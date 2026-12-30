//! Ce qui compose une plage de publicité un jour donné, avec les règles de l'antenne : fichiers permanents et
//! programmés, alternance entre horaires, places « Premier » et « Dernier », habillage.

use crate::ads::{day_key, random_client, seq_open, spot_open, weekday, RANDOM_LABEL};
use crate::app::App;
use crate::i18n::tr;
use crate::model::*;
use crate::theme::*;
use crate::widgets::{self, col_widths, grid_row, header_row, Cell, Icon};
use chrono::{Duration, NaiveDate, Timelike};
use egui::{vec2, Color32, RichText, Ui};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Before,
    Ad,
    Between,
    After,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Airs,
    /// Maximum quotidien déjà atteint.
    Maxed,
    /// Hors de ses dates, de ses jours ou de ses heures.
    Closed,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub part: Part,
    /// Fichier publicitaire ; absent pour l'habillage et un fichier au hasard.
    pub spot: Option<u64>,
    /// Client, ou nature de l'habillage.
    pub who: String,
    pub title: String,
    pub secs: f64,
    /// Programmé pour ce jour-là, et non présent à chaque passage.
    pub planned: bool,
    pub state: State,
    pub kind: ItemKind,
}

impl Line {
    fn airs(&self) -> bool {
        self.state == State::Airs
    }
}

/// Publicités diffusées et durée totale, habillage compris.
pub fn totals(lines: &[Line]) -> (usize, f64) {
    (lines.iter().filter(|l| l.part == Part::Ad && l.airs()).count(), lines.iter().filter(|l| l.airs()).map(|l| l.secs).sum())
}

impl Database {
    /// Séquence dont le contenu passe à l'horaire de `seq` ce jour-là : elle-même, ou une autre du même nom
    /// quand les horaires alternent.
    pub fn sequence_source<'a>(&'a self, seq: &'a Sequence, date: NaiveDate) -> &'a Sequence {
        use chrono::Datelike;
        if !seq.group_rotation {
            return seq;
        }
        let (key, wd) = (day_key(date), weekday(date));
        let mut group: Vec<&Sequence> = self
            .sequences
            .iter()
            .filter(|s| (s.id == seq.id || seq_open(s, &key, wd)) && s.group_rotation && crate::ads::same_name(&s.title, &seq.title))
            .collect();
        group.sort_by_key(|s| (s.time, s.id));
        match group.iter().position(|s| s.id == seq.id) {
            Some(pos) if group.len() > 1 => group[(pos + date.num_days_from_ce().unsigned_abs() as usize) % group.len()],
            _ => seq,
        }
    }

    /// Contenu de la plage ce jour-là, dans l'ordre prévu ; les fichiers qui ne passeront pas sont à la fin.
    pub fn sequence_content(&self, seq: &Sequence, date: NaiveDate, hour: usize) -> Vec<Line> {
        let (key, wd) = (day_key(date), weekday(date));
        let src = self.sequence_source(seq, date);
        let placed = self.placed_in(src.id, &key);
        let today = date == crate::ntp::now().date_naive();
        let ad = |id: u64, state: Option<State>| -> Line {
            let client = random_client(id);
            let sp = self.spots.iter().find(|s| s.id == id);
            let planned = placed.contains(&id);
            let full = today && !planned && self.ad_full(id, &key);
            Line {
                part: Part::Ad,
                spot: sp.map(|s| s.id),
                who: client.or(sp.map(|s| s.client_id)).map(|c| self.client_name(c)).unwrap_or_default(),
                title: if client.is_some() { tr(RANDOM_LABEL).into() } else { sp.map(|s| s.title.clone()).unwrap_or_default() },
                secs: self.ad_seconds(id, &key),
                planned: planned && !src.spot_ids.contains(&id),
                state: state.unwrap_or(if full { State::Maxed } else { State::Airs }),
                kind: ItemKind::Spot,
            }
        };
        let rank = |l: &Line| match l.spot.and_then(|id| self.spots.iter().find(|s| s.id == id)).map(|s| s.position) {
            Some(0) => 0,
            Some(1) => 2,
            _ => 1,
        };
        let all: Vec<Line> = self.sequence_spots(src, &placed, &key, wd, hour).into_iter().map(|id| ad(id, None)).collect();
        let (mut ads, mut out_of): (Vec<Line>, Vec<Line>) = all.into_iter().partition(Line::airs);
        ads.sort_by_key(rank);
        // Rattachés à la plage, mais pas valables à ce moment.
        let mut seen = std::collections::HashSet::new();
        for id in src.spot_ids.iter().chain(&placed).filter(|id| seen.insert(**id)) {
            if self.spots.iter().any(|s| s.id == *id && !spot_open(s, &key, wd, hour)) {
                out_of.push(ad(*id, Some(State::Closed)));
            }
        }
        if ads.is_empty() {
            return out_of;
        }
        let pkg = self.packaging_by_id(seq.packaging_id);
        let wrap = |part: Part, list: &[PlaylistItem], old: &str| -> Vec<Line> {
            let line = |kind: ItemKind, title: String, secs: f64| Line { part, spot: None, who: kind.label().into(), title, secs, planned: false, state: State::Airs, kind };
            if list.is_empty() {
                return if old.is_empty() { vec![] } else { vec![line(ItemKind::Jingle, old.into(), 4.0)] };
            }
            // La durée de chacun dépend de ce qui le suit.
            (0..list.len()).map(|i| line(list[i].kind, list[i].title.clone(), self.packaging_duration(&list[i..]) - self.packaging_duration(&list[i + 1..]))).collect()
        };
        let mut out = wrap(Part::Before, &pkg.before, &seq.jingle_before);
        let n = ads.len();
        for (i, l) in ads.into_iter().enumerate() {
            out.push(l);
            if i + 1 < n {
                out.extend(wrap(Part::Between, &pkg.between, ""));
            }
        }
        out.extend(wrap(Part::After, &pkg.after, &seq.jingle_after));
        out.extend(out_of);
        out
    }

