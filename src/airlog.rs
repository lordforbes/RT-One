//! Relevé d'antenne : chaque chanson et chaque publicité diffusée est inscrite dans un fichier CSV
//! par journée (`logs/chansons` et `logs/publicites`). Rapport publicitaire par client, plage ou objet.

use crate::i18n::tr;
use crate::app::App;
use crate::csv_io::csv_escape;
use crate::editors::{action, right};
use crate::model::*;
use crate::theme::*;
use crate::widgets::{col_widths, grid_row, header_row, list_row, Cell, ROW_H};
use crate::windows::date_edit;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Timelike};
use egui::{vec2, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

/// Éteint tant que l'application ne l'allume pas : ni les tests ni les captures n'écrivent de relevé.
static ON: AtomicBool = AtomicBool::new(false);

const SONGS: &str = k!("Date;Heure;Tranche horaire;Interprète;Titre;Album;Durée;Catégorie;Style 1;Style 2;Style 3;Langue;Année;BPM;Appréciation;Rotation Hits;Diffusions;Commentaire;Fichier");
const ADS: &str = k!("Date;Heure;Tranche horaire;Client;Objet;Plage;Durée;Fichier");
const ALL: &str = k!("Date;Heure;Tranche horaire;Type;Titre;Interprète / Détail;Durée;Note;Fichier");
const NO_SEQ: &str = k!("Hors plage");
const NO_CLIENT: &str = k!("Sans client");

pub fn set_enabled(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Ce qu'il faut savoir d'une publicité diffusée, tel que c'était à ce moment-là.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AdInfo {
    pub spot_id: Option<u64>,
    pub client: String,
    pub object: String,
    /// « 09:00 PUBLICITÉ » ; vide hors séquence horaire.
    pub seq: String,
    pub duration: f64,
}

fn local(when: i64) -> DateTime<Local> {
    DateTime::from_timestamp(when, 0).map(|d| d.with_timezone(&Local)).unwrap_or_else(Local::now)
}

fn hour_slot(t: &DateTime<Local>) -> String {
    format!("{:02}h-{:02}h", t.hour(), (t.hour() + 1) % 24)
}

fn line(cells: &[String]) -> String {
    cells.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(";")
}

/// Un objet part à l'antenne : compteurs de la chanson, rapport publicitaire et fichiers du jour.
pub fn aired(db: &mut Database, item: &PlaylistItem) {
    let when = crate::ntp::now().timestamp();
    if let Some(id) = item.song_id {
        db.log_play(id, when);
    }
    if item.kind == ItemKind::Song {
        crate::audience::song(db, item, when);
    }
    let day = local(when).format("%Y-%m-%d").to_string();
    let on = ON.load(Ordering::Relaxed);
    if on {
        let all_row = all_line(db, item, when);
        queue_row("complet", &day, ALL, all_row);
    }
    let row = match item.kind {
        ItemKind::Song => ("chansons", SONGS, song_line(db, item, when)),
        ItemKind::Spot => {
            let ad = ad_info(db, item);
            // Le compteur suit l'antenne : une publicité sautée ou retirée n'use pas son maximum quotidien.
            if let Some(sp) = ad.spot_id.and_then(|id| db.spots.iter_mut().find(|s| s.id == id)) {
                if sp.plays_date != day {
                    (sp.plays_date, sp.plays_today) = (day.clone(), 0);
                }
                sp.plays_today += 1;
                sp.plays_total += 1;
            }
            let row = ad_line(&ad, when, &item.path);
            db.spot_log.push(LogEntry {
                when,
                title: item.title.clone(),
                kind: item.kind,
                props: item.note.clone(),
                song_id: item.song_id,
                path: item.path.clone(),
                ad: Some(ad),
            });
            ("publicites", ADS, row)
        }
        _ => return,
    };
    if on {
        queue_row(row.0, &day, row.1, row.2);
    }
}

/// Au-delà, les passages de publicité quittent la base pour un fichier à part.
const KEPT_DAYS: i64 = 400;

/// Range les vieux passages de publicité dans `releve_pubs_anciennes.jsonl` (un par ligne) : rien n'est perdu, et la
/// base ne grossit plus sans fin. Rien ne quitte la base si ce fichier ne peut pas être écrit.
pub fn shelve_old(db: &mut Database) {
    let limit = crate::ntp::now().timestamp() - KEPT_DAYS * 86_400;
    // Les passages sont dans l'ordre : le premier suffit pour savoir s'il y a à faire.
    if db.spot_log.first().is_none_or(|l| l.when >= limit) {
        return;
    }
    if let Err(e) = shelve(db, limit, &crate::model::data_dir().join(crate::backup::OLD_ADS)) {
        crate::logger::log("ERROR", &format!("Anciens passages de publicité : {e}"));
    }
}

fn shelve(db: &mut Database, limit: i64, file: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    // Une semaine à la fois au moins, pour ne pas écrire à chaque passage.
    let limit = if db.spot_log.first().is_some_and(|l| l.when >= limit - 7 * 86_400) { return Ok(()) } else { limit };
    let text: String = db.spot_log.iter().filter(|l| l.when < limit).filter_map(|l| serde_json::to_string(l).ok()).map(|l| l + "\n").collect();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file)?;
    f.write_all(text.as_bytes())?;
    f.sync_data()?;
    db.spot_log.retain(|l| l.when >= limit);
    Ok(())
}

