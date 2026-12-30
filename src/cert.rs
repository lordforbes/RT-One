//! Certificat reconnu par les navigateurs, demandé à Let's Encrypt pour l'adresse IP publique (protocole ACME, RFC 8555).
//!
//! - Let's Encrypt se connecte au port 443 de cette adresse, que la box envoie vers le port du contrôle à distance.
//!   La preuve est un certificat spécial, montré sur ce même port à qui le demande (`acme-tls/1`, RFC 8737 et 8738).
//! - Ces certificats durent environ six jours : renouvelé tous les trois jours, et dès que l'adresse change.
//! - Rien à fournir : le compte est une clé faite ici. Échecs et dates sont gardés d'un lancement à l'autre, car
//!   Let's Encrypt refuse de répondre à qui insiste trop.
//! - Sur le réseau local, le certificat fait par RT One reste montré : RT Link le reconnaît à son empreinte.

use base64::Engine;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const DIRECTORY: &str = "https://acme-v02.api.letsencrypt.org/directory";
pub const TERMS: &str = "https://letsencrypt.org/repository/";
const PROOF: &[u8] = b"acme-tls/1";
const HOUR: i64 = 3600;
/// Âge auquel un certificat est renouvelé.
const RENEW: i64 = 72 * HOUR;
/// Attente après le premier échec, le deuxième... Le dernier délai sert ensuite.
const WAITS: [i64; 5] = [HOUR / 4, HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR];
/// Let's Encrypt accepte cinq échecs par heure pour une adresse.
const PER_HOUR: usize = 4;

type Tls = Arc<rustls::ServerConfig>;

/// Ce que montre la Configuration.
#[derive(Clone, Default)]
pub struct Info {
    pub ip: Option<IpAddr>,
    /// Fin du certificat ; 0 : aucun.
    pub until: i64,
    pub busy: bool,
    pub error: String,
    /// Prochain essai après un échec, et quand la personne peut le demander plus tôt.
    pub next: i64,
    pub again: i64,
}

impl Info {
    pub fn valid(&self) -> bool {
        self.until > now()
    }
}

/// Gardé dans `web-le.json`.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
struct Memo {
    ip: String,
    got: i64,
    until: i64,
    /// Échecs depuis le dernier succès, le plus ancien en tête.
    fails: Vec<i64>,
}

