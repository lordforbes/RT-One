//! La file à l'antenne pilotée depuis RT Link (vue « Direct »).
//!
//! RT One envoie les premières lignes de la file dès qu'elles changent (`frame`). RT Link les modifie chez
//! lui et renvoie la liste voulue avec celle d'où il est parti : seule la différence est appliquée, ligne
//! par ligne. Un titre parti à l'antenne pendant la modification ne revient donc pas, et ce qui a changé
//! ici entre-temps reste.

use crate::app::App;
use crate::controls::Control;
use crate::engine::{self, Engine, Mode};
use crate::model::*;
use crate::remote::{complete_songs, LiveItem, RemoteState};
use crate::windows::{is_ad_queue_item, queue_sequence_bounds};
use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Lignes montrées à distance.
pub const ROWS: usize = 20;
const EVERY: Duration = Duration::from_millis(100);

/// Une ligne voulue. `item` : son contenu, s'il est nouveau ou s'il a changé.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AirRow {
    pub uid: u64,
    pub item: Option<PlaylistItem>,
}

/// `base` : numéros des lignes d'où RT Link est parti ; `rows` : ce qu'il veut à la place.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AirEdit {
    pub seq: u32,
    pub base: Vec<u64>,
    pub rows: Vec<AirRow>,
    /// Points changés sur l'objet en cours de diffusion.
    pub current: Option<PlaylistItem>,
    /// Reçue illisible : seul son numéro compte.
    #[serde(skip)]
    pub bad: bool,
}

/// Bouton pressé à distance.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AirControl {
    pub what: String,
    pub on: bool,
    /// Ligne de la file, ou playlist à charger.
    pub id: u64,
    pub items: Vec<PlaylistItem>,
}

#[derive(Default)]
pub struct AirState {
    pub edits: Vec<AirEdit>,
    pub controls: Vec<AirControl>,
    /// Dernière modification appliquée, et numéros donnés à ses nouvelles lignes.
    pub ack: u32,
    pub ids: Vec<(u64, u64)>,
    /// Ce qui n'a pas pu se faire. `note_no` change à chaque message.
    pub note: String,
    pub note_no: u32,
    /// Dernière copie de la file (JSON), renvoyée quand `rev` change.
    pub frame: Arc<Vec<u8>>,
    pub rev: u64,
    last: Option<Instant>,
    /// Spectre de l'objet en cours (`wave`), renvoyé quand `wave_rev` change, et l'objet dont il vient.
    pub wave: Arc<Vec<u8>>,
    pub wave_rev: u64,
    wave_of: Option<(u64, String)>,
    /// Sons de cette copie, que RT Link peut écouter.
    pub paths: Vec<String>,
}

impl AirState {
    /// Modification illisible : acquittée à son tour, sans rien changer.
    pub(crate) fn refuse(&mut self, seq: u32) {
        self.edits.push(AirEdit { seq, bad: true, ..Default::default() });
    }

    pub(crate) fn say(&mut self, note: String) {
        if !note.is_empty() {
            self.note = note;
            self.note_no += 1;
        }
    }
}

#[derive(Serialize)]
struct Frame<'a> {
    ack: u32,
    ids: &'a [(u64, u64)],
    note: &'a str,
    note_no: u32,
    total: usize,
    items: &'a [PlaylistItem],
    current: Option<&'a PlaylistItem>,
    /// Fond sonore à l'antenne, que l'éditeur de mix montre sous l'objet en cours.
    bed: Option<&'a PlaylistItem>,
    history: Vec<LiveItem>,
}

/// Spectre à envoyer : numéro de l'objet, puis une crête par octet (`PEAKS_PER_SEC`), environ 5 Ko par chanson.
fn wave(uid: u64, peaks: &[f32]) -> Vec<u8> {
    let mut v = uid.to_le_bytes().to_vec();
    v.extend(peaks.iter().map(|p| (p.clamp(0.0, 1.0) * 255.0).round() as u8));
    v
}

fn at(q: &[PlaylistItem], uid: u64) -> Option<usize> {
    q.iter().position(|i| i.uid == uid)
}