fn all_line(db: &Database, item: &PlaylistItem, when: i64) -> String {
    let t = local(when);
    let kind_label = item.kind.label().to_string();
    let (title, detail) = match item.kind {
        ItemKind::Song => match item.song_id.and_then(|id| db.song(id)) {
            Some(s) => (s.title.clone(), s.artist.clone()),
            None => (item.title.clone(), String::new()),
        },
        ItemKind::Spot => {
            let ad = ad_info(db, item);
            (ad.object, ad.client)
        }
        _ => (item.title.clone(), String::new()),
    };
    line(&[
        t.format("%d/%m/%Y").to_string(),
        t.format("%H:%M:%S").to_string(),
        hour_slot(&t),
        kind_label,
        title,
        detail,
        fmt_ms(item.length()),
        item.note.clone(),
        item.path.clone(),
    ])
}

fn song_line(db: &Database, item: &PlaylistItem, when: i64) -> String {
    let t = local(when);
    let mut cells = vec![t.format("%d/%m/%Y").to_string(), t.format("%H:%M:%S").to_string(), hour_slot(&t)];
    let len = fmt_ms(item.length());
    match item.song_id.and_then(|id| db.song(id)) {
        Some(s) => cells.extend([
            s.artist.clone(),
            s.title.clone(),
            s.album.clone(),
            len,
            s.category.clone(),
            s.genre.clone(),
            s.style.clone(),
            s.genre3.clone(),
            s.language.clone(),
            if s.year > 0 { s.year.to_string() } else { String::new() },
            if s.bpm > 0.0 { format!("{:.1}", s.bpm).replace('.', ",") } else { String::new() },
            s.rating.to_string(),
            if s.hitlist { t!("Oui") } else { t!("Non") }.into(),
            s.plays.to_string(),
            s.comment.clone(),
        ]),
        // Chanson absente de la base : il ne reste que le nom de l'objet.
        None => {
            cells.extend([String::new(), item.title.clone(), String::new(), len]);
            cells.resize(18, String::new());
        }
    }
    cells.push(item.path.clone());
    line(&cells)
}

fn ad_line(ad: &AdInfo, when: i64, path: &str) -> String {
    let t = local(when);
    let seq = if ad.seq.is_empty() { tr(NO_SEQ) } else { &ad.seq };
    line(&[
        t.format("%d/%m/%Y").to_string(),
        t.format("%H:%M:%S").to_string(),
        hour_slot(&t),
        ad.client.clone(),
        ad.object.clone(),
        seq.to_string(),
        fmt_ms(ad.duration),
        path.to_string(),
    ])
}

