//! Corbeille des playlists : celles dont la dernière date est passée y vont seules, une fois par jour.
//! Elles n'y sont supprimées automatiquement que si une durée est choisie (Configuration > Général).

use crate::app::App;
use crate::model::*;
use chrono::NaiveDate;
use std::collections::BTreeSet;
use std::time::Instant;

/// Rubriques de l'éditeur, dans l'ordre des onglets ; la corbeille est l'icône à côté.
pub const TABS: [PlaylistKind; 4] = [PlaylistKind::Scheduled, PlaylistKind::Template, PlaylistKind::Archived, PlaylistKind::Trashed];

impl SavedPlaylist {
    /// Dernière date possible à l'antenne ; vide sans date.
    fn last_date(&self) -> &str {
        let end = self.end_date.trim();
        if end.is_empty() { self.start_date.trim() } else { end }
    }
    /// Vrai si ses dates sont passées : elle ne se lancera plus jamais d'elle-même.
    pub fn expired(&self, today: NaiveDate) -> bool {
        NaiveDate::parse_from_str(self.last_date(), "%Y-%m-%d").is_ok_and(|d| d < today)
    }
    /// Passée par la corbeille avec cette date : remise ailleurs, elle y reste tant que la date ne change pas.
    pub fn note_binned(&mut self, today: NaiveDate) {
        if self.expired(today) {
            self.binned_for = self.last_date().into();
        }
    }
    pub fn move_to(&mut self, kind: PlaylistKind, today: NaiveDate) {
        if self.kind == PlaylistKind::Trashed || kind == PlaylistKind::Trashed {
            self.note_binned(today);
        }
        if kind != PlaylistKind::Trashed {
            self.binned_at.clear();
        } else if self.kind != PlaylistKind::Trashed || self.binned_at.is_empty() {
            self.binned_at = today.to_string();
        }
        self.kind = kind;
    }
}

/// Lancées autrement que par leur date : celle de secours et celles des événements actifs.
fn launched(db: &Database) -> BTreeSet<u64> {
    let mut used: BTreeSet<u64> = db.settings.fallback_loop.into_iter().collect();
    used.extend(db.events.iter().filter(|e| e.enabled).filter_map(|e| match e.action {
        EventAction::LoadPlaylist { id, .. } | EventAction::LoadTemplate { id, .. } => Some(id),
        _ => None,
    }));
    let runs = db.events.iter().filter(|e| e.enabled).filter_map(|e| if let EventAction::Run(l) = &e.action { Some(l) } else { None }).flatten();
    // Et celles que chargent un événement, une action enregistrée, ou une action d'une liste hors de la corbeille.
    let items = db.playlists.iter().filter(|p| p.kind != PlaylistKind::Trashed).flat_map(|p| p.items.iter().chain(&p.template_items)).chain(&db.queue);
    let acts = items.flat_map(|i| i.command.iter().chain(&i.on_start).chain(&i.on_end));
    used.extend(db.settings.action_sets.iter().flat_map(|s| &s.list).chain(runs).chain(acts).filter_map(|c| match c.inner() {
        Command::Load { id, .. } => Some(*id),
        _ => None,
    }));
    used
}

/// Celles qui servent encore : lancées par autre chose, ou modèle intégré dans une liste hors de la corbeille.
fn in_use(db: &Database) -> BTreeSet<u64> {
    let mut used = launched(db);
    let lists = db.playlists.iter().filter(|p| p.kind != PlaylistKind::Trashed);
    used.extend(lists.flat_map(|p| p.items.iter().chain(&p.template_items)).filter_map(|i| i.template_id));
    used
}

/// Date l'arrivée de celles qui n'en ont pas (mises à la corbeille par une version d'avant) : leur délai part d'aujourd'hui.
fn stamp(db: &mut Database, today: NaiveDate) -> bool {
    let mut any = false;
    for p in db.playlists.iter_mut().filter(|p| p.kind == PlaylistKind::Trashed && NaiveDate::parse_from_str(&p.binned_at, "%Y-%m-%d").is_err()) {
        p.binned_at = today.to_string();
        any = true;
    }
    any
}

