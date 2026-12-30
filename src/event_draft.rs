//! Événements et enregistrements programmés en cours de modification. Rien ne change vraiment avant « Enregistrer ».

use crate::model::{Event, ScheduledRecording};

/// Une fiche qui se déclenche à une heure.
pub trait Timed: Clone + PartialEq {
    fn id(&self) -> u64;
    fn on(&self) -> bool;
    fn set_on(&mut self, on: bool);
    /// Reprend de `now` la date de dernière exécution.
    fn ran_like(&mut self, now: &Self);
}

impl Timed for Event {
    fn id(&self) -> u64 {
        self.id
    }
    fn on(&self) -> bool {
        self.enabled
    }
    fn set_on(&mut self, on: bool) {
        self.enabled = on;
    }
    fn ran_like(&mut self, now: &Self) {
        self.last_fired.clone_from(&now.last_fired);
    }
}

impl Timed for ScheduledRecording {
    fn id(&self) -> u64 {
        self.id
    }
    fn on(&self) -> bool {
        self.enabled
    }
    fn set_on(&mut self, on: bool) {
        self.enabled = on;
    }
    fn ran_like(&mut self, now: &Self) {
        self.last_recorded.clone_from(&now.last_recorded);
        self.last_slot.clone_from(&now.last_slot);
    }
}

struct Draft<T> {
    /// L'événement tel qu'il est montré.
    ev: T,
    /// Sa case « Actif » dans la base : une action peut la changer pendant ce temps.
    was_on: bool,
    /// Jamais enregistré : « Annuler » le retire.
    fresh: bool,
}

pub struct Drafts<T>(Vec<Draft<T>>);

impl<T> Default for Drafts<T> {
    fn default() -> Self {
        Drafts(vec![])
    }
}

/// La date de dernière exécution n'est pas une modification.
fn same<T: Timed>(a: &T, b: &T) -> bool {
    let mut b = b.clone();
    b.ran_like(a);
    *a == b
}

impl<T: Timed> Drafts<T> {
    /// Événements à enregistrer.
    pub fn ids(&self) -> Vec<u64> {
        self.0.iter().map(|d| d.ev.id()).collect()
    }

    /// Ce que la vue montre : la base, avec les modifications en attente.
    pub fn show(&mut self, saved: &[T]) -> Vec<T> {
        self.0.retain(|d| saved.iter().any(|e| e.id() == d.ev.id()));
        saved
            .iter()
            .map(|e| match self.0.iter_mut().find(|d| d.ev.id() == e.id()) {
                Some(d) => {
                    d.ev.ran_like(e);
                    if d.was_on != e.on() {
                        d.ev.set_on(e.on());
                        d.was_on = e.on();
                    }
                    d.ev.clone()
                }
                None => e.clone(),
            })
            .collect()
    }

    /// Après la vue : retient ce qui diffère de la base.
    pub fn note(&mut self, saved: &[T], shown: &[T]) {
        for (e, s) in saved.iter().filter_map(|e| Some((e, shown.iter().find(|s| s.id() == e.id())?))) {
            match self.0.iter().position(|d| d.ev.id() == e.id()) {
                Some(i) if same(e, s) && !self.0[i].fresh => drop(self.0.remove(i)),
                Some(i) => self.0[i].ev = s.clone(),
                None if same(e, s) => {}
                None => self.0.push(Draft { ev: s.clone(), was_on: e.on(), fresh: false }),
            }
        }
    }

    /// Nouvel événement : inactif dans la base tant qu'il n'est pas enregistré.
    pub fn add(&mut self, saved: &mut Vec<T>, ev: T) {
        let mut off = ev.clone();
        off.set_on(false);
        saved.push(off);
        self.0.push(Draft { ev, was_on: false, fresh: true });
    }

    pub fn keep(&mut self, saved: &mut [T], ids: &[u64]) {
        self.0.retain(|d| {
            if !ids.contains(&d.ev.id()) {
                return true;
            }
            if let Some(e) = saved.iter_mut().find(|e| e.id() == d.ev.id()) {
                let mut new = d.ev.clone();
                new.ran_like(e);
                *e = new;
            }
            false
        });
    }