impl Memo {
    fn load(dir: &Path) -> Self {
        std::fs::read(dir.join("web-le.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self, dir: &Path) {
        let done = serde_json::to_vec_pretty(self).map_err(|e| e.to_string()).and_then(|b| std::fs::write(dir.join("web-le.json"), b).map_err(|e| e.to_string()));
        if let Err(e) = done {
            crate::logger::log("WARN", &format!("Certificat Let's Encrypt, suivi non gardé : {e}"));
        }
    }
    /// Faut-il un nouveau certificat pour `ip` ?
    fn due(&self, ip: IpAddr, at: i64) -> bool {
        self.ip != ip.to_string() || at >= self.got + RENEW || at >= self.until || at < self.got - 24 * HOUR
    }
    /// Quand le prochain essai est permis. `asked` : demandé par la personne.
    fn next(&self, asked: bool) -> i64 {
        let Some(&last) = self.fails.last() else { return 0 };
        if !asked {
            return last + WAITS[self.fails.len().min(WAITS.len()) - 1];
        }
        let full = self.fails.len().checked_sub(PER_HOUR).map_or(0, |i| self.fails[i] + HOUR + 60);
        full.max(last + 30)
    }
}

#[derive(Default)]
struct Shared {
    info: Info,
    /// Certificat reconnu.
    good: Option<Tls>,
    /// Certificat de preuve, le temps d'une vérification.
    proof: Option<Tls>,
    /// Adresse que la box met à la place de celle des visiteurs d'Internet, si elle le fait.
    router: Option<IpAddr>,
}

static STATE: Mutex<Shared> = Mutex::new(Shared { info: Info { ip: None, until: 0, busy: false, error: String::new(), next: 0, again: 0 }, good: None, proof: None, router: None });
static ON: AtomicBool = AtomicBool::new(false);
/// Un seul fil travaille : un numéro plus récent arrête les précédents.
static TURN: AtomicU64 = AtomicU64::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
static WORK: Mutex<()> = Mutex::new(());

fn state() -> MutexGuard<'static, Shared> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    crate::ntp::now().timestamp()
}

pub fn info() -> Info {
    state().info.clone()
}

/// « Réessayer maintenant ».
pub fn retry() {
    ASKED.store(true, Ordering::Relaxed);
}

/// Met en route ou arrête, à appeler quand le réglage change.
pub fn set(on: bool) {
    if ON.swap(on, Ordering::Relaxed) == on {
        return;
    }
    let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
    if !on {
        *state() = Shared::default();
        return;
    }
    std::thread::spawn(move || {
        let _one = WORK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = crate::model::data_dir();
        let alive = || TURN.load(Ordering::Relaxed) == turn;
        let mut wake = 0;
        while alive() {
            let asked = ASKED.swap(false, Ordering::Relaxed);
            if asked || now() >= wake {
                wake = now() + work(&dir, asked, &alive).clamp(30, HOUR / 2);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// Un passage : l'adresse, puis le certificat s'il le faut. Rend l'attente jusqu'au suivant, en secondes.
fn work(dir: &Path, asked: bool, alive: &dyn Fn() -> bool) -> i64 {
    let mut memo = Memo::load(dir);
    // Celui du lancement précédent sert avant même d'avoir Internet.
    if state().good.is_none() && memo.until > now() {
        if let Ok(t) = read(dir) {
            show(alive, |s| {
                s.good = Some(t);
                s.info.until = memo.until;
                s.info.ip = memo.ip.parse().ok();
            });
        } else {
            memo.got = 0;
        }
    }
    let Some(ip) = crate::app::ask_public_ip() else {
        show(alive, |s| s.info.error = t!("Pas de connexion à Internet pour l'instant.").into());
        return 60;
    };
    let same = memo.ip == ip.to_string();
    show(alive, |s| {
        s.info.ip = Some(ip);
        if !same {
            (s.good, s.info.until) = (None, 0);
        }
    });
    if !memo.due(ip, now()) {
        show(alive, |s| (s.info.error, s.info.next) = (String::new(), 0));
        return HOUR / 2;
    }
    let next = memo.next(asked);
    if next > now() {
        show(alive, |s| {
            (s.info.next, s.info.again) = (next, memo.next(true));
            if s.info.error.is_empty() {
                s.info.error = t!("La dernière demande a échoué.").into();
            }
        });
        return next - now();
    }
    show(alive, |s| s.info.busy = true);
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).user_agent("RT One").build();
    let got = order(agent, DIRECTORY, dir, ip, alive);
    show(alive, |s| (s.info.busy, s.proof) = (false, None));
    match got.and_then(|until| read(dir).map(|t| (t, until)).map_err(Fail::here)) {
        Ok((tls, until)) => {
            memo = Memo { ip: ip.to_string(), got: now(), until, fails: vec![] };
            memo.save(dir);
            crate::logger::log("INFO", &format!("Certificat Let's Encrypt obtenu pour {ip}"));
            show(alive, |s| {
                s.good = Some(tls);
                (s.info.until, s.info.next, s.info.error) = (until, 0, String::new());
            });
            HOUR / 2
        }
        // Arrêté pendant la demande : ce n'est pas un échec.
        Err(_) if !alive() => HOUR,
        Err(f) => {
            crate::logger::log("WARN", &format!("Certificat Let's Encrypt refusé pour {ip} : {}", f.log));
            // Let's Encrypt injoignable : ce n'est pas un échec pour lui, inutile d'attendre longtemps.
            let next = if f.offline {
                now() + 300
            } else {
                memo.fails.push(now());
                let from = memo.fails.len().saturating_sub(20);
                memo.fails.drain(..from);
                memo.save(dir);
                memo.next(false).max(now() + f.wait)
            };
            show(alive, |s| (s.info.error, s.info.next, s.info.again) = (f.text, next, memo.next(true)));
            next - now()
        }
    }
}

/// Change ce qui est montré, sauf si la case a été décochée entre-temps.
fn show(alive: &dyn Fn() -> bool, f: impl FnOnce(&mut Shared)) {
    let mut s = state();
    if alive() {
        f(&mut s);
    }
}

// ---------------------------------------------------------------- côté serveur

/// Le certificat à montrer à ce client. `None` : celui que RT One fabrique.
pub fn pick(peer: Option<IpAddr>, hello: &rustls::server::ClientHello) -> Option<Tls> {
    let mut s = state();
    if hello.alpn().is_some_and(|mut l| l.any(|p| p == PROOF)) {
        // Hors d'un renouvellement en cours, n'importe quel poste du réseau pourrait se faire passer pour la box.
        if s.proof.is_some() {
            s.router = peer.filter(|p| near(*p) && !p.is_loopback());
        }
        return s.proof.clone();
    }
    let peer = peer?;
    (s.info.valid() && (!near(peer) || s.router == Some(peer))).then(|| s.good.clone()).flatten()
}

/// Réseau local, ou privé comme Tailscale.
fn near(a: IpAddr) -> bool {
    crate::command_run::is_local_ip(a)
}

fn build(chain: Vec<rustls::pki_types::CertificateDer<'static>>, key: Vec<u8>, proof: bool) -> Result<Tls, String> {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    #[allow(deprecated)]
    let with = Arc::new(rustls::crypto::ring::default_provider());
    let b = rustls::ServerConfig::builder_with_provider(with).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.with_no_client_auth();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key));
    if !proof {
        return b.with_single_cert(chain, key).map(Arc::new).map_err(|e| e.to_string());
    }
    // Sa marque spéciale est inconnue de rustls, qui refuserait ce certificat s'il le relisait.
    let key = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|e| e.to_string())?;
    let mut cfg = b.with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(rustls::sign::CertifiedKey::new(chain, key))));
    cfg.alpn_protocols = vec![PROOF.to_vec()];
    Ok(Arc::new(cfg))
}

