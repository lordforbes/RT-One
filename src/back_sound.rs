//! Retour casque de RT Link : le son de l'antenne sans la voix de l'animateur, en mono compressé (IMA ADPCM).
//!
//! Le codeur garde son état d'un paquet à l'autre : le remettre à zéro à chaque paquet faisait craquer le son.
//! Chaque paquet porte cet état, donc en perdre un ne dérègle pas la suite.
//! Paquet : `[fréquence u32][échantillons u16][niveau i16][pas u8][0][deux échantillons par octet]`.

use crate::remote::{IMA_INDEX_TABLE, IMA_STEP_TABLE};

/// Fréquence la plus haute envoyée (~200 kbit/s) ; une carte plus rapide est divisée.
const RATE_MAX: u32 = 48_000;

#[derive(Default)]
pub struct Encoder {
    level: i32,
    step: i32,
    /// Trames réunies en un échantillon quand la carte dépasse `RATE_MAX`.
    sum: i64,
    n: u32,
}

impl Encoder {
    /// `pcm` entrelacé sur `ch` canaux, à `rate`. Vide si ce son ne remplit pas un échantillon.
    pub fn packet(&mut self, pcm: &[i16], ch: u16, rate: u32) -> Vec<u8> {
        let (ch, div) = (ch.max(1) as usize, rate.div_ceil(RATE_MAX).max(1));
        let mut out = vec![0u8; 10];
        out.reserve(pcm.len() / ch / 2 + 1);
        out[0..4].copy_from_slice(&(rate / div).to_le_bytes());
        out[6..8].copy_from_slice(&(self.level as i16).to_le_bytes());
        out[8] = self.step as u8;
        let mut count = 0u16;
        for f in pcm.chunks_exact(ch) {
            self.sum += f.iter().map(|s| *s as i64).sum::<i64>();
            self.n += 1;
            if self.n < div {
                continue;
            }
            let s = (self.sum / (self.n as i64 * ch as i64)) as i32;
            (self.sum, self.n) = (0, 0);
            let code = self.code(s);
            if count % 2 == 0 {
                out.push(code);
            } else if let Some(b) = out.last_mut() {
                *b |= code << 4;
            }
            count += 1;
            if count == u16::MAX {
                break;
            }
        }
        out[4..6].copy_from_slice(&count.to_le_bytes());
        if count == 0 {
            out.clear();
        }
        out
    }

    fn code(&mut self, s: i32) -> u8 {
        let step = IMA_STEP_TABLE[self.step as usize];
        let mut left = (s - self.level).abs();
        let (mut code, mut by) = (if s < self.level { 8u8 } else { 0 }, step >> 3);
        for (bit, part) in [(4u8, step), (2, step >> 1), (1, step >> 2)] {
            if left >= part {
                code |= bit;
                left -= part;
                by += part;
            }
        }
        self.level = (if code & 8 != 0 { self.level - by } else { self.level + by }).clamp(-32768, 32767);
        self.step = (self.step + IMA_INDEX_TABLE[code as usize]).clamp(0, 88);
        code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le même décodage que RT Link.
    fn decode(p: &[u8]) -> (u32, Vec<i16>) {
        let n = u16::from_le_bytes([p[4], p[5]]) as usize;
        let (mut l, mut i) = (i16::from_le_bytes([p[6], p[7]]) as i32, p[8] as i32);
        let out = (0..n).map(|k| {
            let c = p[10 + k / 2] >> (k % 2 * 4) & 15;
            let s = IMA_STEP_TABLE[i as usize];
            let by = (s >> 3) + if c & 4 != 0 { s } else { 0 } + if c & 2 != 0 { s >> 1 } else { 0 } + if c & 1 != 0 { s >> 2 } else { 0 };
            l = (if c & 8 != 0 { l - by } else { l + by }).clamp(-32768, 32767);
            i = (i + IMA_INDEX_TABLE[c as usize]).clamp(0, 88);
            l as i16
        });
        (u32::from_le_bytes(p[..4].try_into().unwrap()), out.collect())
    }

    /// Rien de perdu ni ajouté, pas de craquement entre les paquets, à toute fréquence de carte.
    #[test]
    fn retour_propre() {
        for rate in [44_100u32, 48_000, 96_000, 192_000] {
            let mut e = Encoder::default();
            let tone = |t: f64| (t * 440.0 * std::f64::consts::TAU).sin() * 9000.0 + (t * 3100.0 * std::f64::consts::TAU).sin() * 4000.0;
            let (mut got, mut at) = (vec![], 0);
            for _ in 0..200 {
                let pcm: Vec<i16> = (at..at + 480).flat_map(|i| [tone(i as f64 / rate as f64) as i16; 2]).collect();
                at += 480;
                let (r, v) = decode(&e.packet(&pcm, 2, rate));
                assert_eq!(r, rate.min(if rate == 44_100 { 44_100 } else { 48_000 }));
                got.extend(v);
            }
            let div = rate.div_ceil(48_000) as usize;
            assert_eq!(got.len(), 200 * 480 / div);
            let (mut son, mut bruit) = (0.0, 0.0);
            for (k, g) in got.iter().enumerate().skip(1000) {
                let want = (0..div).map(|d| tone((k * div + d) as f64 / rate as f64)).sum::<f64>() / div as f64;
                son += want * want;
                bruit += (want - *g as f64).powi(2);
            }
            let db = 10.0 * (son / bruit).log10();
            assert!(db > 27.0, "{rate} Hz : {db:.1} dB");
        }
    }
}
