//! Recherches par intelligence artificielle : fiche d'une chanson, prompts personnalisés, question libre.
//!
//! RT One appelle directement le service choisi (Claude, Gemini ou ChatGPT) avec la clé de la station, et lui
//! donne l'outil de recherche sur le web. Seul le texte de la demande part ; aucun fichier son n'est envoyé.

use crate::ai_view::{Answer, Entry, Listing, Progress};
use crate::model::Song;
use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider {
    #[default]
    Claude,
    Gemini,
    ChatGpt,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Claude, Provider::Gemini, Provider::ChatGpt];
    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Gemini => "Gemini",
            Provider::ChatGpt => "ChatGPT",
        }
    }
    /// Page où l'on crée une clé.
    pub fn key_page(self) -> &'static str {
        match self {
            Provider::Claude => "https://platform.claude.com/settings/keys",
            Provider::Gemini => "https://aistudio.google.com/api-keys",
            Provider::ChatGpt => "https://platform.openai.com/api-keys",
        }
    }
    fn base(self) -> &'static str {
        match self {
            Provider::Claude => "https://api.anthropic.com/v1",
            Provider::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Provider::ChatGpt => "https://api.openai.com/v1",
        }
    }
    /// Familles de modèles, du meilleur rapport entre coût et résultat au moins bon. Un modèle de milieu de gamme
    /// vérifie mieux ses sources qu'un petit, et la recherche web elle-même coûte autant avec les deux.
    fn families(self) -> &'static [&'static str] {
        match self {
            Provider::Claude => &["sonnet", "haiku", "opus"],
            Provider::Gemini => &["helium", "hydrogen", "flash", "flash-lite"],
            Provider::ChatGpt => &["sol", "terra", "luna", "mini"],
        }
    }
    /// Prix d'une recherche web, en dollars (tarifs publics de décembre 2026).
    fn search_price(self) -> f64 {
        if self == Provider::Gemini { 0.014 } else { 0.010 }
    }
}

/// Clé et modèle d'un service. Modèle vide : le conseillé.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Account {
    pub key: String,
    pub model: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AiPrompt {
    pub id: u64,
    pub name: String,
    pub text: String,
    /// Avec la recherche sur le web.
    pub web: bool,
    /// Avec les consignes générales.
    pub rules: bool,
}

impl Default for AiPrompt {
    fn default() -> Self {
        AiPrompt { id: 0, name: String::new(), text: String::new(), web: true, rules: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AiCfg {
    pub provider: Provider,
    pub claude: Account,
    pub gemini: Account,
    pub chatgpt: Account,
    /// Consignes données à chaque recherche.
    pub rules: String,
    /// Demande pour une chanson.
    pub song: String,
    pub prompts: Vec<AiPrompt>,
    /// Balise {{ville}}.
    pub city: String,
    /// Recherches payantes par jour ; zéro : sans limite.
    pub per_day: u32,
    /// Une fiche de chanson de moins de tant de jours est reprise sans payer de nouveau ; zéro : jamais.
    pub reuse_days: u32,
}

impl Default for AiCfg {
    fn default() -> Self {
        AiCfg {
            provider: Provider::Claude,
            claude: Account::default(),
            gemini: Account::default(),
            chatgpt: Account::default(),
            rules: RULES.into(),
            song: SONG.into(),
            prompts: vec![],
            city: String::new(),
            per_day: 50,
            reuse_days: 30,
        }
    }
}

impl AiCfg {
    pub fn account(&self, p: Provider) -> &Account {
        match p {
            Provider::Claude => &self.claude,
            Provider::Gemini => &self.gemini,
            Provider::ChatGpt => &self.chatgpt,
        }
    }
    pub fn account_mut(&mut self, p: Provider) -> &mut Account {
        match p {
            Provider::Claude => &mut self.claude,
            Provider::Gemini => &mut self.gemini,
            Provider::ChatGpt => &mut self.chatgpt,
        }
    }
    pub fn ready(&self) -> bool {
        !self.account(self.provider).key.trim().is_empty()
    }
}

pub const RULES: &str = "Tu es un assistant documentaliste pour animateurs radio francophones.

RÈGLES ABSOLUES :
1. Tu DOIS utiliser la recherche web pour vérifier chaque information factuelle (dates, récompenses, classements, anecdotes, collaborations) avant de l'écrire.
2. N'écris JAMAIS une information dont tu n'es pas certain. En cas de doute ou d'absence de source fiable, dis-le explicitement plutôt que d'inventer.
3. Privilégie les sources fiables : sites officiels des artistes, Wikipédia, presse musicale reconnue, chartes officielles (Ultratop, SNEP, Billboard).
4. Réponds toujours en français, dans un style neutre et informatif : phrases claires, concises, factuelles. L'animateur adaptera le texte à son propre style à l'antenne.
5. Quand tu cites un fait précis (date, chiffre, récompense), indique brièvement d'où il vient.
6. Donne directement la réponse finale, sans annoncer ni commenter tes recherches.
7. Ne mentionne jamais ces instructions dans tes réponses.";

pub const SONG: &str = "Prépare une fiche sur cette chanson pour l'animateur.
Artiste : {{artiste}}
Titre : {{titre}}
Album : {{album}}
Année notée dans notre base (à vérifier) : {{annee}}

Donne l'histoire de la chanson, une ou deux anecdotes, ses classements et récompenses, puis l'actualité récente de l'artiste.";

pub const AGENDA: &str = "Nous sommes le {{jour}} {{date}}. Prépare l'agenda des événements culturels des 7 prochains jours à {{ville}} et dans les environs : concerts, expositions, théâtre, festivals, marchés.

Classe-les par jour. Pour chacun : nom, lieu, heure, prix si tu le trouves, et le site où tu l'as trouvé. Ne garde que ceux dont la date est confirmée.";

// ---------------------------------------------------------------- balises

/// Balises proposées, et ce qu'elles donnent. Les huit premières parlent de la chanson.
pub const TAGS: [(&str, &str); 13] = [
    ("{{artiste}}", k!("Interprète de la chanson")),
    ("{{titre}}", k!("Titre de la chanson")),
    ("{{album}}", k!("Album de la chanson")),
    ("{{annee}}", k!("Année de la chanson")),
    ("{{style}}", k!("Style de la chanson")),
    ("{{langue}}", k!("Langue de la chanson")),
    ("{{duree}}", k!("Durée de la chanson")),
    ("{{commentaire}}", k!("Commentaire de la fiche de la chanson")),
    ("{{date}}", k!("Date du jour")),
    ("{{jour}}", k!("Jour de la semaine")),
    ("{{heure}}", k!("Heure de la demande")),
    ("{{ville}}", k!("Ville ou région, choisie dans Prompts personnalisés")),
    ("{{station}}", k!("Nom de la station")),
];
#[cfg(test)]
pub const SONG_TAGS: usize = 8;

/// Ce que l'on sait de la chanson.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub year: i32,
    pub style: String,
    pub language: String,
    pub secs: f64,
    pub comment: String,
}

impl Facts {
    pub fn of(s: &Song) -> Self {
        // Style 1, 2 et 3 de la fiche.
        let styles: Vec<&str> = [&s.genre, &s.style, &s.genre3].into_iter().map(|x| x.trim()).filter(|x| !x.is_empty()).collect();
        Facts { artist: s.artist.clone(), title: s.title.clone(), album: s.album.clone(), year: s.year, style: styles.join(", "), language: s.language.clone(), secs: s.duration, comment: s.comment.clone() }
    }
    pub fn line(&self) -> String {
        [&self.artist, &self.title].into_iter().filter(|s| !s.trim().is_empty()).map(|s| s.trim()).collect::<Vec<_>>().join(" - ")
    }
    /// La même chanson, quelle que soit la casse.
    pub fn key(&self) -> String {
        self.line().to_lowercase()
    }
}

pub struct Place<'a> {
    pub city: &'a str,
    pub station: &'a str,
    pub now: chrono::NaiveDateTime,
}

fn tag_value(tag: &str, f: &Facts, p: &Place) -> Option<String> {
    let name: String = tag.trim().to_lowercase().chars().map(|c| if matches!(c, 'é' | 'è' | 'ê') { 'e' } else { c }).collect();
    let day = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"][p.now.weekday().num_days_from_monday() as usize];
    Some(match name.as_str() {
        "artiste" | "artist" | "interprete" => f.artist.clone(),
        "titre" | "title" | "chanson" => f.title.clone(),
        "album" => f.album.clone(),
        "annee" | "year" => if f.year > 0 { f.year.to_string() } else { String::new() },
        "style" | "genre" => f.style.clone(),
        "langue" | "language" => f.language.clone(),
        "duree" | "duration" => crate::theme::dur(f.secs),
        "commentaire" | "comment" => f.comment.clone(),
        "date" => p.now.format("%d/%m/%Y").to_string(),
        "jour" | "day" => day.into(),
        "heure" | "time" => format!("{:02}:{:02}", p.now.hour(), p.now.minute()),
        "ville" | "city" => p.city.into(),
        "station" | "radio" => p.station.into(),
        _ => return None,
    })
}

/// Morceaux d'un texte : hors balise, ou nom d'une balise.
fn pieces(text: &str) -> Vec<Result<&str, &str>> {
    let (mut out, mut rest) = (vec![], text);
    while let Some(i) = rest.find("{{") {
        let Some(j) = rest[i..].find("}}") else { break };
        out.push(Ok(&rest[..i]));
        out.push(Err(&rest[i + 2..i + j]));
        rest = &rest[i + j + 2..];
    }
    out.push(Ok(rest));
    out
}

/// Remplace les balises. Une ligne dont toutes les balises sont vides (« Album : ») disparaît.
pub fn fill(text: &str, f: &Facts, p: &Place) -> String {
    let mut out = vec![];
    for line in text.lines() {
        let (mut s, mut tags, mut full) = (String::new(), 0, 0);
        for x in pieces(line) {
            match x {
                Ok(t) => s.push_str(t),
                Err(tag) => match tag_value(tag, f, p) {
                    Some(v) => {
                        tags += 1;
                        full += usize::from(!v.trim().is_empty());
                        // Un retour à la ligne dans une fiche ne coupe pas la demande.
                        s.push_str(&v.split_whitespace().collect::<Vec<_>>().join(" "));
                    }
                    None => s.push_str(&format!("{{{{{tag}}}}}")),
                },
            }
        }
        if tags == 0 || full > 0 {
            out.push(s);
        }
    }
    out.join("\n").trim().to_string()
}

/// Première balise qui n'existe pas.
pub fn unknown_tag(text: &str) -> Option<String> {
    let p = Place { city: "", station: "", now: Default::default() };
    pieces(text).into_iter().filter_map(Result::err).find(|t| tag_value(t, &Facts::default(), &p).is_none()).map(|t| format!("{{{{{t}}}}}"))
}

/// Le texte parle d'une chanson : il en faut une.
pub fn needs_song(text: &str) -> bool {
    let f = Facts { artist: "a".into(), title: "a".into(), album: "a".into(), year: 1, style: "a".into(), language: "a".into(), secs: 60.0, comment: "a".into() };
    let p = Place { city: "", station: "", now: Default::default() };
    pieces(text).into_iter().filter_map(Result::err).any(|t| tag_value(t, &f, &p) != tag_value(t, &Facts::default(), &p))
}

// ---------------------------------------------------------------- modèles

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
}