    /// Prochaine plage active de la journée, sinon la première.
    pub fn next_sequence(&self) -> Option<u64> {
        let now = crate::ntp::now();
        let (key, wd, sod) = (day_key(now.date_naive()), weekday(now.date_naive()), now.num_seconds_from_midnight());
        let mut open: Vec<&Sequence> = self.sequences.iter().filter(|s| seq_open(s, &key, wd)).collect();
        open.sort_by_key(|s| s.time);
        open.iter().find(|s| s.time >= sod).or(open.first()).copied().or(self.sequences.first()).map(|s| s.id)
    }
}

fn state_label(l: &Line) -> (&'static str, Color32) {
    match (l.state, l.part) {
        (State::Closed, _) => (t!("Pas ce jour-là"), WARN()),
        (State::Maxed, _) => (t!("Maximum du jour atteint"), WARN()),
        (_, Part::Ad) if l.planned => (t!("Programmé ce jour-là"), ACCENT_TEXT()),
        (_, Part::Ad) => (t!("À chaque passage"), SOFT()),
        _ => (t!("Habillage"), MUTED()),
    }
}

/// Liste de ce que contient la plage. Rend le fichier publicitaire sur lequel on a cliqué.
pub fn table(ui: &mut Ui, salt: &str, lines: &[Line], start: u32, narrow: bool, on: impl Fn(u64) -> bool) -> Option<u64> {
    let w = ui.available_width() - 14.0;
    let widths = if narrow { col_widths(&[28.0, -1.0, -1.2, 52.0, 0.01, 0.01], w) } else { col_widths(&[34.0, -1.0, -1.3, 58.0, 78.0, 190.0], w) };
    let (at, why) = if narrow { ("", "") } else { (t!("^Passe à"), t!("Présence")) };
    header_row(ui, &["", t!("Client"), t!("Titre"), t!("^Durée"), at, why], &widths, None);
    let mut clicked = None;
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let mut t = start as f64;
        for (i, l) in lines.iter().enumerate() {
            let ad = l.part == Part::Ad;
            let c = |c: Color32| if l.airs() { c } else { FAINT() };
            let (icon, tint) = if ad { (widgets::glyph(Icon::Spot), c(WARN())) } else { widgets::kind_icon(l.kind) };
            let who = Cell::new(l.who.clone()).fg(c(if ad { TEXT() } else { MUTED() }));
            let (why, ink) = state_label(l);
            let cells = [
                Cell::icon((icon, tint)),
                if ad { who.bold() } else { who },
                Cell::new(if l.title.is_empty() { "—".into() } else { l.title.clone() }).fg(c(if ad { SOFT() } else { MUTED() })),
                Cell::num(dur(l.secs)).fg(c(if ad { TEXT() } else { MUTED() })).center(),
                Cell::num(if l.airs() { fmt_hms(t as i64 % 86400) } else { "—".into() }).fg(c(MUTED())).center(),
                Cell::new(why).fg(ink),
            ];
            let resp = grid_row(ui, &cells, &widths, l.spot.is_some_and(&on), ui.id().with((salt, i)));
            let resp = if narrow && !l.airs() { resp.on_hover_text(why) } else { resp };
            if resp.clicked() {
                clicked = l.spot;
            }
            if l.airs() {
                t += l.secs;
            }
        }
    });
    clicked
}