    /// À la fermeture : ceux qui n'ont jamais été enregistrés ne restent pas dans la base.
    pub fn forget(&mut self, saved: &mut Vec<T>) {
        let all = self.ids();
        self.undo(saved, &all);
    }

    pub fn undo(&mut self, saved: &mut Vec<T>, ids: &[u64]) {
        saved.retain(|e| !(ids.contains(&e.id()) && self.0.iter().any(|d| d.fresh && d.ev.id() == e.id())));
        self.0.retain(|d| !ids.contains(&d.ev.id()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: u64, name: &str) -> Event {
        Event { id, name: name.into(), ..Default::default() }
    }

    #[test]
    fn rien_ne_change_avant_enregistrer() {
        let mut db = vec![ev(1, "A"), ev(2, "B")];
        let mut d = Drafts::default();
        let mut v = d.show(&db);
        (v[0].name, v[0].time) = ("A2".into(), 3600);
        d.note(&db, &v);
        assert_eq!((d.ids(), db[0].name.as_str(), db[0].time), (vec![1], "A", 0));
        // Pendant ce temps, il s'exécute et une action le désactive : les deux sont gardés.
        (db[0].last_fired, db[0].enabled) = ("hier".into(), false);
        let v = d.show(&db);
        assert_eq!((v[0].name.as_str(), v[0].last_fired.as_str(), v[0].enabled), ("A2", "hier", false));
        d.note(&db, &v);
        d.keep(&mut db, &[1]);
        assert_eq!((db[0].name.as_str(), db[0].time, db[0].last_fired.as_str(), db[0].enabled, d.ids().len()), ("A2", 3600, "hier", false, 0));
        // Remis comme avant à la main : plus rien à enregistrer.
        let mut v = d.show(&db);
        v[1].enabled = false;
        d.note(&db, &v);
        assert_eq!(d.ids(), [2]);
        v[1].enabled = true;
        d.note(&db, &v);
        assert!(d.ids().is_empty());
        // Fermer sans enregistrer : le nouveau ne laisse rien derrière lui.
        d.add(&mut db, ev(9, "Nouveau"));
        assert_eq!(db.len(), 3);
        d.forget(&mut db);
        assert_eq!((db.len(), d.ids().len()), (2, 0));
        // Annuler.
        v[1].name = "X".into();
        d.note(&db, &v);
        d.undo(&mut db, &[2]);
        assert_eq!((d.show(&db)[1].name.as_str(), db.len()), ("B", 2));
    }

    #[test]
    fn un_nouvel_evenement_attend_d_etre_enregistre() {
        let mut db = vec![];
        let mut d = Drafts::default();
        d.add(&mut db, ev(5, "N"));
        d.add(&mut db, ev(6, "M"));
        assert!(!db[0].enabled && d.show(&db)[0].enabled, "inactif dans la base, actif à l'écran");
        // Décoché avant d'être enregistré, il reste à enregistrer.
        let mut v = d.show(&db);
        v[0].enabled = false;
        d.note(&db, &v);
        assert_eq!(d.ids(), [5, 6]);
        d.undo(&mut db, &[5]);
        d.keep(&mut db, &[6]);
        assert!(db.len() == 1 && db[0].id == 6 && db[0].enabled && d.ids().is_empty());
        // Supprimé ailleurs.
        d.note(&db, &[Event { time: 9, ..db[0].clone() }]);
        db.clear();
        assert!(d.show(&db).is_empty() && d.ids().is_empty());
    }

    /// Un enregistrement qui tourne garde ses réglages, et sa date, pendant qu'on modifie sa fiche.
    #[test]
    fn enregistrement_en_attente() {
        let mut db = vec![ScheduledRecording { id: 1, end_time: 7200, ..Default::default() }];
        let mut d = Drafts::default();
        let mut v = d.show(&db);
        v[0].end_time = 9000;
        d.note(&db, &v);
        db[0].last_recorded = "2027-01-01".into();
        assert_eq!((d.ids(), db[0].end_time, d.show(&db)[0].end_time), (vec![1], 7200, 9000));
        d.keep(&mut db, &[1]);
        assert_eq!((db[0].end_time, db[0].last_recorded.as_str(), d.ids().len()), (9000, "2027-01-01", 0));
    }
}
