//! Actions qui ne regardent pas la playlist : cartouches, titre web, adresses appelées, messages, repères, MIDI.
//! L'antenne exécute les autres elle-même (voir `Engine::run_actions`).

use crate::guard::Whole;
use crate::app::App;
use crate::command::{Command, Lists, Notice};
use crate::ftp::NowPlaying;
use crate::model::{CartBank, Database, PlaylistItem};
use crate::streaming::format_metadata;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// Un compte à rebours terminé reste affiché ce temps-là.
const AFTER: Duration = Duration::from_secs(5);
/// RT Link ne montre plus un message resté sans réponse au studio.
const REMOTE: Duration = Duration::from_secs(600);

struct Shown {
    id: u64,
    text: String,
    born: Instant,
    until: Option<Instant>,
    /// Pour ce poste seulement, quelques secondes.
    local: bool,
}

pub struct State {
    shown: Vec<Shown>,
    next: u64,
    /// Titre imposé par une action.
    pub web_title: Option<String>,
    /// Dernière chanson à l'antenne.
    pub now: NowPlaying,
    pub titles: crate::icy::Titles,
    /// Résultats de ce qui se fait dans d'autres fils.
    tx: Sender<String>,
    rx: Receiver<String>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { shown: vec![], next: chrono::Utc::now().timestamp_millis().max(1) as u64, web_title: None, now: Default::default(), titles: Default::default(), tx, rx }
    }
}

impl State {
    fn show(&mut self, text: &str, secs: u32) {
        let now = Instant::now();
        self.shown.retain(|s| s.text != text);
        self.shown.push(Shown { id: self.next, text: text.into(), born: now, until: (secs > 0).then(|| now + Duration::from_secs(secs as u64)), local: false });
        self.next += 1;
    }

    /// Refus d'une action, à l'écran un moment.
    pub fn warn(&mut self, text: &str) {
        self.show(text, 0);
        if let Some(s) = self.shown.last_mut() {
            s.local = true;
        }
    }

    /// Pour les captures d'écran.
    pub fn sample(&mut self) {
        self.show("Reprise de l'antenne dans", 90);
        self.show("Le prochain invité est arrivé, il attend dans le couloir du studio", 0);
    }

    pub fn dismiss(&mut self, id: u64) {
        self.shown.retain(|s| s.id != id);
    }

    /// Messages à montrer ; `remote` : ceux qui valent encore pour RT Link.
    pub fn notices(&mut self, remote: bool) -> Vec<Notice> {
        let now = Instant::now();
        self.shown.retain(|s| s.until.is_none_or(|u| now < u + AFTER) && !(s.local && s.born.elapsed() > Duration::from_secs(8)));
        let list = self.shown.iter().filter(|s| !remote || !s.local && (s.until.is_some() || s.born.elapsed() < REMOTE));
        list.map(|s| Notice { id: s.id, text: s.text.clone(), left: s.until.map(|u| u.saturating_duration_since(now).as_secs_f64().ceil() as u32) }).collect()
    }
}

/// Remplace %artist%, %title%… dans une adresse ou un contenu, sans que le titre puisse en casser la forme.
fn fill(tpl: &str, n: &NowPlaying, esc: &dyn Fn(&str) -> String) -> String {
    if tpl.trim().is_empty() {
        return String::new();
    }
    format_metadata(tpl, &esc(&n.artist), &esc(&n.title), &esc(&n.album), n.year, &esc(&n.style), &esc(&n.playlist), &esc(&n.station))
}

/// Contenu envoyé et son type, deviné d'après sa forme.
fn body(tpl: &str, n: &NowPlaying) -> (&'static str, String) {
    let t = tpl.trim();
    if t.starts_with(['{', '[']) {
        let json = |s: &str| serde_json::to_string(s).map(|q| q[1..q.len() - 1].to_string()).unwrap_or_default();
        ("application/json", fill(t, n, &json))
    } else if t.contains('=') && !t.contains(['\n', ' ']) {
        ("application/x-www-form-urlencoded", fill(t, n, &crate::cuert::url_encode))
    } else {
        ("text/plain; charset=utf-8", fill(t, n, &|s| s.into()))
    }
}