fn files(dir: &Path) -> (PathBuf, PathBuf) {
    (dir.join("web-le-cert.pem"), dir.join("web-le-key.der"))
}

/// Le certificat gardé dans le dossier de données.
fn read(dir: &Path) -> Result<Tls, String> {
    let (cert, key) = files(dir);
    let pem = std::fs::read_to_string(cert).map_err(|e| e.to_string())?;
    build(chain(&pem), std::fs::read(key).map_err(|e| e.to_string())?, false)
}

fn chain(pem: &str) -> Vec<rustls::pki_types::CertificateDer<'static>> {
    use rustls::pki_types::pem::PemObject;
    rustls::pki_types::CertificateDer::pem_slice_iter(pem.as_bytes()).filter_map(Result::ok).collect()
}

/// Fin de validité, lue dans le certificat : deux dates `AAMMJJHHMMSSZ` qui se suivent.
fn end_of(der: &[u8]) -> Option<i64> {
    let at = der.windows(4).position(|w| w == [0x30, 0x1e, 0x17, 0x0d])? + 4 + 13;
    let t = std::str::from_utf8(der.get(at..at + 15)?.strip_prefix(&[0x17, 0x0d])?).ok()?;
    chrono::NaiveDateTime::parse_from_str(t, "%y%m%d%H%M%SZ").ok().map(|d| d.and_utc().timestamp())
}

// ---------------------------------------------------------------- la demande

/// Pourquoi ça n'a pas marché : pour l'écran, et en détail pour le journal.
#[derive(Debug)]
struct Fail {
    text: String,
    log: String,
    /// Attente demandée par Let's Encrypt, en secondes.
    wait: i64,
    /// Aucune réponse de Let's Encrypt.
    offline: bool,
}

impl Fail {
    /// Un souci sur ce PC, ou une réponse incompréhensible.
    fn here(e: impl ToString) -> Self {
        let log = e.to_string();
        Fail { text: tf!("La demande a échoué : {log}"), log, wait: 0, offline: false }
    }
    /// D'après l'erreur que rend Let's Encrypt.
    fn from(v: &Value, wait: i64) -> Self {
        let kind = v["type"].as_str().unwrap_or("").rsplit(':').next().unwrap_or("");
        let detail = v["detail"].as_str().unwrap_or("").to_string();
        let text = match kind {
            "connection" => t!("Let's Encrypt n'arrive pas à joindre RT One. Vérifiez la redirection du port 443 dans la box, et le pare-feu de ce PC.").to_string(),
            "tls" | "unauthorized" | "incorrectResponse" => t!("Un autre appareil répond sur le port 443 de votre adresse IP. Dans la box, redirigez ce port vers ce PC.").to_string(),
            "rateLimited" => t!("Trop de demandes : Let's Encrypt demande d'attendre.").to_string(),
            _ => tf!("Let's Encrypt a refusé la demande : {detail}"),
        };
        Fail { text, log: format!("{kind} : {detail}"), wait: if kind == "rateLimited" { wait.max(HOUR) } else { wait }, offline: false }
    }
}

