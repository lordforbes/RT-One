//! Client de l'API collaborative CueRT (https://cuert.radiotools.be/developpeurs/)
//!
//! Utilise `curl.exe` sous Windows (avec `CREATE_NO_WINDOW`) et `curl` sous macOS / Linux
//! pour ne jamais ouvrir de fenêtre de terminal ni ajouter de dépendance réseau lourde.
//! Les requêtes tournent sur un thread séparé avec une cadence respectant le quota
//! (1500 ms entre deux appels pour les lots).

use crate::model::{Marks, Song};
use rodio::Source;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const API_BASE: &str = "https://cuert.radiotools.be/api/v1";
const CADENCE_MS: u64 = 1500;
const TOLERANCE_MS: f64 = 3000.0;

/// Réponse pour une chanson. Les positions sont comptées depuis le début du fichier.
#[derive(Clone, Debug, Default)]
pub struct CueResult {
    pub song_id: u64,
    pub found: bool,
    pub message: String,
    pub intro: Option<f64>,
    pub refrain_in: Option<f64>,
    pub outro: Option<f64>,
    pub next: Option<f64>,
    pub is_single_props: bool,
    sound: Option<Sound>,
}

impl CueResult {
    /// Pose les points trouvés. Next d'abord : les autres repères doivent tenir avant lui, et lui avant la fin
    /// du fichier (pas avant l'ancien Next, qui peut être plus tôt que celui de CueRT).
    /// `longest` : fondu par défaut des réglages.
    pub fn apply_to(&self, marks: &mut Marks, fade: &mut f64, duration: f64, longest: f64) {
        let start = marks.start.max(0.0);
        let limit = self.sound.map_or(duration, |s| s.duration);
        if let Some(v) = self.next.filter(|v| *v > start && (limit <= 0.0 || *v <= limit + 0.5)) {
            marks.end = if limit > 0.0 { v.min(limit) } else { v };
            if let Some(s) = self.sound {
                *fade = ((s.end - marks.end).max(0.1).min(longest.max(0.0)) * 100.0).round() / 100.0;
            }
        }
        let end = marks.end.max(0.0);
        let fits = |v: &f64| *v >= start && (end == 0.0 || *v < end);
        if let Some(v) = self.intro.filter(fits) {
            marks.intro = v;
        }
        if let Some(v) = self.refrain_in.filter(fits) {
            marks.refrain_in = v;
        }
        // Outro (où le chanteur s'arrête) et Next (départ du titre suivant) sont distincts.
        if let Some(v) = self.outro.filter(fits) {
            marks.outro = v;
        }
        // Un Next avancé ne laisse pas derrière lui un repère d'avant.
        if end > 0.0 {
            for m in [&mut marks.intro, &mut marks.outro] {
                if *m >= end {
                    *m = 0.0;
                }
            }
            if marks.refrain_in >= end || marks.refrain_out > end {
                (marks.refrain_in, marks.refrain_out) = (0.0, 0.0);
            }
        }
    }

    /// Remplace les points de mix existants (Intro, Refrain, Outro) par ceux de CueRT afin de ne jamais
    /// mélanger d'anciens repères avec les nouveaux. Si l'ancien Début tombe après le premier point CueRT,
    /// il est recalé sur l'ancre du son (ou 0) pour ne pas faire rejeter les points reçus.
    pub fn replace_on(&self, marks: &mut Marks, fade: &mut f64, duration: f64, longest: f64) {
        marks.intro = 0.0;
        marks.outro = 0.0;
        // CueRT ne connaît que le début du refrain : la fin déjà réglée reste, si elle tient avec lui.
        if self.refrain_in.is_some_and(|v| marks.refrain_out < v + 1.0) {
            (marks.refrain_in, marks.refrain_out) = (0.0, 0.0);
        }
        let first = [self.intro, self.refrain_in, self.outro, self.next].into_iter().flatten().reduce(f64::min);
        if let Some(f) = first {
            if marks.start >= f {
                marks.start = self.sound.map_or(0.0, |s| s.anchor);
            }
        }
        self.apply_to(marks, fade, duration, longest);
    }
}