/// Retire une ligne avec les protections des publicités de RT One. Faux si elle doit rester.
fn remove(db: &mut Database, uid: u64, gone: &mut Vec<PlaylistItem>) -> bool {
    let Some(i) = at(&db.queue, uid) else { return true };
    if is_ad_queue_item(&db.queue, i) {
        if db.settings.ads_lock_delete {
            return false;
        }
        if let Some((s, e)) = queue_sequence_bounds(&db.queue, i).filter(|_| db.settings.ads_as_block) {
            gone.extend(db.queue.drain(s..e));
            return true;
        }
    }
    gone.push(db.queue.remove(i));
    true
}

/// Met une nouvelle ligne à la place `i`, comme les fenêtres d'insertion : un modèle ou une publicité
/// amène son contenu du moment, un créneau aléatoire est tiré au sort. Rend les numéros donnés.
fn insert(e: &mut Engine, db: &mut Database, i: usize, mut it: PlaylistItem, expand: bool) -> Vec<u64> {
    let i = i.min(db.queue.len());
    let before = db.queue.len();
    it.uid = db.new_id();
    it.speed = 1.0;
    match it.kind {
        ItemKind::Template => e.insert_template(db, i, &it),
        ItemKind::SequenceMarker if expand => {
            let seq = it.sequence_id.and_then(|id| db.sequences.iter().find(|s| s.id == id)).cloned();
            let now = crate::ntp::now();
            let items = match seq {
                Some(s) => e.build_sequence_items(db, &s, &now.format("%Y-%m-%d").to_string(), now.hour() as usize, now.weekday().num_days_from_monday() as usize),
                None => vec![it],
            };
            db.queue.splice(i..i, items);
        }
        _ => {
            it = draw(e, db, i, it);
            complete_songs(db, std::slice::from_mut(&mut it));
            db.queue.insert(i, it);
        }
    }
    db.queue[i..i + db.queue.len() - before].iter().map(|x| x.uid).collect()
}

/// Tire au sort un créneau aléatoire pour la place `i`. Une ligne déjà choisie est rendue telle quelle.
fn draw(e: &Engine, db: &mut Database, i: usize, it: PlaylistItem) -> PlaylistItem {
    if it.rule.is_none() || !it.undecided() {
        return it;
    }
    let start = crate::ntp::now().timestamp() + e.time_to_next() as i64;
    let (queued, times) = engine::planned_plays(db, &db.queue, start);
    let start = times.get(i).or(times.last()).copied().unwrap_or(start);
    let mut played = engine::plays_on_air(db, start);
    played.extend(queued);
    let uid = it.uid;
    match engine::resolve_items(db, &mut Rng::seeded(), vec![it.clone()], start, played, false).pop() {
        Some(new) => PlaylistItem { uid, ..new },
        None => it,
    }
}

/// Numéros donnés gardés pour RT Link, qui a pu envoyer d'autres changements avant de les connaître.
const GIVEN: usize = 500;

/// Lignes que RT Link désigne encore par le numéro provisoire d'un envoi précédent.
fn known(e: &mut AirEdit, given: &[(u64, u64)]) {
    for u in e.base.iter_mut().chain(e.rows.iter_mut().map(|r| &mut r.uid)) {
        if let Some((_, real)) = given.iter().find(|g| g.0 == *u) {
            *u = *real;
        }
    }
}