/// Cherche les adresses d'un appel, et refuse au besoin celles du réseau local. La liaison s'ouvre sur l'adresse vérifiée
/// ici : un nom ne peut pas en changer entre-temps.
#[derive(Clone)]
struct Gate(std::sync::Arc<GateState>);

struct GateState {
    /// Le réseau local est permis.
    open: std::sync::atomic::AtomicBool,
    /// La dernière adresse trouvée est locale.
    local: std::sync::atomic::AtomicBool,
    refused: std::sync::atomic::AtomicBool,
}

impl ureq::Resolver for Gate {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs;
        use std::sync::atomic::Ordering::Relaxed;
        let all: Vec<_> = netloc.to_socket_addrs()?.collect();
        let local = all.iter().any(|a| is_local_ip(a.ip()));
        self.0.local.store(local, Relaxed);
        if local && !self.0.open.load(Relaxed) {
            self.0.refused.store(true, Relaxed);
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok(all)
    }
}

/// Appelle l'adresse. L'erreur ne la cite pas : elle peut contenir un mot de passe.
fn call(post: bool, url: &str, tpl: &str, n: &NowPlaying) -> Result<(), String> {
    use std::sync::atomic::Ordering::Relaxed;
    let url = fill(url, n, &crate::cuert::url_encode);
    // Une action écrite dans RT One peut viser une box ou un NAS ; celle d'un compte RT Link, jamais.
    let gate = Gate(std::sync::Arc::new(GateState { open: (!is_remote_host(&bare_host(&url))).into(), local: false.into(), refused: false.into() }));
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(6)).timeout(Duration::from_secs(15)).redirects(0).resolver(gate.clone()).user_agent("RT One").build();
    let why = |e: ureq::Error| if gate.0.refused.load(Relaxed) { t!("ce site renvoie vers une adresse du réseau local : refusé").to_string() } else { crate::icy::why(e) };
    let r = if post {
        let (kind, text) = body(tpl, n);
        agent.post(&url).set("Content-Type", kind).send_string(&text)
    } else {
        agent.get(&url).call()
    };
    let (mut at, mut r) = (url, r.map_err(why)?);
    // Les renvois sont suivis à la main : un site ne doit pas pouvoir envoyer RT One vers la box ou un NAS.
    for _ in 0..5 {
        if !(300..400).contains(&r.status()) {
            return Ok(());
        }
        let Some(to) = r.header("Location").map(|l| follow(&at, l)) else { return Ok(()) };
        if !gate.0.local.load(Relaxed) {
            gate.0.open.store(false, Relaxed);
        }
        r = agent.get(&to).call().map_err(why)?;
        at = to;
    }
    Err(t!("trop de renvois d'une adresse à l'autre").into())
}

/// Adresse d'un renvoi, complète ou non.
fn follow(from: &str, to: &str) -> String {
    let (kind, rest) = from.split_once("://").unwrap_or(("http", from));
    if to.contains("://") {
        to.into()
    } else if let Some(t) = to.strip_prefix("//") {
        format!("{kind}://{t}")
    } else if to.starts_with('/') {
        format!("{kind}://{}{to}", rest.split(['/', '?', '#']).next().unwrap_or(""))
    } else {
        let dir = rest.split(['?', '#']).next().unwrap_or("");
        let dir = dir.rsplit_once('/').map_or(dir, |d| d.0);
        format!("{kind}://{dir}/{to}")
    }
}

/// Noms de domaine déjà cherchés : mènent-ils au réseau local ?
static LOCAL_NAMES: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(vec![]);

