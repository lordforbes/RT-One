//! « Annuler » de la Configuration : revient aux réglages d'avant l'ouverture de la page, ou du dernier « Sauver ».
//!
//! Seul ce qui a été changé dans la Configuration est défait. Ce que RT One ou une autre fenêtre change pendant ce
//! temps (boutons Playlists, Publicités, Événements, dossiers retrouvés...) est noté au passage et reste.

use crate::app::App;
use crate::ftp::FtpCfg;
use crate::model::{Database, Settings};
use crate::streaming::{EncoderCfg, WebcastCfg};
use serde_json::Value;

/// Changés par la Configuration hors de sa page : la touche ou le bouton MIDI attendu arrive par la fenêtre.
const OURS: [&str; 1] = ["controls"];

#[derive(Default)]
pub struct CfgUndo {
    /// Réglages auxquels « Annuler » revient.
    base: Value,
    /// Réglages à la fin de l'image précédente.
    last: Value,
    /// Somme de contrôle de `last` : tant qu'elle ne bouge pas, rien n'est recopié (deux fois par image).
    sum: u64,
    dirty: bool,
    /// Encodeurs supprimés pendant qu'ils diffusaient.
    pub cut: Vec<String>,
}

fn sum(db: &Database) -> u64 {
    crate::model::sum(&(&db.settings, &db.webcast, &db.ftp))
}

fn snap(db: &Database) -> Value {
    serde_json::to_value((&db.settings, &db.webcast, &db.ftp)).unwrap_or_default()
}

/// Exemplaires de `a` qui ne sont pas dans `b`.
fn minus(a: &[Value], b: &[Value]) -> Vec<Value> {
    let mut left = b.to_vec();
    let gone = |v: &&Value| match left.iter().position(|x| x == *v) {
        Some(i) => {
            left.swap_remove(i);
            false
        }
        None => true,
    };
    a.iter().filter(gone).cloned().collect()
}

/// Reporte dans `base` ce qui a changé de `old` à `new`.
fn absorb(base: &mut Value, old: &Value, new: &Value) {
    if old == new {
        return;
    }
    match (base, old, new) {
        (Value::Object(b), Value::Object(o), Value::Object(n)) => {
            for k in o.keys().filter(|k| !n.contains_key(*k)) {
                b.remove(k);
            }
            for (k, v) in n.iter().filter(|(k, _)| !OURS.contains(&k.as_str())) {
                match (b.get_mut(k), o.get(k)) {
                    (Some(b), Some(o)) => absorb(b, o, v),
                    (_, Some(o)) if o == v => {}
                    _ => drop(b.insert(k.clone(), v.clone())),
                }
            }
        }
        // Une liste changée des deux côtés : seuls les ajouts et les retraits sont reportés.
        (Value::Array(b), Value::Array(o), Value::Array(n)) if b != o => {
            // Même valeur plusieurs fois (horloge « A, B, A ») : chaque exemplaire compte.
            for v in minus(o, n) {
                if let Some(i) = b.iter().rposition(|x| *x == v) {
                    b.remove(i);
                }
            }
            for v in minus(n, o) {
                if b.iter().filter(|x| **x == v).count() < n.iter().filter(|x| **x == v).count() {
                    b.push(v);
                }
            }
        }
        (b, ..) => *b = new.clone(),
    }
}

impl CfgUndo {
    /// Avant de dessiner la page.
    pub fn before(&mut self, db: &Database) {
        let sum = sum(db);
        if sum == self.sum && !self.base.is_null() {
            return;
        }
        self.sum = sum;
        let now = snap(db);
        if self.base.is_null() {
            self.base = now.clone();
        } else if let (Value::Array(b), Value::Array(o), Value::Array(n)) = (&mut self.base, &self.last, &now) {
            // Réglages, webcast et FTP, chacun à sa place.
            for ((b, o), n) in b.iter_mut().zip(o).zip(n) {
                absorb(b, o, n);
            }
        }
        self.last = now;
        self.dirty = self.last != self.base;
    }

    /// Après la page. Vrai si quelque chose peut être annulé.
    pub fn after(&mut self, db: &Database) -> bool {
        let sum = sum(db);
        if sum != self.sum {
            self.sum = sum;
            self.last = snap(db);
            self.dirty = self.last != self.base;
        }
        self.dirty
    }

    /// « Sauver » : il n'y a plus rien à annuler.
    pub fn keep(&mut self) {
        self.base = self.last.clone();
        self.dirty = false;
        self.cut.clear();
    }

    fn old(&self) -> Result<(Settings, WebcastCfg, FtpCfg), serde_json::Error> {
        serde_json::from_value(self.base.clone())
    }
}