/// Indique si une chanson possède déjà des points de mix définis. Une fiche d'avant le calcul automatique ne
/// dit pas d'où viennent les siens : un Début ou un Next déplacé y compte aussi.
pub fn has_mix_points(m: &Marks, points: crate::automix::Points, duration: f64) -> bool {
    let moved = m.start > 0.05 || (duration > 0.0 && m.end > 0.0 && m.end < duration - 0.5);
    points == crate::automix::Points::Done
        || (points == crate::automix::Points::Unknown && moved)
        || m.intro > 0.0
        || m.refrain_in > 0.0
        || m.refrain_out > 0.0
        || m.outro > 0.0
}

/// Où commence et finit le son d'un fichier, en secondes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sound {
    /// Premier son réel : CueRT compte ses positions à partir de là.
    anchor: f64,
    end: f64,
    duration: f64,
}

/// Ancre définie par CueRT : premier échantillon au-dessus de -45 dBFS, si 10 des 20 millisecondes qui suivent
/// le dépassent aussi. La fin est le dernier échantillon au-dessus du même seuil.
fn sound(samples: impl Iterator<Item = f32>, rate: u32, channels: u16) -> Option<Sound> {
    let (rate, ch) = (rate as usize, channels as usize);
    let limit = 10f32.powf(-45.0 / 20.0);
    let slice = ((rate as f64 / 1000.0).round() as usize).max(1);
    if rate == 0 || ch == 0 {
        return None;
    }
    let (mut n, mut last, mut anchor) = (0usize, 0usize, None);
    // Départ à l'essai : image de départ, dernière tranche comptée, tranches au-dessus du seuil.
    let mut essay: Option<(usize, usize, u32)> = None;
    let mut loud = false;
    for (i, s) in samples.enumerate() {
        loud |= s.abs() > limit;
        if i % ch != ch - 1 {
            continue;
        }
        if anchor.is_none() {
            if essay.is_some_and(|(from, _, _)| n >= from + 20 * slice) {
                essay = None;
            }
            if loud {
                let (from, seen, count) = essay.get_or_insert((n, usize::MAX, 0));
                let k = (n - *from) / slice;
                if k != *seen {
                    (*seen, *count) = (k, *count + 1);
                }
                if *count >= 10 {
                    anchor = Some(*from);
                }
            }
        }
        if loud {
            last = n + 1;
        }
        n += 1;
        loud = false;
    }
    let t = |v: usize| v as f64 / rate as f64;
    Some(Sound { anchor: t(anchor?), end: t(last), duration: t(n) })
}

fn sound_of(path: &str) -> Option<Sound> {
    if path.trim().is_empty() {
        return None;
    }
    let path = if std::path::Path::new(path).is_file() { path.to_string() } else { crate::audio::find_moved(path)? };
    std::panic::catch_unwind(|| {
        let d = crate::audio::decoder(&path, false)?;
        let (rate, ch) = (d.sample_rate(), d.channels());
        sound(d.convert_samples::<f32>(), rate, ch)
    })
    .ok()
    .flatten()
}

#[derive(Clone)]
pub struct CueQuery {
    pub song_id: u64,
    pub artist: String,
    pub title: String,
    pub path: String,
    pub duration_ms: u64,
    pub is_single_props: bool,
}

impl CueQuery {
    pub fn from_song(s: &Song, is_single_props: bool) -> Self {
        let dur_sec = if s.duration > 0.0 {
            s.duration
        } else {
            s.marks.end
        };
        CueQuery {
            song_id: s.id,
            artist: s.artist.clone(),
            title: s.title.clone(),
            path: s.path.clone(),
            duration_ms: (dur_sec.max(0.0) * 1000.0).round() as u64,
            is_single_props,
        }
    }
}