/// Cherche l'adresse des sites cités dans une demande reçue, pour que `is_local_url` reconnaisse un nom qui mène
/// au réseau local. `wait` au plus.
pub fn look_up(body: &[u8], wait: Duration) {
    let Ok(text) = std::str::from_utf8(body) else { return };
    let known = |h: &str| LOCAL_NAMES.lock().is_ok_and(|l| l.iter().any(|x| x.0 == h));
    let urls = text.split("\"url\"").skip(1).filter_map(|t| t.trim_start_matches([':', ' ']).strip_prefix('"')?.split('"').next());
    let mut hosts: Vec<String> = urls.filter(|u| u.starts_with("http")).map(bare_host).filter(|h| !h.is_empty() && h.parse::<std::net::IpAddr>().is_err() && !known(h)).collect();
    hosts.sort();
    hosts.dedup();
    if hosts.is_empty() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    for h in hosts.into_iter().take(20) {
        let tx = tx.clone();
        std::thread::spawn(move || {
            use std::net::ToSocketAddrs;
            if let Ok(all) = (h.as_str(), 80).to_socket_addrs() {
                let local = all.into_iter().any(|a| is_local_ip(a.ip()));
                if let Ok(mut l) = LOCAL_NAMES.lock() {
                    l.retain(|x| x.0 != h);
                    if l.len() >= 500 {
                        l.clear();
                    }
                    l.push((h, local));
                }
            }
            drop(tx);
        });
    }
    drop(tx);
    let _: Result<(), _> = rx.recv_timeout(wait);
}

/// Sites cités par des actions reçues de RT Link : ils ne mènent jamais au réseau local, même si leur nom change
/// d'adresse ensuite. Gardés d'un lancement à l'autre.
fn remote_hosts() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<String>> {
    static HOSTS: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeSet<String>>> = std::sync::OnceLock::new();
    HOSTS.get_or_init(|| std::sync::Mutex::new(std::fs::read(remote_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default())).whole()
}

fn remote_file() -> PathBuf {
    crate::model::data_dir().join("sites_rt_link.json")
}

fn is_remote_host(host: &str) -> bool {
    remote_hosts().contains(host)
}

fn note_remote(url: &str) {
    let host = bare_host(url);
    // Une adresse en chiffres ne change pas : `is_local_url` suffit.
    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        return;
    }
    let mut all = remote_hosts();
    if all.insert(host) && !cfg!(test) {
        if let Ok(b) = serde_json::to_vec(&*all) {
            if let Err(e) = std::fs::write(remote_file(), b) {
                crate::logger::log("WARN", &format!("Sites reçus de RT Link non gardés : {e}"));
            }
        }
    }
}

/// L'hôte d'une adresse, sans le port ni les crochets d'une adresse IPv6.
fn bare_host(url: &str) -> String {
    let host = crate::command::host_of(url).trim().to_lowercase();
    let host = match host.strip_prefix('[') {
        Some(h) => h.split(']').next().unwrap_or("").to_string(),
        None => host.split(':').next().unwrap_or("").to_string(),
    };
    host.trim_end_matches('.').into()
}

