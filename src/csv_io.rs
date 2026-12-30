//! Import / Export CSV des chansons et import de bases externes (MB Studio).

use crate::i18n::{every, tr};
use crate::automix::Points;
use crate::mbsongs::{rounded, untouched, MbRow};
use crate::model::{real_language, Database, ItemKind, Marks, PlaylistItem, RandomRule, Song};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsvImportSource {
    Native,
    MbStudio,
    /// Base d'un autre logiciel de radio (`other_db`).
    Other(crate::other_db::Soft),
}

impl CsvImportSource {
    pub fn label(self) -> &'static str {
        match self {
            CsvImportSource::Native => t!("Liste CSV (RT One)"),
            CsvImportSource::MbStudio => "MB Studio (CSV)",
            CsvImportSource::Other(s) => s.name(),
        }
    }

    /// L'autre logiciel ne dit pas tout d'une chanson : ce qu'il ignore ne change pas une fiche déjà là.
    fn partial(self) -> bool {
        matches!(self, CsvImportSource::Other(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsvImportMode {
    /// Ajoute les nouvelles chansons et met à jour celles qui existent déjà.
    Merge,
    /// Remplace intégralement la base de données chansons.
    Replace,
    /// Ne change que les points de mix des chansons déjà présentes.
    Points,
}

/// Normalise un nom de colonne pour le faire correspondre malgré la casse, les accents ou « : ».
fn norm_header(h: &str) -> String {
    let h = crate::width::narrow(h);
    let trimmed = h.trim().trim_start_matches('\u{feff}').trim_end_matches(':').trim();
    let mut out = String::with_capacity(trimmed.len());
    for c in trimmed.to_lowercase().chars() {
        match c {
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'à' | 'â' | 'ä' => out.push('a'),
            'î' | 'ï' => out.push('i'),
            'ô' | 'ö' => out.push('o'),
            'ù' | 'û' | 'ü' => out.push('u'),
            'ç' => out.push('c'),
            ' ' | '_' | '-' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Décode des octets UTF-8 (avec ou sans BOM), sinon en Shift-JIS si c'en est, sinon en Windows-1252.
pub(crate) fn decode_bytes(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    decode_sjis(bytes).unwrap_or_else(|| decode_1252(bytes))
}

/// Texte en Shift-JIS (CP932) des vieux programmes japonais ; `None` si ce n'en est pas. « Téléchargement » se lit aussi
/// en Shift-JIS : ses accents y donnent des kanji rares, alors que les kana et les kanji courants, eux, commencent par
/// 0x81 à 0x9F et se suivent. Ces octets-là, en Windows-1252, sont des guillemets isolés.
pub(crate) fn decode_sjis(bytes: &[u8]) -> Option<String> {
    let text = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
    let bad = text.chars().filter(|c| matches!(c, '\u{fffd}' | '\u{e000}'..='\u{f8ff}' | '\u{80}'..='\u{9f}')).count();
    let (mut high, mut common, mut i, mut after) = (0, 0, 0, false);
    while i < bytes.len() {
        let b = bytes[i];
        let len = if matches!(b, 0x81..=0x9f | 0xe0..=0xfc) { 2 } else { 1 };
        let next = bytes.get(i + len).is_some_and(|n| !n.is_ascii());
        if !b.is_ascii() {
            high += 1;
            common += (matches!(b, 0x82 | 0x83) || (matches!(b, 0x81..=0x9f) && (after || next))) as usize;
        }
        after = !b.is_ascii();
        i += len;
    }
    // Un champ coupé au milieu d'un caractère, dans un grand fichier, n'empêche pas de lire le reste.
    (common > 0 && bad * 100 <= high && common * 2 >= high).then(|| text.into_owned())
}

/// Décodage Windows-1252 simplifié (couvre Latin-1 + caractères typographiques courants 0x80..0x9F).
pub(crate) fn decode_1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = match b {
            0x80 => '\u{20AC}',
            0x82 => '\u{201A}',
            0x83 => '\u{0192}',
            0x84 => '\u{201E}',
            0x85 => '\u{2026}',
            0x86 => '\u{2020}',
            0x87 => '\u{2021}',
            0x88 => '\u{02C6}',
            0x89 => '\u{2030}',
            0x8A => '\u{0160}',
            0x8B => '\u{2039}',
            0x8C => '\u{0152}',
            0x8E => '\u{017D}',
            0x91 => '\u{2018}',
            0x92 => '\u{2019}',
            0x93 => '\u{201C}',
            0x94 => '\u{201D}',
            0x95 => '\u{2022}',
            0x96 => '\u{2013}',
            0x97 => '\u{2014}',
            0x98 => '\u{02DC}',
            0x99 => '\u{2122}',
            0x9A => '\u{0161}',
            0x9B => '\u{203A}',
            0x9C => '\u{0153}',
            0x9E => '\u{017E}',
            0x9F => '\u{0178}',
            _ => b as char,
        };
        out.push(ch);
    }
    out
}

/// Détecte le séparateur le plus probable sur la ligne d'en-tête.
fn detect_delim(first_line: &str) -> char {
    let semi = first_line.matches(';').count();
    let comma = first_line.matches(',').count();
    let tab = first_line.matches('\t').count();
    if semi >= comma && semi >= tab && semi > 0 {
        ';'
    } else if tab >= comma && tab > 0 {
        '\t'
    } else {
        ','
    }
}

/// Le guillemet qui vient d'être lu entoure-t-il tout le champ ? Sinon il fait partie du texte.
fn closes(mut rest: std::iter::Peekable<std::str::Chars>, delim: char) -> bool {
    while let Some(c) = rest.next() {
        if c == '"' && rest.next_if_eq(&'"').is_none() {
            while rest.next_if(|c| *c == ' ').is_some() {}
            return rest.peek().is_none_or(|c| *c == delim || matches!(c, '\r' | '\n'));
        }
    }
    false
}

/// Découpe un texte CSV complet (RFC 4180) en en-têtes et lignes.
pub fn parse_csv_rows(bytes: &[u8]) -> (Vec<String>, Vec<Vec<String>>) {
    let text = decode_bytes(bytes);
    let first_line = text.lines().next().unwrap_or("");
    let delim = detect_delim(first_line);

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && (field.is_empty() || field.trim().is_empty() && closes(chars.clone(), delim)) {
            // Une espace glissée avant le guillemet n'en fait pas partie.
            field.clear();
            in_quotes = true;
        } else if c == delim {
            row.push(unguard(std::mem::take(&mut field)));
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(unguard(std::mem::take(&mut field)));
            if row.iter().any(|s| !s.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else if c == '\n' {
            row.push(unguard(std::mem::take(&mut field)));
            if row.iter().any(|s| !s.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(unguard(field));
        if row.iter().any(|s| !s.trim().is_empty()) {
            rows.push(row);
        }
    }

    if rows.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let headers = rows.remove(0);
    (headers, rows)
}

fn header_index(headers: &[String]) -> HashMap<String, usize> {
    headers
        .iter()
        .enumerate()
        .map(|(i, h)| (norm_header(h), i))
        .collect()
}

fn get_col<'a>(row: &'a [String], idx: &HashMap<String, usize>, keys: &[&str]) -> &'a str {
    for k in keys {
        if let Some(&i) = idx.get(*k) {
            if let Some(v) = row.get(i) {
                return v.trim();
            }
        }
    }
    ""
}

fn has_any_col(idx: &HashMap<String, usize>, keys: &[&str]) -> bool {
    keys.iter().any(|k| idx.contains_key(*k))
}

/// Excel exécuterait ce texte comme une formule. « -M- » ou « +44 » n'en sont pas.
fn formula(s: &str) -> bool {
    let s = s.trim_start_matches('\'');
    s.starts_with(['=', '@', '\t', '\r']) || (s.starts_with(['+', '-']) && s.contains(['(', '|', '!']))
}

/// Une apostrophe devant : le tableur affiche alors le texte tel quel. `unguard` la retire en relisant.
pub(crate) fn guard(s: &str) -> std::borrow::Cow<'_, str> {
    if formula(s) { format!("'{s}").into() } else { s.into() }
}

pub(crate) fn unguard(s: String) -> String {
    match s.strip_prefix('\'').filter(|r| formula(r)) {
        Some(r) => r.into(),
        None => s,
    }
}

/// Échappe un champ CSV pour un séparateur `;`.
pub(crate) fn csv_escape(s: &str) -> String {
    let s = &*guard(s);
    if s.contains(';') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// En-têtes des fichiers exportés, écrits dans la langue choisie.
const SONG_COLS: &str = k!("Interprète;Titre;Album;Catégorie;Style 1;Style 2;Style 3;Langue;Année;BPM;Appréciation;Priorité;Active;Rotation Hits;Durée Hits;Fin Hits;Actif depuis;Expiration;Diffusions;Dernier play;Début;Intro;Refrain début;Refrain fin;Outro;Fin;Durée;Fade Out;Commentaire;Fichier;Fade In;Ajoutée le;Heures;Jours;Mois;Liner;LUFS;Crête");
const ITEM_COLS: &str = k!("Objet;Type;Durée;Fichier;Note;Aléatoire;Styles;Langues;Appr. min;Appr. max;Année de;Année à;Hits;Filtre commentaire;Famille jingle;Volume;Fondu sortie;Fondu entrée;BPM min;BPM max;Type jingle");

/// En-têtes ramenés au français : un fichier exporté dans une langue se relit dans une autre.
fn in_french(headers: &[String], cols: &'static str) -> Vec<String> {
    let fr: Vec<&str> = cols.split(';').collect();
    let at = |h: &str| every(cols).find_map(|l| l.split(';').position(|c| c.to_lowercase() == h.trim().to_lowercase()));
    headers.iter().map(|h| at(h).and_then(|i| fr.get(i)).map_or(h.clone(), |c| c.to_string())).collect()
}

/// Heures, jours (J1 : lundi) ou mois permis : « h6 h7 h8 ». Vide : tous. « 0 » : aucun.
fn csv_mask(on: &[bool], mark: &str, first: usize) -> String {
    match on.iter().filter(|x| **x).count() {
        n if n == on.len() => String::new(),
        0 => "0".into(),
        _ => on.iter().enumerate().filter(|x| *x.1).map(|(i, _)| format!("{mark}{}", i + first)).collect::<Vec<_>>().join(" "),
    }
}

fn read_mask(cell: &str, n: usize, first: usize) -> Vec<bool> {
    let all: Vec<usize> = cell.split_whitespace().filter_map(|w| w.trim_start_matches(char::is_alphabetic).parse().ok()).collect();
    if cell.trim().is_empty() || (all.is_empty() && cell.trim() != "0") {
        return vec![true; n];
    }
    if cell.trim() == "0" {
        return vec![false; n];
    }
    (0..n).map(|i| all.contains(&(i + first))).collect()
}

/// Ce fichier a-t-il toutes les colonnes d'un export de RT One ? Une case vide y veut alors dire « rien ».
pub fn is_whole_export(bytes: &[u8]) -> bool {
    let have = in_french(&parse_csv_rows(bytes).0, SONG_COLS);
    SONG_COLS.split(';').all(|c| have.iter().any(|h| h.trim() == c))
}

/// Exporte la liste complète des chansons au format CSV UTF-8 (avec BOM pour Excel).
pub fn export_songs_csv(songs: &[Song]) -> String {
    let mut out = format!("\u{FEFF}{}\r\n", tr(SONG_COLS));
    for s in songs {
        let stamp = |t: i64| {
            let d = chrono::DateTime::from_timestamp(t, 0).filter(|_| t > 0);
            d.map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
        };
        let fields = [
            csv_escape(&s.artist),
            csv_escape(&s.title),
            csv_escape(&s.album),
            csv_escape(&s.category),
            csv_escape(&s.genre),
            csv_escape(&s.style),
            csv_escape(&s.genre3),
            csv_escape(&s.language),
            if s.year > 0 { s.year.to_string() } else { String::new() },
            if s.bpm > 0.0 { format!("{:.1}", s.bpm) } else { String::new() },
            s.rating.to_string(),
            s.weight.to_string(),
            if s.enabled { t!("Oui").into() } else { t!("Non").into() },
            if s.hitlist { t!("Oui").into() } else { t!("Non").into() },
            if s.hit_days > 0 { s.hit_days.to_string() } else { String::new() },
            csv_escape(&s.hit_until),
            csv_escape(&s.active_from),
            csv_escape(&s.expiration),
            s.plays.to_string(),
            stamp(s.last_play),
            format!("{:.2}", s.marks.start),
            format!("{:.2}", s.marks.intro),
            format!("{:.2}", s.marks.refrain_in),
            format!("{:.2}", s.marks.refrain_out),
            format!("{:.2}", s.marks.outro),
            format!("{:.2}", s.marks.end),
            format!("{:.2}", s.duration),
            format!("{:.2}", s.fade_out),
            csv_escape(&s.comment),
            csv_escape(&s.path),
            format!("{:.2}", s.marks.fade_in),
            stamp(s.added),
            csv_mask(&s.hours, "h", 0),
            csv_mask(&s.days, "J", 1),
            csv_mask(&s.months, "M", 1),
            csv_escape(&s.liner),
            s.lufs.map(|v| format!("{v:.2}")).unwrap_or_default(),
            s.peak.map(|v| format!("{v:.4}")).unwrap_or_default(),
        ];
        out.push_str(&fields.join(";"));
        out.push_str("\r\n");
    }
    out
}

/// Convertit une durée MB Studio (« -:04:21 », « --:19 », « 01:02:03 », « 12.5 ») en secondes.
fn parse_mb_duration(raw: &str) -> f64 {
    let s = raw.trim().replace(',', ".");
    if s.is_empty() {
        return 0.0;
    }
    // Retire le préfixe « -: » ou « --: » utilisé par MB Studio.
    let cleaned = s.trim_start_matches('-').trim_start_matches(':').trim();
    if cleaned.is_empty() {
        return 0.0;
    }
    let parts: Vec<&str> = cleaned.split(':').collect();
    match parts.len() {
        1 => parts[0].trim().parse::<f64>().unwrap_or(0.0).max(0.0),
        2 => {
            let m = parts[0].trim().parse::<f64>().unwrap_or(0.0);
            let sec = parts[1].trim().parse::<f64>().unwrap_or(0.0);
            (m * 60.0 + sec).max(0.0)
        }
        3 => {
            let h = parts[0].trim().parse::<f64>().unwrap_or(0.0);
            let m = parts[1].trim().parse::<f64>().unwrap_or(0.0);
            let sec = parts[2].trim().parse::<f64>().unwrap_or(0.0);
            (h * 3600.0 + m * 60.0 + sec).max(0.0)
        }
        _ => 0.0,
    }
}

/// Convertit une date MB Studio (« DD-MM-YY » ou « DD/MM/YYYY » ou « YYYY-MM-DD ») en « YYYY-MM-DD ».
pub(crate) fn parse_date_iso(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "01-01-00" || s == "00-00-00" {
        return String::new();
    }
    if s.len() == 8 {
        for fmt in ["%d-%m-%y", "%d/%m/%y", "%d.%m.%y"] {
            if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
                return d.format("%Y-%m-%d").to_string();
            }
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d.format("%Y-%m-%d").to_string();
    }
    for fmt in ["%d-%m-%Y", "%d/%m/%Y", "%d.%m.%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            return d.format("%Y-%m-%d").to_string();
        }
    }
    String::new()
}

/// Convertit une date/heure de dernière lecture (« DD-MM-YY HH:MM:SS » ou « YYYY-MM-DD HH:MM:SS ») en timestamp Unix.
pub(crate) fn parse_datetime_ts(raw: &str) -> i64 {
    let s = raw.trim();
    if s.is_empty() || s.starts_with("01-01-00") || s.starts_with("00-00-00") {
        return 0;
    }
    if let Some((date_part, _)) = s.split_once(' ') {
        if date_part.len() == 8 {
            if let Ok(ndt) = NaiveDateTime::parse_from_str(s, "%d-%m-%y %H:%M:%S") {
                return chrono::Local
                    .from_local_datetime(&ndt)
                    .earliest()
                    .map(|dt| dt.timestamp())
                    .unwrap_or(0);
            }
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%d/%m/%Y %H:%M:%S", "%d-%m-%Y %H:%M:%S"] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return chrono::Local
                .from_local_datetime(&ndt)
                .earliest()
                .map(|dt| dt.timestamp())
                .unwrap_or(0);
        }
    }
    let iso = parse_date_iso(s);
    if let Ok(d) = NaiveDate::parse_from_str(&iso, "%Y-%m-%d") {
        let ndt = d.and_time(NaiveTime::from_hms_opt(0, 0, 0).unwrap());
        return chrono::Local
            .from_local_datetime(&ndt)
            .earliest()
            .map(|dt| dt.timestamp())
            .unwrap_or(0);
    }
    0
}

/// Convertit la colonne FadeOut de MB Studio (« +5,2 sec. », « Paramètre prédéfini », « -0,4 sec. »).
fn parse_mb_fade(raw: &str, default_fade: f64) -> f64 {
    let s = raw.trim();
    if s.is_empty() {
        return default_fade;
    }
    let low = s.to_lowercase();
    if low.contains("prédéfini") || low.contains("predefini") || low.contains("default") {
        return default_fade;
    }
    let cleaned = low
        .replace("sec.", "")
        .replace("sec", "")
        .replace('s', "")
        .replace(',', ".")
        .trim()
        .to_string();
    cleaned.parse::<f64>().unwrap_or(default_fade).clamp(0.0, 15.0)
}

/// « Oui » ou « Non » dans n'importe quelle langue de l'interface.
fn yes_no(raw: &str) -> Option<bool> {
    let is = |k: &'static str| every(k).any(|l| l.to_lowercase() == raw.trim().to_lowercase());
    if is("Oui") { Some(true) } else { is("Non").then_some(false) }
}

fn parse_bool(raw: &str, default_val: bool) -> bool {
    if let Some(v) = yes_no(raw) {
        return v;
    }
    match raw.trim().to_lowercase().as_str() {
        "" => default_val,
        "1" | "oui" | "yes" | "true" | "vrai" | "x" => true,
        "0" | "non" | "no" | "false" | "faux" => false,
        _ => default_val,
    }
}

fn parse_f64(raw: &str) -> f64 {
    raw.trim().replace(',', ".").parse::<f64>().unwrap_or(0.0)
}

fn join_base_path(base_folder: &str, raw_path: &str) -> String {
    let p = raw_path.trim();
    if p.is_empty() || base_folder.trim().is_empty() {
        return p.to_string();
    }
    let path = Path::new(p);
    if path.is_absolute() || p.contains(":\\") || p.starts_with("\\\\") {
        p.to_string()
    } else {
        Path::new(base_folder.trim()).join(p).to_string_lossy().to_string()
    }
}

/// Rang du fichier audio et numéro de fiche dans une ligne. MB Studio n'échappe pas les `;` contenus dans
/// un nom d'artiste : tout ce qui suit est alors décalé.
fn mb_file(row: &[String], file: usize, index: usize) -> (usize, Option<usize>) {
    let num = |i: usize| row.get(i).and_then(|v| v.trim().parse::<usize>().ok());
    let audio = |i: &usize| Path::new(row[*i].trim()).extension().is_some_and(|e| crate::app::is_audio(Path::new(&row[*i])) && !e.is_empty());
    if index > file && num(index).is_some() && row.get(file).is_some_and(|_| audio(&file)) {
        return (file, num(index));
    }
    match (file..row.len()).find(audio) {
        Some(j) => (j, num((j + index).saturating_sub(file))),
        None => (file, num(index)),
    }
}

/// Importe un export CSV MB Studio (« Liste des chansons_XXXXXXXX.csv »), avec des points de mix arrondis.
/// Chaque chanson est rendue avec sa ligne, de quoi retrouver les points exacts (`mbsongs`).
pub fn parse_mb_studio_csv(bytes: &[u8], default_fade: f64, base_folder: &str) -> Result<Vec<(Song, MbRow)>, String> {
    let (headers, rows) = parse_csv_rows(bytes);
    if headers.is_empty() {
        return Err(t!("Le fichier CSV est vide.").into());
    }
    let idx = header_index(&headers);
    if !has_any_col(&idx, &["interprete", "artiste"]) && !has_any_col(&idx, &["titre", "title"]) {
        return Err(t!("Colonnes MB Studio introuvables (Interpréte / Titre).").into());
    }

    let mut songs = Vec::with_capacity(rows.len());
    for row in &rows {
        let artist = get_col(row, &idx, &["interprete", "artiste", "artist"]).to_string();
        let title = get_col(row, &idx, &["titre", "title"]).to_string();
        let mut raw_file = get_col(row, &idx, &["nomdufichier", "fichier", "filename", "path"]).to_string();
        let mut mb = MbRow::default();
        if let (Some(&f), Some(&i)) = (idx.get("nomdufichier"), idx.get("indice")) {
            let (j, index) = mb_file(row, f, i);
            mb = MbRow { index, file: row.get(j).cloned().unwrap_or_default(), cut: j > f, ..mb };
            if mb.cut {
                raw_file = row[f..=j].join("; ");
            }
        }
        if artist.is_empty() && title.is_empty() && raw_file.is_empty() {
            continue;
        }

        // Des durées, coupées à la seconde : de Début à Next, de Début à la fin de l'intro, d'Outro à Next.
        // La colonne Refrain est la longueur du refrain : elle ne dit pas où il se trouve.
        mb.dur = parse_mb_duration(get_col(row, &idx, &["duree", "duration"]));
        mb.intro = parse_mb_duration(get_col(row, &idx, &["intro"]));
        mb.outro = parse_mb_duration(get_col(row, &idx, &["outro"]));
        let marks = rounded(&mb);

        let year = get_col(row, &idx, &["annee", "year"]).parse::<i32>().unwrap_or(0);
        let rating = get_col(row, &idx, &["appreciation", "rating"])
            .parse::<u8>()
            .map(|r| r.clamp(1, 10))
            .unwrap_or(5);
        let weight = get_col(row, &idx, &["poids", "priorite", "weight"])
            .parse::<u8>()
            .map(|w| w.clamp(0, 10))
            .unwrap_or(5);
        let bpm = get_col(row, &idx, &["bpm"]).replace(',', ".").parse::<f32>().unwrap_or(0.0);
        let plays = get_col(row, &idx, &["hits", "diffusions", "plays"]).parse::<u32>().unwrap_or(0);
        let last_play = parse_datetime_ts(get_col(row, &idx, &["dernierplay", "lastplay"]));

        let hit_raw = get_col(row, &idx, &["hitlist"]);
        let hitlist = !hit_raw.is_empty() && !matches!(hit_raw.to_lowercase().as_str(), "0" | "no" | "non" | "false");
        let hit_until = parse_date_iso(get_col(row, &idx, &["expirationhitlist", "finhits"]));

        let active_from = parse_date_iso(get_col(row, &idx, &["actifdepuis", "activefrom"]));
        let expiration = parse_date_iso(get_col(row, &idx, &["expiration"]));

        let fade_out = parse_mb_fade(get_col(row, &idx, &["fadeout"]), default_fade);
        let language = {
            let l = get_col(row, &idx, &["langue", "language"]);
            if l.eq_ignore_ascii_case("n'importe") || !real_language(l) {
                String::new()
            } else {
                l.to_string()
            }
        };

        let song = Song {
            id: 0,
            artist,
            title,
            album: get_col(row, &idx, &["album"]).to_string(),
            path: join_base_path(base_folder, &raw_file),
            category: "Récurrent".into(),
            genre: get_col(row, &idx, &["genre", "style1", "style"]).to_string(),
            style: get_col(row, &idx, &["genre2", "style2"]).to_string(),
            genre3: get_col(row, &idx, &["genre3", "style3"]).to_string(),
            language,
            year,
            rating,
            weight,
            bpm,
            duration: marks.end,
            marks,
            fade_out,
            liner: String::new(),
            hours: vec![true; 24],
            days: vec![true; 7],
            months: vec![true; 12],
            active_from,
            expiration,
            plays,
            last_play,
            added: 0,
            comment: get_col(row, &idx, &["commentaire", "comment"]).to_string(),
            hitlist,
            hit_days: 0,
            hit_until,
            enabled: true,
            lufs: None,
            peak: None,
            points: Default::default(),
        };
        songs.push((song, mb));
    }
    Ok(songs)
}

/// Ajoute à l'Habillage les jingles d'un autre logiciel, sauf ceux dont le fichier y est déjà. Rend leur nombre.
pub fn add_jingles(db: &mut Database, incoming: Vec<crate::model::Jingle>) -> usize {
    let mut there: std::collections::HashSet<String> = db.jingles.iter().map(|j| path_id(&j.path)).collect();
    let before = db.jingles.len();
    for mut j in incoming {
        if there.insert(path_id(&j.path)) {
            j.id = db.new_id();
            j.points = if crate::automix::unset(&j.marks, j.duration) { Points::Todo } else { Points::Done };
            db.jingles.push(j);
        }
    }
    db.jingles.len() - before
}

/// Importe un fichier CSV natif RT One (nouveau format complet ou ancien format 13 colonnes).
pub fn parse_native_csv(bytes: &[u8], default_fade: f64) -> Result<Vec<Song>, String> {
    let (headers, rows) = parse_csv_rows(bytes);
    if headers.is_empty() {
        return Err(t!("Le fichier CSV est vide.").into());
    }
    let idx = header_index(&in_french(&headers, SONG_COLS));
    if !has_any_col(&idx, &["interprete", "artiste", "artist"]) && !has_any_col(&idx, &["titre", "title"]) {
        return Err(t!("Colonnes CSV introuvables (Interprète / Titre).").into());
    }

    let mut songs = Vec::with_capacity(rows.len());
    for row in &rows {
        let artist = get_col(row, &idx, &["interprete", "artiste", "artist"]).to_string();
        let title = get_col(row, &idx, &["titre", "title"]).to_string();
        let path = get_col(row, &idx, &["fichier", "nomdufichier", "path", "filename"]).to_string();
        if artist.is_empty() && title.is_empty() && path.is_empty() {
            continue;
        }

        let start = parse_f64(get_col(row, &idx, &["debut", "start"]));
        let intro = parse_mb_duration(get_col(row, &idx, &["intro"]));
        let refrain_in = parse_mb_duration(get_col(row, &idx, &["refraindebut", "refrain", "refrainin"]));
        let refrain_out = parse_mb_duration(get_col(row, &idx, &["refrainfin", "refrainout"]));
        let outro = parse_mb_duration(get_col(row, &idx, &["outro"]));
        let end_raw = parse_mb_duration(get_col(row, &idx, &["fin", "end"]));
        let dur_raw = parse_mb_duration(get_col(row, &idx, &["duree", "duration"]));
        let end = if end_raw > 0.0 { end_raw } else { dur_raw };
        let duration = if dur_raw > 0.0 { dur_raw } else { end };

        let genre = get_col(row, &idx, &["style1", "genre"]).to_string();
        let style = get_col(row, &idx, &["style2", "style", "genre2"]).to_string();
        let genre3 = get_col(row, &idx, &["style3", "genre3"]).to_string();

        let year = get_col(row, &idx, &["annee", "year"]).parse::<i32>().unwrap_or(0);
        let bpm = get_col(row, &idx, &["bpm"]).replace(',', ".").parse::<f32>().unwrap_or(0.0);
        let rating = get_col(row, &idx, &["appreciation", "rating"])
            .parse::<u8>()
            .map(|r| r.clamp(1, 10))
            .unwrap_or(5);
        let weight = get_col(row, &idx, &["priorite", "poids", "weight"])
            .parse::<u8>()
            .map(|w| w.clamp(0, 10))
            .unwrap_or(5);
        let enabled = parse_bool(get_col(row, &idx, &["active", "enabled"]), true);
        let hitlist = parse_bool(get_col(row, &idx, &["rotationhits", "hitlist"]), false);
        let hit_days = get_col(row, &idx, &["dureehits", "hitdays"]).parse::<u32>().unwrap_or(0);
        let hit_until = parse_date_iso(get_col(row, &idx, &["finhits", "expirationhitlist", "hituntil"]));
        let active_from = parse_date_iso(get_col(row, &idx, &["actifdepuis", "activefrom"]));
        let expiration = parse_date_iso(get_col(row, &idx, &["expiration"]));
        let plays = get_col(row, &idx, &["diffusions", "hits", "plays"]).parse::<u32>().unwrap_or(0);
        let last_play = parse_datetime_ts(get_col(row, &idx, &["dernierplay", "lastplay"]));
        let fade_out = {
            let f = get_col(row, &idx, &["fadeout"]);
            if f.is_empty() { default_fade } else { parse_mb_fade(f, default_fade) }
        };
        let category = {
            let c = get_col(row, &idx, &["categorie", "category"]);
            if c.is_empty() { "Récurrent".to_string() } else { c.to_string() }
        };

        songs.push(Song {
            id: 0,
            artist,
            title,
            album: get_col(row, &idx, &["album"]).to_string(),
            path,
            category,
            genre,
            style,
            genre3,
            language: Some(get_col(row, &idx, &["langue", "language"])).filter(|l| real_language(l)).unwrap_or_default().to_string(),
            year,
            rating,
            weight,
            bpm,
            marks: Marks { start, intro, refrain_in, refrain_out, outro, end, fade_in: parse_mb_fade(get_col(row, &idx, &["fadein"]), 0.0) },
            duration,
            fade_out,
            liner: get_col(row, &idx, &["liner"]).to_string(),
            hours: read_mask(get_col(row, &idx, &["heures"]), 24, 0),
            days: read_mask(get_col(row, &idx, &["jours"]), 7, 1),
            months: read_mask(get_col(row, &idx, &["mois"]), 12, 1),
            active_from,
            expiration,
            plays,
            last_play,
            added: parse_datetime_ts(get_col(row, &idx, &["ajouteele", "added"])),
            comment: get_col(row, &idx, &["commentaire", "comment"]).to_string(),
            hitlist,
            hit_days,
            hit_until,
            enabled,
            lufs: get_col(row, &idx, &["lufs"]).replace(',', ".").parse().ok(),
            peak: get_col(row, &idx, &["crete"]).replace(',', ".").parse().ok(),
            points: Default::default(),
        });
    }
    Ok(songs)
}

fn song_match_key(artist: &str, title: &str) -> (String, String) {
    (crate::width::fold(artist.trim()), crate::width::fold(title.trim()))
}

/// Nom du fichier seul, en minuscules.
/// Un même fichier écrit « C:/Musique/a.mp3 » ou « C:\\Musique\\A.mp3 ».
fn path_id(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

fn file_key(path: &str) -> String {
    path.trim().rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
}

/// Applique un import dans la base : remplacement total, fusion (ajout + mise à jour) ou points de mix seuls.
/// Avec `keep`, les points retouchés dans RT One restent. Retourne `(ajoutées, mises_à_jour, points gardés)`.
/// Dans la file et les playlists, une chanson dont les points n'ont pas été changés à part suit la base.
/// `whole` : export complet de RT One, dont les cases vides effacent.
pub fn apply_import(db: &mut Database, incoming: Vec<Song>, mode: CsvImportMode, source: CsvImportSource, keep: bool, whole: bool) -> (usize, usize, usize) {
    let old: HashMap<u64, Marks> = db.songs.iter().map(|s| (s.id, s.marks.clone())).collect();
    let mut rows: HashMap<u64, PlaylistItem> = db.songs.iter().map(|s| (s.id, PlaylistItem::from_song(s, 0))).collect();
    let ((a, b), kept) = import_songs(db, incoming, mode, source, keep, whole);
    let new: HashMap<u64, Marks> = db.songs.iter().filter(|s| old.get(&s.id).is_some_and(|m| !same_marks(m, &s.marks))).map(|s| (s.id, s.marks.clone())).collect();
    let lists = db.playlists.iter_mut().flat_map(|p| p.items.iter_mut().chain(p.template_items.iter_mut()));
    for it in db.queue.iter_mut().chain(lists) {
        if let Some((id, m)) = it.song_id.and_then(|id| new.get(&id).map(|m| (id, m))) {
            if same_marks(&it.marks, &old[&id]) {
                it.marks = m.clone();
            }
        }
    }
    // Titre, fichier et fondu suivent aussi.
    let changed = db.songs.iter().filter_map(|s| Some((s.id, (rows.remove(&s.id)?, PlaylistItem::from_song(s, 0)))));
    let changed = changed.filter(|(_, (a, b))| (&a.title, &a.path) != (&b.title, &b.path) || a.fade_out != b.fade_out).collect();
    let lists = db.playlists.iter_mut().flat_map(|p| p.items.iter_mut().chain(p.template_items.iter_mut()));
    crate::model::follow_songs(db.queue.iter_mut().chain(lists), &changed);
    (a, b, kept)
}

pub(crate) fn same_marks(a: &Marks, b: &Marks) -> bool {
    let v = |m: &Marks| [m.start, m.intro, m.refrain_in, m.refrain_out, m.outro, m.end, m.fade_in];
    v(a).iter().zip(v(b)).all(|(x, y)| (x - y).abs() < 0.002)
}

/// Chanson ajoutée : ses points sont calculés si le fichier importé n'en donne pas.
fn arrive(s: &mut Song) {
    let now = crate::ntp::now().timestamp();
    s.date_added(now);
    if s.added == 0 {
        s.added = now;
    }
    s.points = if crate::automix::unset(&s.marks, s.duration) { Points::Todo } else { Points::Done };
}

/// Une chanson d'un logiciel qui ne donne ni appréciation ni poids prend ceux d'une nouvelle fiche.
fn usual(s: &mut Song) {
    let new = Song::default();
    s.rating = if s.rating == 0 { new.rating } else { s.rating };
    s.weight = if s.weight == 0 { new.weight } else { s.weight };
}

fn import_songs(db: &mut Database, incoming: Vec<Song>, mode: CsvImportMode, source: CsvImportSource, keep: bool, whole: bool) -> ((usize, usize), usize) {
    let mut kept = 0;
    let done = match mode {
        CsvImportMode::Replace => {
            let n = incoming.len();
            // Ce que le fichier ne contient pas revient de l'ancienne fiche du même fichier audio.
            // Son numéro aussi : les playlists et la file la désignent par lui. À défaut, celle du même interprète et du même titre.
            let mut old: Vec<Option<Song>> = std::mem::take(&mut db.songs).into_iter().map(Some).collect();
            let mut by_path: HashMap<String, usize> = HashMap::new();
            let mut by_name: HashMap<(String, String), Vec<usize>> = HashMap::new();
            for (i, s) in old.iter().flatten().enumerate() {
                if !s.path.trim().is_empty() {
                    by_path.entry(path_id(&s.path)).or_insert(i);
                }
                by_name.entry(song_match_key(&s.artist, &s.title)).or_default().push(i);
            }
            let mut from: Vec<Option<Song>> = incoming.iter().map(|s| by_path.get(&path_id(&s.path)).and_then(|i| old[*i].take())).collect();
            for (s, o) in incoming.iter().zip(&mut from).filter(|(s, o)| o.is_none() && !(s.artist.trim().is_empty() && s.title.trim().is_empty())) {
                *o = by_name.get(&song_match_key(&s.artist, &s.title)).and_then(|l| l.iter().find_map(|i| old[*i].take()));
            }
            db.songs = incoming
                .into_iter()
                .zip(from)
                .map(|(mut s, o)| {
                    s.id = o.as_ref().map_or_else(|| db.new_id(), |o| o.id);
                    if let Some(o) = o {
                        if source.partial() {
                            s.category = o.category;
                            s.rating = if s.rating == 0 { o.rating } else { s.rating };
                            s.weight = if s.weight == 0 { o.weight } else { s.weight };
                            (s.hitlist, s.hit_days, s.hit_until) = (o.hitlist, o.hit_days, o.hit_until);
                        }
                        if !whole {
                            (s.hours, s.days, s.months, s.liner) = (o.hours, o.days, o.months, o.liner);
                        }
                        if path_id(&o.path) == path_id(&s.path) {
                            (s.lufs, s.peak) = (s.lufs.or(o.lufs), s.peak.or(o.peak));
                        }
                    }
                    if source.partial() {
                        usual(&mut s);
                    }
                    arrive(&mut s);
                    s
                })
                .collect();
            (n, 0)
        }
        CsvImportMode::Merge | CsvImportMode::Points => {
            let mut by_path: HashMap<String, usize> = HashMap::new();
            let mut by_name: HashMap<(String, String), usize> = HashMap::new();
            let mut by_file: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, s) in db.songs.iter().enumerate() {
                if !s.path.trim().is_empty() {
                    by_path.insert(path_id(&s.path), i);
                    by_file.entry(file_key(&s.path)).or_default().push(i);
                }
                let k = song_match_key(&s.artist, &s.title);
                if !k.0.is_empty() || !k.1.is_empty() {
                    by_name.entry(k).or_insert(i);
                }
            }
            let mut added = 0usize;
            let mut updated = 0usize;
            // Deux versions d'un même titre dans l'autre logiciel restent deux fiches : chacune ne prend qu'une fiche d'ici.
            let before = db.songs.len();
            let mut taken = std::collections::HashSet::new();
            for mut inc in incoming {
                // MB Studio ne donne que le nom du fichier, là où RT One a pu retrouver son dossier.
                let twins = by_file.get(&file_key(&inc.path)).filter(|_| source == CsvImportSource::MbStudio);
                let named = song_match_key(&inc.artist, &inc.title);
                let twin = twins.and_then(|v| v.iter().find(|i| song_match_key(&db.songs[**i].artist, &db.songs[**i].title) == named).or(v.first())).copied();
                let existing_idx = (!inc.path.trim().is_empty() && twin.is_none())
                    .then(|| by_path.get(&path_id(&inc.path)).copied())
                    .flatten()
                    .or(twin)
                    .or_else(|| {
                        let k = song_match_key(&inc.artist, &inc.title);
                        if !k.0.is_empty() || !k.1.is_empty() {
                            let free = |i: &usize| !source.partial() || (*i < before && !taken.contains(i));
                            let same = by_file.get(&file_key(&inc.path)).filter(|_| source.partial());
                            let same = same.and_then(|v| v.iter().copied().find(|i| free(i) && song_match_key(&db.songs[*i].artist, &db.songs[*i].title) == k));
                            same.or(by_name.get(&k).copied().filter(free))
                        } else {
                            None
                        }
                    });
                taken.extend(existing_idx);
                if let Some(i) = existing_idx {
                    let s = &mut db.songs[i];
                    if source.partial() {
                        if keep && !crate::automix::unset(&s.marks, s.duration) {
                            kept += (inc.marks.end > 0.0 && !same_marks(&s.marks, &inc.marks)) as usize;
                        } else if inc.marks.end > 0.0 {
                            (s.marks, s.fade_out, s.points) = (inc.marks.clone(), inc.fade_out, Points::Done);
                            if inc.duration > 0.0 {
                                s.duration = inc.duration;
                            }
                            updated += (mode == CsvImportMode::Points) as usize;
                        }
                        if mode == CsvImportMode::Points {
                            continue;
                        }
                    }
                    if source == CsvImportSource::MbStudio {
                        if keep && !untouched(&s.marks) && !same_marks(&s.marks, &inc.marks) {
                            kept += 1;
                        } else if inc.marks.end > 0.0 {
                            s.marks = inc.marks.clone();
                            s.duration = inc.duration;
                            updated += (mode == CsvImportMode::Points) as usize;
                        }
                        if mode == CsvImportMode::Points {
                            continue;
                        }
                    }
                    if !inc.artist.is_empty() { s.artist = inc.artist; }
                    if !inc.title.is_empty() { s.title = inc.title; }
                    if whole {
                        // Vidées dans le tableur, ces cases le sont aussi ici.
                        for t in [&mut s.album, &mut s.genre, &mut s.style, &mut s.genre3, &mut s.language, &mut s.hit_until, &mut s.active_from, &mut s.expiration, &mut s.comment, &mut s.liner] {
                            t.clear();
                        }
                        (s.year, s.bpm, s.hit_days) = (0, 0.0, 0);
                        (s.hours, s.days, s.months) = (inc.hours, inc.days, inc.months);
                        s.liner = inc.liner;
                        if inc.lufs.is_some() { (s.lufs, s.peak) = (inc.lufs, inc.peak); }
                    }
                    if !inc.album.is_empty() { s.album = inc.album; }
                    if source == CsvImportSource::Native && !inc.category.is_empty() {
                        s.category = inc.category;
                    }
                    if !inc.genre.is_empty() { s.genre = inc.genre; }
                    if !inc.style.is_empty() { s.style = inc.style; }
                    if !inc.genre3.is_empty() { s.genre3 = inc.genre3; }
                    if !inc.language.is_empty() { s.language = inc.language; }
                    if inc.year > 0 { s.year = inc.year; }
                    if inc.bpm > 0.0 { s.bpm = inc.bpm; }
                    if inc.rating > 0 || !source.partial() { s.rating = inc.rating; }
                    if inc.weight > 0 || !source.partial() { s.weight = inc.weight; }
                    if source == CsvImportSource::Native {
                        s.enabled = inc.enabled;
                    }
                    if !source.partial() { s.hitlist = inc.hitlist; }
                    if inc.hit_days > 0 { s.hit_days = inc.hit_days; }
                    if !inc.hit_until.is_empty() { s.hit_until = inc.hit_until; }
                    if !inc.active_from.is_empty() { s.active_from = inc.active_from; }
                    if !inc.expiration.is_empty() { s.expiration = inc.expiration; }
                    if inc.plays > 0 { s.plays = inc.plays; }
                    if inc.last_play > 0 { s.last_play = inc.last_play; }
                    if inc.added > 0 { s.added = inc.added; }
                    if source == CsvImportSource::Native {
                    if inc.duration > 0.0 { s.duration = inc.duration; }
                    if inc.marks.intro > 0.0 { s.marks.intro = inc.marks.intro; }
                    if inc.marks.refrain_in > 0.0 { s.marks.refrain_in = inc.marks.refrain_in; }
                    if inc.marks.refrain_out > 0.0 { s.marks.refrain_out = inc.marks.refrain_out; }
                    if inc.marks.outro > 0.0 { s.marks.outro = inc.marks.outro; }
                    if inc.marks.end > 0.0 { s.marks.end = inc.marks.end; }
                    if inc.marks.start > 0.0 { s.marks.start = inc.marks.start; }
                    if inc.marks.fade_in > 0.0 { s.marks.fade_in = inc.marks.fade_in; }
                    }
                    if !source.partial() { s.fade_out = inc.fade_out; }
                    if !inc.comment.is_empty() { s.comment = inc.comment; }
                    // Un simple nom n'efface pas le dossier déjà connu de ce même fichier.
                    let bare = !inc.path.contains(['\\', '/']) && file_key(&s.path) == file_key(&inc.path);
                    // Le chemin d'un autre logiciel peut être celui d'un autre ordinateur : celui d'ici reste.
                    let known = source.partial() && !s.path.trim().is_empty();
                    if !inc.path.is_empty() && !bare && !known {
                        by_path.insert(path_id(&inc.path), i);
                        s.path = inc.path;
                    }
                    updated += 1;
                } else if mode != CsvImportMode::Points {
                    inc.id = db.new_id();
                    if source.partial() {
                        usual(&mut inc);
                    }
                    arrive(&mut inc);
                    let new_idx = db.songs.len();
                    if !inc.path.trim().is_empty() {
                        by_path.insert(path_id(&inc.path), new_idx);
                        by_file.entry(file_key(&inc.path)).or_default().push(new_idx);
                    }
                    let k = song_match_key(&inc.artist, &inc.title);
                    if !k.0.is_empty() || !k.1.is_empty() {
                        by_name.entry(k).or_insert(new_idx);
                    }
                    db.songs.push(inc);
                    added += 1;
                }
            }
            (added, updated)
        }
    };
    (done, kept)
}

/// Bornes d'un même côté : « 1980 », ou « 1980 + 2000 » quand il y a plusieurs plages (0 : sans limite).
fn csv_bounds(l: impl Iterator<Item = f32>) -> String {
    let l: Vec<f32> = l.collect();
    if l.iter().all(|v| *v <= 0.0) { String::new() } else { l.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" + ") }
}

/// Relit les deux côtés : la première plage, et les autres.
fn csv_ranges(from: &str, to: &str, max: f64) -> ((f32, f32), Vec<(f32, f32)>) {
    let side = |t: &str| t.split('+').map(|v| parse_csv_f64(v.trim()).unwrap_or(0.0).clamp(0.0, max) as f32).collect::<Vec<_>>();
    let (a, b) = (side(from), side(to));
    let at = |l: &[f32], i: usize| l.get(i).copied().unwrap_or(0.0);
    let mut all: Vec<_> = (0..a.len().max(b.len())).map(|i| (at(&a, i), at(&b, i))).filter(|p| *p != (0.0, 0.0)).collect();
    if all.is_empty() { Default::default() } else { (all.remove(0), all) }
}

/// Exporte une playlist (ou un modèle de playlist) au format CSV UTF-8 avec BOM pour Excel.
/// Conserve aussi les règles aléatoires (styles, langues, appréciation, années, hits, famille jingle)
/// afin de pouvoir modifier le fichier dans Excel puis le réimporter sans perte.
pub fn export_playlist_csv(items: &[PlaylistItem]) -> String {
    let mut out = format!("\u{feff}{}\n", tr(ITEM_COLS));
    for it in items {
        let (is_rand, styles, langs, rmin, rmax, yfrom, yto, hits, cmt, jgrp) = if let Some(r) = &it.rule {
            (
                "1",
                r.styles.join(", "),
                r.languages.join(", "),
                r.rating_min.to_string(),
                r.rating_max.to_string(),
                csv_bounds(r.ages().map(|p| p.0 as f32)),
                csv_bounds(r.ages().map(|p| p.1 as f32)),
                if r.hits_only { "1" } else { "0" },
                r.comment_filter.clone(),
                r.groups().join(", "),
            )
        } else {
            (
                "0",
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                "",
                String::new(),
                String::new(),
            )
        };
        let bpm = |of: fn((f32, f32)) -> f32| it.rule.as_ref().map(|r| csv_bounds(r.tempos().map(of))).unwrap_or_default();
        let dur = format!("{:.1}", it.length());
        let fade = format!("{:.1}", it.fade_out);
        let fields = [
            csv_escape(&it.title),
            csv_escape(it.kind.label()),
            dur,
            csv_escape(&it.path),
            csv_escape(&it.note),
            is_rand.to_string(),
            csv_escape(&styles),
            csv_escape(&langs),
            rmin,
            rmax,
            yfrom,
            yto,
            hits.to_string(),
            csv_escape(&cmt),
            csv_escape(&jgrp),
            it.volume.to_string(),
            fade,
            format!("{:.1}", it.marks.fade_in),
            bpm(|p| p.0),
            bpm(|p| p.1),
            csv_escape(&it.rule.as_ref().map(|r| r.jingle_families.join(", ")).unwrap_or_default()),
        ];
        out.push_str(&fields.join(";"));
        out.push('\n');
    }
    out
}

fn parse_item_kind_label(s: &str) -> ItemKind {
    let k = s.trim().to_lowercase();
    for kind in ItemKind::ALL {
        if every(kind.key()).any(|l| l.to_lowercase() == k) {
            return kind;
        }
    }
    match k.as_str() {
        "song" | "titre" | "musique" => ItemKind::Song,
        "jingle" | "habillage" => ItemKind::Jingle,
        "spot" | "pub" | "publicite" | "publicité" => ItemKind::Spot,
        "file" | "fichier" | "audio" => ItemKind::File,
        "delay" | "delai" | "délai" | "attente" => ItemKind::Delay,
        "voice track" | "voicetrack" | "voix" => ItemKind::VoiceTrack,
        "voice intro" => ItemKind::VoiceIntro,
        "voice outro" => ItemKind::VoiceOutro,
        "bed" | "tapis" | "fond sonore" => ItemKind::Bed,
        "overlay" | "superposition" => ItemKind::Overlay,
        "time" | "timeannounce" | "annonce horaire" | "horaire" => ItemKind::TimeAnnounce,
        "command" | "action" => ItemKind::Command,
        "stream" | "flux" | "stream externe" => ItemKind::Stream,
        _ => ItemKind::Song,
    }
}

fn parse_csv_bool(s: &str) -> bool {
    yes_no(s) == Some(true) || matches!(
        s.trim().to_lowercase().as_str(),
        "1" | "true" | "oui" | "yes" | "x" | "vrai"
    )
}

fn parse_csv_f64(s: &str) -> Option<f64> {
    let clean = s.trim().replace(',', ".");
    if clean.is_empty() {
        None
    } else {
        clean.parse::<f64>().ok()
    }
}

fn parse_csv_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Résultat d'un import CSV de playlist.
pub struct PlaylistImportStats {
    pub items: Vec<PlaylistItem>,
    pub matched_songs: usize,
    pub matched_jingles: usize,
    pub random_rules: usize,
}

/// Importe un fichier CSV de playlist ou de modèle de playlist (format complet RT One ou ancien 4 colonnes).
pub fn parse_playlist_csv(db: &mut Database, bytes: &[u8]) -> Result<PlaylistImportStats, String> {
    let (headers, rows) = parse_csv_rows(bytes);
    if headers.is_empty() {
        return Err(t!("Le fichier CSV est vide.").into());
    }
    let headers = in_french(&headers, ITEM_COLS);
    let find_col = |names: &[&str]| -> Option<usize> {
        headers.iter().position(|h| {
            let hl = h.trim().to_lowercase();
            names.iter().any(|n| hl == *n)
        })
    };
    let c_title = find_col(&["objet", "titre", "title", "nom"]);
    let c_type = find_col(&["type", "kind"]);
    let c_dur = find_col(&["durée", "duree", "duration"]);
    let c_path = find_col(&["fichier", "chemin", "path", "file"]);
    let c_note = find_col(&["note", "commentaire"]);
    let c_rand = find_col(&["aléatoire", "aleatoire", "random", "règle", "regle"]);
    let c_styles = find_col(&["styles", "style", "genres", "genre"]);
    let c_langs = find_col(&["langues", "langue", "languages", "language"]);
    let c_rmin = find_col(&["appr. min", "appr min", "note min", "rating min"]);
    let c_rmax = find_col(&["appr. max", "appr max", "note max", "rating max"]);
    let c_yfrom = find_col(&["année de", "annee de", "year from"]);
    let c_yto = find_col(&["année à", "annee a", "year to"]);
    let c_hits = find_col(&["hits", "rotation hits", "hits only"]);
    let c_cmt = find_col(&["filtre commentaire", "comment filter"]);
    let c_jgrp = find_col(&["famille jingle", "groupe jingle", "jingle group"]);
    let c_jfam = find_col(&["type jingle", "jingle type"]);
    let c_vol = find_col(&["volume", "vol"]);
    let c_fade = find_col(&["fondu sortie", "fondu", "fade out", "fade"]);
    let c_rise = find_col(&["fondu entrée", "fondu entree", "fade in"]);
    let c_bmin = find_col(&["bpm min", "bpm min."]);
    let c_bmax = find_col(&["bpm max", "bpm max."]);

    if c_title.is_none() && c_path.is_none() {
        return Err(t!("Colonnes CSV introuvables (Objet / Fichier).").into());
    }

    fn get<'a>(row: &'a [String], col: Option<usize>) -> &'a str {
        col.and_then(|i| row.get(i)).map(|s| s.trim()).unwrap_or("")
    }

    let mut stats = PlaylistImportStats {
        items: Vec::new(),
        matched_songs: 0,
        matched_jingles: 0,
        random_rules: 0,
    };

    for row in rows {
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let title = get(&row, c_title).to_string();
        let kind = {
            let t = get(&row, c_type);
            if t.is_empty() {
                ItemKind::Song
            } else {
                parse_item_kind_label(t)
            }
        };
        let dur = parse_csv_f64(get(&row, c_dur)).unwrap_or(0.0).max(0.0);
        let path = get(&row, c_path).to_string();
        let note = get(&row, c_note).to_string();
        let is_rand = parse_csv_bool(get(&row, c_rand));
        let vol = get(&row, c_vol).parse::<u8>().ok().map(|v| v.min(100));
        let fade = parse_csv_f64(get(&row, c_fade)).map(|f| f.max(0.0));
        let rise = parse_csv_f64(get(&row, c_rise)).map(|f| f.max(0.0));

        let uid = db.new_id();
        if is_rand {
            let (age, ages) = csv_ranges(get(&row, c_yfrom), get(&row, c_yto), 9999.0);
            let (bpm, bpms) = csv_ranges(get(&row, c_bmin), get(&row, c_bmax), 250.0);
            // Une virgule sépare plusieurs groupes, sauf si un groupe porte ce nom entier.
            let names = |text: &str, of: fn(&crate::model::Jingle) -> &String| {
                let whole = db.jingles.iter().any(|j| of(j).trim().eq_ignore_ascii_case(text));
                if whole { vec![text.to_string()] } else { parse_csv_list(text) }
            };
            let rule = RandomRule {
                styles: parse_csv_list(get(&row, c_styles)),
                languages: parse_csv_list(get(&row, c_langs)),
                rating_min: get(&row, c_rmin).parse::<u8>().unwrap_or(1).clamp(1, 10),
                rating_max: get(&row, c_rmax).parse::<u8>().unwrap_or(10).clamp(1, 10),
                year_from: age.0 as i32,
                year_to: age.1 as i32,
                years: ages.iter().map(|p| (p.0 as i32, p.1 as i32)).collect(),
                bpm_min: bpm.0,
                bpm_max: bpm.1,
                bpms,
                hits_only: parse_csv_bool(get(&row, c_hits)),
                comment_filter: get(&row, c_cmt).to_string(),
                ..RandomRule::jingles(names(get(&row, c_jfam), |j| &j.family), names(get(&row, c_jgrp), |j| &j.group))
            };
            let mut it = PlaylistItem {
                uid,
                kind,
                title: if title.is_empty() {
                    if kind == ItemKind::Jingle {
                        t!("Jingle aléatoire").into()
                    } else {
                        t!("Chanson aléatoire").into()
                    }
                } else {
                    title
                },
                marks: Marks { end: if dur > 0.0 { dur } else { 180.0 }, fade_in: rise.unwrap_or(0.0), ..Default::default() },
                note,
                volume: vol.unwrap_or(100),
                fade_out: fade.unwrap_or(0.0),
                rule: Some(rule),
                ..Default::default()
            };
            if kind == ItemKind::Jingle && it.fade_out == 0.0 && dur == 0.0 {
                it.marks.end = 10.0;
            }
            stats.random_rules += 1;
            stats.items.push(it);
            continue;
        }

        if kind == ItemKind::Template {
            let same = |p: &&crate::model::SavedPlaylist| p.kind == crate::model::PlaylistKind::Template && p.title.trim().eq_ignore_ascii_case(title.trim());
            let found = db.playlists.iter().find(same).map(|p| db.template_item(p));
            let it = found.unwrap_or_else(|| PlaylistItem { kind, title, marks: Marks { end: dur, ..Default::default() }, ..Default::default() });
            stats.items.push(PlaylistItem { uid, note, ..it });
            continue;
        }

        // Recherche par chemin ou titre dans les chansons / jingles existants.
        let path_low = path_id(&path);
        if kind == ItemKind::Song {
            let matched = if !path_low.is_empty() {
                db.songs.iter().find(|s| path_id(&s.path) == path_low).cloned()
            } else if !title.is_empty() {
                let tl = title.to_lowercase();
                db.songs.iter().find(|s| {
                    let full = format!("{} - {}", s.artist, s.title).to_lowercase();
                    full == tl || s.title.to_lowercase() == tl
                }).cloned()
            } else {
                None
            };
            if let Some(song) = matched {
                let mut it = PlaylistItem::from_song(&song, uid);
                if !note.is_empty() {
                    it.note = note;
                }
                if let Some(v) = vol {
                    it.volume = v;
                }
                if let Some(f) = fade {
                    it.fade_out = f;
                }
                if let Some(f) = rise {
                    it.marks.fade_in = f;
                }
                stats.matched_songs += 1;
                stats.items.push(it);
                continue;
            }
        } else if kind == ItemKind::Jingle && !path_low.is_empty() {
            if let Some(j) = db.jingles.iter().find(|j| path_id(&j.path) == path_low).cloned() {
                let it = PlaylistItem {
                    uid,
                    kind: ItemKind::Jingle,
                    title: if title.is_empty() { j.title } else { title },
                    path: j.path,
                    marks: Marks { fade_in: rise.unwrap_or(j.marks.fade_in), ..j.marks },
                    fade_out: fade.unwrap_or(j.fade_out),
                    volume: vol.unwrap_or(j.volume),
                    note: if note.is_empty() { j.group } else { note },
                    ..Default::default()
                };
                stats.matched_jingles += 1;
                stats.items.push(it);
                continue;
            }
        }

        let it = PlaylistItem {
            uid,
            kind,
            title: if title.is_empty() {
                Some(crate::files::stem(&path)).filter(|s| !s.is_empty()).unwrap_or_else(|| kind.label().to_string())
            } else {
                title
            },
            path,
            marks: Marks { end: dur, fade_in: rise.unwrap_or(0.0), ..Default::default() },
            note,
            volume: vol.unwrap_or(100),
            fade_out: fade.unwrap_or(0.0),
            ..Default::default()
        };
        stats.items.push(it);
    }

    if stats.items.is_empty() {
        return Err(t!("Aucune ligne valide trouvée dans le fichier CSV.").into());
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vieux_csv_japonais() {
        let text = "アーティスト,タイトル,アルバム\r\n宇多田ヒカル,桜流し,ＢＡＤモード\r\nABBA,Waterloo,Gold\r\n髙橋,ソ表能,\r\n";
        let sjis = encoding_rs::SHIFT_JIS.encode(text).0;
        assert_eq!(decode_bytes(&sjis), text);
        let songs = parse_native_csv(&sjis, 0.0).unwrap();
        assert_eq!((songs.len(), songs[0].artist.as_str(), songs[2].title.as_str()), (3, "宇多田ヒカル", "ソ表能"));
        assert_eq!(decode_bytes(text.as_bytes()), text);
        // Aucun texte européen ne passe pour du japonais, même seul.
        for (code, _, json) in crate::i18n::LANGS.iter().filter(|l| l.0 != "ja") {
            let all: std::collections::HashMap<String, String> = serde_json::from_str(json.trim_start_matches('\u{feff}')).unwrap();
            let whole = all.values().cloned().collect::<Vec<_>>().join("\r\n");
            for t in all.values().chain([&whole]) {
                let old = encoding_rs::WINDOWS_1252.encode(t).0;
                assert!(old.is_ascii() || std::str::from_utf8(&old).is_ok() || decode_sjis(&old).is_none(), "{code} : {t}");
            }
        }
    }

    /// « Oui » et « Non » se relisent dans la langue où ils ont été exportés.
    #[test]
    fn oui_et_non_dans_chaque_langue() {
        for (yes, no) in every("Oui").zip(every("Non")) {
            assert_eq!((parse_bool(yes, false), parse_bool(no, true), parse_csv_bool(yes), parse_csv_bool(no)), (true, false, true, false), "{yes}/{no}");
        }
    }

    #[test]
    fn espace_avant_le_guillemet() {
        let row = |t: &str| parse_csv_rows(format!("a;b\n{t}\n").as_bytes()).1.remove(0);
        assert_eq!(row("x; \"un;deux\""), ["x", "un;deux"]);
        assert_eq!(row("x; \"dit \"\"oui\"\"\" "), ["x", "dit \"oui\" "]);
        // Un titre qui commence par des guillemets les garde.
        assert_eq!(row("x; \"Heroes\" (live)"), ["x", " \"Heroes\" (live)"]);
    }

    #[test]
    fn fusion_barres_et_doublons_du_fichier() {
        let song = |p: &str, t: &str| Song { path: p.into(), artist: "A".into(), title: t.into(), ..Default::default() };
        let mut db = Database { songs: vec![Song { id: 1, ..song("C:\\M\\a.mp3", "Un") }], next_id: 5, ..Default::default() };
        let r = apply_import(&mut db, vec![song("c:/m/A.mp3", "Un bis")], CsvImportMode::Merge, CsvImportSource::Native, false, false);
        assert_eq!((r, db.songs.len(), db.songs[0].title.as_str()), ((0, 1, 0), 1, "Un bis"));
        // Le même fichier deux fois dans l'export de MB Studio : une seule fiche.
        let r = apply_import(&mut db, vec![song("n.mp3", "Neuf"), song("n.mp3", "Neuf (radio)")], CsvImportMode::Merge, CsvImportSource::MbStudio, false, false);
        assert_eq!((r.0, r.1, db.songs.len()), (1, 1, 2));
    }

    /// Rien ne s'exécute dans Excel, et tout se relit à l'identique.
    #[test]
    fn formules_desarmees() {
        for bad in ["=1+1", "@SUM(A1)", "+cmd|' /C calc'!A0", "-2+3+cmd|'x'!A0", "'=1", "\t=1"] {
            let c = csv_escape(bad);
            assert!(c.trim_start_matches('"').starts_with('\''), "{c}");
        }
        for ok in ["-M-", "+44", "-14.2", "L'été", "'Till I Collapse", "AC/DC"] {
            assert_eq!(csv_escape(ok), ok);
        }
        let l = ["=1+1", "'=1", "''@x", "-M-", "'Till", "@home; x"];
        let text = format!("a;b;c;d;e;f\r\n{}", l.map(csv_escape).join(";"));
        assert_eq!(parse_csv_rows(text.as_bytes()).1[0], l);
    }

    /// « Tout remplacer » garde ce que le fichier CSV ne contient pas.
    #[test]
    fn remplacer_garde_les_heures_permises() {
        let mut db = Database::default();
        let s = Song { id: 3, path: "D:/a.mp3".into(), liner: "L".into(), lufs: Some(-9.0), hours: vec![false; 24], months: vec![false; 12], ..Default::default() };
        db.songs = vec![s.clone()];
        import_songs(&mut db, vec![Song { title: "Neuf".into(), path: "d:/A.mp3".into(), ..Default::default() }], CsvImportMode::Replace, CsvImportSource::Native, false, false);
        assert_eq!((db.songs[0].title.as_str(), (&db.songs[0].hours, &db.songs[0].months), db.songs[0].liner.as_str(), db.songs[0].lufs), ("Neuf", (&s.hours, &s.months), "L", Some(-9.0)));
    }

    /// Les playlists désignent les chansons par leur numéro : « Tout remplacer » le garde.
    #[test]
    fn remplacer_garde_les_numeros() {
        let song = |id, t: &str, p: &str| Song { id, artist: "A".into(), title: t.into(), path: p.into(), ..Default::default() };
        let mut db = Database { songs: vec![song(1, "Un", "D:/un.mp3"), song(2, "Deux", "D:/deux.mp3"), song(3, "Trois", "D:/trois.mp3")], next_id: 50, ..Default::default() };
        db.queue = vec![PlaylistItem::from_song(&db.songs[1], 9)];
        // Autre ordre, un dossier déplacé, une nouvelle.
        let new = vec![song(0, "Neuf", "D:/neuf.mp3"), song(0, "Deux", "E:/deux.mp3"), song(0, "Un (bis)", "d:\\UN.mp3")];
        apply_import(&mut db, new, CsvImportMode::Replace, CsvImportSource::Native, false, false);
        let ids: Vec<u64> = db.songs.iter().map(|s| s.id).collect();
        assert_eq!(ids[1..], [2, 1]);
        assert!(ids[0] >= 50);
        assert_eq!((db.queue[0].song_id, db.queue[0].path.as_str()), (Some(2), "E:/deux.mp3"), "la playlist suit le fichier déplacé");
    }

    /// Export complet : tout revient, et une case vidée dans le tableur est vidée ici.
    #[test]
    fn export_complet_et_cases_videes() {
        let mut days = vec![true; 7];
        days[6] = false;
        let mut hours = vec![false; 24];
        (hours[0], hours[23]) = (true, true);
        let s = Song { id: 1, artist: "A".into(), title: "T".into(), path: "t.mp3".into(), style: "Pop".into(), comment: "note".into(), liner: "L; x".into(), lufs: Some(-9.5), peak: Some(-1.0), days: days.clone(), hours: hours.clone(), months: vec![false; 12], ..Default::default() };
        let csv = export_songs_csv(&[s.clone()]);
        assert!(is_whole_export(csv.as_bytes()));
        let back = parse_native_csv(csv.as_bytes(), 0.0).unwrap().remove(0);
        assert_eq!((&back.days, &back.hours, &back.months, &back.liner), (&days, &hours, &s.months, &s.liner));
        assert_eq!((back.lufs, back.peak), (s.lufs, s.peak));
        let empty = Song { style: String::new(), comment: String::new(), ..back };
        let mut db = Database { songs: vec![s.clone()], next_id: 5, ..Default::default() };
        apply_import(&mut db, vec![empty.clone()], CsvImportMode::Merge, CsvImportSource::Native, false, true);
        assert_eq!((db.songs[0].style.as_str(), db.songs[0].comment.as_str(), db.songs[0].id), ("", "", 1));
        // Fichier partiel : une case vide ne dit rien.
        assert!(!is_whole_export("Interprète;Titre;Fichier\nA;T;t.mp3\n".as_bytes()));
        db.songs = vec![s];
        apply_import(&mut db, vec![empty], CsvImportMode::Merge, CsvImportSource::Native, false, false);
        assert_eq!((db.songs[0].style.as_str(), db.songs[0].comment.as_str()), ("Pop", "note"));
    }

    #[test]
    fn fondu_d_entree_garde() {
        use crate::model::{read_jingles_csv, read_songs_csv, write_jingles_csv, write_songs_csv, Jingle};
        let p = std::env::temp_dir().join(format!("rtone_fadein_{}.csv", std::process::id()));
        let marks = Marks { start: 4.77, end: 200.0, fade_in: 3.5, ..Default::default() };
        let song = Song { id: 1, title: "A".into(), path: "a.mp3".into(), marks: marks.clone(), duration: 200.0, ..Default::default() };
        write_songs_csv(&p, &[song.clone()]).unwrap();
        assert_eq!(read_songs_csv(&p).unwrap()[0].marks, marks);
        write_jingles_csv(&p, &[Jingle { id: 1, title: "J".into(), path: "j.mp3".into(), marks: marks.clone(), ..Default::default() }]).unwrap();
        assert_eq!(read_jingles_csv(&p).unwrap()[0].marks, marks);
        let _ = std::fs::remove_file(p);
        // Fichiers exportés.
        assert_eq!(parse_native_csv(export_songs_csv(&[song.clone()]).as_bytes(), 0.0).unwrap()[0].marks, marks);
        let list = export_playlist_csv(&[PlaylistItem::from_song(&song, 1)]);
        assert_eq!(parse_playlist_csv(&mut Database::default(), list.as_bytes()).unwrap().items[0].marks.fade_in, 3.5);
        // Playlist enregistrée avant cette version : départ net.
        let old = r#"{"start":1.0,"intro":0.0,"refrain_in":0.0,"refrain_out":0.0,"outro":0.0,"end":9.0}"#;
        assert_eq!(serde_json::from_str::<Marks>(old).unwrap().fade_in, 0.0);
    }

    #[test]
    fn test_playlist_csv_roundtrip_and_legacy() {
        let mut db = Database::default();
        db.songs.push(Song {
            id: 1,
            artist: "Daft Punk".into(),
            title: "One More Time".into(),
            path: r"C:\Music\daft.mp3".into(),
            marks: Marks { end: 320.0, ..Default::default() },
            ..Default::default()
        });
        let song_item = PlaylistItem::from_song(&db.songs[0], 10);
        let rule_item = PlaylistItem {
            uid: 11,
            kind: ItemKind::Song,
            title: "Chanson Pop".into(),
            rule: Some(RandomRule {
                styles: vec!["Pop".into(), "Electro".into()],
                languages: vec!["FR".into()],
                rating_min: 7,
                rating_max: 10,
                year_from: 2010,
                year_to: 2026,
                bpm_min: 95.5,
                bpm_max: 118.0,
                hits_only: true,
                comment_filter: "ete".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let many = PlaylistItem::random_jingle(RandomRule::jingles(vec!["Top".into(), "Sweeper".into()], vec!["Matin".into(), "Soir".into()]));
        let back = parse_playlist_csv(&mut db, export_playlist_csv(std::slice::from_ref(&many)).as_bytes()).unwrap();
        assert_eq!(back.items[0].rule, many.rule);
        // Plusieurs époques et plusieurs tempos, dont un sans limite d'un côté.
        let rule = RandomRule { year_from: 1980, year_to: 1989, years: vec![(2000, 2009)], bpm_max: 95.5, bpms: vec![(118.0, 0.0)], ..Default::default() };
        let many = PlaylistItem { title: "Mélange".into(), rule: Some(rule), ..Default::default() };
        let back = parse_playlist_csv(&mut db, export_playlist_csv(std::slice::from_ref(&many)).as_bytes()).unwrap();
        assert_eq!(back.items[0].rule, many.rule);
        let csv = export_playlist_csv(&[song_item, rule_item]);
        let res = parse_playlist_csv(&mut db, csv.as_bytes()).unwrap();
        assert_eq!(res.items.len(), 2);
        assert_eq!(res.matched_songs, 1);
        assert_eq!(res.random_rules, 1);
        assert_eq!(res.items[0].song_id, Some(1));
        let r = res.items[1].rule.as_ref().unwrap();
        assert_eq!(r.styles, vec!["Pop", "Electro"]);
        assert_eq!(r.languages, vec!["FR"]);
        assert_eq!(r.rating_min, 7);
        assert_eq!(r.year_from, 2010);
        assert!(r.hits_only);
        assert_eq!((r.bpm_min, r.bpm_max), (95.5, 118.0));
        assert_eq!(r.comment_filter, "ete");

        // Ancien format 4 colonnes toujours supporté
        let legacy = "Objet;Type;Durée;Fichier\nDaft Punk - One More Time;Chanson;320.0;C:\\Music\\daft.mp3\n";
        let leg = parse_playlist_csv(&mut db, legacy.as_bytes()).unwrap();
        assert_eq!(leg.items.len(), 1);
        assert_eq!(leg.matched_songs, 1);
    }

    #[test]
    fn test_mb_studio_helpers() {
        assert!((parse_mb_duration("-:04:21") - 261.0).abs() < 0.01);
        assert!((parse_mb_duration("--:19") - 19.0).abs() < 0.01);
        assert!((parse_mb_duration("01:02:03") - 3723.0).abs() < 0.01);
        assert_eq!(parse_date_iso("10-10-14"), "2014-10-10");
        assert_eq!(parse_date_iso("01-01-00"), "");
        assert!((parse_mb_fade("+5,2 sec.", 2.5) - 5.2).abs() < 0.01);
        assert!((parse_mb_fade("Paramètre prédéfini", 2.5) - 2.5).abs() < 0.01);
        assert!((parse_mb_fade("-0,4 sec.", 2.5) - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_parse_real_mb_sample_line() {
        let sample = "\u{FEFF}Interpréte;Titre;Langue;Genre;Genre2;Genre3;Année;Intro;Refrain;Outro;Durée;Actif depuis;Expiration;Hits:;Dernier play;HitList:;Expiration HitList;Appréciation;Poids;Distance;BPM;FadeOut;MusicLine;Commentaire;Album\n10CC;I'M NOT IN LOVE 1975;English;Pop;Slow;;1975;--:29;--:11;--:03;-:05:12;10-10-14;;4;11-10-24 20:03:55;1;13-03-27;8;7;5 /   8;67;+4 sec.;Yes;Classic;The Original Soundtrack\n";
        let songs = parse_mb_studio_csv(sample.as_bytes(), 2.5, "").unwrap();
        assert_eq!(songs.len(), 1);
        let s = &songs[0].0;
        assert_eq!(s.artist, "10CC");
        assert_eq!(s.genre, "Pop");
        assert_eq!(s.style, "Slow");
        assert_eq!(s.year, 1975);
        assert!((s.duration - 312.8).abs() < 0.01);
        assert!((s.marks.intro - 29.8).abs() < 0.01);
        assert!(s.marks.refrain_in == 0.0, "longueur du refrain, pas sa position");
        assert!((s.marks.outro - 309.3).abs() < 0.01);
        assert_eq!(s.active_from, "2014-10-10");
        assert_eq!(s.plays, 4);
        assert!(s.hitlist);
        assert_eq!(s.hit_until, "2027-03-13");
        assert_eq!(s.rating, 8);
        assert_eq!(s.weight, 7);
        assert!((s.fade_out - 4.0).abs() < 0.01);
        assert!(s.last_play > 0);
    }

    /// Un vrai export de MB Studio, posé sur le bureau. Sans lui, le test ne fait rien.
    fn real_mb_export() -> std::path::PathBuf {
        Path::new(&std::env::var("USERPROFILE").unwrap_or_default()).join(r"Desktop\base mb\Liste des chansons_24122026.csv")
    }

    #[test]
    fn test_real_mb_export_file_if_present() {
        let p = &real_mb_export();
        if !p.exists() {
            return;
        }
        let bytes = std::fs::read(p).unwrap();
        let songs = parse_mb_studio_csv(&bytes, 2.5, "").unwrap();
        assert_eq!(songs.len(), 16851);
        // Avec la base de MB Studio, quand elle est là : les points exacts, sans rien inventer.
        let rows: Vec<MbRow> = songs.iter().map(|s| s.1.clone()).collect();
        if let Some(b) = crate::mbsongs::locate(p, &rows) {
            println!("{} : {} sur {}", b.path.display(), b.known(&rows), rows.len());
            for (_, r) in songs.iter().filter(|(_, r)| b.find(r).is_none()).take(10) {
                println!("{r:?}");
            }
            assert!(b.known(&rows) > 16000);
        }
        let songs: Vec<Song> = songs.into_iter().map(|s| s.0).collect();
        assert!(songs.iter().any(|s| s.artist.contains("10CC")));
        assert!(songs.iter().filter(|s| s.hitlist).count() > 0);
        assert!(songs.iter().filter(|s| s.marks.intro > 0.0).count() > 100);
        assert!(songs.iter().filter(|s| s.marks.outro > 0.0).count() > 100);
    }

    /// Ligne coupée par un `;` dans un nom d'artiste, import des points seuls, playlists et retouches.
    #[test]
    fn import_des_points_seuls() {
        let csv = "Interpréte;Titre;Outro;Durée;Artistes associés;Nom du fichier;Custom 1;Indice\n\
                   X;UN;--:02;-:03:36;;un.mp3;;1\nX;DEUX;;-:03:00;;deux.mp3;;0\nX;TROIS;;-:03:36;Y;Z;W - trois.mp3;;1\nX;QUATRE;;-:01:00;;quatre.mp3;;7\n";
        let rows = parse_mb_studio_csv(csv.as_bytes(), 2.0, "").unwrap();
        assert_eq!(rows[2].0.path, "Z; W - trois.mp3");
        assert_eq!((rows[2].1.index, rows[2].1.cut), (Some(1), true));

        let base = crate::mbsongs::tests::base("un.mp3", [0.4, 0.0, 0.0, 0.0, 214.2, 216.9, 0.0, 220.0]);
        let incoming: Vec<Song> = rows.into_iter().map(|(mut s, r)| { crate::mbsongs::place(&mut s, &r, Some(&base)); s }).collect();
        let mut db = Database::default();
        let song = |id, title: &str, path: &str, end| Song { id, artist: "X".into(), title: title.into(), path: path.into(), rating: 9, marks: Marks { end, ..Default::default() }, ..Default::default() };
        // « un » vient de l'ancien import ; « deux » a été retouchée dans RT One ; « quatre » n'y est pas.
        db.songs = vec![song(1, "UN", "E:\\Musique\\un.mp3", 216.0), song(2, "DEUX", "deux.mp3", 170.25)];
        let it = |s: &Song| crate::model::PlaylistItem::from_song(s, 5);
        db.queue = vec![it(&db.songs[0]), it(&db.songs[0])];
        db.queue[1].marks.end = 100.0;
        let mut autre = Database { songs: db.songs.clone(), ..Default::default() };
        assert_eq!(apply_import(&mut db, incoming.clone(), CsvImportMode::Points, CsvImportSource::MbStudio, true, false), (0, 1, 1));
        assert_eq!((db.songs.len(), db.songs[0].marks.end, db.songs[1].marks.end), (2, 216.9, 170.25));
        assert_eq!((db.songs[0].marks.start, db.songs[0].marks.outro, db.songs[0].rating), (0.4, 214.2, 9));
        assert_eq!((db.queue[0].marks.end, db.queue[1].marks.end), (216.9, 100.0), "le réglage propre à la file reste");
        // La fusion garde le dossier déjà connu et ajoute ce qui manque ; sans `keep`, tout suit MB Studio.
        assert_eq!(apply_import(&mut autre, incoming, CsvImportMode::Merge, CsvImportSource::MbStudio, false, false), (2, 2, 0));
        assert_eq!(autre.songs[0].path, "E:\\Musique\\un.mp3");
        assert!((autre.songs[1].marks.end - 180.8).abs() < 1e-9);
    }

    /// Correction des points sur la vraie base, en mémoire seulement : rien n'est enregistré.
    #[test]
    #[ignore]
    fn points_sur_la_vraie_base() {
        let csv = &real_mb_export();
        let station = Path::new(&std::env::var_os("APPDATA").unwrap()).join("RT One\\station.json");
        let mut db: Database = serde_json::from_slice(&std::fs::read(station).unwrap()).unwrap();
        let before = db.songs.clone();
        let list = parse_mb_studio_csv(&std::fs::read(csv).unwrap(), 2.0, "").unwrap();
        let rows: Vec<MbRow> = list.iter().map(|x| x.1.clone()).collect();
        let base = crate::mbsongs::locate(csv, &rows).unwrap();
        let songs = list.into_iter().map(|(mut s, r)| { crate::mbsongs::place(&mut s, &r, Some(&base)); s }).collect();
        println!("base {} : {} sur {}", base.path.display(), base.known(&rows), rows.len());
        println!("{:?}", apply_import(&mut db, songs, CsvImportMode::Points, CsvImportSource::MbStudio, true, false));
        let gap = |i: usize| db.songs[i].marks.end - before[i].marks.end;
        for i in (0..before.len()).filter(|i| gap(*i) > 12.0 || !untouched(&before[*i].marks) || gap(*i) < -0.01).take(40) {
            println!("{} · Next {:.2} -> {:.2} · Début {:.2}", before[i].title, before[i].marks.end, db.songs[i].marks.end, db.songs[i].marks.start);
        }
        println!("inchangées : {}", (0..before.len()).filter(|i| gap(*i).abs() < 1e-6).count());
        println!("encore arrondies : {}", db.songs.iter().filter(|s| untouched(&s.marks)).count());
    }
}