/// Applique une modification à la file. Rend les numéros donnés aux nouvelles lignes, et ce qui a été refusé.
fn apply(e: &mut Engine, db: &mut Database, edit: AirEdit, gone: &mut Vec<PlaylistItem>) -> (Vec<(u64, u64)>, String) {
    let mut note = String::new();
    if let Some(c) = edit.current {
        match e.decks.iter_mut().find(|d| d.current && d.item.uid == c.uid) {
            Some(d) => {
                // Mêmes précautions que l'éditeur de mix : une fin déjà franchie couperait l'antenne.
                let moved = (c.marks.end - d.item.marks.end).abs() > 0.005;
                if d.pos() >= d.item.marks.end.max(1.0) || (moved && c.marks.end <= d.pos() + 0.2) {
                    note = "Trop tard pour changer le mix de l'objet en cours".into();
                } else {
                    if moved {
                        d.ends_at = c.marks.end;
                    }
                    let was = d.item.clone();
                    (d.item.marks, d.item.fade_out, d.item.points) = (c.marks, c.fade_out, c.points);
                    db.learn_points(&[was], std::slice::from_ref(&d.item));
                }
            }
            None => note = "L'objet dont le mix a changé n'est plus à l'antenne".into(),
        }
    }
    if edit.base.is_empty() && edit.rows.is_empty() {
        return (vec![], note);
    }
    if e.block {
        return (vec![], "La playlist est verrouillée (« Bloc ») : rien n'a été changé".into());
    }

    let wanted = |uid: u64| edit.rows.iter().any(|r| r.uid == uid);
    // Lignes protégées, que RT Link voulait retirer.
    let mut kept_ads: Vec<u64> = vec![];
    for uid in edit.base.iter().filter(|u| !wanted(**u)) {
        if !remove(db, *uid, gone) {
            kept_ads.push(*uid);
        }
    }
    if !kept_ads.is_empty() {
        note = "Suppression des publicités bloquée par la configuration de RT One".into();
    }

    for r in &edit.rows {
        if let (Some(it), Some(i)) = (&r.item, at(&db.queue, r.uid)) {
            let here = &db.queue[i];
            let mut it = PlaylistItem { uid: r.uid, speed: here.speed, guarded: here.guarded, in_loop: here.in_loop, from_template: here.from_template, ..it.clone() };
            // Autres critères pour un créneau déjà tiré : une autre chanson est choisie tout de suite.
            if !db.queue[i].undecided() {
                it = draw(e, db, i, it);
            }
            let was = std::mem::replace(&mut db.queue[i], it.clone());
            db.learn_points(&[was], &[it]);
        }
    }

    // L'ordre n'est repris que si RT Link l'a changé : sinon c'est celui d'ici qui vaut.
    let old: Vec<u64> = edit.base.iter().copied().filter(|u| wanted(*u) && at(&db.queue, *u).is_some()).collect();
    let new: Vec<u64> = edit.rows.iter().map(|r| r.uid).filter(|u| old.contains(u)).collect();
    if old != new {
        let places: Vec<usize> = (0..db.queue.len()).filter(|i| new.contains(&db.queue[*i].uid)).collect();
        let items: Vec<PlaylistItem> = new.iter().filter_map(|u| db.queue.iter().find(|i| i.uid == *u).cloned()).collect();
        for (i, it) in places.into_iter().zip(items) {
            db.queue[i] = it;
        }
    }

    let mut ids = vec![];
    let mut after: Option<u64> = None;
    for (k, r) in edit.rows.iter().enumerate() {
        if edit.base.contains(&r.uid) {
            if at(&db.queue, r.uid).is_some() {
                after = Some(r.uid);
            }
            continue;
        }
        let Some(it) = r.item.clone() else { continue };
        db.learn_points(&[], std::slice::from_ref(&it));
        // À la suite de la ligne d'avant ; si elle est partie à l'antenne, devant celle d'après.
        let next = || edit.rows[k + 1..].iter().find_map(|n| at(&db.queue, n.uid));
        let i = after.and_then(|u| at(&db.queue, u)).map(|i| i + 1).or_else(next).unwrap_or(0);
        // Une séquence copiée avec ses spots est déjà complète.
        let whole = edit.rows.get(k + 1).and_then(|n| n.item.as_ref()).is_some_and(|n| n.sequence_id.is_some() && n.sequence_id == it.sequence_id);
        // Celle qu'elle devait remplacer est protégée, elle reste : pas les deux.
        if it.kind == ItemKind::SequenceMarker && db.queue.get(i).is_some_and(|x| kept_ads.contains(&x.uid)) {
            continue;
        }
        let one = !matches!(it.kind, ItemKind::Template | ItemKind::SequenceMarker) || whole;
        let given = insert(e, db, i, it, !whole);
        if let (true, Some(u)) = (one, given.first()) {
            ids.push((r.uid, *u));
        }
        after = given.last().copied().or(after);
    }
    (ids, note)
}