fn ad_info(db: &Database, item: &PlaylistItem) -> AdInfo {
    let named = |s: &&Spot| format!("{} - {}", db.client_name(s.client_id), s.title) == item.title;
    let same_file = |s: &&Spot| !item.path.is_empty() && s.path == item.path;
    // Un même fichier peut servir à plusieurs objets : le nom départage.
    let spot = item.spot_id.and_then(|id| db.spots.iter().find(|s| s.id == id));
    let spot = spot.or_else(|| db.spots.iter().find(|s| named(s) && s.path == item.path)).or_else(|| db.spots.iter().find(same_file));
    let seq = item.sequence_id.and_then(|id| db.sequences.iter().find(|s| s.id == id));
    AdInfo {
        spot_id: spot.map(|s| s.id),
        client: spot.map(|s| db.client_name(s.client_id)).unwrap_or_else(|| item.note.clone()),
        object: spot.map(|s| s.title.clone()).unwrap_or_else(|| item.title.clone()),
        seq: seq.map(|s| format!("{} {}", crate::engine::fmt_hm(s.time / 60), s.title)).unwrap_or_default(),
        duration: item.length(),
    }
}

// ---------------------------------------------------------------- fichiers

fn append(path: &Path, header: &str, rows: &str) -> std::io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    let head = if f.metadata()?.len() == 0 { format!("\u{feff}{header}\r\n") } else { String::new() };
    f.write_all(format!("{head}{rows}\r\n").as_bytes())
}

/// Ligne à écrire, ou demande de réponse quand tout ce qui précède est écrit.
enum Job {
    Row { logs: PathBuf, kind: &'static str, day: String, header: String, row: String },
    Flush(Sender<()>),
}

/// Le relevé s'écrit dans sa propre tâche : un disque lent ne retarde pas l'objet suivant.
fn writer() -> &'static Mutex<Sender<Job>> {
    static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            for j in rx {
                match j {
                    Job::Row { logs, kind, day, header, row } => write_row(&logs, kind, &day, &header, &row),
                    Job::Flush(done) => drop(done.send(())),
                }
            }
        });
        Mutex::new(tx)
    })
}

fn send(j: Job) {
    let _ = writer().lock().unwrap_or_else(|e| e.into_inner()).send(j);
}

fn queue_row(kind: &'static str, day: &str, header: &str, row: String) {
    send(Job::Row { logs: crate::logger::logs_dir(), kind, day: day.into(), header: header.into(), row });
}

/// Avant de quitter : attend que les dernières lignes soient écrites.
pub fn flush() {
    let (tx, rx) = channel();
    send(Job::Flush(tx));
    let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
}

/// Ajoute une ligne au relevé du jour. S'il est verrouillé (ouvert dans Excel), la ligne attend dans
/// un fichier « (suite) », repris dès que le relevé est libre.
fn write_row(logs: &Path, kind: &str, day: &str, header: &str, row: &str) {
    let dir = logs.join(kind);
    let _ = std::fs::create_dir_all(&dir);
    let main = dir.join(format!("{kind}-{day}.csv"));
    let more = dir.join(format!("{kind}-{day} (suite).csv"));
    let waiting = std::fs::read_to_string(&more).ok().and_then(|t| t.split_once("\r\n").map(|(_, rows)| rows.trim_end().to_string()));
    let rows = match &waiting {
        Some(w) if !w.is_empty() => format!("{w}\r\n{row}"),
        _ => row.to_string(),
    };
    if append(&main, header, &rows).is_ok() {
        // Impossible à effacer : on le vide, pour ne pas reprendre ses lignes deux fois.
        if waiting.is_some() && std::fs::remove_file(&more).is_err() {
            let _ = std::fs::write(&more, "");
        }
    } else if let Err(e) = append(&more, header, row) {
        crate::logger::log("ERROR", &format!("Relevé d'antenne non écrit ({}) : {e}", main.display()));
    }
}