pub(crate) fn is_local_ip(a: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match a {
        // 100.64.0.0/10 : réseau d'un opérateur, ou privé comme Tailscale.
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local() || a.octets()[0] == 0 || a.is_broadcast() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64),
        IpAddr::V6(a) => a.is_loopback() || a.is_unspecified() || a.to_ipv4_mapped().is_some() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// Fichier des repères d'un enregistrement, à côté de lui.
pub fn marks_file(audio: &Path) -> PathBuf {
    let stem = audio.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    audio.with_file_name(format!("{stem} - {}.txt", t!("repères")))
}

/// Une ligne par repère, telle qu'Audacity l'importe (Fichier > Importer > Marqueurs).
fn add_mark(audio: &Path, secs: f64, text: &str) -> std::io::Result<()> {
    let text = text.replace(['\t', '\r', '\n'], " ");
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(marks_file(audio))?;
    writeln!(f, "{secs:.3}\t{secs:.3}\t{text}")
}

/// Ce que les actions peuvent viser, pour leurs listes de choix.
pub fn lists(db: &Database) -> Lists {
    let carts = |b: &CartBank| b.carts.iter().take(b.shown()).filter(|c| !c.is_empty()).map(|c| (c.id, c.name.clone())).collect();
    Lists {
        encoders: db.webcast.encoders.iter().map(|e| format!("{} {}", e.profile(), e.server())).collect(),
        banks: db.cart_banks.iter().map(|b| (b.id, b.name.clone(), carts(b))).collect(),
        downloads: db.scheduled_downloads.iter().map(|d| (d.id, d.name.clone())).collect(),
        midi: crate::midi::outputs(),
        sets: db.settings.action_sets.iter().map(|s| (s.id, s.name.clone())).collect(),
        prompts: db.settings.ai.prompts.iter().map(|p| (p.id, p.name.clone())).collect(),
        news: db.bulletins.iter().map(|b| (b.id, b.name.clone())).collect(),
        ftp: Some(db.ftp.ready()),
    }
}

fn commands_of(it: &PlaylistItem) -> impl Iterator<Item = &Command> {
    it.command.iter().chain(&it.on_start).chain(&it.on_end)
}

/// Un programme ne se choisit que sur ce PC : un compte RT Link pourrait sinon y lancer n'importe quoi.
/// Ceux déjà prévus ici sont gardés. Rend le nombre d'actions retirées.
pub fn drop_foreign_launches<'a>(db: &Database, items: impl IntoIterator<Item = &'a mut PlaylistItem>) -> usize {
    let launch = |c: &Command| matches!(c.inner(), Command::Launch { .. });
    let mut n = 0;
    for it in items {
        if !commands_of(it).any(launch) {
            continue;
        }
        let mine = db.playlists.iter().flat_map(|p| p.items.iter().chain(&p.template_items)).chain(&db.queue).chain(db.all_packs().flat_map(|p| p.before.iter().chain(&p.between).chain(&p.after)));
        let known: Vec<&Command> = mine.flat_map(commands_of).filter(|c| launch(c)).map(Command::inner).collect();
        let bad = |c: &Command| launch(c) && !known.contains(&c.inner());
        n += commands_of(it).filter(|c| bad(c)).count();
        it.command = it.command.take().filter(|c| !bad(c));
        it.on_start.retain(|c| !bad(c));
        it.on_end.retain(|c| !bad(c));
    }
    if n > 0 {
        crate::logger::log("ERROR", &format!("{n} action(s) « Lancer un programme » reçue(s) à distance et retirée(s)"));
    }
    n
}

/// Adresse du PC lui-même ou de son réseau : box, NAS, lampes du studio...
fn is_local_url(url: &str) -> bool {
    let host = bare_host(url);
    match host.parse::<std::net::IpAddr>() {
        Ok(a) => is_local_ip(a),
        // « nas », « localhost », « box.local », « 2130706433 » : jamais un vrai site.
        Err(_) => {
            !host.contains('.')
                || [".local", ".lan", ".home", ".internal", ".localhost"].iter().any(|e| host.ends_with(e))
                || host.rsplit('.').next().is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()))
                || LOCAL_NAMES.lock().is_ok_and(|l| l.iter().any(|x| x.0 == host && x.1))
        }
    }
}

/// Première action qu'un compte RT Link n'a pas le droit d'ajouter. `live` : il peut prendre l'antenne.
/// `known` : celles déjà prévues dans RT One, toujours acceptées.
pub fn refused_command<'a>(items: impl IntoIterator<Item = &'a PlaylistItem>, live: bool, known: &dyn Fn(&Command) -> bool) -> Option<String> {
    let bad = |c: &&Command| match c.inner() {
        Command::Http { url, .. } => !live || is_local_url(url),
        Command::Saved { .. } | Command::Encoder { .. } | Command::Download { .. } | Command::ClearQueue | Command::AskAi { .. } => !live,
        _ => false,
    };
    for c in items.into_iter().flat_map(commands_of) {
        if bad(&c) && !known(c.inner()) {
            return Some(c.label());
        }
        if let Command::Http { url, .. } = c.inner() {
            if !is_local_url(url) && !known(c.inner()) {
                note_remote(url);
            }
        }
    }
    None
}