impl App {
    fn air_control(&mut self, mut c: AirControl) -> String {
        crate::command_run::drop_foreign_launches(&self.db, &mut c.items);
        let e = &mut self.engine;
        match c.what.as_str() {
            "auto" if (e.mode == Mode::Automatic) != c.on => self.control_do(Control::Automatic),
            "pause" if e.paused != c.on => self.control_do(Control::Pause),
            "stop" => self.control_do(Control::Stop),
            "auto" | "pause" => {}
            "skip_intro" => e.skip_intro = c.on,
            "loop_intro" => e.loop_intro = c.on,
            "ignore_mix_end" => e.ignore_mix_end = c.on,
            "refrain" => e.refrain = c.on,
            "block" => e.block = c.on,
            "repeat" => e.repeat = c.on,
            _ if e.block => return "La playlist est verrouillée (« Bloc ») : rien n'a été changé".into(),
            "append" => {
                for it in c.items {
                    let end = self.db.queue.len();
                    insert(&mut self.engine, &mut self.db, end, it, true);
                }
            }
            "load" | "load_top" | "replace" => {
                let Some(p) = self.db.playlists.iter().find(|p| p.id == c.id).cloned() else { return "Cette playlist n'existe plus dans RT One".into() };
                // Comme « Charger Playlist ».
                let insert = match c.what.as_str() {
                    "replace" => QueueInsert::Replace,
                    "load_top" => QueueInsert::Front,
                    _ => QueueInsert::Back,
                };
                self.engine.load_playlist_at(&mut self.db, &SavedPlaylist { append_previous: insert != QueueInsert::Replace, stop_current: false, ..p }, insert);
                self.sel = None;
            }
            "clear" => {
                self.clear_queue();
            }
            "redraw" => {
                let Some(i) = at(&self.db.queue, c.id) else { return "Cette chanson n'est plus dans la file".into() };
                return match self.engine.replace_random(&mut self.db, i) {
                    Some(title) => format!("Remplacé par : {title}"),
                    None => "Aucune autre chanson correspondante trouvée".into(),
                };
            }
            _ => return "Fonction inconnue : mettez RT One à jour".into(),
        }
        String::new()
    }

    /// Applique ce que RT Link demande, puis lui prépare une copie à jour de la file. `on` : le direct est ouvert.
    pub(crate) fn air_tick(&mut self, state: &Arc<Mutex<RemoteState>>, on: bool) {
        let Ok((edits, controls, due, mut given)) = state.lock().map(|mut s| {
            let a = &mut s.air;
            (std::mem::take(&mut a.edits), std::mem::take(&mut a.controls), a.last.is_none_or(|t| t.elapsed() >= EVERY), a.ids.clone())
        }) else {
            return;
        };
        if !on || (!due && edits.is_empty() && controls.is_empty()) {
            return;
        }
        let sel = self.sel.and_then(|s| self.db.queue.get(s)).map(|i| i.uid);
        let (mut notes, mut done) = (vec![], None::<u32>);
        for c in controls {
            notes.push(self.air_control(c));
        }
        for mut e in edits {
            if e.bad {
                done = Some(e.seq);
                continue;
            }
            crate::command_run::drop_foreign_launches(&self.db, e.rows.iter_mut().filter_map(|r| r.item.as_mut()));
            let (seq, mut gone) = (e.seq, vec![]);
            if seq <= 1 {
                // Nouvelle liaison : RT Link recommence sa numérotation.
                given.clear();
            }
            known(&mut e, &given);
            let order = self.queue_order();
            let (ids, note) = apply(&mut self.engine, &mut self.db, e, &mut gone);
            if self.db.settings.ads_as_block {
                engine::gather_ads(&mut self.db.queue, self.engine.ads_on_air());
            }
            self.note_removed(order, gone);
            notes.push(note);
            given.extend(ids);
            given.drain(..given.len().saturating_sub(GIVEN));
            done = Some(seq);
        }
        // La ligne choisie ici reste la même, où qu'elle soit passée.
        self.sel = sel.and_then(|u| at(&self.db.queue, u));

        let Ok(mut s) = state.lock() else { return };
        let a = &mut s.air;
        a.last = Some(Instant::now());
        if let Some(seq) = done {
            (a.ack, a.ids) = (seq, given);
        }
        notes.into_iter().for_each(|n| a.say(n));
        let q = &self.db.queue;
        let items = &q[..q.len().min(ROWS)];
        let current = self.engine.current().map(|d| &d.item);
        let bed = self.engine.music_bed();
        let history = self.db.history.iter().rev().take(15).map(past).collect();
        let f = Frame { ack: a.ack, ids: &a.ids, note: &a.note, note_no: a.note_no, total: q.len(), items, current, bed, history };
        let bytes = serde_json::to_vec(&f).unwrap_or_default();
        if *a.frame != bytes {
            a.frame = Arc::new(bytes);
            a.rev += 1;
            a.paths = items.iter().chain(current).chain(bed).flat_map(crate::remote::sounds_of).map(str::to_string).collect();
        }
        // Le spectre part une fois par objet, dès que l'analyse faite pour l'antenne est prête.
        if let Some(c) = current.filter(|c| c.kind != ItemKind::Stream) {
            let of = Some((c.uid, crate::app::item_key(c)));
            if a.wave_of != of {
                if let Some(an) = self.analyzer.get(&crate::app::item_key(c), c.marks.end.max(1.0)) {
                    a.wave = Arc::new(wave(c.uid, &an.peaks));
                    a.wave_rev += 1;
                    a.wave_of = of;
                }
            }
        }
    }
}

