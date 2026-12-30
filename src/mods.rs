//! Mod di gioco: cambiano il livello o le regole, valgono su qualsiasi difficoltà.

use crate::chart::{star_rating, Chart, Note};

/// Moltiplicatori di punteggio: modificali qui.
pub const MULT_ONE_FINGER: f32 = 0.80;
pub const MULT_TWO_FINGERS: f32 = 0.90;
pub const MULT_ONE_FINGER_X2: f32 = 0.70;
pub const MULT_TWO_FINGERS_X2: f32 = 0.80;
pub const MULT_SURVIVAL: f32 = 1.10;

/// Vita in Survival: quanto si guadagna o perde a ogni giudizio.
pub const HP_PERFECT: f32 = 0.022;
pub const HP_GOOD: f32 = 0.012;
pub const HP_OK: f32 = -0.005;
pub const HP_MISS: f32 = -0.09;
pub const HP_HOLD_BROKEN: f32 = -0.04;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Mods {
    /// 0 = tasti della difficoltà, 1 = Just One Finger, 2 = Just Two Fingers
    pub fingers: u8,
    /// due tasti per ogni pulsante (si possono alternare sulle ripetizioni)
    pub dual: bool,
    pub auto: bool,
    pub survival: bool,
}

pub struct ModInfo {
    pub name: &'static str,
    pub key: &'static str,
    pub effect: String,
}

impl Mods {
    pub fn mult(&self) -> f32 {
        let mut m = 1.0;
        m *= match (self.fingers, self.dual) {
            (1, false) => MULT_ONE_FINGER,
            (1, true) => MULT_ONE_FINGER_X2,
            (2, false) => MULT_TWO_FINGERS,
            (2, true) => MULT_TWO_FINGERS_X2,
            _ => 1.0,
        };
        if self.survival {
            m *= MULT_SURVIVAL;
        }
        m
    }

    /// Il punteggio finisce in classifica?
    pub fn ranked(&self) -> bool {
        !self.auto
    }

    pub fn any(&self) -> bool {
        self.fingers != 0 || self.auto || self.survival
    }

    /// Le mod nell'ordine dei pulsanti.
    pub fn list() -> [ModInfo; 6] {
        let p = |m: f32| format!("punti x{m:.2}");
        [
            ModInfo { name: "1 Finger", key: "1", effect: p(MULT_ONE_FINGER) },
            ModInfo { name: "1 Finger x2", key: "2", effect: p(MULT_ONE_FINGER_X2) },
            ModInfo { name: "2 Fingers", key: "3", effect: p(MULT_TWO_FINGERS) },
            ModInfo { name: "2 Fingers x2", key: "4", effect: p(MULT_TWO_FINGERS_X2) },
            ModInfo { name: "Survival", key: "S", effect: p(MULT_SURVIVAL) },
            ModInfo { name: "Auto", key: "A", effect: "non salva".into() },
        ]
    }

    pub fn is_on(&self, i: usize) -> bool {
        match i {
            0 => self.fingers == 1 && !self.dual,
            1 => self.fingers == 1 && self.dual,
            2 => self.fingers == 2 && !self.dual,
            3 => self.fingers == 2 && self.dual,
            4 => self.survival,
            _ => self.auto,
        }
    }

    pub fn toggle(&mut self, i: usize) {
        match i {
            0..=3 => {
                if self.is_on(i) {
                    self.fingers = 0;
                    self.dual = false;
                } else {
                    self.fingers = 1 + (i as u8) / 2;
                    self.dual = i % 2 == 1;
                }
            }
            4 => self.survival = !self.survival,
            _ => self.auto = !self.auto,
        }
    }

    pub fn short(&self) -> String {
        let mut v = Vec::new();
        match (self.fingers, self.dual) {
            (1, false) => v.push("1 FINGER"),
            (1, true) => v.push("1 FINGER x2"),
            (2, false) => v.push("2 FINGERS"),
            (2, true) => v.push("2 FINGERS x2"),
            _ => {}
        }
        if self.survival {
            v.push("SURVIVAL");
        }
        if self.auto {
            v.push("AUTO");
        }
        v.join(" + ")
    }

    pub fn parse(s: &str) -> Mods {
        let mut m = Mods::default();
        for p in s.split(|c| c == '+' || c == ',') {
            match p.trim().to_lowercase().as_str() {
                "1" | "1 finger" => m.fingers = 1,
                "2" | "2 fingers" => m.fingers = 2,
                "1x2" | "1 finger x2" => (m.fingers, m.dual) = (1, true),
                "2x2" | "2 fingers x2" => (m.fingers, m.dual) = (2, true),
                "s" | "survival" => m.survival = true,
                "a" | "auto" => m.auto = true,
                _ => {}
            }
        }
        m
    }
}