impl App {
    /// Choix de la plage et du jour, en haut de l'onglet Objets.
    pub(crate) fn content_bar(&mut self, ui: &mut Ui) {
        let mut order: Vec<(u64, String)> = self.db.sequences.iter().map(|s| (s.id, format!("{}  {}", fmt_hms(s.time as i64), s.title))).collect();
        order.sort_by(|a, b| a.1.cmp(&b.1));
        let sp = &mut self.w.spot;
        if !sp.sel_seq.is_some_and(|id| order.iter().any(|o| o.0 == id)) {
            sp.sel_seq = self.db.next_sequence();
        }
        let at = order.iter().position(|o| Some(o.0) == sp.sel_seq);
        ui.horizontal_wrapped(|ui| {
            small_label(ui, t!("Plage"));
            if btn(ui, Look::Neutral, "‹", vec2(28.0, 30.0), at.is_some_and(|i| i > 0)).on_hover_text(t!("Plage précédente")).clicked() {
                sp.sel_seq = at.map(|i| order[i - 1].0);
            }
            let shown = at.map(|i| order[i].1.clone()).unwrap_or_else(|| t!("Aucune plage").into());
            egui::ComboBox::from_id_salt("content_seq").selected_text(shown).width(250.0).height(320.0).truncate().show_ui(ui, |ui| {
                for (id, label) in &order {
                    ui.selectable_value(&mut sp.sel_seq, Some(*id), label);
                }
            });
            if btn(ui, Look::Neutral, "›", vec2(28.0, 30.0), at.is_some_and(|i| i + 1 < order.len())).on_hover_text(t!("Plage suivante")).clicked() {
                sp.sel_seq = at.map(|i| order[i + 1].0);
            }
            ui.add_space(12.0);
            small_label(ui, t!("Jour"));
            if btn(ui, Look::Neutral, "‹ ", vec2(28.0, 30.0), true).on_hover_text(t!("Jour précédent")).clicked() {
                sp.content_day -= 1;
            }
            let date = crate::ntp::now().date_naive() + Duration::days(sp.content_day);
            let day = format!("{} {}", crate::windows::days_label(&(0..7).map(|i| i == weekday(date)).collect::<Vec<_>>()), date.format("%d/%m/%Y"));
            ui.label(RichText::new(day).font(bold(12.5)).color(TEXT()));
            if btn(ui, Look::Neutral, "› ", vec2(28.0, 30.0), true).on_hover_text(t!("Jour suivant")).clicked() {
                sp.content_day += 1;
            }
            if sp.content_day != 0 && push(ui, t!("Aujourd'hui")) {
                sp.content_day = 0;
            }
            sp.content_day = sp.content_day.clamp(-366, 366);
        });
        // L'onglet Séquences reste sur la même plage.
        if !sp.sel_seq.is_some_and(|id| sp.multi.seqs.contains(&id)) {
            sp.multi.seqs = sp.sel_seq.into_iter().collect();
        }
    }