fn b64(b: impl AsRef<[u8]>) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn sha(b: &[u8]) -> ring::digest::Digest {
    ring::digest::digest(&ring::digest::SHA256, b)
}

/// Conversation avec Let's Encrypt. Chaque message est signé par la clé du compte.
struct Acme {
    agent: ureq::Agent,
    key: EcdsaKeyPair,
    dir: Value,
    account: String,
    nonce: Option<String>,
}

struct Reply {
    location: String,
    body: String,
}

impl Reply {
    fn json(&self) -> Result<Value, Fail> {
        serde_json::from_str(&self.body).map_err(Fail::here)
    }
}

impl Acme {
    fn open(agent: ureq::Agent, directory: &str, key: EcdsaKeyPair) -> Result<Self, Fail> {
        let body = agent.get(directory).call().map_err(|e| Self::lost(&e))?.into_string().map_err(Fail::here)?;
        let mut a = Acme { agent, key, dir: serde_json::from_str(&body).map_err(Fail::here)?, account: String::new(), nonce: None };
        // Une clé déjà connue rend le compte qui existe.
        a.account = a.post(&a.url("newAccount")?, Some(json!({ "termsOfServiceAgreed": true })))?.location;
        Ok(a)
    }

    fn lost(e: &ureq::Error) -> Fail {
        Fail { text: t!("Let's Encrypt ne répond pas pour l'instant.").into(), log: e.to_string(), wait: 0, offline: true }
    }

    fn url(&self, name: &str) -> Result<String, Fail> {
        self.dir[name].as_str().map(String::from).ok_or_else(|| Fail::here(format!("{name} ?")))
    }