pub fn open_folder(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(target_os = "windows")]
    let app = "explorer";
    #[cfg(target_os = "macos")]
    let app = "open";
    #[cfg(target_os = "linux")]
    let app = "xdg-open";
    let _ = std::process::Command::new(app).arg(dir).spawn();
}

// ---------------------------------------------------------------- rapport

#[derive(Clone, Debug, PartialEq)]
struct Row {
    when: i64,
    client: String,
    object: String,
    seq: String,
    duration: f64,
}

impl Row {
    fn group(&self, by: u8) -> String {
        match by {
            0 => self.client.clone(),
            1 => self.seq.clone(),
            _ => format!("{} · {}", self.object, self.client),
        }
    }
}

type Key = (usize, String, String, u8, Option<String>, i64);

#[derive(Default)]
pub struct ReportState {
    from: String,
    to: String,
    /// 0 = client, 1 = plage, 2 = objet
    pub by: u8,
    sel: Option<String>,
    confirm: bool,
    /// Lignes affichées et groupes de la période, recalculés au plus toutes les deux secondes.
    key: Option<Key>,
    shown: Vec<Row>,
    groups: BTreeMap<String, (usize, f64)>,
}

fn valid(d: &str) -> Option<String> {
    NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok().map(|d| d.format("%Y-%m-%d").to_string())
}

fn or(s: &str, none: &str) -> String {
    if s.trim().is_empty() { none } else { s.trim() }.to_string()
}

/// Publicités diffusées dans la période (bornes comprises, vides = sans limite), les plus anciennes d'abord.
fn rows(db: &Database, from: &str, to: &str) -> Vec<Row> {
    let spots: HashMap<u64, &Spot> = db.spots.iter().map(|s| (s.id, s)).collect();
    let clients: HashMap<u64, &str> = db.clients.iter().map(|c| (c.id, c.name.as_str())).collect();
    let mut out = vec![];
    for l in &db.spot_log {
        let day = local(l.when).format("%Y-%m-%d").to_string();
        if !crate::engine::date_in(&day, from, to) {
            continue;
        }
        let ad = l.ad.clone().unwrap_or_else(|| AdInfo { client: l.props.clone(), object: l.title.clone(), ..Default::default() });
        // Un client ou un objet renommé depuis garde un seul groupe, sous son nom actuel.
        let spot = ad.spot_id.and_then(|id| spots.get(&id));
        let client = spot.and_then(|s| clients.get(&s.client_id)).map(|c| c.to_string()).unwrap_or(ad.client);
        let object = spot.map(|s| s.title.clone()).unwrap_or(ad.object);
        out.push(Row { when: l.when, client: or(&client, tr(NO_CLIENT)), object, seq: or(&ad.seq, tr(NO_SEQ)), duration: ad.duration });
    }
    out
}

fn groups(rows: &[Row], by: u8) -> BTreeMap<String, (usize, f64)> {
    let mut out = BTreeMap::new();
    for r in rows {
        let g: &mut (usize, f64) = out.entry(r.group(by)).or_default();
        g.0 += 1;
        g.1 += r.duration;
    }
    out
}

fn report_csv(rows: &[Row]) -> String {
    let mut out = format!("\u{feff}{}\r\n", t!("Date;Heure;Tranche horaire;Client;Objet;Plage;Durée"));
    for r in rows {
        let t = local(r.when);
        let cells = [
            t.format("%d/%m/%Y").to_string(),
            t.format("%H:%M:%S").to_string(),
            hour_slot(&t),
            r.client.clone(),
            r.object.clone(),
            r.seq.clone(),
            fmt_ms(r.duration),
        ];
        out.push_str(&line(&cells));
        out.push_str("\r\n");
    }
    out
}