pub fn spawn_fetch(queries: Vec<CueQuery>) -> Receiver<CueResult> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for (idx, q) in queries.into_iter().enumerate() {
            if idx > 0 {
                std::thread::sleep(Duration::from_millis(CADENCE_MS));
            }
            let res = fetch_one(&q);
            if tx.send(res).is_err() {
                break;
            }
        }
    });
    rx
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Appel de l'API : adresse, et corps JSON éventuel (envoyé par l'entrée de curl, qui ne lit pas l'UTF-8 dans
/// ses arguments sous Windows). L'erreur est `(message affiché, détail pour le journal)`.
fn call(url: &str, body: Option<Value>) -> Result<Value, (String, String)> {
    let curl = if cfg!(target_os = "windows") { "curl.exe" } else { "curl" };
    let mut cmd = Command::new(curl);
    cmd.args(["-s", "-S", "--max-time", "10"]);
    if body.is_some() {
        cmd.args(["-H", "Content-Type: application/json", "--data-binary", "@-"]);
    }
    cmd.arg(url).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .spawn()
        .and_then(|mut c| {
            if let (Some(mut i), Some(b)) = (c.stdin.take(), &body) {
                // Un curl déjà arrêté refuse l'écriture : son propre message d'erreur dira pourquoi.
                let _ = i.write_all(b.to_string().as_bytes());
            }
            c.wait_with_output()
        })
        .map_err(|e| (tf!("Erreur réseau CueRT : {e}"), e.to_string()))?;
    if !output.status.success() {
        return Err((t!("CueRT inaccessible (délai dépassé ou hors ligne)").into(), String::from_utf8_lossy(&output.stderr).trim().to_string()));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| (t!("Réponse CueRT invalide").to_string(), format!("{e} : {}", String::from_utf8_lossy(&output.stdout).chars().take(120).collect::<String>())))?;
    if json["ok"].as_bool() != Some(true) {
        let code = json["erreur"]["code"].as_str().unwrap_or("erreur");
        return Err((tf!("CueRT : {code}"), json["erreur"]["message"].as_str().unwrap_or("").to_string()));
    }
    Ok(json["donnees"].clone())
}

/// Bonne fiche parmi les réponses de `correspondance` : d'abord dans le sens de la base, puis artiste et titre
/// échangés (fichiers nommés « Titre - Artiste »). Échangés, le titre seul ne suffit pas.
fn pick(answers: &Value, ms: f64) -> Option<(Value, &'static str)> {
    let near = |m: &&Value| (m["duree_ms"].as_f64().unwrap_or(0.0) - ms).abs() <= TOLERANCE_MS;
    for (key, how) in [("a", "artiste et titre"), ("b", "artiste et titre échangés")] {
        let d = &answers["resultats"][key];
        if key == "b" && d["methode"].as_str() == Some("titre_duree") {
            continue;
        }
        let m = Some(&d["morceau"]).filter(|m| m.is_object()).or_else(|| d["autres"].as_array()?.iter().find(near));
        if let Some(m) = m {
            return Some((m.clone(), how));
        }
    }
    None
}

/// Fiche de même durée parmi les réponses de `recherche`, la plus proche.
fn closest(answers: &Value, ms: f64) -> Option<Value> {
    let gap = |m: &Value| (m["duree_ms"].as_f64().unwrap_or(0.0) - ms).abs();
    answers["resultats"].as_array()?.iter().filter(|m| gap(m) <= TOLERANCE_MS).min_by(|a, b| gap(a).total_cmp(&gap(b))).cloned()
}