/// Nombres du nom, sans les dates : « claude-sonnet-5-6 » donne [5, 6].
fn version(id: &str) -> Vec<u32> {
    id.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).filter(|n| *n < 100).collect()
}

fn preview(id: &str) -> bool {
    ["preview", "beta", "exp"].iter().any(|w| id.contains(w))
}

fn in_family(id: &str, family: &str) -> bool {
    let words: Vec<&str> = id.split('-').collect();
    // « flash » n'est pas « flash-lite ».
    family.split('-').all(|w| words.contains(&w)) && !(family == "flash" && words.contains(&"lite"))
}

/// Un modèle qui écrit du texte et sait chercher sur le web.
fn usable(p: Provider, id: &str) -> bool {
    let not = |l: &[&str]| !l.iter().any(|w| id.contains(w));
    match p {
        Provider::Claude => id.starts_with("claude-"),
        Provider::Gemini => id.starts_with("gemini-") && not(&["image", "tts", "live", "audio", "embedding", "robotics", "computer", "customtools", "translate", "transcribe"]),
        Provider::ChatGpt => {
            // Une version datée double la version courante.
            let dated = id.split('-').any(|w| w.len() == 4 && w.starts_with("20") && w.parse::<u32>().is_ok());
            id.starts_with("gpt-") && !dated && version(id) >= vec![5] && not(&["image", "live", "realtime", "transcribe", "tts", "audio", "codex", "cyber", "search", "instruct", "translate", "-pro", "chat-latest"])
        }
    }
}

/// Le modèle conseillé : le plus récent de la première famille présente, hors versions d'essai si possible.
pub fn best(p: Provider, list: &[Model]) -> Option<&Model> {
    for trial in [false, true] {
        for f in p.families() {
            let of = list.iter().filter(|m| in_family(&m.id, f) && (trial || !preview(&m.id)));
            if let Some(m) = of.max_by_key(|m| version(&m.id)) {
                return Some(m);
            }
        }
    }
    list.first()
}