fn total(secs: f64) -> String {
    let s = secs.round() as i64;
    match s / 3600 {
        0 => tf!("{} min {:02} s", s / 60, s % 60),
        h => tf!("{h} h {:02} min", s / 60 % 60),
    }
}

fn count(n: usize) -> String {
    if n > 1 { tf!("{n} diffusions") } else { tf!("{n} diffusion") }
}

/// Nom de fichier : sans les caractères refusés par Windows.
fn file_name(parts: &[&str]) -> String {
    let name = parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("_");
    name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '-' } else { c }).collect()
}

impl App {
    pub(crate) fn spot_report(&mut self, ui: &mut Ui) {
        let st = &mut self.w.spot.report;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            small_label(ui, t!("Du"));
            date_edit(ui, "rep_from", &mut st.from, 150.0, t!("début"));
            small_label(ui, t!("au"));
            date_edit(ui, "rep_to", &mut st.to, 150.0, t!("aujourd'hui"));
            let today = crate::ntp::now().date_naive();
            let first = today.with_day(1).unwrap_or(today);
            let last_month = first - Duration::days(1);
            let quick = [
                (t!("Aujourd'hui"), Some((today, today))),
                (t!("7 jours"), Some((today - Duration::days(6), today))),
                (t!("Ce mois"), Some((first, today))),
                (t!("Mois dernier"), Some((last_month.with_day(1).unwrap_or(last_month), last_month))),
                (t!("Tout"), None),
            ];
            for (label, range) in quick {
                if btn(ui, Look::Ghost, label, vec2(0.0, 28.0), true).clicked() {
                    let key = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
                    (st.from, st.to) = range.map(|(a, b)| (key(a), key(b))).unwrap_or_default();
                }
            }
        });
        let bad = [&st.from, &st.to].iter().any(|d| !d.trim().is_empty() && valid(d).is_none());
        if bad {
            ui.colored_label(REC_HOVER(), t!("Date incomplète ou incorrecte : elle est ignorée (format AAAA-MM-JJ)."));
        }
        let (from, to) = (valid(&st.from).unwrap_or_default(), valid(&st.to).unwrap_or_default());
        if !from.is_empty() && !to.is_empty() && from > to {
            ui.colored_label(REC_HOVER(), t!("La date de début est après la date de fin : la période est vide."));
        }
        ui.horizontal(|ui| {
            if segmented(ui, &[(0u8, t!("Par client")), (1, t!("Par plage de pub")), (2, t!("Par objet"))], &mut st.by, 420.0, 3) {
                st.sel = None;
            }
        });
        let tick = ui.input(|i| i.time / 2.0) as i64;
        let key = (self.db.spot_log.len(), from.clone(), to.clone(), st.by, st.sel.clone(), tick);
        if st.key.as_ref() != Some(&key) {
            let all = rows(&self.db, &from, &to);
            st.groups = groups(&all, st.by);
            // Plus rien pour ce choix dans la période : retour à l'ensemble.
            st.sel = st.sel.take().filter(|s| st.groups.contains_key(s));
            st.shown = all.into_iter().filter(|r| st.sel.as_ref().is_none_or(|s| r.group(st.by) == *s)).collect();
            st.key = Some((key.0, key.1, key.2, key.3, st.sel.clone(), key.5));
        }
        ui.add_space(4.0);

        let area = ui.available_rect_before_wrap();
        let list_w = (area.width() * 0.26).clamp(210.0, 330.0);
        let mut clicked = None;
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("rep_groups").max_rect(area.with_max_x(area.left() + list_w)), |ui| {
            egui::ScrollArea::vertical().id_salt("rep_g").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let (n, d) = st.groups.values().fold((0, 0.0), |a, g| (a.0 + g.0, a.1 + g.1));
                let sum = |n: usize, d: f64| format!("{}  ·  {}", count(n), total(d));
                let all = [t!("Tous les clients"), t!("Toutes les plages"), t!("Tous les objets")][st.by.min(2) as usize];
                if list_row(ui, ui.id().with("rep_all"), st.sel.is_none(), None, ("", all), &sum(n, d), "").clicked() {
                    clicked = Some(None);
                }
                for (name, (n, d)) in &st.groups {
                    if list_row(ui, ui.id().with(("rep_g", name)), st.sel.as_ref() == Some(name), None, ("", name), &sum(*n, *d), "").clicked() {
                        clicked = Some(Some(name.clone()));
                    }
                }
            });
        });
        let panel = area.with_min_x(area.left() + list_w + 12.0);
        ui.painter().rect_filled(panel, 10.0, PANEL());
        let mut clear = false;
        let status = None;
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("rep_rows").max_rect(panel.shrink(14.0)), |ui| {
            ui.horizontal(|ui| {
                let time: f64 = st.shown.iter().map(|r| r.duration).sum();
                ui.label(format!("{}  ·  {}", count(st.shown.len()), total(time)));
                right(ui, |ui| {
                    if action(ui, Look::Primary, G_CSV, t!("Exporter (CSV)"), !st.shown.is_empty()) {
                        let name = file_name(&["rapport_pub", st.sel.as_deref().unwrap_or(""), &from, &to]);
                        let text = report_csv(&st.shown);
                        crate::pick::new("rapport").add_filter("CSV", &["csv"]).set_file_name(format!("{name}.csv")).write(move |p| match std::fs::write(p, text) {
                            Ok(()) => tf!("Rapport exporté : {}", p.display()),
                            Err(e) => tf!("Rapport non exporté : {e}"),
                        });
                    }
                    if action(ui, Look::Neutral, G_FOLDER, t!("Relevés du jour"), true) {
                        open_folder(&crate::logger::logs_dir().join("publicites"));
                    }
                    if st.confirm {
                        if action(ui, Look::Danger, G_TRASH, t!("Effacer tout l'historique"), true) {
                            clear = true;
                            st.confirm = false;
                        }
                        if btn(ui, Look::Ghost, t!("Garder"), vec2(0.0, 34.0), true).clicked() {
                            st.confirm = false;
                        }
                    } else if action(ui, Look::Ghost, G_TRASH, t!("Vider"), !self.db.spot_log.is_empty()) {
                        st.confirm = true;
                    }
                });
            });
            let widths = col_widths(&[100.0, 80.0, -1.2, -1.6, -1.2, 70.0], ui.available_width() - 14.0);
            header_row(ui, &[t!("Date"), t!("Heure"), t!("Client"), t!("Objet"), t!("Plage"), t!("^Durée")], &widths, None);
            if st.shown.is_empty() {
                ui.add_space(12.0);
                note(ui, if self.db.spot_log.is_empty() { t!("Les publicités diffusées apparaîtront ici.") } else { t!("Aucune publicité diffusée dans cette période.") });
            }
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let n = st.shown.len();
            egui::ScrollArea::vertical().id_salt("rep").auto_shrink([false, false]).show_rows(ui, ROW_H, n, |ui, range| {
                for i in range {
                    let r = &st.shown[n - 1 - i];
                    let t = local(r.when);
                    let cells = [
                        Cell::num(t.format("%d/%m/%Y").to_string()),
                        Cell::num(t.format("%H:%M:%S").to_string()).fg(TEXT()),
                        Cell::new(r.client.clone()).bold(),
                        Cell::new(r.object.clone()),
                        Cell::new(r.seq.clone()),
                        Cell::num(if r.duration > 0.0 { fmt_ms(r.duration) } else { "—".into() }).center(),
                    ];
                    grid_row(ui, &cells, &widths, false, ui.id().with(("rep", i)));
                }
            });
        });
        if let Some(s) = clicked {
            st.sel = s;
        }
        if clear {
            self.db.spot_log.clear();
        }
        if let Some(s) = status {
            self.status = s;
        }
    }

    /// Diffusions factices pour la capture du rapport.
    pub(crate) fn sample_report(&mut self) {
        let now = crate::ntp::now().timestamp();
        let seqs: Vec<Sequence> = self.db.sequences.iter().take(4).cloned().collect();
        for (i, s) in self.db.spots.clone().iter().cycle().take(40).enumerate() {
            let item = PlaylistItem {
                kind: ItemKind::Spot,
                title: format!("{} - {}", self.db.client_name(s.client_id), s.title),
                path: s.path.clone(),
                sequence_id: seqs.get(i % 5).map(|q| q.id),
                marks: Marks { end: s.duration, ..Default::default() },
                ..Default::default()
            };
            aired(&mut self.db, &item);
            if let Some(l) = self.db.spot_log.last_mut() {
                l.when = now - (40 - i as i64) * 9_000;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rtone-airlog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn base() -> Database {
        let mut db = Database::default();
        db.clients = vec![Client { id: 1, name: "Garage".into(), ..Default::default() }, Client { id: 2, name: "Boulangerie".into(), ..Default::default() }];
        let spot = |id, client_id, title: &str| Spot { id, client_id, title: title.into(), path: "c:/pub.mp3".into(), ..Default::default() };
        db.spots = vec![spot(10, 1, "Pneus"), spot(11, 2, "Pain")];
        db.sequences = vec![Sequence { id: 20, time: 9 * 3600, title: "MATIN".into(), ..Default::default() }];
        db
    }

    fn pub_item(title: &str, seq: Option<u64>) -> PlaylistItem {
        PlaylistItem { kind: ItemKind::Spot, title: title.into(), path: "c:/pub.mp3".into(), sequence_id: seq, marks: Marks { end: 20.0, ..Default::default() }, ..Default::default() }
    }

    /// Les vieux passages quittent la base sans se perdre.
    #[test]
    fn vieux_passages_ranges_a_part() {
        const D: i64 = 86_400;
        let f = std::env::temp_dir().join(format!("rtone-releve-{}.jsonl", std::process::id()));
        let entry = |when| LogEntry { when, title: format!("P{when}"), kind: ItemKind::Spot, props: String::new(), song_id: None, path: String::new(), ad: None };
        let mut db = Database { spot_log: vec![entry(1), entry(5 * D), entry(100 * D)], ..Default::default() };
        shelve(&mut db, 6 * D, &f).unwrap();
        assert_eq!(db.spot_log.len(), 3, "moins d'une semaine à ranger : on attend");
        shelve(&mut db, 50 * D, &f).unwrap();
        assert_eq!(db.spot_log.len(), 1);
        let kept: Vec<LogEntry> = std::fs::read_to_string(&f).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(kept.iter().map(|l| l.when).collect::<Vec<_>>(), [1, 5 * D]);
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn une_pub_garde_client_objet_et_plage() {
        let mut db = base();
        aired(&mut db, &pub_item("Boulangerie - Pain", Some(20)));
        aired(&mut db, &pub_item("Garage - Pneus", None));
        let ad = db.spot_log[0].ad.clone().unwrap();
        assert_eq!((ad.spot_id, ad.client.as_str(), ad.object.as_str(), ad.seq.as_str(), ad.duration), (Some(11), "Boulangerie", "Pain", "09:00 MATIN", 20.0));
        // Renommé après coup : le rapport suit.
        db.clients[1].name = "Boulangerie du Marché".into();
        let all = rows(&db, "", "");
        assert_eq!(groups(&all, 0).keys().cloned().collect::<Vec<_>>(), ["Boulangerie du Marché", "Garage"]);
        assert_eq!(groups(&all, 1).keys().cloned().collect::<Vec<_>>(), ["09:00 MATIN", NO_SEQ]);
        assert_eq!(groups(&all, 2)["Pneus · Garage"], (1, 20.0));
        assert_eq!(report_csv(&all).lines().count(), 3);
    }

    /// Par le moteur : une pub superposée et une chanson lancée sous une voix d'intro comptent aussi.
    #[test]
    fn le_moteur_compte_chaque_passage() {
        use crate::engine::{Engine, Mode};
        let path = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let mut db = base();
        db.songs = vec![Song { id: 5, title: "T".into(), path: path.clone(), ..Default::default() }];
        let it = |kind, intro| PlaylistItem { kind, path: path.clone(), marks: Marks { end: 60.0, intro, ..Default::default() }, ..Default::default() };
        db.queue = vec![
            PlaylistItem { mix: MixMode::Superpose, sequence_id: Some(20), ..it(ItemKind::Spot, 0.0) },
            it(ItemKind::Spot, 0.0),
            it(ItemKind::VoiceIntro, 0.0),
            PlaylistItem { song_id: Some(5), ..it(ItemKind::Song, 10.0) },
        ];
        let audio = crate::audio::Audio::new(true, "");
        let mut e = Engine::new();
        e.set_mode(Mode::Automatic);
        e.trigger_next(&mut db, &audio, false);
        assert_eq!(db.spot_log.iter().map(|l| l.ad.as_ref().unwrap().seq.as_str()).collect::<Vec<_>>(), ["09:00 MATIN", ""]);
        e.trigger_next(&mut db, &audio, false);
        assert_eq!((db.spot_log.len(), db.songs[0].plays), (2, 1));
    }

    #[test]
    fn periode_bornes_comprises() {
        let mut db = base();
        aired(&mut db, &pub_item("Garage - Pneus", None));
        let day = local(db.spot_log[0].when).format("%Y-%m-%d").to_string();
        assert_eq!(rows(&db, &day, &day).len(), 1);
        assert_eq!(rows(&db, "", "2020-01-01").len(), 0);
    }

    #[test]
    fn ancienne_entree_sans_detail() {
        let old = r#"{"when":1798204075,"title":"Garage - Pneus","kind":"Spot","props":"Garage","song_id":null,"path":""}"#;
        let mut db = base();
        db.spot_log = vec![serde_json::from_str(old).unwrap()];
        assert_eq!(rows(&db, "", "")[0].client, "Garage");
    }

    #[test]
    fn chanson_autant_de_cases_que_de_titres() {
        let mut db = base();
        db.songs = vec![Song { id: 5, artist: "A;B".into(), title: "T".into(), path: "c:/t.mp3".into(), ..Default::default() }];
        let mut it = PlaylistItem { kind: ItemKind::Song, title: "T".into(), song_id: Some(5), ..Default::default() };
        aired(&mut db, &it);
        assert_eq!(db.songs[0].plays, 1);
        let now = crate::ntp::now().timestamp();
        let n = SONGS.split(';').count();
        let l = song_line(&db, &it, now);
        assert!(l.contains("\"A;B\""));
        assert_eq!(l.replace("\"A;B\"", "x").split(';').count(), n);
        it.song_id = None;
        assert_eq!(song_line(&db, &it, now).split(';').count(), n);
        assert_eq!(ad_line(&AdInfo::default(), now, "").split(';').count(), ADS.split(';').count());
    }

    #[cfg(windows)]
    #[test]
    fn releve_verrouille_rien_de_perdu() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("lock");
        let main = d.join("chansons").join("chansons-2026-12-25.csv");
        let more = d.join("chansons").join("chansons-2026-12-25 (suite).csv");
        let put = |r: &str| write_row(&d, "chansons", "2026-12-25", "H", r);
        put("un");
        let excel = OpenOptions::new().read(true).share_mode(1).open(&main).unwrap();
        put("deux");
        put("trois");
        assert!(more.exists());
        drop(excel);
        put("quatre");
        assert!(!more.exists());
        assert_eq!(std::fs::read_to_string(&main).unwrap(), "\u{feff}H\r\nun\r\ndeux\r\ntrois\r\nquatre\r\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
