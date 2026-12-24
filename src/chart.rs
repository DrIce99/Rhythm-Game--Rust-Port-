//! Generatore di livelli: dalla lista di eventi musicali a cinque difficoltà in stile osu!.
//!
//! Le difficoltà non sono la stessa mappa con note tolte a caso: ognuna sceglie
//! gli eventi più importanti per il proprio "budget" di note, battuta per battuta,
//! e cambia tasti, spaziature, accordi e note tenute.

use crate::analysis::{Analysis, Drop, Event, Layer};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

pub const MAP_VERSION: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Diff {
    Easy,
    Normal,
    Hard,
    Insane,
    Expert,
}

impl Diff {
    pub const ALL: [Diff; 5] = [Diff::Easy, Diff::Normal, Diff::Hard, Diff::Insane, Diff::Expert];

    pub fn name(self) -> &'static str {
        match self {
            Diff::Easy => "Easy",
            Diff::Normal => "Normal",
            Diff::Hard => "Hard",
            Diff::Insane => "Insane",
            Diff::Expert => "Expert",
        }
    }

    pub fn keys(self) -> usize {
        match self {
            Diff::Easy => 2,
            Diff::Normal => 3,
            _ => 4,
        }
    }

    /// Finestre di giudizio in secondi: PERFECT, GOOD, OK.
    pub fn windows(self) -> (f64, f64, f64) {
        match self {
            Diff::Easy => (0.050, 0.095, 0.140),
            Diff::Normal => (0.044, 0.084, 0.125),
            Diff::Hard => (0.038, 0.073, 0.110),
            Diff::Insane => (0.033, 0.064, 0.098),
            Diff::Expert => (0.029, 0.056, 0.088),
        }
    }

    /// Secondi di anticipo con cui la nota compare, a velocità 1.0.
    pub fn approach(self) -> f64 {
        match self {
            Diff::Easy => 1.50,
            Diff::Normal => 1.30,
            Diff::Hard => 1.12,
            Diff::Insane => 0.98,
            Diff::Expert => 0.88,
        }
    }
}

struct Rules {
    /// note al secondo: zone calme, zone piene
    nps: (f32, f32),
    min_gap: f64,
    jack: f64,
    /// pesi di kick, snare, hat, lead
    w: [f32; 4],
    /// soglia minima di importanza
    floor: f32,
    /// quota massima di accordi e distanza minima attorno a un accordo
    chords: f32,
    chord_gap: f64,
    /// penalità di ottavi, sedicesimi, terzine, fuori griglia
    sub_pen: [f32; 5],
    /// durata minima delle note tenute (in battiti); None = le altre note possono sovrapporsi
    hold_min: f64,
    hold_overlap: bool,
}