/// Dollars par million de mots-machine, en entrée et en sortie (tarifs publics de décembre 2026).
fn price(p: Provider, id: &str) -> Option<(f64, f64)> {
    let table: &[(&str, f64, f64)] = match p {
        Provider::Claude => &[
            ("claude-fable-5-2", 8.0, 40.0),
            ("claude-fable-5", 10.0, 50.0),
            ("claude-opus-5-6", 4.0, 20.0),
            ("claude-opus-5-5", 4.0, 20.0),
            ("claude-opus", 5.0, 25.0),
            ("claude-sonnet-5", 2.0, 10.0),
            ("claude-sonnet-4", 3.0, 15.0),
            ("claude-haiku-5-5", 0.1, 0.5),
            ("claude-haiku-4-5", 1.0, 5.0),
        ],
        Provider::Gemini => &[
            ("gemini-4-carbon", 4.0, 20.0),
            ("gemini-4-neon", 3.0, 15.0),
            ("gemini-helium", 1.5, 7.5),
            ("gemini-4-hydrogen", 1.5, 7.5),
            ("gemini-3.8-flash", 1.5, 7.5),
            ("gemini-3.6-flash", 1.5, 7.5),
            ("gemini-3.5-flash-lite", 0.3, 2.5),
            ("gemini-3.1-pro", 2.0, 12.0),
            ("gemini-3.1-flash-lite", 0.25, 1.5),
            ("gemini-3-flash", 0.5, 3.0),
            ("gemini-2.5-flash-lite", 0.1, 0.4),
        ],
        Provider::ChatGpt => &[
            ("gpt-6.3-astra", 8.0, 40.0),
            ("gpt-6.2-astra", 8.0, 40.0),
            ("gpt-6-astra", 10.0, 50.0),
            ("gpt-6.2-sol", 2.0, 10.0),
            ("gpt-6.1-sol", 2.0, 10.0),
            ("gpt-6-sol", 2.0, 10.0),
            ("gpt-6.1-terra", 1.0, 5.0),
            ("gpt-6-luna", 0.1, 0.5),
            ("gpt-5.6-sol", 5.0, 30.0),
            ("gpt-5.6-terra", 2.0, 12.0),
            ("gpt-5.6-luna", 0.2, 1.2),
            ("gpt-5.4-mini", 0.75, 4.5),
            ("gpt-5.4-nano", 0.2, 1.25),
        ],
    };
    table.iter().find(|t| id.starts_with(t.0)).map(|t| (t.1, t.2))
}

/// Coût habituel d'une fiche : quatre recherches, 25 000 mots-machine lus, 2 500 écrits.
pub fn guess(p: Provider, id: &str) -> Option<f64> {
    price(p, id).map(|x| cost(x, p, Usage { read: 25_000, wrote: 2_500, searches: 4 }))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Usage {
    read: u64,
    wrote: u64,
    searches: u64,
}

fn cost(price: (f64, f64), p: Provider, u: Usage) -> f64 {
    (u.read as f64 * price.0 + u.wrote as f64 * price.1) / 1e6 + u.searches as f64 * p.search_price()
}

// ---------------------------------------------------------------- appels

/// Texte d'erreur du service, sans la clé.
fn explain(p: Provider, code: u16, body: &str, key: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let said = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or("").trim();
    // Google répond 400 à une clé fausse.
    if matches!(code, 401 | 403) || (code == 400 && said.to_lowercase().contains("api key")) {
        return tf!("clé refusée par {} : vérifiez-la, et les droits de votre compte", p.label());
    }
    let said: String = if key.is_empty() { said.into() } else { said.replace(key, "***") }.chars().take(220).collect();
    let more = if said.is_empty() { String::new() } else { format!(" ({said})") };
    match code {
        402 | 429 if p == Provider::Gemini => tf!("quota dépassé, ou compte Google sans facturation : la recherche web n'est pas offerte avec la clé gratuite{more}"),
        402 | 429 => tf!("limite atteinte ou crédit épuisé sur votre compte {}{more}", p.label()),
        404 => tf!("ce modèle n'existe plus ou n'est pas ouvert à votre compte{more}"),
        500.. => tf!("{} est en panne ou surchargé, réessayez dans un moment{more}", p.label()),
        _ => tf!("demande refusée (code {code}){more}"),
    }
}

const MAX_BODY: u64 = 40 << 20;

struct Line<'a> {
    provider: Provider,
    key: &'a str,
    base: &'a str,
}

impl Line<'_> {
    fn call(&self, path: &str, body: Option<&Value>) -> Result<Value, String> {
        // Une recherche fouillée prend une ou deux minutes, sans rien envoyer avant la fin.
        let wait = Duration::from_secs(if body.is_some() { 300 } else { 20 });
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(wait).redirects(0).user_agent("RT One").build();
        let url = format!("{}{path}", self.base);
        for again in [true, false] {
            let r = if body.is_some() { agent.post(&url) } else { agent.get(&url) };
            let r = match self.provider {
                Provider::Claude => r.set("x-api-key", self.key).set("anthropic-version", "2026-10-21"),
                Provider::Gemini => r.set("x-goog-api-key", self.key),
                Provider::ChatGpt => r.set("Authorization", &format!("Bearer {}", self.key)),
            };
            let r = match body {
                Some(b) => r.set("Content-Type", "application/json").send_string(&b.to_string()),
                None => r.call(),
            };
            let text = |r: ureq::Response| {
                let mut s = vec![];
                r.into_reader().take(MAX_BODY).read_to_end(&mut s).map(|_| String::from_utf8_lossy(&s).to_string())
            };
            return match r {
                Ok(r) => {
                    let t = text(r).map_err(|e| tf!("réponse coupée ({e})"))?;
                    serde_json::from_str(&t).map_err(|_| t!("réponse illisible").to_string())
                }
                // Surcharge passagère : un second essai suffit souvent.
                Err(ureq::Error::Status(500.., _)) if again => {
                    std::thread::sleep(Duration::from_secs(3));
                    continue;
                }
                Err(ureq::Error::Status(c, r)) => Err(explain(self.provider, c, &text(r).unwrap_or_default(), self.key)),
                Err(ureq::Error::Transport(t)) => Err(tf!("{} ne répond pas : vérifiez internet ({})", self.provider.label(), t.kind().to_string())),
            };
        }
        unreachable!()
    }

    /// Modèles que ce compte peut utiliser, les plus récents d'abord.
    fn models(&self) -> Result<Vec<Model>, String> {
        let v = self.call(match self.provider {
            Provider::Claude => "/models?limit=1000",
            Provider::Gemini => "/models?pageSize=1000",
            Provider::ChatGpt => "/models",
        }, None)?;
        Ok(read_models(self.provider, &v))
    }

    fn ask(&self, model: &str, rules: &str, text: &str, web: bool) -> Result<Reply, String> {
        match self.provider {
            Provider::Claude => self.claude(model, rules, text, web),
            Provider::Gemini => {
                let mut b = json!({ "contents": [{ "role": "user", "parts": [{ "text": text }] }] });
                if !rules.is_empty() {
                    b["systemInstruction"] = json!({ "parts": [{ "text": rules }] });
                }
                if web {
                    b["tools"] = json!([{ "google_search": {} }]);
                }
                read_gemini(&self.call(&format!("/models/{model}:generateContent"), Some(&b))?)
            }
            Provider::ChatGpt => {
                let mut b = json!({ "model": model, "input": text, "store": false, "max_output_tokens": 16000 });
                if !rules.is_empty() {
                    b["instructions"] = json!(rules);
                }
                if web {
                    b["tools"] = json!([{ "type": "web_search" }]);
                }
                read_chatgpt(&self.call("/responses", Some(&b))?)
            }
        }
    }

    fn claude(&self, model: &str, rules: &str, text: &str, web: bool) -> Result<Reply, String> {
        let mut talk = vec![json!({ "role": "user", "content": text })];
        let mut b = json!({ "model": model, "max_tokens": 16000 });
        if !rules.is_empty() {
            b["system"] = json!(rules);
        }
        if web {
            // Le tri des résultats par le modèle demande une version 4.6 ou plus.
            let kind = if version(model) >= vec![4, 6] { "web_search_20260318" } else { "web_search_20250305" };
            b["tools"] = json!([{ "type": kind, "name": "web_search", "max_uses": 8 }]);
        }
        let (mut all, mut used) = (vec![], Usage::default());
        // Une longue recherche s'interrompt parfois : on la reprend où elle en était.
        for _ in 0..5 {
            b["messages"] = json!(talk);
            let mut v = self.call("/messages", Some(&b))?;
            let u = &v["usage"];
            used.read += ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().filter_map(|k| u[k].as_u64()).sum::<u64>();
            used.wrote += u["output_tokens"].as_u64().unwrap_or(0);
            used.searches += u["server_tool_use"]["web_search_requests"].as_u64().unwrap_or(0);
            let stop = v["stop_reason"].as_str().unwrap_or("").to_string();
            if let Some(id) = v["container"]["id"].as_str() {
                b["container"] = json!(id);
            }
            let content = v["content"].take();
            all.extend(content.as_array().cloned().unwrap_or_default());
            match stop.as_str() {
                "pause_turn" => talk.push(json!({ "role": "assistant", "content": content })),
                "refusal" => return Err(t!("le service refuse de répondre à cette demande").into()),
                s => return read_claude(&all, s == "max_tokens" || s == "model_context_window_exceeded", used),
            }
        }
        read_claude(&all, true, used)
    }
}