/// Celles qui sont dans la corbeille depuis `bin_days` jours, sauf celles qui servent encore.
fn overdue(db: &Database, today: NaiveDate) -> Vec<u64> {
    let days = db.settings.bin_days as i64;
    if days == 0 {
        return vec![];
    }
    let used = in_use(db);
    let old = |p: &&SavedPlaylist| NaiveDate::parse_from_str(&p.binned_at, "%Y-%m-%d").is_ok_and(|d| (today - d).num_days() >= days);
    db.playlists.iter().filter(|p| p.kind == PlaylistKind::Trashed && !used.contains(&p.id)).filter(old).map(|p| p.id).collect()
}

/// Met à la corbeille les playlists expirées, sauf `busy`. Rend leur nombre, et s'il en reste d'occupées.
pub fn sweep(db: &mut Database, today: NaiveDate, busy: impl Fn(u64) -> bool) -> (usize, bool) {
    let used = launched(db);
    let (mut n, mut left) = (0, false);
    for p in &mut db.playlists {
        if p.kind != PlaylistKind::Scheduled || !p.expired(today) || p.binned_for == p.last_date() || used.contains(&p.id) {
            continue;
        }
        if busy(p.id) {
            left = true;
            continue;
        }
        p.move_to(PlaylistKind::Trashed, today);
        crate::logger::log("INFO", &format!("Playlist expirée « {} » ({}) mise à la corbeille", p.title, p.last_date()));
        n += 1;
    }
    (n, left)
}

impl App {
    /// Au lancement, à chaque changement de jour, et dès que l'option est cochée.
    pub fn bin_tick(&mut self) {
        let today = crate::ntp::now().date_naive();
        self.purge_tick(today);
        if !self.db.settings.bin_expired {
            self.w.ple.binned = None;
            return;
        }
        // Une playlist était occupée : nouvel essai chaque minute.
        if self.w.ple.binned.is_some_and(|(day, retry)| day == today && retry.is_none_or(|at: Instant| at.elapsed().as_secs() < 60)) {
            return;
        }
        let editing = self.ple_unsaved();
        let busy = self.busy_lists();
        let (n, left) = sweep(&mut self.db, today, busy);
        self.w.ple.binned = Some((today, left.then(Instant::now)));
        if n == 0 {
            return;
        }
        // Ouverte sans changement dans l'éditeur : elle suit.
        if let Some(id) = self.w.ple.editing_id.filter(|id| editing != Some(*id) && self.db.playlists.iter().any(|p| p.id == *id && p.kind == PlaylistKind::Trashed)) {
            if self.w.ple.edit.kind == PlaylistKind::Scheduled {
                self.open_playlist(id);
            }
        }
        self.status = tf!("{n} playlist(s) expirée(s) mise(s) à la corbeille");
        self.save();
    }

    /// Playlist ouverte dans l'éditeur avec des changements pas encore sauvés.
    fn ple_unsaved(&self) -> Option<u64> {
        let ple = &self.w.ple;
        ple.editing_id.filter(|_| serde_json::to_string(&ple.edit).unwrap_or_default() != ple.saved_snapshot)
    }

    /// Vrai pour celles qu'on modifie, qui tournent en boucle ou qu'un poste RT Link tient.
    fn busy_lists(&self) -> impl Fn(u64) -> bool {
        let editing = self.ple_unsaved();
        let looping = self.engine.looping().map(|l| l.id);
        let state = self.remote_server.as_ref().map(|r| r.state.clone());
        move |id| editing == Some(id) || looping == Some(id) || state.as_ref().and_then(|s| s.lock().ok()).is_some_and(|mut s| s.active_lock(id).is_some())
    }

