//! Signal DTMF qui met fin à un flux externe : le fichier à fournir au studio distant, et l'écoute
//! qui le reconnaît dans le son reçu.

use std::collections::VecDeque;
use std::path::Path;

/// Fréquences des touches (Hz) : les quatre lignes, puis les quatre colonnes.
const FREQS: [f32; 8] = [697.0, 770.0, 852.0, 941.0, 1209.0, 1336.0, 1477.0, 1633.0];
const KEYS: [[char; 4]; 4] = [['1', '2', '3', 'A'], ['4', '5', '6', 'B'], ['7', '8', '9', 'C'], ['*', '0', '#', 'D']];

/// Séquence proposée. La lettre manque aux téléphones courants : un auditeur ne peut pas la composer.
pub const ADVISED: &str = "A9#";
/// Une seule touche ressemblerait trop à un son ordinaire ; au-delà de huit, le signal dépasse `SPAN`.
pub const MIN_KEYS: usize = 2;
pub const MAX_KEYS: usize = 8;
/// Durée maximale de la séquence, du début de la première touche à la reconnaissance de la dernière (s).
const SPAN: f64 = 1.0;
/// Son retiré avant la première touche (s) : une compression MP3 ou AAC fait déborder le bip vers l'avant.
pub const MARGIN: f64 = 0.04;
/// Avance que l'écoute doit garder sur l'antenne (s) pour que rien du signal ne soit déjà parti.
pub const AHEAD: f64 = SPAN + MARGIN + 0.06;

/// Ne garde que les touches valables, en majuscules.
pub fn clean(s: &str) -> String {
    s.chars().map(|c| c.to_ascii_uppercase()).filter(|c| pair(*c).is_some()).take(MAX_KEYS).collect()
}

/// La séquence peut-elle servir ?
pub fn usable(s: &str) -> bool {
    clean(s).len() >= MIN_KEYS
}

/// Ligne et colonne d'une touche.
fn pair(key: char) -> Option<(usize, usize)> {
    KEYS.iter().enumerate().find_map(|(r, l)| l.iter().position(|k| *k == key).map(|c| (r, c)))
}

// ---------------------------------------------------------------- fichier

/// Le signal, une voie : 65 ms par touche puis 35 ms de silence, 20 ms de silence au début et à la fin.
/// Les deux sinusoïdes ensemble culminent à -6 dBFS.
pub fn signal(seq: &str, rate: u32) -> Vec<i16> {
    let n = |ms: f64| (rate as f64 * ms / 1000.0).round() as usize;
    let (tone, ramp) = (n(65.0), n(3.0));
    let mut out = vec![0i16; n(20.0)];
    for (r, c) in clean(seq).chars().filter_map(pair) {
        let wave = |f: f32, i: usize| (std::f64::consts::TAU * f as f64 * i as f64 / rate as f64).sin();
        out.extend((0..tone).map(|i| {
            let edge = (i.min(tone - 1 - i) as f64 / ramp as f64).min(1.0);
            ((wave(FREQS[r], i) + wave(FREQS[4 + c], i)) * 0.25 * edge * 32767.0) as i16
        }));
        out.resize(out.len() + n(35.0), 0);
    }
    out.resize(out.len() + n(20.0), 0);
    out
}