/// Tasti → corsie per un livello a `keys` corsie (già trasformato da `apply`).
pub fn bindings(set: &crate::store::Settings, keys: usize, m: Mods) -> Vec<(String, usize)> {
    let pick = |id: usize, lane: &dyn Fn(usize) -> usize| -> Vec<(String, usize)> {
        set.keys(id).iter().enumerate().map(|(i, k)| (k.clone(), lane(i))).collect()
    };
    let mut b = match (m.fingers, m.dual, keys) {
        (1, false, _) => pick(1, &|_| 0),
        (1, true, _) => pick(5, &|_| 0),
        (2, true, 2) => pick(6, &|i| i / 2),
        _ => pick(keys, &|i| i),
    };
    if keys == 2 && !m.dual && !b.iter().any(|x| x.0 == "SPACE") {
        // con due tasti anche SPAZIO vale come tasto blu, come nella versione originale
        b.push(("SPACE".into(), 0));
    }
    b
}

/// Nomi dei tasti di ogni corsia, per lo schermo ("D/F").
pub fn lane_labels(b: &[(String, usize)], keys: usize) -> Vec<String> {
    (0..keys)
        .map(|l| {
            let v: Vec<&str> = b.iter().filter(|x| x.1 == l && !(keys == 2 && x.0 == "SPACE" && b.iter().filter(|y| y.1 == l).count() > 1)).map(|x| x.0.as_str()).collect();
            v.join("/")
        })
        .collect()
}

/// Livello giocato con meno tasti: le corsie si fondono.
/// La distanza comoda tra due note della stessa corsia non vale più:
/// ciò che prima era su due dita diventa un "jack" su un dito solo.
pub fn apply(c: &Chart, m: Mods) -> Chart {
    let k = c.keys;
    let target = match m.fingers {
        1 => 1,
        2 => k.min(2),
        _ => k,
    };
    if target == k {
        return c.clone();
    }
    let mut out: Vec<Note> = Vec::with_capacity(c.notes.len());
    let mut last = 1u8;
    let mut i = 0;
    while i < c.notes.len() {
        let t = c.notes[i].t;
        let mut j = i;
        while j < c.notes.len() && c.notes[j].t == t {
            j += 1;
        }
        let mut group: Vec<Note> = c.notes[i..j].to_vec();
        // le corsie laterali prima: la centrale va dove resta posto
        group.sort_by_key(|n| (k == 3 && n.lane == 1) as u8);
        let first = out.len();
        for n in group {
            let lane = if target == 1 {
                0
            } else if k == 4 {
                n.lane / 2
            } else {
                match n.lane {
                    0 => 0,
                    2 => 1,
                    _ => {
                        // centrale: dall'altra parte rispetto a prima, così le due dita si alternano
                        let used = |l: u8| out[first..].iter().any(|x| x.lane == l);
                        if used(0) {
                            1
                        } else if used(1) {
                            0
                        } else {
                            1 - last
                        }
                    }
                }
            };
            match out[first..].iter_mut().find(|x| x.lane == lane) {
                Some(x) => {
                    x.len = x.len.max(n.len);
                    x.impact |= n.impact;
                }
                None => out.push(Note { lane, ..n }),
            }
        }
        if let Some(x) = out.last() {
            last = x.lane;
        }
        i = j;
    }
    // colpi vicinissimi, nati per corsie diverse: su una sola diventano una nota
    let min = if m.dual { 0.045 } else { 0.066 };
    let mut prev = vec![(f64::MIN, false); target];
    out.retain(|n| {
        let p = &mut prev[n.lane as usize];
        let keep = n.t - p.0 >= min || n.impact && !p.1;
        if keep {
            *p = (n.t, n.impact);
        }
        keep
    });
    // una nota tenuta non può coprire la nota successiva sulla stessa corsia
    for l in 0..target as u8 {
        let idx: Vec<usize> = (0..out.len()).filter(|&i| out[i].lane == l).collect();
        for w in idx.windows(2) {
            let (a, b) = (w[0], w[1]);
            if out[a].len > 0.0 && out[a].t + out[a].len > out[b].t - 0.15 {
                let len = out[b].t - 0.18 - out[a].t;
                out[a].len = if len >= 0.25 { len } else { 0.0 };
            }
        }
    }
    let stars = star_rating(&out, target);
    Chart { diff: c.diff, keys: target, stars, notes: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::SongMap;

    /// Tutte le mappe salvate, tutte le difficoltà: corsie valide, niente note doppie,
    /// nessuna nota tenuta che copre la successiva.
    #[test]
    fn fingers_on_every_map() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("maps");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let Some(m) = SongMap::load(&e.path()) else { continue };
            for c in &m.charts {
                for f in [1u8, 2] {
                    let o = apply(c, Mods { fingers: f, ..Default::default() });
                    assert_eq!(o.keys, if f == 1 { 1 } else { c.keys.min(2) });
                    for l in 0..o.keys as u8 {
                        let v: Vec<&Note> = o.notes.iter().filter(|x| x.lane == l).collect();
                        for w in v.windows(2) {
                            assert!(w[1].t > w[0].t, "doppione");
                            assert!(w[0].len == 0.0 || w[0].t + w[0].len < w[1].t - 0.1, "tenuta sovrapposta");
                        }
                    }
                    if f == 1 {
                        println!("{:<7} {:.2} -> 1 dito {:.2}   note {} -> {}", c.diff.name(), c.stars, o.stars, c.notes.len(), o.notes.len());
                    }
                    n += 1;
                }
            }
        }
        assert!(n > 0);
    }
}