    /// Au lancement et à chaque changement de jour. Jamais dans la Configuration : la durée peut y être en train d'être tapée.
    fn purge_tick(&mut self, today: NaiveDate) {
        // Une playlist était occupée : nouvel essai chaque minute.
        if self.w.ple.purged.is_some_and(|(day, retry)| day == today && retry.is_none_or(|at: Instant| at.elapsed().as_secs() < 60)) || self.view == crate::app::View::Config {
            return;
        }
        let stamped = stamp(&mut self.db, today);
        let busy = self.busy_lists();
        let (kept, ids): (Vec<u64>, Vec<u64>) = overdue(&self.db, today).into_iter().partition(|id| busy(*id));
        self.w.ple.purged = Some((today, (!kept.is_empty()).then(Instant::now)));
        if !ids.is_empty() {
            let n = self.drop_binned(&ids);
            self.status = tf!("{n} playlist(s) supprimée(s) de la corbeille");
        }
        if stamped || !ids.is_empty() {
            self.save();
        }
    }

    /// Supprime pour de bon celles de `ids` qui sont toujours dans la corbeille. Rend leur nombre.
    pub fn drop_binned(&mut self, ids: &[u64]) -> usize {
        let before = self.db.playlists.len();
        self.db.playlists.retain(|p| {
            let gone = p.kind == PlaylistKind::Trashed && ids.contains(&p.id);
            if gone {
                crate::logger::log("INFO", &format!("Playlist « {} » ({}) supprimée de la corbeille", p.title, p.last_date()));
            }
            !gone
        });
        if self.w.ple.editing_id.is_some_and(|id| ids.contains(&id) && !self.db.playlists.iter().any(|p| p.id == id)) {
            self.w.ple.blank();
        }
        before - self.db.playlists.len()
    }