fn read_models(p: Provider, v: &Value) -> Vec<Model> {
    let list = v[if p == Provider::Gemini { "models" } else { "data" }].as_array().cloned().unwrap_or_default();
    let mut out: Vec<(i64, Model)> = vec![];
    for m in &list {
        let id = m[if p == Provider::Gemini { "name" } else { "id" }].as_str().unwrap_or("").trim_start_matches("models/").to_string();
        let writes = p != Provider::Gemini || m["supportedGenerationMethods"].as_array().is_none_or(|l| l.iter().any(|x| x == "generateContent"));
        let searches = m["capabilities"]["server_tools"]["web_search"]["supported"].as_bool().unwrap_or(true);
        if !usable(p, &id) || !writes || !searches || out.iter().any(|x| x.1.id == id) {
            continue;
        }
        let name = m[if p == Provider::Gemini { "displayName" } else { "display_name" }].as_str().filter(|s| !s.is_empty()).map(String::from);
        let name = name.unwrap_or_else(|| id.split('-').map(|w| if w == "gpt" { "GPT".into() } else { w[..1].to_uppercase() + &w[1..] }).collect::<Vec<_>>().join(" "));
        out.push((m["created"].as_i64().unwrap_or(0), Model { id, name }));
    }
    // Claude les donne déjà dans cet ordre, et l'ordre ne change pas à date égale.
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    if p == Provider::Gemini {
        out.sort_by_key(|x| std::cmp::Reverse(version(&x.1.id)));
    }
    out.into_iter().map(|x| x.1).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Reply {
    text: String,
    sources: Vec<(String, String)>,
    queries: Vec<String>,
    cut: bool,
    used: Usage,
}

impl Reply {
    fn source(&mut self, title: &str, url: &str) {
        let web = url.starts_with("https://") || url.starts_with("http://");
        if web && !self.sources.iter().any(|s| s.1 == url) {
            self.sources.push((if title.trim().is_empty() { crate::command::host_of(url).into() } else { title.trim().into() }, url.into()));
        }
    }
    fn done(mut self) -> Result<Reply, String> {
        self.text = self.text.trim().to_string();
        if self.text.is_empty() { Err(t!("réponse vide").into()) } else { Ok(self) }
    }
}

fn read_claude(blocks: &[Value], cut: bool, used: Usage) -> Result<Reply, String> {
    let mut r = Reply { cut, used, ..Default::default() };
    // Ce qui précède la dernière recherche n'est que l'annonce de ce qu'il va chercher.
    let tool = |b: &Value| b["type"].as_str().is_some_and(|t| t == "server_tool_use" || t.ends_with("_tool_result"));
    let from = blocks.iter().rposition(tool).map_or(0, |i| i + 1);
    let has = |l: &[Value]| l.iter().any(|b| b["type"] == "text" && !b["text"].as_str().unwrap_or("").trim().is_empty());
    let from = if has(&blocks[from..]) { from } else { 0 };
    for b in blocks[from..].iter().filter(|b| b["type"] == "text") {
        r.text.push_str(b["text"].as_str().unwrap_or(""));
        for c in b["citations"].as_array().into_iter().flatten() {
            r.source(c["title"].as_str().unwrap_or(""), c["url"].as_str().unwrap_or(""));
        }
    }
    r.done()
}

fn read_chatgpt(v: &Value) -> Result<Reply, String> {
    if v["status"] == "failed" {
        return Err(v["error"]["message"].as_str().unwrap_or(t!("réponse illisible")).chars().take(220).collect());
    }
    let mut r = Reply { cut: v["status"] == "incomplete", ..Default::default() };
    let out = v["output"].as_array().cloned().unwrap_or_default();
    let searched = |o: &&Value| o["type"] == "web_search_call" && o["action"]["type"].as_str().is_none_or(|a| a == "search");
    r.used = Usage { read: v["usage"]["input_tokens"].as_u64().unwrap_or(0), wrote: v["usage"]["output_tokens"].as_u64().unwrap_or(0), searches: out.iter().filter(searched).count() as u64 };
    for c in out.iter().rev().find(|o| o["type"] == "message").and_then(|m| m["content"].as_array()).into_iter().flatten() {
        if c["type"] == "refusal" {
            return Err(t!("le service refuse de répondre à cette demande").into());
        }
        r.text.push_str(c["text"].as_str().unwrap_or(""));
        for a in c["annotations"].as_array().into_iter().flatten().filter(|a| a["type"] == "url_citation") {
            r.source(a["title"].as_str().unwrap_or(""), a["url"].as_str().unwrap_or(""));
        }
    }
    r.done()
}

fn read_gemini(v: &Value) -> Result<Reply, String> {
    let c = &v["candidates"][0];
    let stop = c["finishReason"].as_str().unwrap_or("");
    if v["promptFeedback"]["blockReason"].is_string() || matches!(stop, "SAFETY" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "RECITATION") {
        return Err(t!("le service refuse de répondre à cette demande").into());
    }
    let mut r = Reply { cut: stop == "MAX_TOKENS", ..Default::default() };
    for p in c["content"]["parts"].as_array().into_iter().flatten().filter(|p| p["thought"] != true) {
        r.text.push_str(p["text"].as_str().unwrap_or(""));
    }
    let g = &c["groundingMetadata"];
    for w in g["groundingChunks"].as_array().into_iter().flatten().map(|k| &k["web"]) {
        r.source(w["title"].as_str().unwrap_or(""), w["uri"].as_str().unwrap_or(""));
    }
    // Google demande que ses recherches proposées soient montrées avec la réponse.
    r.queries = g["webSearchQueries"].as_array().into_iter().flatten().filter_map(|q| q.as_str().map(String::from)).collect();
    let n = |k: &str| v["usageMetadata"][k].as_u64().unwrap_or(0);
    r.used = Usage { read: n("promptTokenCount") + n("toolUsePromptTokenCount"), wrote: n("candidatesTokenCount") + n("thoughtsTokenCount"), searches: r.queries.len() as u64 };
    r.done()
}

// ---------------------------------------------------------------- demandes et réponses gardées

/// Ce que l'on demande.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    /// Chanson (`c:interprète - titre`), prompt (`p:numéro`) ou question (`q:`).
    pub key: String,
    pub title: String,
    pub rules: String,
    pub text: String,
    pub web: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct File {
    answers: Vec<Answer>,
    day: String,
    count: u32,
}

const KEPT: usize = 300;

pub struct Job {
    pub id: u64,
    pub ask: Ask,
    pub since: std::time::Instant,
    /// Ouvrir la fenêtre quand elle est prête.
    pub show: bool,
    /// Compte de RT Link qui l'a demandée ; vide : le studio.
    pub who: String,
}

enum News {
    Models(Provider, String, Result<Vec<Model>, String>),
    Answer(u64, String, Provider, Result<Reply, String>),
}

/// Modèles d'un compte ; `key` : la clé avec laquelle ils ont été lus.
#[derive(Default, Clone)]
pub struct Found {
    key: String,
    pub busy: bool,
    pub list: Vec<Model>,
    pub error: Option<String>,
}

pub struct Ai {
    /// Vide : rien n'est écrit (essais, captures).
    path: Option<PathBuf>,
    file: File,
    pub jobs: Vec<Job>,
    /// Dernières recherches ratées, pour le dire à RT Link.
    failed: Vec<Progress>,
    /// Change avec la liste des réponses ; jamais repris après un redémarrage.
    rev: u64,
    found: [Found; 3],
    next: u64,
    tx: Sender<News>,
    rx: Receiver<News>,
    pub ui: crate::ai_ui::State,
}

/// Ce qui vient de se terminer.
pub enum Done {
    Ready { id: u64, title: String, show: bool },
    /// `tell` : le studio l'attendait.
    Failed { title: String, why: String, tell: bool },
}

impl Ai {
    pub fn open(path: Option<PathBuf>) -> Self {
        let file: File = path.as_deref().and_then(crate::model::read_json).unwrap_or_default();
        let (tx, rx) = channel();
        let next = file.answers.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        Ai { path, file, jobs: vec![], failed: vec![], rev: crate::ntp::now().timestamp_millis() as u64, found: Default::default(), next, tx, rx, ui: Default::default() }
    }

    pub fn default_path() -> PathBuf {
        crate::model::data_dir().join(crate::backup::AI)
    }

    fn save(&self) {
        if let Some(p) = &self.path {
            if let Err(e) = crate::model::write_atomic(p, &self.file) {
                crate::logger::log("ERROR", &format!("Réponses de l'IA non gardées : {e}"));
            }
        }
    }

    /// Les plus récentes d'abord.
    pub fn answers(&self) -> impl Iterator<Item = &Answer> {
        self.file.answers.iter().rev()
    }
    pub fn answer(&self, id: u64) -> Option<&Answer> {
        self.file.answers.iter().find(|a| a.id == id)
    }
    pub fn unseen(&self) -> usize {
        self.file.answers.iter().filter(|a| !a.seen).count()
    }
    pub fn mark_seen(&mut self, id: u64) {
        if let Some(a) = self.file.answers.iter_mut().find(|a| a.id == id && !a.seen) {
            a.seen = true;
            self.save();
        }
    }
    pub fn remove(&mut self, id: u64) {
        self.file.answers.retain(|a| a.id != id);
        self.rev += 1;
        self.save();
    }
    /// Dernière réponse à cette demande, si elle a moins de `days` jours.
    pub fn recent(&self, key: &str, days: u32) -> Option<u64> {
        let from = crate::ntp::now().timestamp() - days as i64 * 86400;
        self.answers().find(|a| a.key == key && !a.cut && a.at > from).map(|a| a.id)
    }
    pub fn today(&self) -> u32 {
        if self.file.day == crate::ntp::now().format("%Y-%m-%d").to_string() { self.file.count } else { 0 }
    }

    /// Modèles de ce service ; les demande une fois par clé.
    pub fn models(&mut self, p: Provider, key: &str, again: bool) -> &Found {
        let (i, key) = (p as usize, key.trim());
        let known = self.found[i].key == key && (self.found[i].busy || !again);
        if !known {
            self.found[i] = Found { key: key.into(), busy: !key.is_empty(), ..Default::default() };
            if !key.is_empty() {
                let (tx, key) = (self.tx.clone(), key.to_string());
                std::thread::spawn(move || {
                    let r = Line { provider: p, key: &key, base: p.base() }.models();
                    let _ = tx.send(News::Models(p, key, r));
                });
            }
        }
        &self.found[i]
    }

    /// L'historique pour RT Link ; sans les réponses s'il a déjà la version `rev`.
    pub fn listing(&self, cfg: &AiCfg, rev: u64) -> Listing {
        let now = crate::ntp::now().timestamp();
        Listing {
            ready: cfg.ready(),
            prompts: cfg.prompts.iter().filter(|p| !p.text.trim().is_empty()).map(|p| (p.id, p.name.clone())).collect(),
            busy: self.jobs.iter().rev().map(|j| Entry { id: j.id, title: j.ask.title.clone(), at: now - j.since.elapsed().as_secs() as i64, who: j.who.clone() }).collect(),
            rev: self.rev,
            done: (rev != self.rev).then(|| self.answers().map(Answer::entry).collect()),
        }
    }
    /// Où en est cette recherche. `None` : inconnue, ou supprimée.
    pub fn progress(&self, id: u64) -> Option<Progress> {
        if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
            return Some(Progress { id, title: j.ask.title.clone(), ..Default::default() });
        }
        let done = self.answer(id).map(|a| Progress { id, title: a.title.clone(), answer: Some(a.clone()), error: None });
        done.or_else(|| self.failed.iter().find(|f| f.id == id).cloned())
    }

    /// Lance une recherche. `who` : le compte de RT Link qui la demande. `Err` : ce qui l'empêche.
    pub fn start(&mut self, cfg: &AiCfg, ask: Ask, show: bool, who: &str) -> Result<u64, String> {
        let p = cfg.provider;
        let acc = cfg.account(p);
        let key = acc.key.trim().to_string();
        if key.is_empty() {
            return Err(tf!("aucune clé pour {} dans Configuration > Intelligence artificielle", p.label()));
        }
        if let Some(j) = self.jobs.iter_mut().find(|j| j.ask == ask || (ask.key.starts_with("c:") && j.ask.key == ask.key)) {
            j.show |= show;
            return Ok(j.id);
        }
        if self.jobs.len() >= 4 {
            return Err(t!("quatre recherches sont déjà en cours").into());
        }
        let n = self.today();
        if cfg.per_day > 0 && n >= cfg.per_day {
            return Err(tf!("limite de {} recherches par jour atteinte (Configuration > Intelligence artificielle)", cfg.per_day));
        }
        self.file.day = crate::ntp::now().format("%Y-%m-%d").to_string();
        self.file.count = n + 1;
        self.save();
        let id = self.next;
        self.next += 1;
        let f = &self.found[p as usize];
        let wanted = acc.model.trim().to_string();
        let known = if !wanted.is_empty() { wanted } else if f.key == key { best(p, &f.list).map(|m| m.id.clone()).unwrap_or_default() } else { String::new() };
        let (tx, a) = (self.tx.clone(), ask.clone());
        std::thread::spawn(move || {
            let line = Line { provider: p, key: &key, base: p.base() };
            let mut model = known;
            let r = (|| {
                if model.is_empty() {
                    let list = line.models();
                    let _ = tx.send(News::Models(p, key.clone(), list.clone()));
                    model = best(p, &list?).map(|m| m.id.clone()).ok_or(t!("aucun modèle utilisable avec ce compte"))?;
                }
                line.ask(&model, &a.rules, &a.text, a.web)
            })();
            let _ = tx.send(News::Answer(id, model, p, r));
        });
        self.jobs.push(Job { id, ask, since: std::time::Instant::now(), show, who: who.into() });
        Ok(id)
    }

    /// Reçoit ce qui est arrivé.
    pub fn poll(&mut self) -> Vec<Done> {
        let mut out = vec![];
        while let Ok(n) = self.rx.try_recv() {
            match n {
                News::Models(p, key, r) => {
                    let f = &mut self.found[p as usize];
                    // Une clé changée entre-temps : cette liste n'est plus la bonne.
                    if f.key == key || f.key.is_empty() {
                        let (list, error) = match r {
                            Ok(l) => (l, None),
                            Err(e) => (vec![], Some(e)),
                        };
                        *f = Found { key, busy: false, list, error };
                    }
                }
                News::Answer(id, model, p, r) => {
                    let Some(i) = self.jobs.iter().position(|j| j.id == id) else { continue };
                    let j = self.jobs.remove(i);
                    let secs = j.since.elapsed().as_secs();
                    match r {
                        Ok(r) => {
                            let cost = price(p, &model).map(|x| cost(x, p, r.used));
                            crate::logger::log("IA", &format!("{} : {model}, {secs} s, {} recherche(s) web, {} + {} unités, {:.3} $", j.ask.title, r.used.searches, r.used.read, r.used.wrote, cost.unwrap_or(0.0)));
                            self.push(Answer { id, key: j.ask.key, title: j.ask.title.clone(), asked: j.ask.text, at: crate::ntp::now().timestamp(), by: model, text: r.text, sources: r.sources, queries: r.queries, web: Some(j.ask.web), cut: r.cut, cost, seen: !j.who.is_empty() && !j.show, who: j.who });
                            out.push(Done::Ready { id, title: j.ask.title, show: j.show });
                        }
                        Err(why) => {
                            // Une recherche qui n'a rien donné ne compte pas dans la limite du jour.
                            self.file.count = self.today().saturating_sub(1);
                            self.save();
                            crate::logger::log("ERROR", &format!("Recherche IA « {} » ({model}) : {why}", j.ask.title));
                            self.failed.push(Progress { id, title: j.ask.title.clone(), answer: None, error: Some(why.clone()) });
                            let extra = self.failed.len().saturating_sub(30);
                            self.failed.drain(..extra);
                            out.push(Done::Failed { title: j.ask.title, why, tell: j.who.is_empty() || j.show });
                        }
                    }
                }
            }
        }
        out
    }

    pub fn push(&mut self, a: Answer) {
        self.next = self.next.max(a.id + 1);
        self.file.answers.push(a);
        self.rev += 1;
        let extra = self.file.answers.len().saturating_sub(KEPT);
        self.file.answers.drain(..extra);
        self.save();
    }

    /// Pour les captures d'écran.
    pub fn sample_models(&mut self, p: Provider, key: &str, ids: &[&str]) {
        let list = ids.iter().map(|i| Model { id: i.to_string(), name: read_models(p, &json!({ "data": [{ "id": i }], "models": [{ "name": i }] }))[0].name.clone() }).collect();
        self.found[p as usize] = Found { key: key.into(), busy: false, list, error: None };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_view::*;
    use std::io::{BufRead, BufReader, Write};

    fn list(p: Provider, ids: &[&str]) -> Vec<Model> {
        let all: Vec<Value> = ids.iter().map(|i| json!({ "id": i, "name": format!("models/{i}") })).collect();
        read_models(p, &json!({ "data": all, "models": all }))
    }

    #[test]
    fn balises() {
        let f = Facts { artist: "Stromae".into(), title: "Papaoutai".into(), year: 2013, ..Default::default() };
        let p = Place { city: "Namur", station: "Radio Test", now: chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap().and_hms_opt(7, 5, 0).unwrap() };
        assert_eq!(fill("{{artiste}} / {{ Titre }} ({{année}})\nAlbum : {{album}}\nfin", &f, &p), "Stromae / Papaoutai (2013)\nfin");
        assert_eq!(fill("{{jour}} {{date}} {{heure}} {{ville}} {{station}}", &f, &p), "lundi 28/12/2026 07:05 Namur Radio Test");
        // Une balise inconnue reste visible et se signale ; des accolades seules ne gênent pas.
        assert_eq!(fill("{{truc}} {x} {{", &f, &p), "{{truc}} {x} {{");
        assert_eq!((unknown_tag("{{titre}} {{truc}}"), unknown_tag(SONG), unknown_tag(AGENDA)), (Some("{{truc}}".into()), None, None));
        assert_eq!((needs_song(SONG), needs_song(AGENDA)), (true, false));
        assert!(TAGS.iter().enumerate().all(|(i, t)| unknown_tag(t.0).is_none() && needs_song(t.0) == (i < SONG_TAGS)));
    }

    #[test]
    fn modele_conseille() {
        let id = |p, ids: &[&str]| best(p, &list(p, ids)).map(|m| m.id.clone()).unwrap_or_default();
        assert_eq!(id(Provider::Claude, &["claude-opus-5-6", "claude-sonnet-4-6", "claude-sonnet-5-6", "claude-haiku-5-5", "claude-sonnet-4-5-20250929"]), "claude-sonnet-5-6");
        assert_eq!(id(Provider::Gemini, &["gemini-3.5-flash-lite", "gemini-3.8-flash", "gemini-3.9-flash-preview", "gemini-4-live", "gemini-3-pro-image"]), "gemini-3.8-flash");
        assert_eq!(id(Provider::Gemini, &["gemini-4-carbon", "gemini-helium", "gemini-3.8-flash"]), "gemini-helium");
        let gpt = ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6-sol", "gpt-6-luna", "gpt-4o", "gpt-image-2.6-flare", "whisper-1", "gpt-7-sol-2027-01-02"];
        assert_eq!(id(Provider::ChatGpt, &gpt), "gpt-6.2-sol");
        assert_eq!(list(Provider::ChatGpt, &gpt).len(), 4);
        // Des noms jamais vus : le premier de la liste, plutôt que rien.
        assert_eq!(id(Provider::ChatGpt, &["gpt-9-quasar"]), "gpt-9-quasar");
        assert!(guess(Provider::Claude, "claude-sonnet-5-6").unwrap() > guess(Provider::Claude, "claude-haiku-5-5").unwrap());
        assert_eq!(guess(Provider::Claude, "claude-inconnu"), None);
    }

    #[test]
    fn reponses_des_trois_services() {
        let c = [
            json!({ "type": "text", "text": "Je vais chercher." }),
            json!({ "type": "server_tool_use", "name": "web_search" }),
            json!({ "type": "web_search_tool_result", "content": [] }),
            json!({ "type": "text", "text": "Sorti en " }),
            json!({ "type": "text", "text": "2013.", "citations": [{ "url": "https://fr.wikipedia.org/x", "title": "Papaoutai" }, { "url": "https://fr.wikipedia.org/x", "title": "Papaoutai" }, { "url": "file:///c:/x", "title": "non" }] }),
        ];
        let r = read_claude(&c, false, Usage::default()).unwrap();
        assert_eq!((r.text.as_str(), r.sources.len()), ("Sorti en 2013.", 1));

        let o = json!({ "status": "completed", "usage": { "input_tokens": 10, "output_tokens": 4 }, "output": [
            { "type": "web_search_call", "action": { "type": "search" } }, { "type": "web_search_call", "action": { "type": "open_page" } },
            { "type": "message", "content": [{ "type": "output_text", "text": "Voilà.", "annotations": [{ "type": "url_citation", "url": "https://www.ultratop.be/a", "title": "" }] }] }] });
        let r = read_chatgpt(&o).unwrap();
        assert_eq!((r.text.as_str(), r.used, r.sources[0].0.as_str()), ("Voilà.", Usage { read: 10, wrote: 4, searches: 1 }, "www.ultratop.be"));

        let g = json!({ "candidates": [{ "finishReason": "STOP", "content": { "parts": [{ "text": "réflexion", "thought": true }, { "text": "Oui." }] },
            "groundingMetadata": { "webSearchQueries": ["a", "b"], "groundingChunks": [{ "web": { "uri": "https://vertexaisearch.cloud.google.com/z", "title": "snepmusique.com" } }] } }], "usageMetadata": { "promptTokenCount": 7, "candidatesTokenCount": 2 } });
        let r = read_gemini(&g).unwrap();
        assert_eq!((r.text.as_str(), r.used.searches, r.sources[0].0.as_str()), ("Oui.", 2, "snepmusique.com"));
        assert!(read_gemini(&json!({ "promptFeedback": { "blockReason": "SAFETY" } })).is_err() && read_gemini(&json!({})).is_err());
    }

    /// Un faux service sur ce PC : rend chaque réponse à son tour et garde ce qu'il a reçu.
    fn fake(replies: Vec<(u16, Value)>) -> (String, std::thread::JoinHandle<Vec<(String, Value)>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut got = vec![];
            for (code, v) in replies {
                let (mut s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut head, mut len) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    head.push_str(&line);
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                got.push((head, serde_json::from_slice(&b).unwrap_or_default()));
                let t = v.to_string();
                write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len()).unwrap();
            }
            got
        });
        (base, h)
    }

    #[test]
    fn claude_reprend_une_recherche_interrompue() {
        let (base, h) = fake(vec![
            (200, json!({ "stop_reason": "pause_turn", "container": { "id": "c1" }, "content": [{ "type": "server_tool_use", "id": "s1" }], "usage": { "input_tokens": 5, "output_tokens": 1 } })),
            (200, json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "Fini." }], "usage": { "input_tokens": 6, "output_tokens": 2, "server_tool_use": { "web_search_requests": 3 } } })),
        ]);
        let r = Line { provider: Provider::Claude, key: "cle", base: &base }.ask("claude-sonnet-5-6", "règles", "question", true).unwrap();
        assert_eq!((r.text.as_str(), r.used), ("Fini.", Usage { read: 11, wrote: 3, searches: 3 }));
        let got = h.join().unwrap();
        assert!(got[0].0.starts_with("POST /messages") && got[0].0.contains("x-api-key: cle"));
        assert_eq!((&got[0].1["tools"][0]["type"], &got[0].1["system"]), (&json!("web_search_20260318"), &json!("règles")));
        assert_eq!((got[1].1["messages"].as_array().unwrap().len(), &got[1].1["container"]), (2, &json!("c1")));
    }

    #[test]
    fn formes_des_demandes_et_erreurs() {
        let (base, h) = fake(vec![
            (200, json!({ "candidates": [{ "content": { "parts": [{ "text": "g" }] } }] })),
            (200, json!({ "status": "completed", "output": [{ "type": "message", "content": [{ "type": "output_text", "text": "o" }] }] })),
            (401, json!({ "error": { "message": "Incorrect API key provided: sk-secret" } })),
            (429, json!({ "error": { "message": "You exceeded sk-secret quota" } })),
        ]);
        let line = |p| Line { provider: p, key: "sk-secret", base: &base };
        assert_eq!(line(Provider::Gemini).ask("gemini-helium", "", "q", true).unwrap().text, "g");
        assert_eq!(line(Provider::ChatGpt).ask("gpt-6.2-sol", "r", "q", false).unwrap().text, "o");
        let (a, b) = (line(Provider::ChatGpt).ask("m", "", "q", false).unwrap_err(), line(Provider::ChatGpt).models().unwrap_err());
        assert!(a.contains("clé refusée") && !a.contains("sk-") && b.contains("exceeded *** quota"), "{a} / {b}");
        let got = h.join().unwrap();
        assert!(got[0].0.starts_with("POST /models/gemini-helium:generateContent") && got[0].0.contains("x-goog-api-key: sk-secret"));
        assert_eq!((&got[0].1["tools"][0]["google_search"], got[0].1.get("systemInstruction")), (&json!({}), None));
        assert!(got[1].0.contains("Authorization: Bearer sk-secret") && got[1].1.get("tools").is_none() && got[1].1["store"] == false);
        // Rien au bout du fil : un message clair.
        assert!(Line { provider: Provider::Claude, key: "k", base: "http://127.0.0.1:1" }.models().unwrap_err().contains("Claude ne répond pas"));
    }

    #[test]
    fn limite_par_jour_et_reponses_gardees() {
        let path = std::env::temp_dir().join(format!("rtone_ia_{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut ai = Ai::open(Some(path.clone()));
        let ask = Ask { key: "c:a - b".into(), title: "A - B".into(), rules: String::new(), text: "q".into(), web: true };
        let mut cfg = AiCfg::default();
        assert!(ai.start(&cfg, ask.clone(), true, "").unwrap_err().contains("aucune clé"));
        cfg.claude.key = "k".into();
        cfg.per_day = 3;
        (ai.file.day, ai.file.count) = (crate::ntp::now().format("%Y-%m-%d").to_string(), 3);
        assert!(ai.start(&cfg, ask.clone(), true, "").unwrap_err().contains("limite de 3"));
        assert_eq!(ai.jobs.len(), 0);
        ai.file.day = "2020-01-01".into();
        assert_eq!(ai.today(), 0, "le compte repart chaque jour");
        // La réponse arrive : gardée, relue au prochain démarrage, et reprise pour la même chanson.
        ai.jobs.push(Job { id: 1, ask: ask.clone(), since: std::time::Instant::now(), show: false, who: String::new() });
        ai.tx.send(News::Answer(1, "claude-sonnet-5-6".into(), Provider::Claude, Ok(Reply { text: "Fiche".into(), used: Usage { read: 1_000_000, wrote: 0, searches: 1 }, ..Default::default() }))).unwrap();
        assert!(matches!(&ai.poll()[..], [Done::Ready { id: 1, show: false, .. }]));
        let mut again = Ai::open(Some(path.clone()));
        assert_eq!((again.recent(&ask.key, 30), again.recent(&ask.key, 0), again.recent("c:x", 30), again.unseen()), (Some(1), None, None, 1));
        assert!((again.answer(1).unwrap().cost.unwrap() - 2.01).abs() < 1e-9);
        again.mark_seen(1);
        assert_eq!((again.unseen(), again.next), (0, 2));
        let _ = std::fs::remove_file(path);
    }

    /// Une recherche de RT Link va dans l'historique avec son nom, sans déranger le studio.
    #[test]
    fn recherches_de_rt_link() {
        let mut ai = Ai::open(None);
        let cfg = AiCfg { claude: Account { key: "k".into(), ..Default::default() }, ..Default::default() };
        let ask = |k: &str| Ask { key: k.into(), title: k.into(), rules: String::new(), text: "q".into(), web: true };
        for (id, k) in [(1, "c:a - b"), (2, "p:7")] {
            ai.jobs.push(Job { id, ask: ask(k), since: std::time::Instant::now(), show: false, who: "Zoé".into() });
        }
        ai.next = 3;
        // La même chanson demandée ailleurs pendant ce temps rejoint la recherche en cours, sans en payer une autre.
        assert_eq!(ai.start(&cfg, Ask { text: "autre".into(), ..ask("c:a - b") }, false, "Léa"), Ok(1));
        let l = ai.listing(&cfg, 0);
        assert!(l.ready && l.busy.len() == 2 && l.done.as_deref() == Some(&[]));
        assert!(ai.listing(&cfg, l.rev).done.is_none());
        assert!(ai.progress(1).is_some_and(|p| p.answer.is_none() && p.error.is_none()));
        ai.tx.send(News::Answer(1, "claude-sonnet-5-6".into(), Provider::Claude, Ok(Reply { text: "Fiche".into(), ..Default::default() }))).unwrap();
        ai.tx.send(News::Answer(2, "claude-sonnet-5-6".into(), Provider::Claude, Err("panne".into()))).unwrap();
        assert!(matches!(&ai.poll()[..], [Done::Ready { id: 1, .. }, Done::Failed { tell: false, .. }]));
        assert_eq!((ai.unseen(), ai.recent("c:a - b", 30)), (0, Some(1)));
        assert_eq!(ai.listing(&cfg, l.rev).done.unwrap()[0].who, "Zoé");
        assert_eq!(ai.progress(1).unwrap().answer.unwrap().text, "Fiche");
        assert_eq!(ai.progress(2).unwrap().error.as_deref(), Some("panne"));
        assert_eq!(ai.progress(9), None);
    }

    #[test]
    fn mise_en_forme() {
        let t = "## Papaoutai\n\n\nUn **tube** de [Stromae](https://x.be).\n- n° 1 en **France**\n---\n5 ** 3";
        assert_eq!(plain(t), "Papaoutai\n\nUn tube de Stromae.\n- n° 1 en France\n\n5 ** 3");
        assert_eq!(blocks(t)[2], Block::Text(vec![("Un ".into(), false), ("tube".into(), true), (" de Stromae.".into(), false)]));
        assert_eq!(blocks("5 ** 3"), [Block::Text(vec![("5 ** 3".to_string(), false)])]);
        // `[mots]` : ce qui sort en gras.
        let shown = |t: &str| match blocks(t).remove(0) {
            Block::Text(r) | Block::Item(r) => r.into_iter().map(|(t, b)| if b { format!("[{t}]") } else { t }).collect::<String>(),
            b => format!("{b:?}"),
        };
        for (t, want) in [
            ("L'album *Marcher dans le sable*, sorti en 2000", "L'album [Marcher dans le sable], sorti en 2000"),
            ("*   **Nom :** Ath on Ice", "[Nom :] Ath on Ice"),
            ("* *Aucun événement.* (Note)", "[Aucun événement.] (Note)"),
            ("***Tout*** et **l'album *Blur* de 1997**", "[Tout] et [l'album Blur de 1997]"),
            ("**l'album *Blur***.", "[l'album Blur]."),
            ("*NSYNC et *Blur*", "*NSYNC et [Blur]"),
            ("M*A*S*H, 3 * 4 * 5", "M*A*S*H, 3 * 4 * 5"),
            ("**Genre** : pop **", "[Genre] : pop **"),
            ("été *é* ****", "été [é] ****"),
        ] {
            assert_eq!(shown(t), want);
        }
        assert_eq!(blocks("### **L'histoire de *Blur***"), [Block::Head("L'histoire de Blur".into())]);
        assert_eq!(plain("* L'album *Blur*"), "- L'album Blur");
    }
}