    /// La clé publique, écrite dans l'ordre exact que demande son empreinte (RFC 7638).
    fn public(&self) -> String {
        let p = self.key.public_key().as_ref();
        format!(r#"{{"crv":"P-256","kty":"EC","x":"{}","y":"{}"}}"#, b64(&p[1..33]), b64(&p[33..65]))
    }

    fn print(&self) -> String {
        b64(sha(self.public().as_bytes()))
    }

    fn fresh(&mut self) -> Result<String, Fail> {
        if let Some(n) = self.nonce.take() {
            return Ok(n);
        }
        let r = self.agent.head(&self.url("newNonce")?).call().map_err(|e| Self::lost(&e))?;
        r.header("Replay-Nonce").map(String::from).ok_or_else(|| Fail::here("nonce ?"))
    }

    /// Sans contenu : une simple lecture, signée elle aussi.
    fn post(&mut self, url: &str, what: Option<Value>) -> Result<Reply, Fail> {
        for again in [true, false] {
            let mut head = json!({ "alg": "ES256", "nonce": self.fresh()?, "url": url });
            if self.account.is_empty() {
                head["jwk"] = serde_json::from_str(&self.public()).map_err(Fail::here)?;
            } else {
                head["kid"] = self.account.clone().into();
            }
            let (head, body) = (b64(head.to_string()), what.as_ref().map_or(String::new(), |v| b64(v.to_string())));
            let sign = self.key.sign(&ring::rand::SystemRandom::new(), format!("{head}.{body}").as_bytes()).map_err(Fail::here)?;
            let msg = json!({ "protected": head, "payload": body, "signature": b64(sign) }).to_string();
            let (r, ok) = match self.agent.post(url).set("Content-Type", "application/jose+json").send_string(&msg) {
                Ok(r) => (r, true),
                Err(ureq::Error::Status(_, r)) => (r, false),
                Err(e) => return Err(Self::lost(&e)),
            };
            self.nonce = r.header("Replay-Nonce").map(String::from);
            let wait = r.header("Retry-After").and_then(|v| v.parse().ok()).unwrap_or(0);
            let location = r.header("Location").unwrap_or_default().to_string();
            let code = r.status();
            let body = r.into_string().map_err(Fail::here)?;
            if ok {
                return Ok(Reply { location, body });
            }
            let v: Value = serde_json::from_str(&body).unwrap_or_default();
            let stale = v["type"].as_str().is_some_and(|t| t.ends_with(":badNonce"));
            if !(stale && again) {
                // En panne chez lui : rien à voir avec les réglages d'ici.
                return Err(if code >= 500 { Fail { offline: true, text: t!("Let's Encrypt ne répond pas pour l'instant.").into(), ..Fail::from(&v, wait) } } else { Fail::from(&v, wait) });
            }
        }
        Err(Fail::here("nonce ?"))
    }

    /// Relit `url` jusqu'à ce que son état ne soit plus dans `busy`.
    fn wait(&mut self, url: &str, busy: &[&str], alive: &dyn Fn() -> bool) -> Result<Value, Fail> {
        let since = Instant::now();
        loop {
            let v = self.post(url, None)?.json()?;
            if !v["status"].as_str().is_some_and(|s| busy.contains(&s)) {
                return Ok(v);
            }
            if since.elapsed() > Duration::from_secs(90) || !alive() {
                return Err(Fail::here(t!("vérification trop longue")));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

/// La clé du compte, faite une fois pour toutes.
fn account(dir: &Path) -> Result<EcdsaKeyPair, Fail> {
    let (file, rng, alg) = (dir.join("web-le-account.der"), ring::rand::SystemRandom::new(), &ECDSA_P256_SHA256_FIXED_SIGNING);
    if let Some(k) = std::fs::read(&file).ok().and_then(|b| EcdsaKeyPair::from_pkcs8(alg, &b, &rng).ok()) {
        return Ok(k);
    }
    let made = EcdsaKeyPair::generate_pkcs8(alg, &rng).map_err(Fail::here)?;
    crate::web::write_secret(&file, made.as_ref()).map_err(Fail::here)?;
    EcdsaKeyPair::from_pkcs8(alg, made.as_ref(), &rng).map_err(Fail::here)
}

/// Demande un certificat pour `ip` et l'écrit dans `dir`. Rend sa fin de validité.
fn order(agent: ureq::Agent, directory: &str, dir: &Path, ip: IpAddr, alive: &dyn Fn() -> bool) -> Result<i64, Fail> {
    let mut a = Acme::open(agent, directory, account(dir)?)?;
    let r = a.post(&a.url("newOrder")?, Some(json!({ "identifiers": [{ "type": "ip", "value": ip.to_string() }], "profile": "shortlived" })))?;
    let (at, order) = (r.location.clone(), r.json()?);
    for auth in order["authorizations"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let v = a.post(auth, None)?.json()?;
        // Déjà prouvé il y a peu.
        if v["status"] == "valid" {
            continue;
        }
        let ways = v["challenges"].as_array().cloned().unwrap_or_default();
        let way = ways.iter().find(|c| c["type"] == "tls-alpn-01").ok_or_else(|| Fail::here("tls-alpn-01 ?"))?;
        let proof = proof(ip, &format!("{}.{}", way["token"].as_str().unwrap_or(""), a.print())).map_err(Fail::here)?;
        show(alive, |s| s.proof = Some(proof));
        a.post(way["url"].as_str().unwrap_or(""), Some(json!({})))?;
        let v = a.wait(auth, &["pending", "processing"], alive)?;
        if v["status"] != "valid" {
            let why = v["challenges"].as_array().into_iter().flatten().find(|c| c["error"].is_object());
            return Err(Fail::from(why.map_or(&Value::Null, |c| &c["error"]), 0));
        }
    }
    let key = rcgen::KeyPair::generate().map_err(Fail::here)?;
    let mut p = rcgen::CertificateParams::new(vec![ip.to_string()]).map_err(Fail::here)?;
    p.distinguished_name = rcgen::DistinguishedName::new();
    let csr = p.serialize_request(&key).map_err(Fail::here)?;
    a.wait(&at, &["pending"], alive)?;
    a.post(order["finalize"].as_str().unwrap_or(""), Some(json!({ "csr": b64(csr.der()) })))?;
    let v = a.wait(&at, &["processing", "ready"], alive)?;
    let Some(url) = v["certificate"].as_str() else { return Err(Fail::from(&v["error"], 0)) };
    let pem = a.post(url, None)?.body;
    let all = chain(&pem);
    let end = all.first().and_then(|c| end_of(c)).unwrap_or_else(|| now() + 6 * 24 * HOUR);
    // Vérifié avant de remplacer celui d'avant.
    build(all, key.serialize_der(), false).map_err(Fail::here)?;
    let (cert_file, key_file) = files(dir);
    crate::web::write_pair((&key_file, &key.serialize_der()), (&cert_file, pem.as_bytes())).map_err(Fail::here)?;
    Ok(end)
}

fn proof(ip: IpAddr, answer: &str) -> Result<Tls, String> {
    let mut p = rcgen::CertificateParams::new(vec![ip.to_string()]).map_err(|e| e.to_string())?;
    p.custom_extensions.push(rcgen::CustomExtension::new_acme_identifier(sha(answer.as_bytes()).as_ref()));
    let key = rcgen::KeyPair::generate().map_err(|e| e.to_string())?;
    let cert = p.self_signed(&key).map_err(|e| e.to_string())?;
    build(vec![cert.der().clone()], key.serialize_der(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quand_redemander() {
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        let mut m = Memo { ip: ip.to_string(), got: 1_000_000, until: 1_000_000 + 160 * HOUR, fails: vec![] };
        assert!(!m.due(ip, 1_000_000 + 71 * HOUR) && m.due(ip, 1_000_000 + 72 * HOUR));
        assert!(m.due("203.0.113.8".parse().unwrap(), 1_000_001), "autre adresse");
        assert!(m.due(ip, 1_000_000 - 48 * HOUR), "horloge remise à l'heure");
        assert_eq!((m.next(false), m.next(true)), (0, 0));
        m.fails = vec![100];
        assert_eq!((m.next(false), m.next(true)), (100 + 900, 130));
        // Quatre échecs dans l'heure : même la personne attend.
        m.fails = vec![100, 200, 300, 400];
        assert_eq!((m.next(false), m.next(true)), (400 + 6 * HOUR, 100 + HOUR + 60));
        m.fails = vec![100; 12];
        assert_eq!(m.next(false), 100 + 12 * HOUR);
    }

    #[test]
    fn reseau_local_ou_internet() {
        for (a, local) in [("192.168.1.4", true), ("10.0.0.2", true), ("100.101.2.3", true), ("100.12.2.3", false), ("127.0.0.1", true), ("82.65.1.2", false)] {
            assert_eq!(near(a.parse().unwrap()), local, "{a}");
        }
    }

    #[test]
    fn fin_de_validite() {
        let mut p = rcgen::CertificateParams::new(vec!["203.0.113.7".into()]).unwrap();
        (p.not_before, p.not_after) = (rcgen::date_time_ymd(2026, 12, 29), rcgen::date_time_ymd(2027, 1, 4));
        let c = p.self_signed(&rcgen::KeyPair::generate().unwrap()).unwrap();
        assert_eq!(end_of(c.der()), chrono::NaiveDate::from_ymd_opt(2027, 1, 4).unwrap().and_hms_opt(0, 0, 0).map(|d| d.and_utc().timestamp()));
        assert_eq!(end_of(&[1, 2, 3]), None);
    }

    /// Toute la demande contre Pebble, le serveur d'essai de Let's Encrypt, réglé pour joindre 127.0.0.1:39443 :
    /// `RTONE_PEBBLE=https://localhost:14000/dir`.
    #[test]
    #[ignore = "demande Pebble"]
    fn certificat_avec_pebble() {
        let url = std::env::var("RTONE_PEBBLE").unwrap();
        let dir = std::env::temp_dir().join(format!("rtone-le-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let agent = || ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).tls_config(crate::ftp::tls_config(true).unwrap()).build();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        // Personne ne répond encore : l'explication parle de la box.
        let f = order(agent(), &url, &dir, ip, &|| true).unwrap_err();
        assert!(f.text.contains("443") && !f.offline, "{f:?}");
        let cfg = crate::remote::RemoteCfg { enabled: true, port: 39443, token: "x".into(), ..Default::default() };
        let _server = crate::remote::start_server(&cfg);
        for _ in 0..2 {
            let until = order(agent(), &url, &dir, ip, &|| true).unwrap();
            println!("valable {} h", (until - now()) / HOUR);
            assert!(until > now() + 24 * HOUR);
        }
        // Il sert aux visiteurs d'Internet, pas au réseau local.
        let good = read(&dir).unwrap();
        *state() = Shared { good: Some(good), info: Info { until: now() + 1000, ..Default::default() }, router: Some(ip), ..Default::default() };
        let shown = |peer: &str| {
            let name = rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap();
            let mut c = rustls::ClientConnection::new(crate::ftp::tls_config(true).unwrap(), name).unwrap();
            if peer == "local" {
                state().router = None;
            }
            let mut s = std::net::TcpStream::connect(("127.0.0.1", 39443)).unwrap();
            while c.is_handshaking() {
                c.complete_io(&mut s).unwrap();
            }
            c.peer_certificates().unwrap()[0].to_vec()
        };
        let mine = chain(&std::fs::read_to_string(files(&dir).0).unwrap())[0].to_vec();
        assert!(shown("box") == mine && shown("local") != mine);
        *state() = Shared::default();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