    /// « Vider la corbeille » : demande d'abord confirmation.
    pub fn ask_empty_bin(&mut self, ids: Vec<u64>) {
        let n = ids.len();
        let used = in_use(&self.db);
        let u = ids.iter().filter(|id| used.contains(id)).count();
        let mut msg = tf!("Voulez-vous vraiment supprimer définitivement les {n} playlist(s) de la corbeille ? Elles ne pourront pas être récupérées.");
        if u > 0 {
            msg = format!("{msg}\n\n{}", tf!("Attention : {u} d'entre elles servent encore (rotation de secours, événement ou modèle intégré dans une liste)."));
        }
        self.ask_delete(crate::windows::DeleteTarget::Bin(ids), t!("Vider la corbeille"), msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modele_d_un_evenement_garde() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        let old = |id| SavedPlaylist { id, kind: PlaylistKind::Trashed, binned_at: "2026-01-01".into(), ..Default::default() };
        let mut db = Database { playlists: vec![old(1), old(2)], ..Default::default() };
        db.settings.bin_days = 30;
        db.events = vec![Event { action: EventAction::LoadTemplate { id: 1, insert: QueueInsert::Front }, enabled: true, ..Default::default() }];
        assert_eq!(overdue(&db, today), [2]);
    }

    #[test]
    fn corbeille_des_playlists_expirees() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();
        let pl = |id, start: &str, end: &str| SavedPlaylist { id, start_date: start.into(), end_date: end.into(), ..Default::default() };
        let mut db = Database::default();
        db.playlists = vec![
            pl(1, "2026-12-26", ""),
            pl(2, "2026-12-27", ""),
            pl(3, "", ""),
            pl(4, "2026-12-01", "2026-12-26"),
            pl(5, "2026-12-01", "2026-12-27"),
            pl(6, "", "2026-12-26"),
            pl(7, "2026-12-26", ""),
            pl(8, "2026-12-26", ""),
            SavedPlaylist { kind: PlaylistKind::Archived, ..pl(9, "2026-12-26", "") },
            pl(10, "2026-12-26", ""),
            pl(11, "bientôt", ""),
        ];
        db.settings.fallback_loop = Some(7);
        db.events = vec![Event { action: EventAction::LoadPlaylist { id: 8, insert: QueueInsert::Replace }, enabled: true, ..Default::default() }];
        let bin = |db: &Database| db.playlists.iter().filter(|p| p.kind == PlaylistKind::Trashed).map(|p| p.id).collect::<Vec<_>>();
        assert!(db.settings.bin_expired, "cochée par défaut");
        assert_eq!(sweep(&mut db, today, |id| id == 10), (3, true));
        assert_eq!(bin(&db), [1, 4, 6]);
        assert_eq!(sweep(&mut db, today, |_| false), (1, false));
        assert_eq!(bin(&db), [1, 4, 6, 10]);

        // Remise en playlist : elle y reste, jusqu'à ce qu'une nouvelle date passe à son tour.
        db.playlists[0].move_to(PlaylistKind::Scheduled, today);
        assert_eq!(sweep(&mut db, today.succ_opt().unwrap(), |id| id != 1), (0, true), "seules 2 et 5 attendent");
        assert_eq!(db.playlists[0].kind, PlaylistKind::Scheduled);
        db.playlists[0].start_date = "2027-01-05".into();
        assert_eq!(sweep(&mut db, NaiveDate::from_ymd_opt(2027, 1, 5).unwrap(), |id| id != 1).0, 0);
        assert_eq!(sweep(&mut db, NaiveDate::from_ymd_opt(2027, 1, 6).unwrap(), |id| id != 1).0, 1);

        // Mise à la main à la corbeille avant sa date : elle suit la règle normale une fois ressortie.
        let p = &mut db.playlists[1];
        p.start_date = "2027-02-01".into();
        p.move_to(PlaylistKind::Trashed, today);
        p.move_to(PlaylistKind::Scheduled, today);
        assert!(p.binned_for.is_empty());

        // Sans durée, rien n'est supprimé. Une playlist sans date d'arrivée la reçoit, et son délai part de là.
        let day = |n| today + chrono::Duration::days(n);
        let mut db = Database::default();
        let bin = |id, at: &str| SavedPlaylist { kind: PlaylistKind::Trashed, binned_at: at.into(), ..pl(id, "2026-12-01", "") };
        db.playlists = vec![bin(1, "2026-12-01"), bin(2, ""), bin(3, "2026-12-01"), bin(4, "2026-12-01"), bin(5, "2026-12-01"), pl(6, "", ""), pl(7, "", "")];
        assert!(stamp(&mut db, today) && !stamp(&mut db, day(1)));
        assert!(overdue(&db, day(5000)).is_empty());
        db.settings.bin_days = 30;
        assert!(overdue(&db, NaiveDate::from_ymd_opt(2026, 12, 30).unwrap()).is_empty());
        assert_eq!(overdue(&db, NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()), [1, 3, 4, 5]);
        assert_eq!((overdue(&db, day(29)).len(), overdue(&db, day(30)).len()), (4, 5));
        // Celles qui servent encore restent.
        db.settings.fallback_loop = Some(3);
        db.events = vec![Event { action: EventAction::LoadPlaylist { id: 4, insert: QueueInsert::Replace }, enabled: true, ..Default::default() }];
        db.playlists[5].items = vec![PlaylistItem { template_id: Some(5), ..Default::default() }];
        assert_eq!(overdue(&db, day(30)), [1, 2]);
        // Ressortie puis remise à la corbeille : le délai repart de zéro.
        db.playlists[0].move_to(PlaylistKind::Scheduled, today);
        assert!(db.playlists[0].binned_at.is_empty());
        db.playlists[0].move_to(PlaylistKind::Trashed, day(20));
        db.playlists[0].move_to(PlaylistKind::Trashed, day(25));
        assert_eq!(overdue(&db, day(30)), [2]);
        assert_eq!(overdue(&db, day(50)), [1, 2]);

        // Un fichier d'une version d'avant, sans les nouveaux champs, se lit toujours.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.bin_expired && old.bin_days == 0);
    }
}