/// Pour chaque encodeur de `new`, sa place dans `old`.
fn places(old: &[EncoderCfg], new: &[EncoderCfg]) -> Vec<Option<usize>> {
    let same = |a: &EncoderCfg, b: &EncoderCfg| serde_json::to_value(a).ok() == serde_json::to_value(b).ok();
    let mut free: Vec<bool> = vec![true; old.len()];
    let mut out = vec![None; new.len()];
    let mut take = |out: &mut Vec<Option<usize>>, fits: &dyn Fn(usize, usize) -> bool| {
        for j in 0..new.len() {
            if out[j].is_none() {
                // D'abord à la même place, puis ailleurs.
                out[j] = std::iter::once(j).chain(0..old.len()).find(|i| *i < old.len() && free[*i] && fits(*i, j));
                if let Some(i) = out[j] {
                    free[i] = false;
                }
            }
        }
    };
    take(&mut out, &|i, j| same(&old[i], &new[j]));
    take(&mut out, &|i, j| old[i].server() == new[j].server());
    // Le serveur lui-même a été modifié : même place, si rien n'a été ajouté ni retiré.
    if old.len() == new.len() {
        take(&mut out, &|i, j| i == j);
    }
    out
}

impl App {
    /// « Annuler » : remet les réglages, et tout ce qu'ils avaient déjà changé dans le logiciel.
    /// Rend vrai si la sortie antenne doit être rouverte.
    pub fn cancel_config(&mut self) -> bool {
        let (st, wc, ftp) = match self.w.cfg_undo.old() {
            Ok(o) => o,
            Err(e) => {
                crate::logger::log("ERROR", &format!("Configuration, annuler : {e}"));
                self.status = tf!("Impossible d'annuler : {e}");
                return false;
            }
        };
        let now = std::mem::replace(&mut self.db.settings, st);
        let web = std::mem::replace(&mut self.db.webcast, wc);
        self.db.ftp = ftp;
        let muted = self.screenshot.is_some();
        let mut failed = None;
        let st = &mut self.db.settings;
        if now.lang != st.lang {
            crate::i18n::set(&st.lang);
        }
        if now.start_with_os != st.start_with_os && !muted {
            if let Err(e) = crate::model::set_autostart(st.start_with_os) {
                st.start_with_os = now.start_with_os;
                failed = Some(e);
            }
        }
        if now.ntp_sync != st.ntp_sync {
            crate::ntp::set_enabled(st.ntp_sync);
        }
        if now.log_enabled != st.log_enabled {
            crate::logger::set_enabled(st.log_enabled);
        }
        crate::ping::set_enabled(st.usage_stats && !muted);
        crate::logger::set_diag(st.log_diag);
        if now.air_log != st.air_log {
            crate::airlog::set_enabled(st.air_log && !muted);
        }
        let output = now.output_device != st.output_device;
        if now.music_folders != st.music_folders || now.voice_folder != st.voice_folder {
            self.folders_changed();
        }
        self.w.learn = None;

        // Le VST d'avant, sans attendre.
        if web.dsp.active_plugin() != self.db.webcast.dsp.active_plugin() {
            self.bus.vst.set(self.db.webcast.dsp.active_plugin());
        }
        (self.w.vst_msg_mm, self.w.vst_msg_st) = (None, None);

        // Les encodeurs en marche continuent sans coupure ; un ajout annulé s'arrête.
        let mut runs = std::mem::take(&mut self.encoders);
        let places = places(&web.encoders, &self.db.webcast.encoders);
        let mut retry = std::mem::take(&mut self.enc_watch.retry);
        self.enc_watch.forget();
        self.enc_watch.retry = places.iter().enumerate().filter_map(|(j, p)| Some((j, retry.remove(&(*p)?)?))).collect();
        self.encoders = places.iter().map(|p| p.and_then(|i| runs.get_mut(i).and_then(Option::take))).collect();
        drop(runs);
        let mut cut = std::mem::take(&mut self.w.cfg_undo.cut);
        for (j, p) in places.iter().enumerate() {
            let back = p.is_none().then(|| cut.iter().position(|s| *s == self.db.webcast.encoders[j].server())).flatten();
            if let Some(c) = back {
                cut.remove(c);
                self.start_encoder_auto(j);
            }
        }
        self.w.enc_sel = self.w.enc_sel.min(self.db.webcast.encoders.len().saturating_sub(1));

        self.w.cfg_undo.after(&self.db);
        self.w.cfg_undo.keep();
        // Une sauvegarde automatique a pu écrire entre-temps les réglages annulés.
        self.save();
        self.status = failed.unwrap_or_else(|| t!("Changements annulés").into());
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(db: &mut Database, u: &CfgUndo) {
        (db.settings, db.webcast, db.ftp) = u.old().unwrap();
    }

    /// Tout revient, et « Tout est sauvé » s'affiche de nouveau, même avec beaucoup de dossiers.
    #[test]
    fn annuler_remet_tout() {
        let mut db = Database::default();
        for i in 0..30 {
            db.settings.music_folders.push(format!("D:/son{i}"));
            db.settings.folder_last_used.insert(format!("D:/son{i}"), i);
        }
        db.settings.normalize_lufs = -14.3;
        db.settings.bg_fade = 0.7;
        let first = snap(&db);
        let mut u = CfgUndo::default();
        u.before(&db);
        assert!(!u.after(&db));
        // Plusieurs images, plusieurs pages.
        for n in 0..5 {
            u.before(&db);
            db.settings.station = format!("Autre {n}");
            db.settings.lang = "en".into();
            db.settings.music_folders.remove(3);
            db.settings.normalize_lufs += 0.5;
            db.settings.lock.pin.push('1');
            db.webcast.encoders.push(EncoderCfg::default());
            db.webcast.encoders[0].password.push('x');
            db.webcast.dsp.master_mix.path = "C:/x.vst3".into();
            db.ftp.host.push('h');
            assert!(u.after(&db));
        }
        put(&mut db, &u);
        assert_eq!(snap(&db), first);
        assert!(!u.after(&db), "plus rien à annuler");
        // Une touche apprise arrive hors de la page : elle s'annule aussi.
        u.keep();
        u.before(&db);
        u.after(&db);
        db.settings.controls.clear();
        u.before(&db);
        assert!(u.after(&db));
        put(&mut db, &u);
        assert_eq!(snap(&db), first);
        // « Sauver » : on revient ensuite à ce qui a été sauvé.
        u.before(&db);
        db.settings.station = "Sauvée".into();
        u.after(&db);
        u.keep();
        u.before(&db);
        db.settings.station = "Non".into();
        assert!(u.after(&db));
        put(&mut db, &u);
        assert_eq!(db.settings.station, "Sauvée");
    }

    /// Ce qui change ailleurs pendant que la Configuration est ouverte n'est pas défait.
    #[test]
    fn le_reste_ne_bouge_pas() {
        let mut db = Database::default();
        db.settings.music_folders = vec!["a".into(), "b".into()];
        let mut u = CfgUndo::default();
        u.before(&db);
        db.settings.station = "Autre".into();
        db.settings.music_folders.push("choisi".into());
        assert!(u.after(&db));
        // Entre deux images : boutons de l'antenne, dossier retrouvé tout seul.
        db.settings.sequences_enabled = !db.settings.sequences_enabled;
        db.settings.music_folders.push("trouvé".into());
        db.settings.folder_last_used.insert("trouvé".into(), 5);
        let pub_on = db.settings.sequences_enabled;
        u.before(&db);
        assert!(u.after(&db));
        put(&mut db, &u);
        assert_eq!(db.settings.sequences_enabled, pub_on);
        assert_eq!(db.settings.music_folders, ["a", "b", "trouvé"]);
        assert_eq!(db.settings.folder_last_used.get("trouvé"), Some(&5));
        assert_eq!(db.settings.station, Settings::default().station);
    }

    /// Une liste où la même valeur revient garde chaque exemplaire.
    #[test]
    fn listes_avec_doublons() {
        let v = |s: &str| Value::Array(s.chars().map(|c| Value::String(c.into())).collect());
        let merge = |base: &str, old: &str, new: &str| {
            let mut b = v(base);
            absorb(&mut b, &v(old), &v(new));
            b.as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect::<String>()
        };
        // Changé dans la page (« x » ajouté), puis ailleurs.
        assert_eq!(merge("aba", "abax", "abaxa"), "abaa");
        assert_eq!(merge("aba", "abax", "abx"), "ab");
        assert_eq!(merge("aba", "abax", "abax"), "aba");
    }

    #[test]
    fn les_encodeurs_gardent_leur_diffusion() {
        let e = |host: &str| EncoderCfg { host: host.into(), kind: crate::streaming::ServerKind::Icecast, ..Default::default() };
        let (a, b, c) = (e("a"), e("b"), e("c"));
        let louder = EncoderCfg { bitrate: 320, ..a.clone() };
        let l = |v: &[&EncoderCfg]| v.iter().map(|e| (*e).clone()).collect::<Vec<_>>();
        // Ajout annulé, suppression annulée, débit changé, adresse changée.
        assert_eq!(places(&l(&[&a, &b, &c]), &l(&[&a, &b])), [Some(0), Some(1)]);
        assert_eq!(places(&l(&[&b, &c]), &l(&[&a, &b, &c])), [None, Some(0), Some(1)]);
        assert_eq!(places(&l(&[&louder, &b]), &l(&[&a, &b])), [Some(0), Some(1)]);
        assert_eq!(places(&l(&[&c, &b]), &l(&[&a, &b])), [Some(0), Some(1)]);
        assert_eq!(places(&l(&[&a, &a]), &l(&[&a, &a])), [Some(0), Some(1)]);
    }
}
