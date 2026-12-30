//! Rattrapage d'une playlist programmée quand RT One revient après une coupure : elle reprend au titre prévu à cette
//! heure-là, et non au début. Option de Configuration > Musique / Playlist ; jamais pour une playlist en boucle.

use crate::engine::{airing_on, day_of, list_name, planned_plays, stays_on_replace, Engine, Request};
use crate::model::*;
use chrono::Timelike;

/// Un objet par lequel la playlist peut reprendre : ni une voix ou une virgule posée sur un autre son, ni le milieu d'un
/// bloc de publicités ou d'infos.
fn opens(items: &[PlaylistItem], i: usize) -> bool {
    let it = &items[i];
    let alone = !matches!(
        it.kind,
        ItemKind::VoiceTrack | ItemKind::VoiceIntro | ItemKind::VoiceOutro | ItemKind::Overlay | ItemKind::Bed | ItemKind::Delay | ItemKind::Comment
    ) && it.mix != MixMode::Superpose;
    let inside = i > 0 && {
        let before = &items[i - 1];
        (it.sequence_id.is_some() && it.sequence_id == before.sequence_id) || it.news.is_some_and(|n| n.block_of(before))
    };
    i == 0 || (alone && !inside)
}

/// Dans une liste commencée à `start`, l'objet dont l'heure prévue est la plus proche de `now`. `None` : elle est finie.
fn entry(db: &Database, items: &[PlaylistItem], start: i64, now: i64) -> Option<usize> {
    let (_, times) = planned_plays(db, items, start);
    if times.last().is_none_or(|end| *end <= now) {
        return None;
    }
    // À la même heure, le premier : les actions placées juste devant un titre partent avec lui.
    (0..items.len()).filter(|i| opens(items, *i)).min_by_key(|i| (times[*i] - now).abs())
}

/// Retire de `items` ce qui aurait déjà dû passer. `None` : tout, la liste n'est alors pas touchée.
pub fn skip_past(db: &Database, items: &mut Vec<PlaylistItem>, start: i64, now: i64) -> Option<usize> {
    let n = entry(db, items, start, now)?;
    items.drain(..n);
    Some(n)
}

impl Engine {
    /// La playlist qui devrait être à l'antenne reprend au bon titre. `seen` : dernière fois où RT One tournait ; `started` :
    /// au lancement, départ de l'objet repris en tête de la file ; `auto` : l'automatique tourne. Vrai si la file a changé.
    pub fn catch_up(&mut self, db: &mut Database, now: i64, seen: Option<i64>, started: Option<i64>, auto: bool) -> bool {
        if !db.settings.catch_up || !db.settings.playlists_enabled {
            return false;
        }
        // Depuis la veille, la dernière prévue ; à la même heure, la même que d'habitude.
        let today = day_of(now);
        let days = [today.pred_opt(), Some(today)];
        let mut due: Vec<(i64, u8, usize, String)> = vec![];
        for (n, p) in db.playlists.iter().enumerate().filter(|(_, p)| !p.items.is_empty()) {
            for day in days.iter().flatten() {
                if let Some(at) = airing_on(p, *day).filter(|at| *at <= now) {
                    let key = fired(&day.format("%Y-%m-%d").to_string(), (p.start_minute * 60 + p.start_second) as i64);
                    due.push((at, p.date_prio(), n, key));
                }
            }
        }
        due.sort_by_key(|d| (d.0, d.1));
        let Some((at, _, n, key)) = due.last().cloned() else { return false };
        let p = db.playlists[n].clone();
        if p.nonstop {
            return false;
        }
        let name = list_name(&p);
        let done = p.last_fired == key;
        // Elle avait commencé, ou attendait derrière une autre, quand RT One s'est arrêté.
        let running = |s: &i64| (self.current_playlist == name && *s >= at - 5) || (done && self.coming.iter().any(|c| c.0 == name));
        if let Some(start) = started.filter(running) {
            db.playlists[n].last_fired = key;
            let mut queue = std::mem::take(&mut db.queue);
            let skipped = skip_past(db, &mut queue, start, now);
            if skipped.is_some() {
                db.queue = queue;
            } else {
                // Terminée pendant la coupure : la suite normale prend sa place.
                self.coming.clear();
                self.current_playlist.clear();
                crate::logger::log("SCHEDULE", &format!("« {} » s'est terminée pendant la coupure : elle n'est pas reprise", p.title));
            }
            if skipped.is_some_and(|n| n > 0) {
                self.tell_caught_up(db, &p, at);
            }
            return skipped != Some(0);
        }
        // Elle n'est jamais partie. Sous 90 s, elle part encore d'elle-même.
        if !auto || done || now - at < 90 || seen.is_none_or(|s| at <= s) {
            return false;
        }
        let held = db.queue.iter().any(|i| i.guarded) || self.current().is_some_and(|d| d.item.guarded);
        if held || p.append_previous {
            // Elle suit celle d'avant : toute la file avance, depuis ce qui passait à la coupure.
            let Some(start) = started else { return false };
            let was = (db.queue.clone(), self.coming.clone(), self.current_playlist.clone());
            self.load_scheduled(db, &p);
            let mut queue = std::mem::take(&mut db.queue);
            if queue.len() == was.0.len() || skip_past(db, &mut queue, start, now).is_none() {
                (db.queue, self.coming, self.current_playlist) = was;
                return false;
            }
            db.queue = queue;
        } else {
            // Ce qui passe encore, puis les publicités en attente, retardent son départ d'autant.
            let left = self.current().filter(|_| !p.stop_current).map_or(0, |d| d.remaining() as i64);
            let ads: Vec<PlaylistItem> = db.queue.iter().filter(|i| stays_on_replace(i)).cloned().collect();
            let from = planned_plays(db, &ads, now + left).1.last().copied().unwrap_or(now);
            if !self.load_list(db, &p, QueueInsert::Replace, Some((at, from))) {
                return false;
            }
        }
        // Celles d'avant sont dépassées : plus de question à leur sujet.
        for (at, _, n, key) in due {
            if seen.is_some_and(|s| at > s) {
                db.playlists[n].last_fired = key;
            }
        }
        self.tell_caught_up(db, &p, at);
        true
    }