fn rules(d: Diff) -> Rules {
    match d {
        Diff::Easy => Rules {
            nps: (0.9, 1.7),
            min_gap: 0.37,
            jack: 0.0,
            w: [1.0, 1.0, 0.0, 1.15],
            floor: 0.55,
            chords: 0.0,
            chord_gap: 9.0,
            sub_pen: [0.45, 0.0, -9.0, -0.5, -0.6],
            hold_min: 1.5,
            hold_overlap: false,
        },
        Diff::Normal => Rules {
            nps: (1.5, 2.8),
            min_gap: 0.19,
            jack: 0.30,
            w: [1.0, 1.0, 0.15, 1.22],
            floor: 0.48,
            chords: 0.05,
            chord_gap: 0.38,
            sub_pen: [0.30, 0.10, -0.55, -0.15, -0.35],
            hold_min: 1.0,
            hold_overlap: false,
        },
        Diff::Hard => Rules {
            nps: (2.3, 4.4),
            min_gap: 0.125,
            jack: 0.24,
            w: [1.0, 1.0, 0.35, 1.22],
            floor: 0.42,
            chords: 0.12,
            chord_gap: 0.19,
            sub_pen: [0.2, 0.10, -0.12, 0.0, -0.12],
            hold_min: 1.0,
            hold_overlap: true,
        },
        Diff::Insane => Rules {
            nps: (3.3, 6.4),
            min_gap: 0.092,
            jack: 0.195,
            w: [1.0, 1.0, 0.5, 1.2],
            floor: 0.36,
            chords: 0.20,
            chord_gap: 0.125,
            sub_pen: [0.12, 0.06, 0.0, 0.0, -0.04],
            hold_min: 0.75,
            hold_overlap: true,
        },
        Diff::Expert => Rules {
            nps: (4.4, 9.0),
            min_gap: 0.066,
            jack: 0.165,
            w: [1.0, 1.0, 0.65, 1.18],
            floor: 0.28,
            chords: 0.28,
            chord_gap: 0.095,
            sub_pen: [0.08, 0.04, 0.0, 0.0, 0.0],
            hold_min: 0.75,
            hold_overlap: true,
        },
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Note {
    /// secondi
    pub t: f64,
    pub lane: u8,
    /// durata in secondi, 0 = nota singola
    #[serde(default)]
    pub len: f64,
    /// 0 kick, 1 snare, 2 hat, 3 melodia
    pub layer: u8,
    /// nota "da impatto": apertura di un drop o ripartenza
    #[serde(default)]
    pub impact: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Chart {
    pub diff: Diff,
    pub keys: usize,
    pub stars: f32,
    pub notes: Vec<Note>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DropInfo {
    pub start: f64,
    pub end: f64,
    pub power: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SongMap {
    pub version: u32,
    pub duration: f64,
    pub bpm: f64,
    pub beats: Vec<f64>,
    pub downbeat: usize,
    pub energy: Vec<f32>,
    pub drops: Vec<DropInfo>,
    pub impacts: Vec<f64>,
    /// pause dentro i drop: [inizio, ripartenza]
    #[serde(default)]
    pub breaks: Vec<[f64; 2]>,
    /// punto da cui far partire l'anteprima
    pub preview: f64,
    pub charts: Vec<Chart>,
}

impl SongMap {
    pub fn load(path: &Path) -> Option<SongMap> {
        let m: SongMap = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        (m.version == MAP_VERSION && !m.charts.is_empty()).then_some(m)
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let s = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(path, s).map_err(|e| format!("Non riesco a salvare il livello: {e}"))
    }
}

fn round3(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

pub fn build(a: &Analysis) -> SongMap {
    let charts = Diff::ALL.iter().map(|&d| build_chart(a, d)).collect();
    // anteprima: poco prima del drop più potente
    let preview = a
        .drops
        .iter()
        .max_by(|x, y| x.power.total_cmp(&y.power))
        .map(|d| (d.start - 6.0).max(0.0))
        .unwrap_or(a.duration * 0.35);
    SongMap {
        version: MAP_VERSION,
        duration: a.duration,
        bpm: (a.bpm() * 100.0).round() / 100.0,
        beats: a.beats.iter().map(|x| round3(*x)).collect(),
        downbeat: a.downbeat,
        energy: a.energy.iter().map(|x| (x * 1000.0).round() / 1000.0).collect(),
        drops: a.drops.iter().map(|d| DropInfo { start: round3(d.start), end: round3(d.end), power: d.power }).collect(),
        impacts: a.impacts.iter().map(|x| round3(*x)).collect(),
        breaks: a.breaks.iter().map(|b| [round3(b.0), round3(b.1)]).collect(),
        preview: round3(preview),
        charts,
    }
}

fn in_drop(drops: &[Drop], t: f64) -> bool {
    drops.iter().any(|d| t >= d.start - 0.02 && t < d.end)
}

#[derive(Clone)]
struct Pick {
    e: Event,
    sal: f32,
    role: Layer,
    /// secondo strato più forte, per gli accordi
    second: Option<(Layer, f32)>,
    impact: bool,
}

fn role_of(e: &Event, w: &[f32; 4], focus: f32) -> (f32, Layer, Option<(Layer, f32)>) {
    let mut v = [
        (e.kick * w[0], Layer::Kick),
        (e.snare * w[1], Layer::Snare),
        (e.hat * w[2], Layer::Hat),
        (e.lead * w[3] * focus, Layer::Lead),
    ];
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    (v[0].0 + 0.2 * (v[1].0 + v[2].0), v[0].1, Some((v[1].1, v[1].0)))
}

fn build_chart(a: &Analysis, d: Diff) -> Chart {
    let r = rules(d);
    let keys = d.keys();
    let nb = a.beats.len();
    if nb < 8 || a.events.is_empty() {
        return Chart { diff: d, keys, stars: 0.0, notes: vec![] };
    }
    let bar_of = |beat: f64| ((beat - a.downbeat as f64) / 4.0).floor() as i64;

    // ── 1. cosa domina in ogni battuta: batteria o melodia? ──
    let mut dom: HashMap<i64, (f32, f32)> = HashMap::new();
    for e in &a.events {
        let x = dom.entry(bar_of(e.beat)).or_default();
        x.0 += e.kick.max(e.snare).powi(2);
        x.1 += e.lead.powi(2);
    }
    let focus = |bar: i64| -> f32 {
        // media su tre battute: la mappa segue uno strumento per frasi, non a singhiozzo
        let (mut dr, mut ld) = (0.0, 0.0);
        for b in bar - 1..=bar + 1 {
            if let Some(x) = dom.get(&b) {
                dr += x.0;
                ld += x.1;
            }
        }
        let share = ld / (dr + ld + 0.01);
        0.88 + 0.5 * (share - 0.25).clamp(0.0, 0.6)
    };

    // ── frasi "libere": voce, parlato o synth volutamente fuori tempo ──
    // Nell'elettronica la batteria è quantizzata: un attacco forte fuori griglia
    // è quasi sempre voce, chop o synth, anche se "suona" come un rullante.
    let strength = |e: &Event| e.lead.max(e.snare).max(0.8 * e.kick).max(0.6 * e.hat);
    let mut offg: HashMap<i64, (f32, f32)> = HashMap::new();
    for e in &a.events {
        let v = strength(e);
        if v > 0.6 {
            let x = offg.entry(bar_of(e.beat)).or_default();
            x.1 += v;
            if e.sub == 4 {
                x.0 += v;
            }
        }
    }
    let frac = |bar: i64| -> Option<f32> {
        let (mut o, mut t) = (0.0, 0.0);
        for b in bar - 1..=bar + 1 {
            if let Some(x) = offg.get(&b) {
                let w = if b == bar { 1.0 } else { 0.5 };
                o += x.0 * w;
                t += x.1 * w;
            }
        }
        (t >= 2.0).then(|| o / t)
    };
    // quanto è "fuori griglia" questo brano di solito: si cercano le frasi che lo sono più del normale
    let typical = {
        let mut v: Vec<f32> = offg.keys().filter_map(|&b| frac(b)).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.get(v.len() / 2).copied().unwrap_or(0.2)
    };
    let free = |bar: i64| -> f32 {
        let Some(f) = frac(bar) else { return 0.0 };
        ((f - typical.max(0.12) - 0.06) / 0.2).max((f - 0.55) / 0.2).clamp(0.0, 1.0)
    };

    // ── 2. importanza di ogni evento ──
    let mut picks: Vec<Pick> = a
        .events
        .iter()
        .map(|e| {
            let bar = bar_of(e.beat);
            let fr = free(bar);
            let (mut s, mut role, mut second) = role_of(e, &r.w, focus(bar) + 0.25 * fr);
            if e.sub == 4 {
                // fuori griglia = parte melodica o parlata
                s = s.max(strength(e) * r.w[3] * (focus(bar) + 0.25 * fr));
                role = Layer::Lead;
                second = None;
            }
            let pen = r.sub_pen[e.sub as usize];
            // in una frase libera la griglia conta poco: niente premio al battito, niente multa al fuori tempo
            s += if e.sub == 4 { pen * (1.0 - fr) + 0.15 * fr } else if e.sub == 0 { pen * (1.0 - 0.7 * fr) } else { pen };
            let on_one = e.sub == 0 && (e.beat.round() as i64 - a.downbeat as i64).rem_euclid(4) == 0;
            if on_one {
                s += 0.12 * (1.0 - fr);
            }
            Pick { e: e.clone(), sal: s, role, second, impact: false }
        })
        .collect();

    // Le frasi si ripetono: se lo stesso punto è importante anche 2 o 4 battute
    // più in là, lo è anche qui. Così i pattern tornano quando torna la musica.
    let slot = |e: &Event| {
        let b = bar_of(e.beat);
        (b, ((e.beat - a.downbeat as f64 - 4.0 * b as f64) * 12.0).round() as i64)
    };
    let table: HashMap<(i64, i64), f32> = picks.iter().map(|p| (slot(&p.e), p.sal)).collect();
    for p in picks.iter_mut() {
        let (b, q) = slot(&p.e);
        let mut s = 0.0;
        let mut n = 0.0;
        for k in [-4, -2, 2, 4] {
            if dom.contains_key(&(b + k)) {
                s += table.get(&(b + k, q)).copied().unwrap_or(0.0);
                n += 1.0;
            }
        }
        if n > 0.0 {
            p.sal = 0.82 * p.sal + 0.18 * s / n;
        }
    }

    // ── 3. scelta battuta per battuta, entro il budget ──
    let bars: Vec<i64> = {
        let mut v: Vec<i64> = dom.keys().copied().collect();
        v.sort();
        v
    };
    let impacts: Vec<f64> = a.drops.iter().map(|x| x.start).chain(a.impacts.iter().copied()).collect();
    let mut chosen: Vec<Pick> = Vec::new();
    // prima di tutto gli impatti: ci sono sempre
    let mut made: Vec<Event> = Vec::new();
    for &t in &impacts {
        if !a.events.iter().any(|e| (e.time - t).abs() < 0.07) {
            let b = a.beats.partition_point(|x| *x < t - 0.01);
            made.push(Event { time: t, beat: b as f64, sub: 0, kick: 1.2, snare: 0.0, hat: 0.0, lead: 0.5, pitch: -1.0, sustain: 0.0 });
        }
    }
    for &t in &impacts {
        let found = picks.iter().filter(|p| (p.e.time - t).abs() < 0.07).min_by(|x, y| (x.e.time - t).abs().total_cmp(&(y.e.time - t).abs()));
        let mut p = match found {
            Some(p) => p.clone(),
            None => {
                let e = made.iter().find(|e| (e.time - t).abs() < 1e-6).unwrap();
                Pick { e: e.clone(), sal: 3.0, role: Layer::Kick, second: None, impact: true }
            }
        };
        p.impact = true;
        p.sal = 9.0;
        chosen.push(p);
    }
    let breath = (r.min_gap * 1.6).clamp(0.16, 0.45);
    let mut taken: Vec<f64> = chosen.iter().map(|p| p.e.time).collect();
    taken.sort_by(|x, y| x.total_cmp(y));
    let mut by_bar: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, p) in picks.iter().enumerate() {
        by_bar.entry(bar_of(p.e.beat)).or_default().push(i);
    }
    // ── frasi ripetute: ogni battuta cerca una battuta precedente con la stessa musica ──
    // (stesse posizioni, stessi suoni, stessa melodia anche trasposta). Se la trova,
    // ne copia le note scelte e, più sotto, anche i tasti: il pattern si riconosce.
    let slot_of = |e: &Event| -> i64 {
        let b = bar_of(e.beat);
        ((e.beat - a.downbeat as f64 - 4.0 * b as f64) * 12.0).round() as i64
    };
    // impronta di ogni battuta, uguale per tutte le difficoltà:
    // ritmo per strumento (48 posizioni x cassa, rullante, hat, melodia) + note della melodia
    let mut fp: HashMap<i64, (Vec<f32>, [f32; 12])> = HashMap::new();
    for e in &a.events {
        let b = bar_of(e.beat);
        let x = fp.entry(b).or_insert_with(|| (vec![0.0; 48 * 4], [0.0; 12]));
        let sl = slot_of(e).clamp(0, 47) as usize;
        for (k, v) in [e.kick, e.snare, e.hat * 0.6, e.lead].iter().enumerate() {
            x.0[sl * 4 + k] += v;
            for d in [sl.wrapping_sub(1), sl + 1] {
                if d < 48 {
                    x.0[d * 4 + k] += 0.4 * v;
                }
            }
        }
        if e.pitch >= 0.0 {
            x.1[(e.pitch.round() as usize) % 12] += e.lead;
        }
    }
    let cos = |x: &[f32], y: &[f32]| {
        let (mut p, mut a2, mut b2) = (0.0, 0.0, 0.0);
        for (u, v) in x.iter().zip(y) {
            p += u * v;
            a2 += u * u;
            b2 += v * v;
        }
        if a2 < 1e-6 || b2 < 1e-6 { 0.0 } else { p / (a2 * b2).sqrt() }
    };
    let same = |x: i64, y: i64| -> f32 {
        let (Some(p), Some(q)) = (fp.get(&x), fp.get(&y)) else { return 0.0 };
        let r = cos(&p.0, &q.0);
        let (np, nq) = (p.1.iter().sum::<f32>(), q.1.iter().sum::<f32>());
        // la stessa melodia anche trasposta: si prova ogni spostamento di semitoni
        let c = if np < 0.8 || nq < 0.8 {
            if (np < 0.8) == (nq < 0.8) { 1.0 } else { 0.5 }
        } else {
            (0..12)
                .map(|k| {
                    let rolled: Vec<f32> = (0..12).map(|i| q.1[(i + k) % 12]).collect();
                    cos(&p.1, &rolled)
                })
                .fold(0.0, f32::max)
        };
        if c < 0.78 { 0.0 } else { r }
    };
    let mut tmpl: HashMap<i64, i64> = HashMap::new();
    for (k, &b) in bars.iter().enumerate() {
        if fp.get(&b).map(|x| x.0.iter().sum::<f32>() < 2.0).unwrap_or(true) {
            continue;
        }
        let mut best = (0.0f32, None);
        for &c in bars[k.saturating_sub(96)..k].iter().rev() {
            let s = same(b, c);
            if s > best.0 + 0.01 {
                best = (s, Some(c));
            }
        }
        if let (s, Some(c)) = best {
            if s >= 0.84 {
                // si punta all'originale, così tutte le ripetizioni seguono la stessa
                tmpl.insert(b, *tmpl.get(&c).unwrap_or(&c));
            }
        }
    }
    // tempo di una posizione in battiti (interpolando la griglia)
    let time_at = |beat: f64| -> f64 {
        let i = (beat.floor().max(0.0) as usize).min(nb - 2);
        a.beats[i] + (beat - i as f64) * (a.beats[i + 1] - a.beats[i])
    };
    let mut sel_slots: HashMap<i64, Vec<Pick>> = HashMap::new();
    for &bar in &bars {
        let idx = &by_bar[&bar];
        let b0 = (bar * 4 + a.downbeat as i64).clamp(0, nb as i64 - 1) as usize;
        let b1 = (b0 + 4).min(nb - 1);
        let dur = (a.beats[b1] - a.beats[b0]).max(0.5);
        let en = a.energy[b0..=b1].iter().sum::<f32>() / (b1 - b0 + 1) as f32;
        let mid = (a.beats[b0] + a.beats[b1]) / 2.0;
        let paused = a.breaks.iter().any(|b| mid >= b.0 && mid < b.1);
        let en = if in_drop(&a.drops, mid) && !paused { 1.0f32.min(0.55 + 0.45 * en) } else { en * 0.72 };
        let budget = ((r.nps.0 + (r.nps.1 - r.nps.0) * en) * dur as f32).round() as usize;
        let mut order = idx.clone();
        order.sort_by(|&x, &y| picks[y].sal.total_cmp(&picks[x].sal));
        let mut left = budget.max(1);
        let tpl = tmpl.get(&bar).and_then(|t| sel_slots.get(t).map(|v| (*t, v.clone())));
        let mut cand: Vec<Pick> = order.iter().map(|&i| picks[i].clone()).collect();
        if let Some((tb, v)) = &tpl {
            // ripetizione: le stesse note della prima volta, né più né meno. Se qui manca
            // l'evento corrispondente, la nota si ricostruisce da quella originale.
            let mut out = Vec::new();
            for tp in v {
                let s0 = slot_of(&tp.e);
                // stessa posizione esatta, e a non più di 12 ms da dove cadeva la prima volta
                let want_t = time_at(tp.e.beat + 4.0 * (bar - tb) as f64);
                let found = cand.iter().filter(|p| slot_of(&p.e) == s0 && (p.e.time - want_t).abs() < 0.012).min_by_key(|p| (p.role != tp.role) as i32);
                out.push(match found {
                    Some(p) => p.clone(),
                    None => {
                        let mut e = tp.e.clone();
                        e.beat += 4.0 * (bar - tb) as f64;
                        e.time = time_at(e.beat);
                        Pick { e, ..tp.clone() }
                    }
                });
            }
            cand = out;
            left = v.len().max(1);
        }
        let mut got = Vec::new();
        for p in &cand {
            if left == 0 || (tpl.is_none() && p.sal < r.floor) {
                break;
            }
            let t = p.e.time;
            let k = taken.partition_point(|x| *x < t);
            let okl = k == 0 || t - taken[k - 1] >= r.min_gap - 0.002;
            let okr = k >= taken.len() || taken[k] - t >= r.min_gap - 0.002;
            if !okl || !okr {
                continue;
            }
            // un respiro prima di ogni impatto: il vuoto rende il botto più grosso
            if impacts.iter().any(|&x| t < x && x - t < breath) {
                continue;
            }
            taken.insert(k, t);
            chosen.push(p.clone());
            got.push(p.clone());
            left -= 1;
        }
        sel_slots.insert(bar, got);
    }
    chosen.sort_by(|x, y| x.e.time.total_cmp(&y.e.time));

    // ── 4. corsie, accordi, note tenute ──
    let max_chords = (chosen.len() as f32 * r.chords) as usize;
    let chord_ok: Vec<bool> = {
        let mut cand: Vec<(f32, usize)> = Vec::new();
        for (i, p) in chosen.iter().enumerate() {
            let Some((l2, s2)) = p.second else { continue };
            let before = if i > 0 { p.e.time - chosen[i - 1].e.time } else { 9.0 };
            let after = chosen.get(i + 1).map(|n| n.e.time - p.e.time).unwrap_or(9.0);
            if p.impact || before < r.chord_gap || after < r.chord_gap || l2 == Layer::Hat && d != Diff::Expert {
                continue;
            }
            // servono davvero due suoni forti insieme, di solito nel drop
            let bonus = if in_drop(&a.drops, p.e.time) { 0.25 } else { -0.1 } + if p.e.sub == 0 { 0.15 } else { 0.0 };
            if s2 > 0.5 {
                cand.push((s2 + bonus, i));
            }
        }
        cand.sort_by(|x, y| y.0.total_cmp(&x.0));
        let mut v = vec![false; chosen.len()];
        for &(_, i) in cand.iter().take(max_chords) {
            v[i] = true;
        }
        v
    };

    let k = keys as i32;
    let mut last_in = vec![-9.0f64; keys];
    let mut busy = vec![-9.0f64; keys]; // fine della nota tenuta
    let mut last_lead: Option<(f64, f32, i32)> = None;
    let mut zig = 1i32;
    let mut last_lane = 0i32;
    let mut notes: Vec<Note> = Vec::new();
    // tasti usati in ogni battuta: (posizione, tasto, secondo tasto dell'accordo)
    let mut lane_rec: HashMap<i64, Vec<(i64, i32, Option<i32>)>> = HashMap::new();
    for (i, p) in chosen.iter().enumerate() {
        let (bar, slot) = (bar_of(p.e.beat), slot_of(&p.e));
        let copy = tmpl
            .get(&bar)
            .and_then(|t| lane_rec.get(t))
            .and_then(|v| v.iter().filter(|x| (x.0 - slot).abs() <= 1).min_by_key(|x| (x.0 - slot).abs()).copied());
        let t = p.e.time;
        let layer = p.role as u8;
        if p.impact {
            for b in busy.iter().enumerate() {
                if *b.1 > t - 0.1 {
                    // chiudi eventuali note tenute prima del botto
                    if let Some(n) = notes.iter_mut().rev().find(|n| n.lane as usize == b.0 && n.len > 0.0) {
                        n.len = (t - 0.18 - n.t).max(0.0);
                        if n.len < 0.25 {
                            n.len = 0.0;
                        }
                    }
                }
            }
            // il "muro": tutte le corsie insieme (Easy e Normal comprese)
            for l in 0..keys {
                notes.push(Note { t: round3(t), lane: l as u8, len: 0.0, layer, impact: true });
                last_in[l] = t;
                busy[l] = t;
            }
            last_lead = None;
            continue;
        }
        // corsia ideale in base al ruolo
        let pref = |role: Layer, last_lead: &Option<(f64, f32, i32)>, zig: &mut i32| -> i32 {
            match role {
                Layer::Kick => if k == 4 { 1 } else { 0 },
                Layer::Snare => if k == 4 { 2 } else { k - 1 },
                Layer::Hat => if last_lane * 2 < k { k - 1 } else { 0 },
                Layer::Lead => match last_lead {
                    Some((lt, lp, ll)) if t - lt < 1.4 => {
                        // la melodia sale → si va a destra; scende → a sinistra
                        let dp = if p.e.pitch >= 0.0 && *lp >= 0.0 { p.e.pitch - lp } else { 0.0 };
                        let step = if dp.abs() < 0.5 {
                            if t - lt > 0.30 { 0 } else { *zig }
                        } else if dp.abs() >= 6.0 && k > 2 {
                            2 * dp.signum() as i32
                        } else {
                            dp.signum() as i32
                        };
                        let mut l = ll + step;
                        if l < 0 || l >= k {
                            *zig = -*zig;
                            l = (ll - step.signum()).clamp(0, k - 1);
                        }
                        l
                    }
                    _ => {
                        if p.e.pitch >= 0.0 {
                            (((p.e.pitch - 8.0) / 28.0).clamp(0.0, 0.999) * k as f32) as i32
                        } else {
                            k / 2
                        }
                    }
                },
            }
        };
        let choose = |want: i32, avoid: Option<i32>, last_in: &[f64], busy: &[f64]| -> Option<i32> {
            let mut best: Option<(f32, i32)> = None;
            for l in 0..k {
                if Some(l) == avoid || busy[l as usize] > t - 0.10 {
                    continue;
                }
                let dt = t - last_in[l as usize];
                let mut c = (l - want).abs() as f32;
                if dt < r.jack {
                    c += 6.0 * (1.0 - (dt / r.jack) as f32) + 2.5;
                } else if dt < r.jack * 1.8 {
                    c += 0.4;
                }
                // stessa mano con l'altra nota tenuta: meglio la mano libera
                if k == 4 {
                    let mate = l ^ 1;
                    if busy[mate as usize] > t {
                        c += 0.8;
                    }
                }
                if best.map(|b| c < b.0).unwrap_or(true) {
                    best = Some((c, l));
                }
            }
            best.map(|b| b.1)
        };
        let want = pref(p.role, &last_lead, &mut zig);
        let free = |l: i32, last_in: &[f64], busy: &[f64]| busy[l as usize] <= t - 0.10 && t - last_in[l as usize] >= r.jack * 0.85;
        // il pattern conta più della lunghezza di una nota tenuta: se ne blocca la copia, si accorcia
        if let Some((_, l, _)) = copy {
            if l < k && busy[l as usize] > t - 0.10 {
                // solo la nota tenuta che copre davvero questo punto, e solo per accorciarla
                if let Some(n) = notes.iter_mut().rev().find(|n| n.lane as i32 == l && n.len > 0.0 && n.t < t - 0.35 && n.t + n.len > t - 0.10) {
                    let len = (t - 0.20 - n.t).min(n.len);
                    n.len = if len >= 0.25 { round3(len) } else { 0.0 };
                    busy[l as usize] = n.t + n.len;
                    last_in[l as usize] = n.t + n.len;
                }
            }
        }
        let lane = match copy {
            // stessa musica di prima: stesso tasto, se le dita ci arrivano comodamente
            Some((_, l, _)) if l < k && free(l, &last_in, &busy) => l,
            Some((_, l, _)) if l < k => match choose(l, None, &last_in, &busy) {
                Some(x) => x,
                None => continue,
            },
            _ => match choose(want, None, &last_in, &busy) {
                Some(x) => x,
                None => continue,
            },
        };

        // nota tenuta: il suono resta, e nel frattempo la melodia non riattacca
        let mut len = 0.0;
        let next = chosen.get(i + 1);
        let bi = (p.e.beat.floor().max(0.0) as usize).min(nb - 2);
        let per = a.beats[bi + 1] - a.beats[bi];
        if p.e.lead > 0.45 && p.e.sustain >= r.hold_min * per * 0.92 {
            let mut max = p.e.sustain.min(4.0 * per);
            if let Some(q) = chosen[i + 1..].iter().take_while(|q| q.e.time < t + max).find(|q| q.impact || (q.role == Layer::Lead && q.e.lead > 0.55)) {
                max = max.min(q.e.time - t - if q.impact { 0.25 } else { 0.5 * per });
            }
            if !r.hold_overlap {
                if let Some(n) = next {
                    max = max.min(n.e.time - t - 0.5 * per);
                }
            }
            let q = (max / per * 2.0 + 0.1).floor() / 2.0;
            let holding = busy.iter().filter(|b| **b > t).count();
            if q >= r.hold_min.max(0.75) && holding == 0 {
                len = q * per;
            }
        }
        notes.push(Note { t: round3(t), lane: lane as u8, len: round3(len), layer, impact: false });
        last_in[lane as usize] = t + len;
        if len > 0.0 {
            busy[lane as usize] = t + len;
        }
        let mut second = None;
        // accordo: nella ripetizione c'è se e solo se c'era la prima volta
        let chord = match copy {
            Some((_, _, s)) => s.is_some() && p.second.is_some(),
            None => chord_ok[i],
        };
        if chord {
            let (l2, _) = p.second.unwrap();
            let w2 = match copy {
                Some((_, _, Some(s))) if s < k && s != lane => s,
                _ => pref(l2, &last_lead, &mut zig),
            };
            if let Some(m) = choose(w2, Some(lane), &last_in, &busy) {
                if t - last_in[m as usize] >= r.jack {
                    notes.push(Note { t: round3(t), lane: m as u8, len: 0.0, layer: l2 as u8, impact: false });
                    last_in[m as usize] = t;
                    second = Some(m);
                }
            }
        }
        lane_rec.entry(bar).or_default().push((slot, lane, second));
        if p.role == Layer::Lead {
            last_lead = Some((t, p.e.pitch, lane));
        }
        last_lane = lane;
    }
    if std::env::var("RB_REP").is_ok() {
        let (mut nt, mut sel_ok, mut lane_ok) = (0, 0, 0);
        for (b, t) in &tmpl {
            nt += 1;
            let (x, y) = (sel_slots.get(b).map(|v| v.len()).unwrap_or(0), sel_slots.get(t).map(|v| v.len()).unwrap_or(0));
            if x == y {
                sel_ok += 1;
            }
            let lx: Vec<i32> = lane_rec.get(b).map(|v| v.iter().map(|q| q.1).collect()).unwrap_or_default();
            let ly: Vec<i32> = lane_rec.get(t).map(|v| v.iter().map(|q| q.1).collect()).unwrap_or_default();
            if lx == ly && !lx.is_empty() {
                lane_ok += 1;
            }
        }
        eprintln!("REP {:7} battute {} con modello {} stesse note {} stessi tasti {}", d.name(), bars.len(), nt, sel_ok, lane_ok);
    }
    notes.sort_by(|x, y| x.t.total_cmp(&y.t).then(x.lane.cmp(&y.lane)));
    let stars = star_rating(&notes, keys);
    Chart { diff: d, keys, stars, notes }
}

/// Stelle calcolate con lo stesso principio di osu!mania: fatica per colonna + fatica globale.
pub fn star_rating(notes: &[Note], keys: usize) -> f32 {
    if notes.len() < 2 {
        return 0.0;
    }
    let mut ind = vec![0.0f64; keys.max(1)];
    let mut last = vec![-9.0f64; keys.max(1)];
    let mut hold_end = vec![-9.0f64; keys.max(1)];
    let mut overall = 1.0f64;
    let mut prev = notes[0].t;
    let sec = 0.4;
    let mut peaks: Vec<f64> = Vec::new();
    let mut cur = 0.0f64;
    let mut end = (notes[0].t / sec).ceil() * sec;
    for n in notes {
        let c = n.lane as usize % ind.len();
        while n.t > end {
            peaks.push(cur);
            cur *= 0.30f64.powf(sec);
            end += sec;
        }
        let dt = (n.t - prev).max(0.0);
        let hf = if hold_end.iter().any(|h| *h > n.t + 0.01) { 1.25 } else { 1.0 };
        ind[c] = ind[c] * 0.125f64.powf((n.t - last[c]).min(10.0)) + 2.0 * hf;
        overall = overall * 0.30f64.powf(dt) + hf;
        last[c] = n.t;
        hold_end[c] = n.t + n.len;
        prev = n.t;
        cur = cur.max(ind[c] + overall);
    }
    peaks.push(cur);
    peaks.sort_by(|a, b| b.total_cmp(a));
    let (mut s, mut w) = (0.0, 1.0);
    for p in peaks {
        s += p * w;
        w *= 0.9;
    }
    ((s * 0.028 * 100.0).round() / 100.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In nessuna mappa una nota tenuta copre un'altra nota della stessa corsia.
    #[test]
    fn no_overlap_in_maps() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("maps");
        let mut checked = 0;
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let Some(m) = SongMap::load(&e.path()) else { continue };
            for c in &m.charts {
                for l in 0..c.keys as u8 {
                    let v: Vec<&Note> = c.notes.iter().filter(|n| n.lane == l).collect();
                    for w in v.windows(2) {
                        assert!(w[1].t > w[0].t + 0.001, "{:?} {} doppione a {}", c.diff, e.path().display(), w[0].t);
                        assert!(w[0].len == 0.0 || w[0].t + w[0].len <= w[1].t - 0.1, "{:?} {} tenuta a {} copre {}", c.diff, e.path().display(), w[0].t, w[1].t);
                    }
                }
                checked += 1;
            }
        }
        assert!(checked > 0);
    }
}