    /// Contenu de la plage choisie, et ce qu'il faut en savoir ce jour-là.
    pub(crate) fn content_lines(&self) -> Option<(Sequence, Vec<Line>, Vec<String>)> {
        let seq = self.db.sequences.iter().find(|s| Some(s.id) == self.w.spot.sel_seq)?.clone();
        let date = crate::ntp::now().date_naive() + Duration::days(self.w.spot.content_day);
        let lines = self.db.sequence_content(&seq, date, seq.time as usize / 3600);
        let mut notes = vec![];
        if !seq.enabled {
            notes.push(t!("Cette plage est désactivée : elle ne passera pas.").to_string());
        } else if !seq_open(&seq, &day_key(date), weekday(date)) {
            notes.push(t!("Cette plage ne passe pas ce jour-là (jours ou dates de la séquence).").to_string());
        }
        let src = self.db.sequence_source(&seq, date);
        if src.id != seq.id {
            notes.push(tf!("Horaires alternés : ce jour-là, cette plage diffuse le contenu de celle de {}.", fmt_hms(src.time as i64)));
        }
        if seq.rotation {
            notes.push(t!("Rotation interne : l'ordre des publicités change à chaque passage.").to_string());
        }
        Some((seq, lines, notes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> (Database, NaiveDate) {
        let mut db = Database::default();
        db.clients = vec![Client { id: 1, name: "Boulangerie".into(), ..Default::default() }, Client { id: 2, name: "Garage".into(), ..Default::default() }];
        let spot = |id, client_id, title: &str, position| Spot { id, client_id, title: title.into(), duration: 20.0, position, ..Default::default() };
        db.spots = vec![spot(10, 1, "Pain", 1), spot(11, 2, "Pneus", 3), spot(12, 2, "Vidange", 0), Spot { end_date: "2020-01-01".into(), ..spot(13, 1, "Vieux", 3) }];
        db.sequences = vec![
            Sequence { id: 20, time: 11 * 3600 + 45 * 60, title: "PUB".into(), spot_ids: vec![10, 11, 13], ..Default::default() },
            Sequence { id: 21, time: 12 * 3600 + 45 * 60, title: "pub ".into(), spot_ids: vec![11], ..Default::default() },
        ];
        let jingle = |t: &str, end| PlaylistItem { kind: ItemKind::Jingle, title: t.into(), marks: Marks { end, ..Default::default() }, ..Default::default() };
        db.ad_packaging.before = vec![jingle("Intro", 5.0)];
        db.ad_packaging.between = vec![jingle("Virgule", 2.0)];
        // Un lundi.
        let day = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        db.spot_plan = vec![Placement { date: day_key(day), seq_id: 20, spot_id: 12 }];
        (db, day)
    }

    #[test]
    fn contenu_d_une_plage() {
        let (db, day) = base();
        let q = &db.sequences[0];
        let l = db.sequence_content(q, day, 11);
        let titles: Vec<&str> = l.iter().map(|x| x.title.as_str()).collect();
        // « Premier » devant, « Dernier » derrière, le fichier périmé à part.
        assert_eq!(titles, ["Intro", "Vidange", "Virgule", "Pneus", "Virgule", "Pain", "Vieux"]);
        assert!(l[1].planned && !l[3].planned);
        assert_eq!((l[6].state, l[1].who.as_str()), (State::Closed, "Garage"));
        let (n, secs) = totals(&l);
        assert_eq!(n, 3);
        assert!((secs - db.sequence_duration_on(q, day)).abs() < 0.01, "{secs}");
        // Le lendemain, plus rien de programmé.
        assert_eq!(totals(&db.sequence_content(q, day.succ_opt().unwrap(), 11)).0, 2);
        // Une plage dont rien ne passe n'a pas d'habillage.
        let seule = Sequence { spot_ids: vec![13], id: 99, ..q.clone() };
        let l = db.sequence_content(&seule, day, 11);
        assert_eq!((l.len(), totals(&l)), (1, (0, 0.0)));
    }

    /// Ce que la liste annonce est ce que l'antenne insère.
    #[test]
    fn comme_a_l_antenne() {
        let (mut db, day) = base();
        db.sequences.iter_mut().for_each(|s| s.group_rotation = true);
        let mut e = crate::engine::Engine::new();
        let mut sources = std::collections::HashSet::new();
        for d in [day, day.succ_opt().unwrap()] {
            for q in db.sequences.clone() {
                let hour = q.time as usize / 3600;
                let vu: Vec<String> = db.sequence_content(&q, d, hour).iter().filter(|l| l.airs()).map(|l| if l.part == Part::Ad { format!("{} - {}", l.who, l.title) } else { l.title.clone() }).collect();
                let joue: Vec<String> = e.build_sequence_items(&mut db, &q, &day_key(d), hour, weekday(d)).iter().skip(1).map(|i| i.title.clone()).collect();
                assert_eq!(vu, joue);
                sources.insert((q.id, db.sequence_source(&q, d).id));
            }
        }
        assert_eq!(sources.len(), 4, "les horaires alternent d'un jour à l'autre");
    }

    #[test]
    fn maximum_du_jour() {
        let (mut db, _) = base();
        let today = crate::ntp::now().date_naive();
        db.spots[1].max_per_day = 2;
        (db.spots[1].plays_today, db.spots[1].plays_date) = (2, day_key(today));
        let l = db.sequence_content(&db.sequences[0], today, 11);
        assert_eq!(l.iter().find(|x| x.title == "Pneus").unwrap().state, State::Maxed);
        assert_eq!(totals(&l).0, 1);
    }
}