fn fetch_one(q: &CueQuery) -> CueResult {
    let (artist, title) = (q.artist.trim(), q.title.trim());
    let blank = CueResult { song_id: q.song_id, is_single_props: q.is_single_props, ..Default::default() };
    let sound = sound_of(&q.path);
    // CueRT compare la durée du son, sans les silences du début et de la fin.
    let ms = sound.map_or(q.duration_ms as f64, |s| ((s.end - s.anchor) * 1000.0).round());
    let no = |message: String, detail: &str| {
        let more = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
        crate::logger::log("CUERT", &format!("« {artist} - {title} », {:.1} s : {message}{more}", ms / 1000.0));
        CueResult { message, ..blank.clone() }
    };
    if title.is_empty() || ms <= 0.0 {
        return no(t!("Titre ou durée manquant").into(), "");
    }

    let ask = |key: &str, a: &str, t: &str| json!({ "ref": key, "artiste": a, "titre": t, "duree_ms": ms as u64 });
    let mut elements = vec![ask("a", artist, title)];
    if !artist.is_empty() {
        elements.push(ask("b", title, artist));
    }
    let mut hit = match call(&format!("{API_BASE}/correspondance"), Some(json!({ "elements": elements }))) {
        Ok(d) => pick(&d, ms),
        Err((m, d)) => return no(m, &d),
    };
    // Rien, ou une simple suggestion à la seconde près : la recherche par mots retrouve les fiches dont le titre
    // porte l'année (« Loser 2026 »), que `correspondance` ne reconnaît pas.
    if !artist.is_empty() && hit.as_ref().is_none_or(|(m, _)| m["source"] == "suggestion") {
        std::thread::sleep(Duration::from_millis(CADENCE_MS));
        match call(&format!("{API_BASE}/recherche?q={}", url_encode(&format!("{artist} {title}"))), None) {
            Ok(d) => {
                if let Some(m) = closest(&d, ms) {
                    hit = Some((m, "recherche par mots"));
                }
            }
            Err((m, d)) if hit.is_none() => return no(m, &d),
            Err(_) => {}
        }
    }
    let Some((m, how)) = hit else {
        return no(t!("Introuvable dans CueRT").into(), "");
    };

    let anchor = sound.map_or(0.0, |s| s.anchor);
    let pt = |name: &str| m["points"][name]["position_ms"].as_f64().map(|v| ((v / 1000.0 + anchor) * 1000.0).round() / 1000.0);
    let r = CueResult { found: true, message: t!("Points de mix CueRT appliqués").into(), intro: pt("intro"), refrain_in: pt("refrain"), outro: pt("outro"), next: pt("next"), sound, ..blank.clone() };
    if [r.intro, r.refrain_in, r.outro, r.next].iter().all(Option::is_none) {
        return no(t!("Aucun point de mix disponible dans CueRT").into(), "");
    }
    let show = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.2}"));
    crate::logger::log(
        "CUERT",
        &format!(
            "« {artist} - {title} », {:.1} s : trouvé « {} - {} » par {how} (intro {}, refrain {}, outro {}, next {}, premier son à {anchor:.2})",
            ms / 1000.0,
            m["artiste"].as_str().unwrap_or(""),
            m["titre"].as_str().unwrap_or(""),
            show(r.intro),
            show(r.refrain_in),
            show(r.outro),
            show(r.next)
        ),
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ancre_et_fin_du_son() {
        // Clic isolé à 0,1 s, puis musique de 0,5 à 2,5 s dans un fichier stéréo de 3 s.
        let f = |i: usize| {
            let n = i / 2;
            if n == 4410 || ((22050..110250).contains(&n) && n % 40 > 5) { 0.3 } else { 0.001 }
        };
        let s = sound((0..264600).map(f), 44100, 2).unwrap();
        assert!((s.anchor - 0.5).abs() < 0.002 && (s.end - 2.5).abs() < 0.002 && (s.duration - 3.0).abs() < 0.001, "{s:?}");
        assert!(sound((0..88200).map(|_| 0.001), 44100, 2).is_none());
    }

    #[test]
    fn next_plus_tard_que_le_calcul() {
        // Next calculé à 173,80 ; CueRT dit 174,97 dans un fichier de 178 s : il était refusé.
        let r = CueResult {
            intro: Some(8.3),
            outro: Some(173.4),
            next: Some(174.97),
            sound: Some(Sound { anchor: 0.0, end: 175.9, duration: 178.0 }),
            ..Default::default()
        };
        let (mut m, mut fade) = (Marks { start: 0.2, end: 173.8, ..Default::default() }, 2.0);
        r.apply_to(&mut m, &mut fade, 178.0, 2.0);
        assert_eq!((m.start, m.intro, m.outro, m.end, fade), (0.2, 8.3, 173.4, 174.97, 0.93));
        // Après la fin du fichier : refusé, et le fondu ne bouge pas.
        let (mut m, mut fade) = (Marks { end: 100.0, ..Default::default() }, 2.0);
        r.apply_to(&mut m, &mut fade, 100.0, 2.0);
        assert_eq!(m.end, 174.97, "la durée mesurée passe avant celle de la fiche");
        let r = CueResult { sound: None, ..r };
        let (mut m, mut fade) = (Marks { end: 100.0, ..Default::default() }, 2.0);
        r.apply_to(&mut m, &mut fade, 100.0, 2.0);
        assert_eq!((m.end, fade, m.outro, m.intro), (100.0, 2.0, 0.0, 8.3));
    }

    #[test]
    fn remplace_les_anciens_points() {
        let r = CueResult {
            intro: Some(6.0),
            refrain_in: None,
            outro: None,
            next: Some(170.0),
            sound: Some(Sound { anchor: 0.2, end: 172.0, duration: 175.0 }),
            ..Default::default()
        };
        let (mut m, mut fade) = (
            Marks { start: 10.0, intro: 15.0, refrain_in: 45.0, refrain_out: 65.0, outro: 160.0, end: 168.0, fade_in: 0.0 },
            2.0,
        );
        assert!(has_mix_points(&m, crate::automix::Points::Done, 175.0));
        r.replace_on(&mut m, &mut fade, 175.0, 4.0);
        assert_eq!((m.start, m.intro, m.refrain_in, m.refrain_out, m.outro, m.end, fade), (0.2, 6.0, 45.0, 65.0, 0.0, 170.0, 2.0));
        // Refrain donné par CueRT : la fin réglée à la main reste avec lui, sauf si elle tombe avant.
        let r = CueResult { refrain_in: Some(48.0), ..r };
        r.replace_on(&mut m, &mut fade, 175.0, 4.0);
        assert_eq!((m.refrain_in, m.refrain_out), (48.0, 65.0));
        CueResult { refrain_in: Some(80.0), ..r }.replace_on(&mut m, &mut fade, 175.0, 4.0);
        assert_eq!((m.refrain_in, m.refrain_out), (80.0, 0.0));
        let whole = Marks { end: 175.0, ..Default::default() };
        assert!(!has_mix_points(&whole, crate::automix::Points::Todo, 175.0) && !has_mix_points(&whole, crate::automix::Points::Unknown, 175.0));
        assert!(has_mix_points(&Marks { end: 160.0, ..whole }, crate::automix::Points::Unknown, 175.0));
    }

    #[test]
    fn choix_de_la_fiche() {
        let m = json!({ "titre": "Babydoll", "duree_ms": 175914 });
        let none = json!({ "morceau": null, "autres": [], "methode": null });
        let d = json!({ "resultats": { "a": none, "b": { "morceau": m, "autres": [], "methode": "artiste_titre" } } });
        assert_eq!(pick(&d, 175900.0).unwrap(), (m.clone(), "artiste et titre échangés"));
        let d = json!({ "resultats": { "a": none, "b": { "morceau": m, "autres": [], "methode": "titre_duree" } } });
        assert!(pick(&d, 175900.0).is_none());
        let d = json!({ "resultats": [{ "duree_ms": 180000 }, { "duree_ms": 177000 }, m] });
        assert_eq!(closest(&d, 176000.0).unwrap()["titre"], "Babydoll");
        assert!(closest(&d, 200000.0).is_none());
    }

    /// Vraies chansons du journal du Mac, sur le vrai site : `cargo test cuert_en_ligne -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn cuert_en_ligne() {
        let list = [
            ("On My Soul", "Bruno Mars", 171.6),
            ("Babydoll", "Jamie Miller", 175.9),
            ("Te rencontrer encore", "ESTL", 168.0),
            ("Chaussures Roses", "TeddyBear", 195.8),
            ("Ain't In LA", "ADÉLA", 182.5),
            ("Le Petit Pêcheur", "Manon Lisa", 124.0),
            ("All I Want for Christmas Is You", "Mariah Carey", 235.0),
            ("Loser", "Tame Impala", 220.5),
        ];
        for (n, (a, t, secs)) in list.into_iter().enumerate() {
            std::thread::sleep(Duration::from_millis(if n > 0 { CADENCE_MS } else { 0 }));
            let r = fetch_one(&CueQuery { song_id: 1, artist: a.into(), title: t.into(), path: String::new(), duration_ms: (secs * 1000.0) as u64, is_single_props: false });
            println!("{a} - {t} : {} intro {:?} refrain {:?} outro {:?} next {:?}", r.message, r.intro, r.refrain_in, r.outro, r.next);
            assert!(r.found && r.next.is_some(), "{a} - {t}");
        }
    }

    /// Début et fin du son de vrais fichiers : `RT_FILES=a.mp3|b.mp3 cargo test son_de_fichiers -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn son_de_fichiers() {
        for f in std::env::var("RT_FILES").unwrap().split('|') {
            println!("{f} : {:?}", sound_of(f));
        }
    }
}