/// L'action `c` est-elle déjà dans l'une de ces lignes ?
pub fn has_command<'a>(items: impl IntoIterator<Item = &'a PlaylistItem>, c: &Command) -> bool {
    items.into_iter().flat_map(commands_of).any(|x| x.inner() == c)
}

impl App {
    fn tell(&mut self, m: String) {
        self.messages.push(format!("{}  {}", crate::ntp::now().format("%H:%M:%S"), m));
        self.status = m;
    }

    pub fn action_do(&mut self, c: Command) {
        if self.screenshot.is_some() {
            return;
        }
        match c {
            Command::Cart { id, name, on, .. } => self.action_cart(id, &name, on),
            Command::CartStop => self.engine.stop_carts(None),
            Command::CartBank { id, name } => {
                if self.db.cart_banks.iter().any(|b| b.id == id) {
                    self.wall_bank(id);
                } else {
                    self.failed(tf!("Cartoucheur : la banque « {} » n'existe plus", name));
                }
            }
            Command::WebTitle(t) => self.act.web_title = Some(t.trim().to_string()).filter(|t| !t.is_empty()),
            Command::Http { post, url, body } => {
                let (tx, now) = (self.act.tx.clone(), self.act.now.clone());
                std::thread::spawn(move || {
                    let host = crate::command::host_of(&url).to_string();
                    let m = match call(post, url.trim(), &body, &now) {
                        Ok(()) => tf!("{} : appel réussi", host),
                        Err(e) => {
                            let m = tf!("{} : appel refusé ({e})", host);
                            crate::logger::log("ERROR", &m);
                            m
                        }
                    };
                    let _ = tx.send(m);
                });
            }
            Command::Message { text, secs } => self.act.show(text.trim(), secs),
            Command::Download { id, name } => {
                if !self.download_now(id, true) {
                    self.failed(tf!("Le téléchargement « {} » n'existe plus", name));
                }
            }
            Command::Marker(t) => self.action_marker(t.trim()),
            Command::Midi { device, kind, channel, num, value } => {
                let tx = self.act.tx.clone();
                crate::midi::send(device, crate::midi::message(kind, channel, num, value), tx);
            }
            Command::AskAi { what, id, name, show } => self.ai_action(what, id, &name, show),
            // Les autres ne passent pas par ici.
            _ => {}
        }
    }

    fn failed(&mut self, m: String) {
        crate::logger::log("ERROR", &m);
        self.tell(m);
    }

    fn action_cart(&mut self, id: u64, name: &str, on: bool) {
        if !on {
            self.engine.stop_cart(id);
            return;
        }
        let Some((c, overlap, again)) = self.db.cart_banks.iter().find_map(|b| Some((b.carts.iter().find(|c| c.id == id && !c.is_empty())?.clone(), b.overlap, b.again))) else {
            self.failed(tf!("La cartouche « {} » n'existe plus", name));
            return;
        };
        // Déjà lancée : elle continue, quel que soit l'effet d'un second appui.
        if self.engine.cart_deck(id).is_some_and(|d| !d.held()) {
            return;
        }
        if let Some(e) = self.cart_out.error.clone() {
            self.failed(e);
        } else if !self.engine.press_cart(&self.cart_out, &c, overlap, again, None) {
            self.failed(tf!("Cartouche « {} » : fichier introuvable ou illisible", c.name));
        }
    }