    fn tell_caught_up(&mut self, db: &Database, p: &SavedPlaylist, at: i64) {
        let first = db.queue.iter().find(|i| !stays_on_replace(i) && !matches!(i.kind, ItemKind::Command | ItemKind::Comment)).map(|i| i.title.clone()).unwrap_or_default();
        let time = chrono::DateTime::from_timestamp(at, 0).map_or(0, |d| d.with_timezone(&chrono::Local).num_seconds_from_midnight());
        let t = tf!("Playlist « {} » prévue à {}, en retard : reprise à « {} »", p.title, fmt_hms(time as i64), first);
        crate::logger::log("SCHEDULE", &t);
        self.requests.push(Request::Message(t));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60;

    fn song(n: usize) -> PlaylistItem {
        let mut i = PlaylistItem { title: format!("T{n}"), path: std::env::current_exe().unwrap().to_string_lossy().into(), ..Default::default() };
        i.marks.end = 240.0;
        i
    }

    /// Midi aujourd'hui, une playlist de dix titres de 4 min prévue à 11 h 30.
    fn setup() -> (Engine, Database, i64) {
        let noon = crate::engine::local_at(day_of(crate::ntp::now().timestamp()), 43_200);
        let mut db = Database::default();
        db.settings.catch_up = true;
        db.playlists = vec![SavedPlaylist { id: 5, title: "Midi".into(), scheduled: true, days: vec![true; 7], start_minute: 690, items: (0..10).map(song).collect(), ..Default::default() }];
        (Engine::new(), db, noon - 30 * MIN)
    }

    fn head(db: &Database) -> &str {
        db.queue.first().map_or("", |i| &i.title)
    }

    #[test]
    fn manquee_elle_reprend_au_titre_le_plus_proche() {
        for (late, want) in [(15, "T4"), (13, "T3"), (39, "T9")] {
            let (mut e, mut db, at) = setup();
            db.queue = vec![PlaylistItem { title: "Vieux".into(), ..song(0) }];
            assert!(e.catch_up(&mut db, at + late * MIN, Some(at - 600), None, true), "{late}");
            assert_eq!((head(&db), e.current_playlist.as_str()), (want, "11:30 Midi"));
            assert!(!db.playlists[0].last_fired.is_empty() && !db.queue.iter().any(|i| i.title == "Vieux"));
            assert!(!e.catch_up(&mut db, at + late * MIN, Some(at - 600), None, true), "une seule fois");
        }
    }

    #[test]
    fn cas_ou_rien_ne_change() {
        let run = |f: &dyn Fn(&mut Database), late: i64, seen: i64, auto: bool| {
            let (mut e, mut db, at) = setup();
            db.queue = vec![PlaylistItem { title: "Avant".into(), ..song(0) }];
            f(&mut db);
            let r = e.catch_up(&mut db, at + late, Some(at + seen), None, auto);
            assert!(r || (head(&db) == "Avant" && db.playlists[0].last_fired.is_empty()));
            r
        };
        assert!(run(&|_| (), 900, -600, true));
        assert!(!run(&|d| d.settings.catch_up = false, 900, -600, true), "option décochée");
        assert!(!run(&|d| d.playlists[0].nonstop = true, 900, -600, true), "boucle");
        assert!(!run(&|d| d.settings.playlists_enabled = false, 900, -600, true));
        assert!(!run(&|_| (), 900, -600, false), "manuel");
        assert!(!run(&|_| (), 900, 60, true), "RT One tournait à cette heure-là");
        assert!(!run(&|_| (), 41 * MIN, -600, true), "déjà finie");
        assert!(!run(&|_| (), 60, -600, true), "elle part encore d'elle-même");
        // Une boucle prévue après elle est ce qui devrait passer.
        assert!(!run(&|d| d.playlists.push(SavedPlaylist { nonstop: true, start_minute: 695, ..d.playlists[0].clone() }), 900, -600, true));
    }

    #[test]
    fn commencee_avant_la_coupure() {
        let (mut e, mut db, at) = setup();
        // Coupure pendant T1, parti à 11 h 34 ; retour à 11 h 46.
        let resume = |e: &mut Engine, db: &mut Database, late: i64| {
            db.queue = (1..10).map(song).collect();
            e.resume_list(db, "11:30 Midi".into(), None, vec![]);
            e.catch_up(db, at + late * MIN, Some(at + 5 * MIN), Some(at + 4 * MIN), true)
        };
        assert!(resume(&mut e, &mut db, 16) && head(&db) == "T4");
        assert!(!resume(&mut e, &mut db, 5) && head(&db) == "T1", "coupure courte");
        assert!(resume(&mut e, &mut db, 60) && db.queue.is_empty() && e.current_playlist.is_empty());
        // Une autre playlist lancée à la main entre-temps : rien ne bouge.
        db.queue = vec![song(1)];
        e.resume_list(&db, "00:00 Autre".into(), None, vec![]);
        assert!(!e.catch_up(&mut db, at + 16 * MIN, Some(at + 5 * MIN), Some(at + 4 * MIN), true) && db.queue.len() == 1);
    }

    #[test]
    fn a_la_suite_de_la_precedente() {
        let (mut e, mut db, at) = setup();
        db.playlists[0].append_previous = true;
        db.queue = vec![PlaylistItem { title: "V1".into(), ..song(0) }, PlaylistItem { title: "V2".into(), ..song(0) }];
        e.resume_list(&db, "10:00 Avant".into(), None, vec![]);
        // V1 parti à 11 h 29 : la playlist aurait commencé à 11 h 37.
        assert!(e.catch_up(&mut db, at + 16 * MIN, Some(at - 30), Some(at - MIN), true));
        assert_eq!(head(&db), "T2");
        // Trop tard : la file d'avant est rendue telle quelle.
        db.playlists[0].last_fired.clear();
        db.queue = vec![song(0)];
        assert!(!e.catch_up(&mut db, at + 90 * MIN, Some(at - 30), Some(at - MIN), true) && db.queue.len() == 1);
    }

    #[test]
    fn jamais_au_milieu_d_un_bloc() {
        let ad = |t: &str| PlaylistItem { title: t.into(), kind: ItemKind::Spot, sequence_id: Some(3), ..song(0) };
        let voice = PlaylistItem { kind: ItemKind::VoiceTrack, ..song(0) };
        let items = vec![song(0), ad("P1"), ad("P2"), ad("P3"), voice, song(1)];
        let db = Database::default();
        let at = |m: i64| entry(&db, &items, 0, m * MIN);
        assert_eq!([at(0), at(4), at(9), at(17), at(24)], [Some(0), Some(1), Some(1), Some(5), None]);
        // L'action placée devant un titre part avec lui.
        let action = PlaylistItem { kind: ItemKind::Command, ..Default::default() };
        assert_eq!(entry(&db, &[song(0), action, song(1)], 0, 4 * MIN), Some(1));
    }
}
