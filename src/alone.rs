//! Un seul RT One à la fois, et relance après un plantage.
//!
//! Le programme lancé par l'utilisateur ne fait que surveiller : il démarre le vrai RT One, attend sa fin, et le relance
//! s'il s'est arrêté sur une erreur. Une fermeture normale, ou un arrêt depuis le gestionnaire des tâches, reste un arrêt.

use std::fs::File;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Posée sur le RT One surveillé.
const WATCHED: &str = "RTONE_GARDE";
/// Posée quand un RT One finit de se fermer : on l'attend.
pub const AFTER: &str = "RTONE_APRES";
/// Posée après un plantage : l'automatique reprend s'il tournait.
const RESUME: &str = "RTONE_REPRISE";
/// Au-delà de ce nombre de plantages en dix minutes, relancer ne sert plus à rien.
const TRIES: usize = 3;

fn file(name: &str) -> PathBuf {
    crate::model::data_dir().join(name)
}

/// Verrou tenu tant que ce RT One tourne. `None` : un autre l'a déjà.
fn take(wait: Duration) -> Option<File> {
    let end = Instant::now() + wait;
    // Dossier en lecture seule : mieux vaut démarrer que refuser.
    let f = File::options().create(true).truncate(false).write(true).open(file("ouvert.lock")).ok();
    let Some(f) = f else { return File::open(std::env::current_exe().ok()?).ok() };
    loop {
        match f.try_lock() {
            Ok(()) => return Some(f),
            Err(std::fs::TryLockError::Error(_)) => return Some(f),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() >= end => return None,
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn patience() -> Duration {
    Duration::from_secs(if std::env::var_os(AFTER).is_some() { 20 } else { 1 })
}

/// Demande au RT One déjà ouvert de passer devant.
fn call() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        AllowSetForegroundWindow(ASFW_ANY);
    }
    let _ = std::fs::write(file("montrer"), "");
}

/// Quelqu'un vient-il de relancer RT One ? À demander une fois par seconde environ.
pub fn called() -> bool {
    std::fs::remove_file(file("montrer")).is_ok()
}

/// Le verrou à garder jusqu'à la fin, ou `None` s'il faut s'arrêter là : un RT One est déjà ouvert.
pub fn enter() -> Option<File> {
    let lock = take(patience());
    if lock.is_none() {
        call();
    } else {
        let _ = std::fs::remove_file(file("montrer"));
    }
    lock
}

/// Relancé après un plantage.
pub fn resumed() -> bool {
    std::env::var_os(RESUME).is_some()
}

/// Dernière minute où RT One tournait, et s'il était en automatique.
pub fn last_seen() -> Option<(i64, bool)> {
    let t = std::fs::read_to_string(file("vu.txt")).ok()?;
    let (at, auto) = t.trim().split_once(' ')?;
    Some((at.parse().ok()?, auto == "auto"))
}

pub fn note_seen(at: i64, auto: bool) {
    let _ = std::fs::write(file("vu.txt"), format!("{at} {}", if auto { "auto" } else { "manuel" }));
}

/// Arrêt sur une erreur du programme, et non voulu par quelqu'un.
fn crashed(s: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        // Instruction interdite, abandon, bus, calcul, mémoire.
        if s.signal().is_some_and(|n| matches!(n, 4 | 6 | 7 | 8 | 11)) {
            return true;
        }
    }
    crash_code(s.code())
}

/// 101 : erreur interne de RT One. Les autres viennent de Windows (0xC0000005 : mémoire…), sauf Ctrl+C et la fin de session.
fn crash_code(code: Option<i32>) -> bool {
    code.is_some_and(|c| c == 101 || ((c as u32) >= 0xC000_0000 && !matches!(c as u32, 0xC000_013A | 0xC000_0142)))
}

/// Surveille le vrai RT One. Rend faux si c'est à ce programme-ci de faire le travail.
pub fn watch() -> bool {
    if !cfg!(any(windows, target_os = "linux")) || cfg!(debug_assertions) || std::env::var_os(WATCHED).is_some() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut falls: Vec<Instant> = vec![];
    loop {
        let mut c = std::process::Command::new(&exe);
        c.args(std::env::args_os().skip(1)).env(WATCHED, "1");
        if !falls.is_empty() {
            c.env(RESUME, "1").env(AFTER, "1");
        }
        let status = match c.spawn().and_then(|mut p| p.wait()) {
            Ok(s) => s,
            Err(e) => {
                crate::logger::log("ERROR", &format!("Surveillance impossible : {e}"));
                return false;
            }
        };
        if !crashed(&status) {
            return true;
        }
        falls.retain(|t| t.elapsed() < Duration::from_secs(600));
        falls.push(Instant::now());
        let again = falls.len() <= TRIES;
        crate::logger::log("ERROR", &format!("RT One s'est arrêté sur une erreur ({status}). {}", if again { "Il est relancé" } else { "Trop de fois de suite : il n'est plus relancé" }));
        if !again {
            return true;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Toute erreur interne, même dans une tâche de fond, laisse une trace dans le journal.
pub fn trace_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let trace: String = trace.lines().take(60).collect::<Vec<_>>().join(" | ");
        let who = std::thread::current().name().unwrap_or("tâche de fond").to_string();
        crate::logger::log("ERROR", &format!("PLANTAGE ({who}) : {p} — {trace}").replace('\n', " "));
        before(p);
    }));
}

#[cfg(test)]
mod tests {
    use super::crash_code;

    #[test]
    fn seuls_les_plantages_relancent() {
        assert!(crash_code(Some(101)));
        assert!(crash_code(Some(0xC000_0005u32 as i32)) && crash_code(Some(0xC000_0409u32 as i32)));
        // Fermeture normale, gestionnaire des tâches, Ctrl+C, fin de session.
        for c in [0, 1, 0xC000_013Au32 as i32, 0x4001_0004] {
            assert!(!crash_code(Some(c)), "{c:x}");
        }
        assert!(!crash_code(None));
    }
}
