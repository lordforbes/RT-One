//! Cartes son perdues en route : débranchées, ou pilote réinitialisé par Windows.
//!
//! L'antenne passe aussitôt sur une autre sortie sans rien couper, puis revient sur sa carte dès qu'elle est là. Le webcast
//! et la pige se rebranchent de même. La liste des cartes est lue dans une tâche à part : elle peut être lente.

use crate::app::{App, View};
use crate::audio::{Audio, INTERNAL_OUT, NONE_DEVICE};
use crate::engine::Role;
use crate::theme::*;
use crate::windows::CfgPage;
use egui::{vec2, RichText, Stroke, Ui};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Une carte qui marche lit du son cent fois par seconde.
const STUCK: Duration = Duration::from_secs(2);
/// Attente entre deux recherches d'une carte absente. Elle s'allonge si la carte est là mais refuse de s'ouvrir.
const WAIT: u64 = 5;
const WAIT_MAX: u64 = 120;

const AIR: usize = 0;
const CARTS: usize = 1;
const MONITOR: usize = 2;
const CAPTURE: usize = 3;

/// Sorties et entrées présentes.
type Found = (Vec<String>, Vec<String>);

pub struct Cards {
    at: Instant,
    /// Contrôles de suite où la carte ne lisait plus rien.
    stuck: [u8; 3],
    /// Prochaine recherche, et attente en cours, pour chaque carte.
    next: [Option<Instant>; 4],
    wait: [u64; 4],
    rx: Option<Receiver<Found>>,
    /// Prochain essai de la pige qui n'a pas pu démarrer.
    pub logger: Option<Instant>,
}

impl Default for Cards {
    fn default() -> Self {
        Cards { at: Instant::now(), stuck: [0; 3], next: [None; 4], wait: [WAIT; 4], rx: None, logger: None }
    }
}

/// La carte demandée est-elle dans la liste ? Les deux premiers noms ne sont pas de vraies cartes.
fn there(found: &Found, want: &str) -> bool {
    let (list, name) = match want.strip_prefix("Entrée : ") {
        Some(n) => (&found.1, n),
        None => (&found.0, want.strip_prefix("Boucle : ").unwrap_or(want)),
    };
    let real = list.get(2..).unwrap_or_default();
    match name {
        "Sortie par défaut" | "Entrée par défaut" => !real.is_empty(),
        n => real.iter().any(|d| d.trim().eq_ignore_ascii_case(n.trim())),
    }
}