    fn action_marker(&mut self, text: &str) {
        let text = if text.is_empty() { self.act.now.text("%artist% - %title%") } else { text.into() };
        let mut to: Vec<(String, f64)> = self.sched_recs.iter().filter_map(|r| Some((r.current_file.lock().ok()?.clone(), r.signal.pos()))).collect();
        if to.is_empty() {
            to.extend(self.logger.iter().filter_map(|l| Some((l.current_file.lock().ok()?.clone(), l.signal.pos()))));
        }
        to.retain(|t| !t.0.is_empty());
        if to.is_empty() {
            self.tell(t!("Repère ignoré : aucun enregistrement en cours").into());
        }
        for (f, secs) in to {
            let name = Path::new(&f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match add_mark(Path::new(&f), secs, &text) {
                Ok(()) => self.tell(tf!("Repère « {text} » posé dans {name}")),
                Err(e) => self.failed(tf!("Repère impossible dans {name} : {e}")),
            }
        }
    }

    /// Titre du moment vers les serveurs de streaming, et résultats des actions.
    pub fn command_tick(&mut self) {
        while let Ok(m) = self.act.rx.try_recv() {
            self.tell(m);
        }
        if self.screenshot.is_some() {
            return;
        }
        let song = self.act.web_title.clone().unwrap_or_else(|| {
            let n = &self.act.now;
            if n.artist.is_empty() && n.title.is_empty() { String::new() } else { n.text(&self.db.webcast.metadata_template) }
        });
        let to = self.encoders.iter().enumerate().filter_map(|(i, e)| crate::icy::Target::new(i, e.as_ref()?.link.since()?, self.db.webcast.encoders.get(i)?)).collect();
        self.act.titles.sync(to, &song);
    }

    pub fn command_lists(&self) -> Lists {
        lists(&self.db)
    }

    /// Lance une action enregistrée, comme si elle se trouvait à cet instant dans la playlist, derrière un écran ou un agenda commencé.
    pub fn run_set(&mut self, id: u64) -> bool {
        let Some(name) = self.db.settings.action_sets.iter().find(|s| s.id == id).map(|s| s.name.clone()) else { return false };
        self.engine.run_actions_next(&mut self.db, &[Command::Saved { id, name }]);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contenus_et_adresses() {
        let n = NowPlaying { artist: "A&B".into(), title: "Dis \"oui\"".into(), ..Default::default() };
        assert_eq!(body("{\"content\":\"%artist% : %title%\"}", &n), ("application/json", "{\"content\":\"A&B : Dis \\\"oui\\\"\"}".into()));
        assert_eq!(body("chat_id=5&text=%artist%", &n), ("application/x-www-form-urlencoded", "chat_id=5&text=A%26B".into()));
        assert_eq!(body("%title% passe", &n).1, "Dis \"oui\" passe");
        assert_eq!(body("", &n).1, "");
        assert_eq!(fill("http://a/?t=%title%", &n, &crate::cuert::url_encode), "http://a/?t=Dis%20%22oui%22");
    }

    #[test]
    fn appel_web() {
        use std::io::Read;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/on?cle=secret", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let mut got = vec![];
            for answer in ["200 OK", "403 Forbidden"] {
                let mut s = l.accept().unwrap().0;
                let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
                let (mut all, mut b) = (String::new(), [0u8; 2048]);
                while let Ok(n @ 1..) = s.read(&mut b) {
                    all += &String::from_utf8_lossy(&b[..n]);
                }
                got.push(all);
                let _ = s.write_all(format!("HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
            }
            got
        });
        let n = NowPlaying { title: "Été".into(), ..Default::default() };
        assert_eq!(call(true, &url, "{\"t\":\"%title%\"}", &n), Ok(()));
        let e = call(false, &url, "", &n).unwrap_err();
        assert!(e.contains("403") && !e.contains("secret"), "{e}");
        let got = t.join().unwrap();
        assert!(got[0].starts_with("POST /on?cle=secret") && got[0].contains("application/json") && got[0].ends_with("{\"t\":\"Été\"}"), "{}", got[0]);
        assert!(got[1].starts_with("GET /on?cle=secret"));
    }

    #[test]
    fn messages_et_comptes_a_rebours() {
        let mut s = State::default();
        s.show("Fin dans", 90);
        s.show("Bonjour", 0);
        s.show("Bonjour", 0);
        let l = s.notices(true);
        assert_eq!(l.iter().map(|n| (n.text.as_str(), n.left)).collect::<Vec<_>>(), [("Fin dans", Some(90)), ("Bonjour", None)]);
        s.dismiss(l[1].id);
        s.shown[0].until = Instant::now().checked_sub(Duration::from_secs(2));
        assert_eq!(s.notices(false)[0].left, Some(0));
        s.shown[0].until = Instant::now().checked_sub(Duration::from_secs(6));
        assert!(s.notices(false).is_empty());
    }

    #[test]
    fn programmes_choisis_ici_seulement() {
        let go = |p: &str| Command::Launch { path: p.into(), args: String::new() };
        let sous = |c| Command::If { when: Default::default(), run: Box::new(c) };
        let mut db = Database::default();
        db.queue = vec![PlaylistItem { on_end: vec![go("studio.exe")], ..Default::default() }];
        let mut l = vec![PlaylistItem { command: Some(sous(go("format.exe"))), on_start: vec![Command::StopBed, go("autre.exe")], on_end: vec![sous(go("studio.exe"))], ..Default::default() }];
        assert_eq!(drop_foreign_launches(&db, &mut l), 2);
        assert_eq!((l[0].command.clone(), l[0].on_start.clone(), l[0].on_end.len()), (None, vec![Command::StopBed], 1));
    }

    #[test]
    fn actions_refusees_a_distance() {
        let http = |u: &str| Command::Http { post: false, url: u.into(), body: String::new() };
        let ask = |c: Command, live: bool| refused_command(&[PlaylistItem { on_start: vec![c], ..Default::default() }], live, &|_| false).is_some();
        for u in ["http://127.0.0.1:9420/api", "http://192.168.1.1/", "http://10.0.0.5/", "http://localhost/x", "http://[::1]/", "http://nas/", "http://2130706433/", "http://0x7f.1/", "http://moi:pw@169.254.169.254/"] {
            assert!(ask(http(u), true), "{u}");
        }
        assert!(ask(http("http://100.100.1.2/"), true) && !ask(http("http://100.128.1.2/"), true));
        // Un nom de domaine qui mène au réseau local, une fois son adresse cherchée.
        assert!(!ask(http("http://piege.example.org/x"), true));
        LOCAL_NAMES.whole().push(("piege.example.org".into(), true));
        assert!(ask(http("http://piege.example.org:8080/x"), true));
        assert_eq!(follow("http://a.fr/x/y?z", "/b"), "http://a.fr/b");
        assert_eq!(follow("https://a.fr/x/y?z", "b"), "https://a.fr/x/b");
        assert_eq!((follow("https://a.fr/x", "//c.fr/d"), follow("https://a.fr/x", "http://e.fr/")), ("https://c.fr/d".into(), "http://e.fr/".into()));
        assert!(!ask(http("https://api.telegram.org/bot"), true) && ask(http("https://api.telegram.org/bot"), false));
        assert!(ask(Command::ClearQueue, false) && ask(Command::Encoder { index: None, name: String::new(), on: false }, false) && !ask(Command::StopBed, false));
        let kept = PlaylistItem { command: Some(http("http://192.168.1.40/on")), ..Default::default() };
        assert!(refused_command([&kept], true, &|c| has_command([&kept], c)).is_none());
    }

    /// Un nom accepté parce qu'il menait à Internet, et qui mène ensuite au réseau local, n'est pas appelé.
    #[test]
    fn nom_qui_change_d_adresse() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let url = format!("http://localhost:{}/x", l.local_addr().unwrap().port());
        remote_hosts().insert("localhost".into());
        let r = call(false, &url, "", &NowPlaying::default());
        remote_hosts().remove("localhost");
        assert!(r.is_err_and(|e| e == t!("ce site renvoie vers une adresse du réseau local : refusé")) && l.accept().is_err());
    }

    #[test]
    fn reperes() {
        let d = std::env::temp_dir().join(format!("rt-reperes-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("Émission.mp3");
        add_mark(&f, 12.5, "Début\tdu jeu").unwrap();
        add_mark(&f, 3661.0, "Fin").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("Émission - repères.txt")).unwrap(), "12.500\t12.500\tDébut du jeu\n3661.000\t3661.000\tFin\n");
        let _ = std::fs::remove_dir_all(d);
    }
}