pub fn write_wav(path: &Path, seq: &str) -> Result<(), String> {
    let spec = hound::WavSpec { channels: 1, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for s in signal(seq, spec.sample_rate) {
        w.write_sample(s).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

/// Nom de fichier proposé : « * » est interdit sous Windows, « # » gêne dans une adresse web.
pub fn file_name(seq: &str) -> String {
    let keys: Vec<String> = clean(seq)
        .chars()
        .map(|c| match c {
            '*' => "etoile".into(),
            '#' => "diese".into(),
            c => c.to_string(),
        })
        .collect();
    format!("coupure_dtmf_{}.wav", keys.join("-"))
}

// ---------------------------------------------------------------- écoute

/// Touche en train d'être reçue.
struct Tone {
    key: char,
    start: u64,
    count: u32,
    peak: f32,
}

/// Cherche la séquence dans un son à deux voies. Les positions se comptent en images depuis le début.
pub struct Detector {
    seq: Vec<char>,
    coef: [f32; 8],
    /// Tranche analysée (20 ms), avancée par moitié pour situer le début d'une touche.
    win: usize,
    span: u64,
    mono: Vec<f32>,
    /// Position de `mono[0]`.
    at: u64,
    tone: Option<Tone>,
    /// Dernières touches reconnues : touche, début et fin.
    keys: VecDeque<(char, u64, u64)>,
}

impl Detector {
    /// `None` : séquence vide ou trop courte, rien à écouter.
    pub fn new(seq: &str, rate: u32) -> Option<Detector> {
        usable(seq).then(|| Detector {
            seq: clean(seq).chars().collect(),
            coef: FREQS.map(|f| 2.0 * (std::f32::consts::TAU * f / rate as f32).cos()),
            win: rate as usize / 50,
            span: (rate as f64 * SPAN) as u64,
            mono: vec![],
            at: 0,
            tone: None,
            keys: VecDeque::new(),
        })
    }

    /// Une touche est-elle en train de sonner ?
    pub fn ringing(&self) -> bool {
        self.tone.is_some()
    }

    /// Analyse la suite du son. Rend le début de la première touche quand la séquence est complète.
    pub fn feed(&mut self, stereo: impl IntoIterator<Item = i16>) -> Option<u64> {
        let mut it = stereo.into_iter();
        while let (Some(l), Some(r)) = (it.next(), it.next()) {
            self.mono.push((l as f32 + r as f32) / 65536.0);
        }
        let (mut from, mut found) = (0, None);
        while from + self.win <= self.mono.len() {
            let heard = self.listen(&self.mono[from..from + self.win]);
            found = found.or(self.step(self.at + from as u64, heard));
            from += self.win / 2;
        }
        self.mono.drain(..from);
        self.at += from as u64;
        found
    }

    /// Touche entendue dans une tranche, avec sa puissance.
    fn listen(&self, x: &[f32]) -> Option<(char, f32)> {
        let n = x.len() as f32;
        let total = x.iter().map(|v| v * v).sum::<f32>() / n;
        // Sous -50 dBFS, il n'y a rien à chercher.
        if total < 1e-5 {
            return None;
        }
        // Goertzel : puissance de la sinusoïde à chaque fréquence.
        let p = self.coef.map(|c| {
            let (a, b) = x.iter().fold((0.0f32, 0.0f32), |(a, b), v| (v + c * a - b, a));
            2.0 * (a * a + b * b - c * a * b) / (n * n)
        });
        let best = |g: &[f32]| (0..4).max_by(|a, b| g[*a].total_cmp(&g[*b])).unwrap_or(0);
        let alone = |g: &[f32], k: usize| (0..4).all(|i| i == k || g[i] * 4.0 < g[k]);
        let (rows, cols) = p.split_at(4);
        let (r, c) = (best(rows), best(cols));
        let (row, col) = (rows[r], cols[c]);
        // Une seule ligne, une seule colonne, de forces voisines (9 dB au plus), et presque rien d'autre.
        let ok = alone(rows, r) && alone(cols, c) && row < col * 8.0 && col < row * 8.0 && row + col > total * 0.6;
        ok.then_some((KEYS[r][c], row + col))
    }

    fn step(&mut self, pos: u64, heard: Option<(char, f32)>) -> Option<u64> {
        let end = pos + self.win as u64;
        let (key, power) = match heard {
            Some(h) => h,
            None => {
                self.tone = None;
                return None;
            }
        };
        let t = self.tone.take().filter(|t| t.key == key).unwrap_or(Tone { key, start: pos, count: 0, peak: 0.0 });
        let t = self.tone.insert(t);
        // Dix fois plus faible que la touche : c'est sa traînée dans le silence qui suit, pas la touche.
        if power * 10.0 < t.peak {
            t.count = 0;
            return None;
        }
        if t.count == 0 {
            t.start = pos;
        }
        t.count += 1;
        t.peak = t.peak.max(power);
        // Trois tranches qui se chevauchent : 40 ms de la même touche.
        if t.count < 3 {
            return None;
        }
        match self.keys.back_mut() {
            // Un accroc d'une tranche au milieu d'une touche n'en fait pas deux.
            Some(k) if k.0 == t.key && t.start <= k.2 => {
                k.2 = end;
                return None;
            }
            _ => self.keys.push_back((t.key, t.start, end)),
        }
        while self.keys.len() > self.seq.len() {
            self.keys.pop_front();
        }
        let first = self.keys.front()?.1;
        if end - first <= self.span && self.keys.iter().map(|k| k.0).eq(self.seq.iter().copied()) {
            self.keys.clear();
            return Some(first);
        }
        None
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// Le même son sur deux voies.
    pub fn stereo(mono: &[i16]) -> Vec<i16> {
        mono.iter().flat_map(|s| [*s, *s]).collect()
    }

    pub fn sine(f: f64, secs: f64, amp: f64) -> Vec<i16> {
        (0..(RATE as f64 * secs) as usize).map(|i| ((std::f64::consts::TAU * f * i as f64 / RATE as f64).sin() * amp * 32767.0) as i16).collect()
    }

    /// Touches entendues dans un son, tranche par tranche.
    pub fn touches(rate: u32, mono: &[i16]) -> Vec<char> {
        let d = Detector::new(ADVISED, rate).unwrap();
        let x: Vec<f32> = mono.iter().map(|s| *s as f32 / 32768.0).collect();
        x.windows(d.win).step_by(d.win / 4).filter_map(|w| d.listen(w)).map(|h| h.0).collect()
    }

    fn find(seq: &str, rate: u32, mono: &[i16]) -> Option<f64> {
        let mut d = Detector::new(seq, rate)?;
        // Par morceaux de tailles quelconques, comme le son d'ffmpeg.
        stereo(mono).chunks(2 * 777).fold(None, |hit, c| hit.or(d.feed(c.iter().copied()))).map(|p| p as f64 / rate as f64)
    }

    /// Bruit blanc reproductible, entre -1 et 1.
    fn noise(n: usize) -> impl Iterator<Item = f64> {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        (0..n).map(move |_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as f64 / (1u64 << 52) as f64 - 1.0
        })
    }

    #[test]
    fn saisie_nettoyee() {
        assert_eq!(clean(" a9-#é z*d"), "A9#*D");
        assert_eq!(clean("1234567890"), "12345678");
        assert!(usable("a9") && !usable("A") && !usable("") && !usable("xyz"));
        assert!(Detector::new("", RATE).is_none() && Detector::new("A", RATE).is_none());
        assert_eq!(file_name("*a#"), "coupure_dtmf_etoile-A-diese.wav");
    }

    #[test]
    fn fichier_ecrit_puis_reconnu() {
        let p = std::env::temp_dir().join(format!("rtone_dtmf_{}.wav", std::process::id()));
        for seq in ["A9#", "*12#", "11", "0D0D", "ABCD", "3456780B"] {
            write_wav(&p, seq).unwrap();
            let r = hound::WavReader::open(&p).unwrap();
            assert_eq!((r.spec().channels, r.spec().sample_rate, r.spec().bits_per_sample), (1, 44_100, 16));
            let s: Vec<i16> = r.into_samples().map(Result::unwrap).collect();
            assert!((s.len() as f64 / 44_100.0 - (0.04 + 0.1 * seq.len() as f64)).abs() < 0.001);
            let peak = 20.0 * (s.iter().map(|v| v.unsigned_abs()).max().unwrap() as f64 / 32768.0).log10();
            assert!((-7.5..=-5.9).contains(&peak), "{seq} : {peak:.1} dBFS");
            // Le début est situé à moins d'une demi-tranche près.
            let at = find(seq, 44_100, &s).unwrap_or_else(|| panic!("{seq} non reconnu"));
            assert!((at - 0.02).abs() <= 0.011, "{seq} à {at:.3} s");
            for autre in ["A9*", "9A#", "*13#", "111", "1D"] {
                assert!(!touches(44_100, &s).is_empty());
                assert_eq!(find(autre, 44_100, &s), None, "{seq} pris pour {autre}");
            }
        }
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn rien_d_autre_ne_coupe() {
        let n = RATE as usize * 60;
        let bruit: Vec<i16> = noise(n).map(|v| (v * 12000.0) as i16).collect();
        // Musique : accords changeants avec harmoniques et souffle. Parole : voix qui glisse, par syllabes.
        let t = |i: usize| i as f64 / RATE as f64;
        let w = |f: f64, i: usize| (std::f64::consts::TAU * f * t(i)).sin();
        let musique: Vec<i16> = noise(n)
            .enumerate()
            .map(|(i, b)| {
                let k = (t(i) * 8.0) as usize;
                let f = |s: usize| 220.0 * 2f64.powf(((k * 7 + s * 5) % 36) as f64 / 12.0);
                let accord: f64 = (0..3).map(|s| w(f(s), i) + 0.5 * w(f(s) * 2.0, i) + 0.25 * w(f(s) * 3.0, i)).sum();
                ((accord * 0.15 + b * 0.02) * 32767.0) as i16
            })
            .collect();
        let mut ph = 0.0;
        let parole: Vec<i16> = (0..n)
            .map(|i| {
                ph += (140.0 + 50.0 * (t(i) * 2.3).sin()) / RATE as f64;
                let v: f64 = (1..25).map(|h| (std::f64::consts::TAU * ph * h as f64).sin() / (1.0 + ((h as f64 * 140.0 - 700.0 - 500.0 * (t(i) * 3.1).sin()) / 250.0).powi(2))).sum();
                (v * 0.12 * (t(i) * 12.0).sin().max(0.0) * 32767.0) as i16
            })
            .collect();
        // Deux notes pures à la fois, sur les fréquences mêmes des touches, mais tenues.
        let tenue: Vec<i16> = sine(697.0, 5.0, 0.3).iter().zip(sine(1633.0, 5.0, 0.3)).map(|(a, b)| a + b).collect();
        let mut coupee = signal("A9", RATE);
        coupee.extend(sine(440.0, 1.0, 0.3));
        coupee.extend(signal("#", RATE));
        let mut lente = signal("A9", RATE);
        lente.extend(vec![0; RATE as usize]);
        lente.extend(signal("#", RATE));
        let cas = [("bruit", bruit), ("440", sine(440.0, 5.0, 0.5)), ("697", sine(697.0, 5.0, 0.5)), ("musique", musique), ("parole", parole), ("tenue", tenue), ("A9", signal("A9", RATE)), ("9#", signal("9#", RATE)), ("coupée", coupee), ("lente", lente)];
        for (nom, son) in &cas {
            for seq in ["A9#", "*12#", "AA"] {
                assert_eq!(find(seq, RATE, son), None, "« {nom} » a coupé ({seq})");
            }
        }
    }

    /// Le signal reste reconnu après la compression d'un vrai flux, à bas niveau ou écrasé par un limiteur.
    #[test]
    fn reconnu_apres_compression() {
        let Some(ff) = crate::streaming::find_ffmpeg() else { return };
        let dir = std::env::temp_dir().join(format!("rtone_dtmf_codec_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("a.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let codecs: [&[&str]; 5] = [&["-c:a", "libmp3lame", "-b:a", "64k", "-f", "mp3"], &["-c:a", "libmp3lame", "-b:a", "128k", "-f", "mp3"], &["-c:a", "aac", "-b:a", "64k", "-f", "adts"], &["-c:a", "aac", "-b:a", "128k", "-f", "adts"], &["-c:a", "libopus", "-b:a", "64k", "-f", "ogg"]];
        for seq in ["A9#", "*12#", "11D"] {
            for (niveau, gain) in [("normal", 1.0), ("faible", 0.1), ("limiteur", 3.0)] {
                let mut son: Vec<f64> = sine(440.0, 2.0, 0.4).iter().zip(noise(RATE as usize * 2)).map(|(s, b)| *s as f64 + b * 2000.0).collect();
                let debut = son.len() as f64 / RATE as f64 + 0.02;
                son.extend(signal(seq, RATE).iter().map(|s| *s as f64));
                son.extend(sine(440.0, 1.0, 0.4).iter().map(|s| *s as f64));
                let mut w = hound::WavWriter::create(&wav, spec).unwrap();
                son.iter().map(|s| (s * gain).clamp(-30000.0, 30000.0) as i16).for_each(|s| [s, s].into_iter().for_each(|s| w.write_sample(s).unwrap()));
                w.finalize().unwrap();
                for c in codecs {
                    let out = dir.join("b.bin");
                    let run = |args: &[&str], to: &Path| crate::streaming::ffmpeg_cmd(&ff).args(["-y", "-loglevel", "error"]).args(args).arg(to).output().unwrap();
                    let r = run(&[&["-i", wav.to_str().unwrap()], c].concat(), &out);
                    assert!(r.status.success(), "{c:?} : {}", String::from_utf8_lossy(&r.stderr));
                    let pcm = dir.join("c.raw");
                    run(&["-i", out.to_str().unwrap(), "-f", "s16le", "-ar", "48000", "-ac", "2"], &pcm);
                    let s: Vec<i16> = std::fs::read(&pcm).unwrap().chunks_exact(4).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                    let at = find(seq, RATE, &s).unwrap_or_else(|| panic!("{seq} perdu : {niveau}, {c:?}"));
                    // Le codec peut décaler tout le son de quelques dizaines de ms.
                    println!("{seq} {niveau} {} {} : {:+.0} ms", c[1], c[3], (at - debut) * 1000.0);
                    assert!((-0.03..0.09).contains(&(at - debut)));
                    // Ce qui part à l'antenne ne contient rien du signal, même étalé par le codec.
                    assert!(touches(RATE, &s[..((at - MARGIN) * RATE as f64) as usize]).is_empty());
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