impl App {
    /// À chaque image ; ne fait quelque chose qu'une fois par seconde.
    pub(crate) fn cards_tick(&mut self) {
        if self.screenshot.is_some() || self.cards.at.elapsed().as_millis() < 1000 {
            return;
        }
        self.cards.at = Instant::now();
        for k in [AIR, CARTS, MONITOR] {
            let a = [&self.audio, &self.cart_out, &self.monitor][k];
            self.cards.stuck[k] = if a.stuck(STUCK) { self.cards.stuck[k] + 1 } else { 0 };
            if self.cards.stuck[k] >= 2 {
                self.cards.stuck[k] = 0;
                self.card_lost(k);
            }
        }
        if let Some(why) = self.bus.watch() {
            self.announce(tf!("Carte captée pour le webcast et la pige : {why}. RT One la reprend dès qu'elle revient."));
        }

        let bad = [
            self.audio.fallback || self.audio.error.is_some(),
            self.cart_out.error.is_some(),
            self.monitor.error.is_some(),
            self.bus.waiting(),
        ];
        for k in 0..4 {
            if !bad[k] {
                (self.cards.next[k], self.cards.wait[k]) = (None, WAIT);
            } else if self.cards.next[k].is_none() {
                self.cards.next[k] = Some(Instant::now() + Duration::from_secs(WAIT));
            }
        }
        let due = |c: &Cards, k: usize| c.next[k].is_some_and(|t| t <= Instant::now());
        match self.cards.rx.as_ref().map(|rx| rx.try_recv()) {
            None if (0..4).any(|k| due(&self.cards, k)) => {
                let (tx, rx) = channel();
                self.cards.rx = Some(rx);
                std::thread::spawn(move || drop(tx.send((crate::audio::output_devices(), crate::audio::input_devices()))));
            }
            Some(Ok(found)) => {
                self.cards.rx = None;
                for k in (0..4).filter(|k| due(&self.cards, *k)).collect::<Vec<_>>() {
                    self.cards.next[k] = Some(Instant::now() + Duration::from_secs(self.cards.wait[k]));
                    let want = [&self.db.settings.output_device, &self.db.settings.cart_device, &self.db.settings.preview_device, &self.db.webcast.capture_device][k];
                    if there(&found, want) {
                        self.cards.wait[k] = (self.cards.wait[k] * 2).min(WAIT_MAX);
                        self.card_back(k);
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => self.cards.rx = None,
            _ => {}
        }

        if self.cards.logger.is_some_and(|t| t.elapsed().as_secs() >= 10) {
            self.cards.logger = None;
            if self.db.webcast.logger.enabled && self.logger.is_none() {
                self.start_logger();
            }
        }
    }

    /// La carte ne lit plus rien.
    fn card_lost(&mut self, k: usize) {
        let st = &self.db.settings;
        let name = crate::bus::device_label([&st.output_device, &st.cart_device, &st.preview_device][k]);
        match k {
            AIR => {
                let want = st.output_device.clone();
                self.audio.change(false, &want);
                let now = match (&self.audio.error, self.audio.fallback) {
                    (Some(_), _) => t!("aucune carte ne s'ouvre, seul le webcast garde le son"),
                    (None, true) => t!("l'antenne passe par la sortie par défaut"),
                    (None, false) => t!("elle a été rouverte"),
                };
                self.announce(tf!("Carte son de l'antenne perdue ({name}) : {now}"));
            }
            CARTS => {
                self.engine.decks.retain(|d| d.role != Role::Cart);
                self.cart_out = Audio::carts(false, &st.cart_device);
                self.announce(tf!("Carte son du cartoucheur perdue ({name})"));
            }
            _ => {
                self.reopen_monitor();
                self.announce(tf!("Carte son de la pré-écoute perdue ({name})"));
            }
        }
    }

    /// La carte absente est de retour : on la reprend.
    fn card_back(&mut self, k: usize) {
        let ok = match k {
            AIR => {
                let want = self.db.settings.output_device.clone();
                self.audio.change(false, &want);
                self.audio.error.is_none() && !self.audio.fallback
            }
            CARTS => {
                self.cart_out = Audio::carts(false, &self.db.settings.cart_device);
                self.cart_out.error.is_none()
            }
            MONITOR => {
                self.reopen_monitor();
                self.monitor.error.is_none()
            }
            _ => {
                self.bus.retry();
                return;
            }
        };
        if ok {
            let t = [t!("La carte son de l'antenne est revenue"), t!("La carte son du cartoucheur est revenue"), t!("La carte son de la pré-écoute est revenue")][k];
            self.announce(t.into());
        }
    }

    /// Ce qui ne va pas avec la carte de l'antenne, tant que cela dure.
    pub(crate) fn card_alert(&self) -> Option<String> {
        let name = crate::bus::device_label(&self.db.settings.output_device);
        if self.audio.error.is_some() {
            return Some(tf!("Carte son de l'antenne absente ({name}) : on n'entend plus rien ici, seul le webcast garde le son"));
        }
        self.audio.fallback.then(|| tf!("Carte son de l'antenne absente ({name}) : l'antenne passe par la sortie par défaut"))
    }

    pub(crate) fn card_banner(&mut self, ui: &mut Ui) {
        if let Some(t) = self.card_alert().filter(|_| self.screenshot.is_none()) {
            egui::Frame::none().fill(BAD().gamma_multiply(0.16)).stroke(Stroke::new(1.0_f32, BAD())).rounding(6.0).inner_margin(egui::Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(G_WARNING).font(icons(14.0)).color(BAD()));
                    ui.label(RichText::new(t).font(bold(12.0)).color(BAD()));
                });
            });
        }
        let st = &self.db.settings;
        let same = st.preview_device == st.output_device && ![INTERNAL_OUT, NONE_DEVICE].contains(&st.output_device.as_str());
        if !same || st.preview_on_air_ok {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(G_WARNING).font(icons(14.0)).color(CAUTION()));
            ui.label(RichText::new(t!("La pré-écoute sort sur la même carte que l'antenne : ce que vous écoutez s'y entend")).font(bold(12.0)).color(CAUTION()));
            if btn(ui, Look::Neutral, t!("Choisir la carte"), vec2(0.0, 26.0), true).clicked() {
                self.w.cfg_page = CfgPage::Audio;
                self.show(View::Config);
            }
            if btn(ui, Look::Ghost, t!("C'est voulu"), vec2(0.0, 26.0), true).on_hover_text(t!("Ne plus afficher ce rappel")).clicked() {
                self.db.settings.preview_on_air_ok = true;
                self.save();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrouve_la_carte_dans_la_liste() {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let f = (v(&["Sortie par défaut", INTERNAL_OUT, "Carte USB"]), v(&["Entrée par défaut", NONE_DEVICE]));
        assert!(there(&f, "carte usb ") && there(&f, "Boucle : Carte USB") && there(&f, "Sortie par défaut"));
        assert!(!there(&f, "Autre carte") && !there(&f, "Entrée : Carte USB") && !there(&f, "Entrée : Entrée par défaut"));
    }
}