/// Titre passé, tel que RT Link l'affiche.
pub(crate) fn past(h: &LogEntry) -> LiveItem {
    let (artist, title) = crate::theme::names(&h.title);
    LiveItem {
        kind: format!("{:?}", h.kind),
        title,
        artist,
        song_id: h.song_id,
        time_label: chrono::DateTime::from_timestamp(h.when, 0).map(|t| t.with_timezone(&Local).format("%H:%M:%S").to_string()).unwrap_or_default(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(uid: u64, title: &str) -> PlaylistItem {
        PlaylistItem { uid, title: title.into(), path: format!("{title}.mp3"), kind: ItemKind::File, marks: Marks { end: 60.0, ..Default::default() }, ..Default::default() }
    }
    fn base(titles: &str) -> (Engine, Database) {
        let queue = titles.chars().enumerate().map(|(i, c)| line(1 + i as u64, &c.to_string())).collect();
        (Engine::new(), Database { queue, next_id: 100, ..Default::default() })
    }
    fn order(db: &Database) -> String {
        db.queue.iter().map(|i| i.title.as_str()).collect()
    }
    fn edit(base: &[u64], rows: &[(u64, Option<&str>)]) -> AirEdit {
        let rows = rows.iter().map(|(uid, t)| AirRow { uid: *uid, item: t.map(|t| line(*uid, t)) }).collect();
        AirEdit { seq: 1, base: base.to_vec(), rows, ..Default::default() }
    }
    fn run(e: &mut Engine, db: &mut Database, x: AirEdit) -> (Vec<(u64, u64)>, String) {
        apply(e, db, x, &mut vec![])
    }

    #[test]
    fn spectre_compact() {
        let v = wave(258, &[0.0, 0.5, 1.0, 1.7]);
        assert_eq!((&v[..8], &v[8..]), (&258u64.to_le_bytes()[..], &[0, 128, 255, 255][..]));
    }

    #[test]
    fn seule_la_difference_est_appliquee() {
        // RT Link a vu ABCD : il retire B, met X après C, change D. Pendant ce temps A est parti et Z est arrivé.
        let (mut e, mut db) = base("ABCDE");
        db.queue.remove(0);
        db.queue.insert(2, line(50, "Z"));
        let (ids, note) = run(&mut e, &mut db, edit(&[1, 2, 3, 4], &[(1, None), (3, None), (900, Some("X")), (4, Some("d"))]));
        assert_eq!((order(&db).as_str(), ids.len(), note.as_str()), ("CXZdE", 1, ""));
        assert_eq!((ids[0].0, db.queue[1].uid), (900, ids[0].1));
        assert_eq!(db.queue[3].uid, 4);
    }

    #[test]
    fn un_titre_parti_ne_revient_pas() {
        // Modifié, déplacé, ou voisin d'une insertion : A est à l'antenne, il n'est pas remis.
        let (mut e, mut db) = base("ABC");
        db.queue.remove(0);
        run(&mut e, &mut db, edit(&[1, 2, 3], &[(3, None), (1, Some("a")), (900, Some("X")), (2, None)]));
        assert_eq!(order(&db), "CXB");
        let (mut e, mut db) = base("AB");
        db.queue.remove(0);
        run(&mut e, &mut db, edit(&[1, 2], &[(1, None), (900, Some("X")), (2, None)]));
        assert_eq!(order(&db), "XB");
        // File entièrement passée : la nouvelle ligne vient quand même.
        db.queue.clear();
        run(&mut e, &mut db, edit(&[1, 2], &[(1, None), (2, None), (901, Some("Y"))]));
        assert_eq!(order(&db), "Y");
    }

    #[test]
    fn ordre_change_des_deux_cotes() {
        let (mut e, mut db) = base("ABCDE");
        run(&mut e, &mut db, edit(&[1, 2, 3, 4], &[(4, None), (1, None), (2, None), (3, None)]));
        assert_eq!(order(&db), "DABCE");
        // Changé ici seulement : une autre modification ne ramène pas l'ancien ordre.
        run(&mut e, &mut db, edit(&[1, 2, 3, 4], &[(1, None), (2, None), (3, None)]));
        assert_eq!(order(&db), "ABCE");
        db.queue.swap(0, 1);
        run(&mut e, &mut db, edit(&[1, 2, 3], &[(1, None), (2, Some("b")), (3, None)]));
        assert_eq!(order(&db), "bACE");
    }

    #[test]
    fn bloc_et_publicites_protegees() {
        let (mut e, mut db) = base("AB");
        db.queue[0].kind = ItemKind::Spot;
        db.settings.ads_lock_delete = true;
        let (_, note) = run(&mut e, &mut db, edit(&[1, 2], &[]));
        assert!(order(&db) == "A" && !note.is_empty());
        // Remplacée à distance : protégée, elle reste, et l'autre ne s'ajoute pas.
        let other = PlaylistItem { kind: ItemKind::SequenceMarker, title: "S".into(), sequence_id: Some(4), ..Default::default() };
        run(&mut e, &mut db, AirEdit { seq: 1, base: vec![1], rows: vec![AirRow { uid: 900, item: Some(other) }], ..Default::default() });
        assert_eq!(order(&db), "A");
        e.block = true;
        let (_, note) = run(&mut e, &mut db, edit(&[1], &[(1, Some("a")), (9, Some("X"))]));
        assert!(order(&db) == "A" && note.contains("Bloc"));
    }

    /// Une publicité protégée n'empêche pas d'en insérer une autre ailleurs dans la file.
    #[test]
    fn publicite_ajoutee_loin_d_une_protegee() {
        let (mut e, mut db) = base("ABC");
        db.queue[0].kind = ItemKind::Spot;
        db.settings.ads_lock_delete = true;
        let other = PlaylistItem { kind: ItemKind::SequenceMarker, title: "S".into(), sequence_id: Some(4), ..Default::default() };
        let rows = vec![AirRow { uid: 2, item: None }, AirRow { uid: 3, item: None }, AirRow { uid: 900, item: Some(other) }];
        run(&mut e, &mut db, AirEdit { seq: 1, base: vec![1, 2, 3], rows, ..Default::default() });
        assert_eq!(order(&db), "ABCS");
    }

    /// Changements envoyés d'affilée : les lignes encore désignées par leur numéro provisoire sont reconnues.
    #[test]
    fn numeros_provisoires_reconnus() {
        let (mut e, mut db) = base("A");
        let (ids, _) = run(&mut e, &mut db, edit(&[1], &[(1, None), (900, Some("X"))]));
        let mut next = edit(&[1, 900], &[(900, Some("x")), (1, None), (901, Some("Y"))]);
        known(&mut next, &ids);
        run(&mut e, &mut db, next);
        assert_eq!(order(&db), "xAY");
    }

    #[test]
    fn creneaux_et_modeles_tires_a_l_insertion() {
        let (mut e, mut db) = base("A");
        db.songs = (1..=30).map(|id| Song { id, path: format!("{id}.mp3"), title: format!("T{id}"), artist: format!("A{id}"), ..Default::default() }).collect();
        let free = PlaylistItem { rule: Some(Default::default()), ..Default::default() };
        db.playlists = vec![SavedPlaylist { id: 7, kind: PlaylistKind::Template, items: vec![free.clone(), free.clone()], ..Default::default() }];
        let rows = vec![
            AirRow { uid: 1, item: None },
            AirRow { uid: 900, item: Some(free) },
            AirRow { uid: 901, item: Some(PlaylistItem { kind: ItemKind::Template, template_id: Some(7), ..Default::default() }) },
            AirRow { uid: 902, item: Some(line(902, "Z")) },
        ];
        let (ids, _) = run(&mut e, &mut db, AirEdit { seq: 1, base: vec![1], rows, ..Default::default() });
        assert_eq!((db.queue.len(), ids.len()), (5, 2));
        assert!(db.queue[1..4].iter().all(|i| i.song_id.is_some()) && db.queue[4].title == "Z");
        let mut uids: Vec<u64> = db.queue.iter().map(|i| i.uid).collect();
        uids.sort();
        uids.dedup();
        assert_eq!(uids.len(), 5);
    }
}
