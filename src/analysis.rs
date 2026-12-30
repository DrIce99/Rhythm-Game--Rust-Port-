//! Analisi musicale: tempo, griglia, batteria, melodia e drop.
//!
//! Schema:
//!  1. due spettrogrammi: finestra corta (attacchi precisi) e lunga (altezze)
//!  2. quattro "strati" con la forza degli attacchi: kick, snare, hat, lead (melodia e growl)
//!  3. tempo costante a tratti, con fase precisa al millisecondo
//!  4. battute, sezioni e drop
//!  5. colpi: ogni attacco reale, a 2 ms, con quanto è netto
//!  6. lista di eventi musicali (colpi + strumento + posizione), pronti per il generatore di livelli

use crate::decode::Track;
use realfft::RealFftPlanner;

pub const FPS: f64 = 200.0; // risoluzione delle curve: 5 ms
const SHORT: usize = 1024;
const LONG: usize = 4096;
const SEMIS: usize = 60; // da 110 Hz a 3520 Hz
/// Ritardo sistematico della curva di attacco rispetto al transiente reale
/// (misurato con click sintetici, vedi test `timing_bias`).
const ONSET_BIAS: f64 = -0.0005;
/// Curva dei colpi: 2 ms, per distinguere anche attacchi vicinissimi.
const HIT_FPS: f64 = 500.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    Kick,
    Snare,
    Hat,
    Lead,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub time: f64,
    /// posizione in battiti dall'inizio della griglia
    pub beat: f64,
    /// 0 = battito, 1 = ottavo, 2 = sedicesimo, 3 = terzina, 4 = fuori griglia
    pub sub: u8,
    /// quanto è netto il colpo, qualunque strumento sia (circa 0..1.3)
    pub hit: f32,
    pub kick: f32,
    pub snare: f32,
    pub hat: f32,
    pub lead: f32,
    /// altezza della melodia in semitoni (0 = 110 Hz), se riconoscibile
    pub pitch: f32,
    /// quanto a lungo il suono resta tenuto (secondi)
    pub sustain: f64,
}

#[derive(Clone, Debug)]
pub struct Drop {
    pub start: f64,
    pub end: f64,
    /// 0..1: quanto è netto lo stacco rispetto a prima
    pub power: f32,
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub start: f64,
    pub bpm: f64,
    pub offset: f64,
}

pub struct Analysis {
    pub duration: f64,
    pub segments: Vec<Segment>,
    pub beats: Vec<f64>,
    /// indice (mod 4) del battito che apre la battuta
    pub downbeat: usize,
    pub drops: Vec<Drop>,
    /// ripartenze forti dentro i drop (non più usate: ora ci sono le pause)
    pub impacts: Vec<f64>,
    /// pause dentro i drop, anche brevi: (inizio, ripartenza)
    pub breaks: Vec<(f64, f64)>,
    /// intensità 0..1 per battito
    pub energy: Vec<f32>,
    pub events: Vec<Event>,
}

impl Analysis {
    pub fn bpm(&self) -> f64 {
        self.segments
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let end = self.segments.get(i + 1).map(|n| n.start).unwrap_or(self.duration);
                (end - s.start, s.bpm)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
            .unwrap_or(120.0)
    }
}

// ───────────────────────── utilità ─────────────────────────

fn percentile(v: &[f32], p: f64) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    let i = ((s.len() - 1) as f64 * p) as usize;
    let (_, x, _) = s.select_nth_unstable_by(i, |a, b| a.total_cmp(b));
    *x
}

/// Normalizza rispetto al livello locale (±10 s), così un'intro tranquilla
/// e un drop hanno entrambi eventi "forti", ma il silenzio resta silenzio.
fn normalize_local(v: &mut [f32]) {
    normalize_with(v, FPS, 10);
}

fn normalize_with(v: &mut [f32], fps: f64, secs: usize) {
    let g = percentile(v, 0.985).max(1e-6);
    let step = fps as usize;
    let half = secs * step;
    let n = v.len();
    let anchors: Vec<f32> = (0..=n / step)
        .map(|i| {
            let c = i * step;
            percentile(&v[c.saturating_sub(half).min(n)..(c + half).min(n)], 0.975).max(0.35 * g)
        })
        .collect();
    for (i, x) in v.iter_mut().enumerate() {
        let a = i / step;
        let f = (i % step) as f32 / step as f32;
        let d = anchors[a] * (1.0 - f) + anchors[(a + 1).min(anchors.len() - 1)] * f;
        *x = (*x / d).min(1.6);
    }
}

fn moving_avg(v: &[f32], half: usize) -> Vec<f32> {
    let mut acc = vec![0.0f64; v.len() + 1];
    for i in 0..v.len() {
        acc[i + 1] = acc[i] + v[i] as f64;
    }
    (0..v.len())
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half + 1).min(v.len());
            ((acc[b] - acc[a]) / (b - a) as f64) as f32
        })
        .collect()
}

fn max_around(v: &[f32], t: f64, half_s: f64) -> f32 {
    let a = ((t - half_s) * FPS).round().max(0.0) as usize;
    let b = (((t + half_s) * FPS).round().max(0.0) as usize + 1).min(v.len());
    if a >= b {
        return 0.0;
    }
    v[a..b].iter().cloned().fold(0.0, f32::max)
}

fn mean_between(v: &[f32], t0: f64, t1: f64) -> f32 {
    let a = ((t0 * FPS).max(0.0) as usize).min(v.len());
    let b = ((t1 * FPS).max(0.0) as usize).min(v.len());
    if a >= b {
        return 0.0;
    }
    v[a..b].iter().sum::<f32>() / (b - a) as f32
}

// ───────────────────────── caratteristiche ─────────────────────────

struct Features {
    n: usize,
    kick: Vec<f32>,
    snare: Vec<f32>,
    hat: Vec<f32>,
    lead: Vec<f32>,
    /// somma pesata per il tempo
    onset: Vec<f32>,
    /// energie in dB circa
    sub: Vec<f32>,
    mid: Vec<f32>,
    high: Vec<f32>,
    loud: Vec<f32>,
    /// flusso grezzo (non normalizzato) di tutta la banda, per le sezioni
    activity: Vec<f32>,
    pitch: Vec<f32>,
    tonal: Vec<f32>,
    /// novità tonale: note nuove che restano (precisa solo a ±30 ms)
    melody: Vec<f32>,
    /// attacchi della parte armonica (voce, synth), separata dalla batteria: precisa
    harm: Vec<f32>,
}

/// Separazione armonico/percussiva a filtri mediani: ciò che dura nel tempo è armonico,
/// ciò che è largo in frequenza è percussivo. Poi flusso positivo della sola parte armonica.
fn harmonic_onsets(spec: &[f32], n: usize, hb: usize) -> Vec<f32> {
    const HT: usize = 8; // ±40 ms
    const PF: usize = 4; // ±4 bin
    let mut harm = vec![0.0f32; n * hb];
    let mut w: Vec<f32> = Vec::with_capacity(2 * HT + 1);
    for k in 0..hb {
        for f in 0..n {
            w.clear();
            for g in f.saturating_sub(HT)..(f + HT + 1).min(n) {
                w.push(spec[g * hb + k]);
            }
            let m = w.len() / 2;
            let (_, h, _) = w.select_nth_unstable_by(m, |a, b| a.total_cmp(b));
            harm[f * hb + k] = *h;
        }
    }
    let mut out = vec![0.0f32; n];
    let mut logs = vec![vec![0.0f32; hb]; 4];
    for f in 0..n {
        let row = &spec[f * hb..(f + 1) * hb];
        let cur = f % 4;
        for k in 0..hb {
            w.clear();
            w.extend_from_slice(&row[k.saturating_sub(PF)..(k + PF + 1).min(hb)]);
            let m = w.len() / 2;
            let p = *w.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
            let h = harm[f * hb + k];
            // maschera morbida: quanto di questo bin è armonico
            let mask = h * h / (h * h + p * p + 1e-12);
            logs[cur][k] = (1.0 + 400.0 * row[k] * mask).ln();
        }
        if f >= 3 {
            let old = &logs[(f + 1) % 4];
            let mut s = 0.0;
            for k in 0..hb {
                let r = old[k.saturating_sub(1)].max(old[k]).max(old[(k + 1).min(hb - 1)]);
                s += (logs[cur][k] - r).max(0.0);
            }
            out[f] = s / hb as f32;
        }
    }
    normalize_local(&mut out);
    out
}

fn features(tr: &Track, progress: &dyn Fn(f32)) -> Features {
    let sr = tr.sr as f64;
    let mono: Vec<f32> = tr.frames.iter().map(|f| (f[0] + f[1]) * 0.5).collect();
    let n = (tr.duration() * FPS) as usize;
    let mut planner = RealFftPlanner::<f32>::new();

    // ── finestra corta: attacchi ──
    let fft = planner.plan_fft_forward(SHORT);
    let win: Vec<f32> = (0..SHORT)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / SHORT as f32).cos())
        .collect();
    let nb = SHORT / 2 + 1;
    let bin = |hz: f64| ((hz * SHORT as f64 / sr).round() as usize).clamp(1, nb - 1);
    // bande: low, lowmid, mid, high, air
    let edges = [
        (bin(35.0), bin(130.0)),
        (bin(150.0), bin(450.0)),
        (bin(350.0), bin(3000.0)),
        (bin(2000.0), bin(8000.0)),
        (bin(8500.0), bin(15000.0)),
    ];
    let mut flux = vec![vec![0.0f32; n]; 5];
    // spettro 180-4500 Hz conservato per separare la parte armonica dalle percussioni
    let (h0, h1) = (bin(180.0), bin(4500.0));
    let hb = h1 - h0 + 1;
    let mut spec = vec![0.0f32; n * hb];
    let mut loud = vec![0.0f32; n];
    let mut mid_e = vec![0.0f32; n];
    let mut high_e = vec![0.0f32; n];
    const LAG: usize = 3;
    let mut hist: Vec<Vec<f32>> = vec![vec![0.0; nb]; LAG + 1];
    let mut buf = fft.make_input_vec();
    let mut out = fft.make_output_vec();
    let scale = 4.0 / SHORT as f32;
    for f in 0..n {
        let c = (f as f64 / FPS * sr) as isize - (SHORT / 2) as isize;
        for i in 0..SHORT {
            let j = c + i as isize;
            buf[i] = if j >= 0 && (j as usize) < mono.len() { mono[j as usize] * win[i] } else { 0.0 };
        }
        fft.process(&mut buf, &mut out).ok();
        let cur = f % (LAG + 1);
        let old = (f + 1) % (LAG + 1);
        let mut e_all = 0.0f32;
        let (mut em, mut eh) = (0.0f32, 0.0f32);
        for k in 0..nb {
            let m = out[k].norm() * scale;
            e_all += m * m;
            if k >= edges[2].0 && k <= edges[2].1 {
                em += m * m;
            } else if k > edges[2].1 {
                eh += m * m;
            }
            hist[cur][k] = (1.0 + 300.0 * m).ln();
            if k >= h0 && k <= h1 {
                spec[f * hb + k - h0] = m;
            }
        }
        loud[f] = 10.0 * (e_all + 1e-7).log10();
        mid_e[f] = 10.0 * (em + 1e-7).log10();
        high_e[f] = 10.0 * (eh + 1e-7).log10();
        if f > LAG {
            for (b, &(lo, hi)) in edges.iter().enumerate() {
                let mut s = 0.0;
                for k in lo..=hi {
                    let p = &hist[old];
                    let r = p[k - 1].max(p[k]).max(p[(k + 1).min(nb - 1)]);
                    s += (hist[cur][k] - r).max(0.0);
                }
                flux[b][f] = s / (hi - lo + 1) as f32;
            }
        }
        if f % 4000 == 0 {
            progress(0.45 * f as f32 / n as f32);
        }
    }

    let harm = harmonic_onsets(&spec, n, hb);
    progress(0.5);

    // ── finestra lunga: altezze e sub ──
    let fft = planner.plan_fft_forward(LONG);
    let win: Vec<f32> = (0..LONG)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / LONG as f32).cos())
        .collect();
    let mut buf = fft.make_input_vec();
    let mut out = fft.make_output_vec();
    let scale = 4.0 / LONG as f32;
    let nh = n / 2 + 1; // 10 ms
    let mut ton = vec![[0.0f32; SEMIS]; nh];
    let mut sub_h = vec![0.0f32; nh];
    let lb = |hz: f64| hz * LONG as f64 / sr;
    let (s0, s1) = (lb(30.0).round() as usize, lb(95.0).round() as usize);
    for h in 0..nh {
        let c = (h as f64 * 2.0 / FPS * sr) as isize - (LONG / 2) as isize;
        for i in 0..LONG {
            let j = c + i as isize;
            buf[i] = if j >= 0 && (j as usize) < mono.len() { mono[j as usize] * win[i] } else { 0.0 };
        }
        fft.process(&mut buf, &mut out).ok();
        let e: f32 = out[s0..=s1].iter().map(|x| x.norm_sqr()).sum::<f32>() * scale * scale;
        sub_h[h] = 10.0 * (e + 1e-7).log10();
        let mut l = [0.0f32; SEMIS];
        for (s, v) in l.iter_mut().enumerate() {
            let hz = 110.0 * 2f64.powf(s as f64 / 12.0);
            let a = lb(hz * 2f64.powf(-0.5 / 12.0)).round() as usize;
            let b = (lb(hz * 2f64.powf(0.5 / 12.0)).round() as usize).max(a);
            let m = out[a..=b].iter().map(|x| x.norm()).fold(0.0, f32::max) * scale;
            *v = (1.0 + 300.0 * m).ln();
        }
        // tieni solo ciò che sporge dal contorno spettrale: il rumore dei drum sparisce
        for s in 0..SEMIS {
            let a = s.saturating_sub(7);
            let b = (s + 8).min(SEMIS);
            let avg = l[a..b].iter().sum::<f32>() / (b - a) as f32;
            ton[h][s] = (l[s] - avg - 0.25).max(0.0);
        }
        if h % 2000 == 0 {
            progress(0.45 + 0.35 * h as f32 / nh as f32);
        }
    }

    // Novità tonale: note che compaiono e RESTANO (60 ms dopo contro 60 ms prima)
    const W: usize = 6;
    let mut tonal_h = vec![0.0f32; nh];
    let mut pitch_h = vec![-1.0f32; nh];
    let mut strength_h = vec![0.0f32; nh];
    let mut pre = vec![[0.0f32; SEMIS]; nh + 1];
    for h in 0..nh {
        for s in 0..SEMIS {
            pre[h + 1][s] = pre[h][s] + ton[h][s];
        }
    }
    let mut last_pitch = -1.0f32;
    for h in 0..nh {
        let a = h.saturating_sub(W);
        let b = (h + W).min(nh);
        let mut nov = 0.0;
        let mut after = [0.0f32; SEMIS];
        let mut before = [0.0f32; SEMIS];
        for s in 0..SEMIS {
            after[s] = (pre[b][s] - pre[h][s]) / (b - h).max(1) as f32;
            before[s] = (pre[h][s] - pre[a][s]) / (h - a).max(1) as f32;
        }
        for s in 0..SEMIS {
            let p = before[s.saturating_sub(1)].max(before[s]).max(before[(s + 1).min(SEMIS - 1)]);
            nov += (after[s] - p).max(0.0);
        }
        tonal_h[h] = nov;
        // altezza: somma delle armoniche, con un po' di continuità
        let mut best = (0.0f32, 0usize);
        for s in 5..48 {
            let g = |i: usize| if i < SEMIS { after[i] } else { 0.0 };
            let mut v = after[s] + 0.5 * g(s + 12) + 0.35 * g(s + 19) + 0.2 * g(s + 24);
            if after[s] < 0.15 {
                v *= 0.3;
            }
            if last_pitch >= 0.0 {
                v *= 1.0 - 0.012 * (s as f32 - last_pitch).abs().min(24.0);
            }
            if v > best.0 {
                best = (v, s);
            }
        }
        strength_h[h] = best.0;
        if best.0 > 0.8 {
            pitch_h[h] = best.1 as f32;
            last_pitch = best.1 as f32;
        }
    }
    let up = |v: &[f32]| -> Vec<f32> {
        (0..n)
            .map(|i| {
                let a = v[(i / 2).min(nh - 1)];
                if i % 2 == 0 { a } else { 0.5 * (a + v[(i / 2 + 1).min(nh - 1)]) }
            })
            .collect()
    };
    let sub = up(&sub_h);
    let tonal_nov = up(&tonal_h);
    let tonal = up(&strength_h);
    let pitch: Vec<f32> = (0..n).map(|i| pitch_h[(i / 2).min(nh - 1)]).collect();

    // ── strati ──
    let activity: Vec<f32> = (0..n)
        .map(|i| flux[0][i] + flux[1][i] + flux[2][i] + flux[3][i])
        .collect();
    let mut kick: Vec<f32> = flux[0].clone();
    let mut snare: Vec<f32> = (0..n).map(|i| (flux[1][i] * flux[3][i]).sqrt()).collect();
    let mut hat = flux[4].clone();
    let mut mid = flux[2].clone();
    let mut tn = tonal_nov;
    for v in [&mut kick, &mut snare, &mut hat, &mut mid, &mut tn] {
        normalize_local(v);
    }
    // la novità tonale è larga (±60 ms): la si usa come "permesso" per il flusso medio, che è preciso
    let lead: Vec<f32> = (0..n)
        .map(|i| {
            let a = i.saturating_sub(5);
            let b = (i + 6).min(n);
            let t = tn[a..b].iter().cloned().fold(0.0, f32::max);
            let m = (mid[i] - 0.35 * snare[i]).max(0.0);
            (m * (0.45 + 0.75 * t)).min(1.6)
        })
        .collect();
    let mut lead = lead;
    normalize_local(&mut lead);
    let onset: Vec<f32> = (0..n)
        .map(|i| 1.1 * kick[i] + 1.1 * snare[i] + 0.35 * hat[i] + 0.8 * lead[i])
        .collect();
    progress(0.85);
    Features { n, kick, snare, hat, lead, onset, sub, mid: mid_e, high: high_e, loud, activity, pitch, tonal, melody: tn, harm }
}

// ───────────────────────── tempo ─────────────────────────

/// Curva "appuntita": solo quanto sporge dalla media locale.
fn sharpen(v: &[f32]) -> Vec<f32> {
    let m = moving_avg(v, 20);
    v.iter().zip(&m).map(|(a, b)| (a - b * 1.1).max(0.0)).collect()
}

fn interp(v: &[f32], x: f64) -> f32 {
    if x < 0.0 {
        return 0.0;
    }
    let i = x as usize;
    if i + 1 >= v.len() {
        return 0.0;
    }
    let f = (x - i as f64) as f32;
    v[i] * (1.0 - f) + v[i + 1] * f
}

/// Forza media di un pettine (battiti pieni, ottavi a peso ridotto) con periodo in frame.
fn comb(env: &[f32], a: f64, b: f64, period: f64, phase: f64) -> f32 {
    let mut s = 0.0;
    let mut w = 0.0;
    let mut k = ((a - phase) / (period * 0.5)).ceil() as i64;
    loop {
        let x = phase + k as f64 * period * 0.5;
        if x >= b {
            break;
        }
        let g = if k.rem_euclid(2) == 0 { 1.0 } else { 0.45 };
        s += g * interp(env, x);
        w += g;
        k += 1;
    }
    if w > 0.0 { s / w } else { 0.0 }
}

fn best_phase(env: &[f32], a: f64, b: f64, period: f64) -> (f64, f32) {
    let steps = period.round() as usize;
    let mut best = (0.0, -1.0f32);
    for i in 0..steps {
        let p = a + i as f64;
        let s = comb(env, a, b, period, p);
        if s > best.1 {
            best = (p, s);
        }
    }
    for i in -8..=8 {
        let p = best.0 + i as f64 * 0.1;
        let s = comb(env, a, b, period, p);
        if s > best.1 {
            best = (p, s);
        }
    }
    best
}

/// Tempo approssimato (frame per battito) in un intervallo, via autocorrelazione.
fn rough_period(env: &[f32], a: usize, b: usize) -> f64 {
    let x = &env[a..b];
    let lags = (60.0 / 400.0 * FPS) as usize..(60.0 / 170.0 * FPS * 8.5) as usize + 400;
    let maxlag = lags.end.min(x.len() / 2);
    let ac: Vec<f32> = (0..maxlag)
        .map(|l| {
            let s: f32 = x[l..].iter().zip(x).map(|(p, q)| p * q).sum();
            s / (x.len() - l) as f32
        })
        .collect();
    let mean = ac.iter().skip(20).sum::<f32>() / ac.len().max(21) as f32;
    let mut best = (0.0, -1.0f32);
    let mut bpm = 85.0f64;
    while bpm < 170.0 {
        let p = 60.0 / bpm * FPS;
        // battito, mezza battuta, battuta, e suddivisioni
        let g = |m: f64| {
            let c = p * m;
            let w = (c * 0.004).max(1.0);
            let mut v = 0.0f32;
            for d in [-w, 0.0, w] {
                v = v.max(interp(&ac, c + d));
            }
            v - mean
        };
        let s = 0.5 * g(0.25) + 0.7 * g(0.5) + g(1.0) + 1.1 * g(2.0) + 0.5 * g(3.0) + 1.2 * g(4.0) + 0.6 * g(8.0);
        let prior = (-0.5 * ((bpm / 135.0).log2() / 0.55).powi(2)).exp() as f32;
        let s = s * (0.6 + 0.4 * prior);
        if s > best.1 {
            best = (p, s);
        }
        bpm += 0.1;
    }
    best.0
}

/// Raffina periodo e fase su [a,b): la precisione cresce con la lunghezza.
fn refine(env: &[f32], a: f64, b: f64, period: f64) -> (f64, f64, f32) {
    let mut p = period;
    let mut span = (b - a).min(12.0 * FPS);
    // parte dalla zona con più attacchi
    let mut start = a;
    let mut be = -1.0;
    let mut x = a;
    while x + span <= b {
        let e = env[x as usize..(x + span) as usize].iter().sum::<f32>();
        if e > be {
            be = e;
            start = x;
        }
        x += span * 0.5;
    }
    let center = start + span / 2.0;
    let (mut phase, mut score);
    loop {
        let lo = (center - span / 2.0).max(a);
        let hi = (center + span / 2.0).min(b);
        let beats = (hi - lo) / p;
        let dp = 1.2 / beats; // errore di fase accettabile ≈ 1 frame ai bordi
        let mut best = (p, 0.0, -1.0f32);
        for i in -14..=14 {
            let q = p + i as f64 * dp * 0.5;
            let (ph, s) = best_phase(env, lo, hi, q);
            if s > best.2 {
                best = (q, ph, s);
            }
        }
        p = best.0;
        phase = best.1;
        score = best.2;
        if span >= (b - a) * 2.0 {
            break;
        }
        span *= 2.0;
    }
    (p, phase, score)
}

fn phase_error(env: &[f32], lo: f64, hi: f64, p: f64, phase: f64) -> (f64, f32) {
    let (ph, s) = best_phase(env, lo, hi, p);
    let base = comb(env, lo, hi, p, phase);
    let mut d = (ph - phase) / p;
    d -= d.round();
    // se la fase attuale è quasi altrettanto buona, non è un vero errore
    if base > s * 0.8 {
        return (0.0, s);
    }
    (d * p / FPS, s)
}

fn tempo_map(env: &[f32], duration: f64) -> Vec<Segment> {
    let n = env.len() as f64;
    let mk = |start: f64, p: f64, ph: f64| {
        let mut bpm = 60.0 * FPS / p;
        let mut off = ph / FPS;
        // i brani elettronici hanno quasi sempre BPM interi: se ci siamo vicini, aggancia
        for g in [1.0, 2.0] {
            let r = (bpm * g).round() / g;
            if (r - bpm).abs() < 0.035 {
                let (ph2, _) = best_phase(env, start * FPS, n.min(start * FPS + 120.0 * FPS), 60.0 * FPS / r);
                off = ph2 / FPS;
                bpm = r;
                break;
            }
        }
        Segment { start, bpm, offset: off + ONSET_BIAS }
    };
    // 1) ipotesi: tempo unico per tutto il brano
    let rough = rough_period(env, 0, env.len());
    let (p, ph, _) = refine(env, 0.0, n, rough);
    let global = mk(0.0, p, ph);
    let gp = 60.0 / global.bpm * FPS;
    let gph = (global.offset - ONSET_BIAS) * FPS;
    let win = 12.0 * FPS;
    let typical = comb(env, 0.0, n, gp, gph);
    let (mut good, mut tot) = (0.0, 0.0);
    let mut x = 0.0;
    while x + win <= n {
        let (d, s) = phase_error(env, x, x + win, gp, gph);
        if s > typical * 0.45 {
            tot += 1.0;
            if d.abs() < 0.025 {
                good += 1.0;
            }
        }
        x += win * 0.5;
    }
    if tot == 0.0 || good / tot >= 0.72 || duration < 40.0 {
        return vec![global];
    }
    // 2) tempo che cambia (flip, accelerazioni, mix): si inseguono i battiti uno a uno
    //    e poi si ricompongono in tratti a tempo costante
    let beats = track_beats(env, gp);
    let segs = fit_segments(env, &beats, &mk);
    if segs.is_empty() { vec![global] } else { segs }
}

/// Tempo locale (Viterbi su autocorrelazioni a finestra) + inseguimento dei battiti.
fn track_beats(env: &[f32], fallback: f64) -> Vec<f64> {
    let n = env.len();
    let hop = FPS as usize;
    let win = 9 * hop;
    let bpms: Vec<f64> = (0..180).map(|i| 82.0 + i as f64 * 0.5).collect();
    let nw = n / hop + 1;
    let mut score = vec![vec![0.0f32; bpms.len()]; nw];
    for (w, row) in score.iter_mut().enumerate() {
        let c = w * hop;
        let x = &env[c.saturating_sub(win / 2)..(c + win / 2).min(n)];
        let maxlag = (2.6 * FPS) as usize;
        if x.len() < maxlag + 100 {
            continue;
        }
        let e0 = x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-4;
        let ac: Vec<f32> = (0..maxlag)
            .map(|l| x[l..].iter().zip(x).map(|(p, q)| p * q).sum::<f32>() / (x.len() - l) as f32 / e0)
            .collect();
        let m = ac[20..].iter().sum::<f32>() / (maxlag - 20) as f32;
        for (k, &bpm) in bpms.iter().enumerate() {
            let p = 60.0 / bpm * FPS;
            let g = |q: f64| {
                let c = p * q;
                [-1.0, 0.0, 1.0].iter().map(|d| interp(&ac, c + d)).fold(0.0, f32::max) - m
            };
            let prior = (-0.5 * ((bpm / 130.0).log2() / 0.6).powi(2)).exp() as f32;
            row[k] = (0.7 * g(0.5) + g(1.0) + g(2.0) + 0.5 * g(3.0) + g(4.0)) * (0.7 + 0.3 * prior);
        }
    }
    // cambiare tempo costa: piccole derive poco, salti netti di più
    let ns = bpms.len();
    let mut cost = score[0].clone();
    let mut back = vec![vec![0usize; ns]; nw];
    for w in 1..nw {
        let (bi, bv) = cost.iter().enumerate().fold((0, f32::MIN), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
        let mut next = vec![0.0; ns];
        for k in 0..ns {
            let mut best = (bi, bv - 1.6);
            for j in k.saturating_sub(3)..(k + 4).min(ns) {
                let v = cost[j] - 0.05 * j.abs_diff(k) as f32;
                if v > best.1 {
                    best = (j, v);
                }
            }
            back[w][k] = best.0;
            next[k] = best.1 + score[w][k];
        }
        cost = next;
    }
    let mut k = (0..ns).max_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap_or(0);
    let mut path = vec![fallback; nw];
    for w in (0..nw).rev() {
        path[w] = 60.0 / bpms[k] * FPS;
        k = back[w][k];
    }
    // programmazione dinamica: battiti forti e regolari rispetto al tempo locale
    let g = percentile(env, 0.98).max(1e-4);
    let mut acc = vec![0.0f32; n];
    let mut prev = vec![usize::MAX; n];
    for t in 0..n {
        let p = path[(t / hop).min(nw - 1)];
        let (lo, hi) = ((p * 0.75) as usize, (p * 1.3) as usize);
        let mut best = (0.0f32, usize::MAX);
        for d in lo..=hi {
            if d > t {
                break;
            }
            let r = (d as f64 / p).ln() as f32;
            let v = acc[t - d] - 45.0 * r * r;
            if v > best.0 {
                best = (v, t - d);
            }
        }
        prev[t] = best.1;
        acc[t] = best.0 + (env[t] / g).min(1.3);
    }
    let tail = n.saturating_sub((fallback * 1.5) as usize);
    let mut t = (tail..n).max_by(|&a, &b| acc[a].total_cmp(&acc[b])).unwrap_or(0);
    let mut beats = Vec::new();
    while t != usize::MAX {
        beats.push(t as f64);
        t = prev[t];
    }
    beats.reverse();
    beats
}

fn line_fit(y: &[f64]) -> (f64, f64) {
    let n = y.len() as f64;
    let mx = (n - 1.0) / 2.0;
    let my = y.iter().sum::<f64>() / n;
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in y.iter().enumerate() {
        a += (i as f64 - mx) * (v - my);
        b += (i as f64 - mx).powi(2);
    }
    let p = a / b;
    (p, my - p * mx)
}

fn fit_segments(env: &[f32], beats: &[f64], mk: &dyn Fn(f64, f64, f64) -> Segment) -> Vec<Segment> {
    let ok = |y: &[f64]| -> bool {
        let (p, o) = line_fit(y);
        let bad = |i: usize| (y[i] - (o + p * i as f64)).abs() > 0.020 * FPS;
        let total = (0..y.len()).filter(|&i| bad(i)).count();
        let tail = (y.len().saturating_sub(6)..y.len()).filter(|&i| bad(i)).count();
        total * 5 <= y.len() && tail <= 3
    };
    let mut segs: Vec<Segment> = Vec::new();
    let mut a = 0;
    while a + 8 < beats.len() {
        let mut b = a + 8;
        while b < beats.len() && ok(&beats[a..=b]) {
            b += 1;
        }
        let (mut p, mut o) = line_fit(&beats[a..b]);
        if b - a >= 24 {
            let r = refine(env, beats[a], beats[b - 1] + 1.0, p);
            if (r.0 - p).abs() / p < 0.006 {
                p = r.0;
                o = r.1;
            }
        }
        let start = if segs.is_empty() { 0.0 } else { beats[a] / FPS - 0.02 };
        let mut s = mk(start, p, o);
        // l'aggancio al BPM intero vale solo se la griglia resta sui battiti trovati
        if b - a < 24 {
            s = Segment { start, bpm: 60.0 * FPS / p, offset: o / FPS + ONSET_BIAS };
        } else {
            let q = 60.0 / s.bpm;
            let (mut e, mut e0) = (0.0, 0.0);
            for &t in &beats[a..b] {
                let d = (t / FPS - s.offset) / q;
                e += ((d - d.round()) * q).abs();
                let d = (t - o) / p;
                e0 += ((d - d.round()) * p / FPS).abs();
            }
            if e > e0 * 1.3 + 0.002 * (b - a) as f64 {
                s = Segment { start, bpm: 60.0 * FPS / p, offset: o / FPS + ONSET_BIAS };
            }
        }
        segs.push(s);
        a = b;
    }
    merge_segments(env, segs, mk)
}

/// Unisce i tratti vicini quando un'unica griglia li spiega (quasi) altrettanto bene.
fn merge_segments(env: &[f32], mut segs: Vec<Segment>, mk: &dyn Fn(f64, f64, f64) -> Segment) -> Vec<Segment> {
    let n = env.len() as f64;
    let quality = |s: &Segment, a: f64, b: f64| comb(env, a, b, 60.0 / s.bpm * FPS, (s.offset - ONSET_BIAS) * FPS);
    loop {
        let mut best: Option<(f32, usize, Segment)> = None;
        for i in 0..segs.len().saturating_sub(1) {
            let a = segs[i].start * FPS;
            let m = segs[i + 1].start * FPS;
            let b = segs.get(i + 2).map(|x| x.start * FPS).unwrap_or(n);
            if (segs[i].bpm - segs[i + 1].bpm).abs() / segs[i].bpm > 0.05 {
                continue;
            }
            let (qa, qb) = (quality(&segs[i], a, m), quality(&segs[i + 1], m, b));
            let sep = (qa as f64 * (m - a) + qb as f64 * (b - m)) / (b - a);
            // prova con la griglia del tratto più lungo, estesa e raffinata
            let base = if m - a > b - m { &segs[i] } else { &segs[i + 1] };
            let r = refine(env, a, b, 60.0 / base.bpm * FPS);
            for c in [mk(segs[i].start, r.0, r.1), Segment { start: segs[i].start, ..base.clone() }] {
                let ratio = quality(&c, a, b) / (sep as f32).max(1e-6);
                let shortest = (m - a).min(b - m) / FPS;
                // i frammenti corti si uniscono più volentieri: lì la stima separata è poco affidabile
                let need = if shortest < 12.0 { 0.78 } else { 0.9 };
                if ratio > need && best.as_ref().map(|x| ratio > x.0).unwrap_or(true) {
                    best = Some((ratio, i, c));
                }
            }
        }
        match best {
            Some((_, i, c)) => {
                segs[i] = c;
                segs.remove(i + 1);
            }
            None => return segs,
        }
    }
}

fn beats_from(segs: &[Segment], duration: f64) -> Vec<f64> {
    let mut beats: Vec<f64> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let end = segs.get(i + 1).map(|x| x.start).unwrap_or(duration);
        let p = 60.0 / s.bpm;
        let mut k = ((s.start - s.offset) / p).ceil();
        loop {
            let t = s.offset + k * p;
            if t >= end {
                break;
            }
            if beats.last().map(|l| t - l > p * 0.6).unwrap_or(true) {
                beats.push(t);
            }
            k += 1.0;
        }
    }
    beats
}

// ───────────────────────── struttura ─────────────────────────

struct BeatFeat {
    sub: Vec<f32>,
    loud: Vec<f32>,
    act: Vec<f32>,
    full: Vec<f32>,
}

fn z(v: &mut [f32]) {
    let n = v.len().max(1) as f32;
    let m = v.iter().sum::<f32>() / n;
    let sd = (v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / n).sqrt().max(1e-3);
    for x in v.iter_mut() {
        *x = ((*x - m) / sd).clamp(-2.5, 2.5);
    }
}

fn beat_features(f: &Features, beats: &[f64], duration: f64) -> BeatFeat {
    let over = |v: &[f32]| -> Vec<f32> {
        (0..beats.len())
            .map(|i| mean_between(v, beats[i], beats.get(i + 1).copied().unwrap_or(duration)))
            .collect()
    };
    let mut sub = over(&f.sub);
    let mut loud = over(&f.loud);
    let mut act = over(&f.activity);
    let (m, h) = (over(&f.mid), over(&f.high));
    // banda piena: medi e alti insieme, come nei drop
    let mut full: Vec<f32> = m.iter().zip(&h).map(|(a, b)| a.min(b + 6.0)).collect();
    for v in [&mut sub, &mut loud, &mut full] {
        for x in v.iter_mut() {
            *x = x.max(-45.0);
        }
        z(v);
    }
    z(&mut act);
    BeatFeat { sub, loud, act, full }
}

fn avg(v: &[f32], a: isize, b: isize) -> f32 {
    let a = a.clamp(0, v.len() as isize) as usize;
    let b = b.clamp(0, v.len() as isize) as usize;
    if a >= b { 0.0 } else { v[a..b].iter().sum::<f32>() / (b - a) as f32 }
}

/// Stacco al battito `i`: quanto esplode il suono rispetto ai battiti precedenti.
fn jump(bf: &BeatFeat, i: usize) -> f32 {
    let i = i as isize;
    let d = |v: &[f32], pre: isize, post: isize| avg(v, i, i + post) - avg(v, i - pre, i);
    let short = 1.0 * d(&bf.sub, 4, 4) + 0.6 * d(&bf.loud, 4, 4) + 0.5 * d(&bf.full, 4, 4) + 0.4 * d(&bf.act, 4, 4);
    let long = 1.0 * d(&bf.sub, 16, 16) + 0.5 * d(&bf.loud, 16, 16) + 0.6 * d(&bf.full, 16, 16) + 0.6 * d(&bf.act, 16, 16);
    0.5 * short + 0.5 * long
}

fn find_downbeat(f: &Features, bf: &BeatFeat, beats: &[f64]) -> usize {
    let n = beats.len();
    let mut score = [0.0f32; 4];
    let k: Vec<f32> = beats.iter().map(|&b| max_around(&f.kick, b, 0.02)).collect();
    let s: Vec<f32> = beats.iter().map(|&b| max_around(&f.snare, b, 0.02)).collect();
    for i in 0..n {
        let p = i % 4;
        score[p] += k[i] / n as f32 * 2.0;
        // half-time: rullante sul 3
        score[(p + 2) % 4] += (s[i] - 0.6 * k[i]).max(0.0) / n as f32 * 2.5;
    }
    // ripartenze secche: un battito pieno dopo due vuoti è quasi sempre un "uno"
    let raw: Vec<f32> = (0..n).map(|i| 0.9 * bf.sub[i] + 0.7 * bf.loud[i] + 0.9 * bf.act[i]).collect();
    for i in 2..n {
        let d = raw[i] - 0.5 * (raw[i - 1] + raw[i - 2]);
        score[i % 4] += (d - 1.2).clamp(0.0, 4.0) / n as f32 * 5.0;
    }
    // gli stacchi grossi cadono quasi sempre sull'uno
    let mut js: Vec<(f32, usize)> = (4..n.saturating_sub(8)).map(|i| (jump(bf, i), i)).collect();
    js.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut used: Vec<usize> = Vec::new();
    for (j, i) in js {
        if used.len() >= 6 || j < 0.8 {
            break;
        }
        if used.iter().any(|u| u.abs_diff(i) < 12) {
            continue;
        }
        used.push(i);
        score[i % 4] += 0.28 * j;
    }
    (0..4).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap_or(0)
}

fn otsu(v: &[f32]) -> f32 {
    let lo = v.iter().cloned().fold(f32::MAX, f32::min);
    let hi = v.iter().cloned().fold(f32::MIN, f32::max);
    let mut best = (0.0f32, (lo + hi) * 0.5);
    for i in 1..40 {
        let t = lo + (hi - lo) * i as f32 / 40.0;
        let (mut a, mut b, mut na, mut nb) = (0.0, 0.0, 0.0f32, 0.0f32);
        for &x in v {
            if x < t {
                a += x;
                na += 1.0;
            } else {
                b += x;
                nb += 1.0;
            }
        }
        if na < 1.0 || nb < 1.0 {
            continue;
        }
        let d = b / nb - a / na;
        let s = na * nb * d * d;
        if s > best.0 {
            best = (s, t);
        }
    }
    best.1
}

fn find_drops(bf: &BeatFeat, beats: &[f64], down: usize, duration: f64) -> (Vec<Drop>, Vec<f64>, Vec<f32>) {
    let n = beats.len();
    let raw: Vec<f32> = (0..n)
        .map(|i| 0.9 * bf.sub[i] + 0.7 * bf.loud[i] + 0.8 * bf.full[i] + 0.9 * bf.act[i])
        .collect();
    // intensità su finestre di 2 battute, senza farsi ingannare dai singoli stop
    let smooth: Vec<f32> = (0..n as isize)
        .map(|i| {
            let mut w: Vec<f32> = raw[(i - 6).max(0) as usize..((i + 7) as usize).min(n)].to_vec();
            w.sort_by(|a, b| a.total_cmp(b));
            w[w.len() * 65 / 100] // più alto della mediana: i drop pieni di stop restano interi
        })
        .collect();
    let (lo, hi) = (percentile(&smooth, 0.05), percentile(&smooth, 0.97));
    let energy: Vec<f32> = smooth.iter().map(|x| ((x - lo) / (hi - lo).max(0.1)).clamp(0.0, 1.0)).collect();
    if n < 48 {
        return (vec![], vec![], energy);
    }

    // Un drop è a piena potenza rispetto al RESTO del brano, non solo rispetto a prima.
    let top = percentile(&smooth, 0.90);
    let spread = (top - percentile(&smooth, 0.25)).max(1.0);
    let thr = (top - (0.38 * spread).clamp(0.9, 2.2)).max(otsu(&smooth));

    // "Botto" al battito i: i due battiti prima (il vuoto) contro i quattro dopo,
    // più il confronto fra la frase precedente e quella che parte.
    let ii = |i: usize| i as isize;
    let hit: Vec<f32> = (0..n)
        .map(|i| {
            if i < 8 || i + 8 > n {
                return 0.0;
            }
            let short = avg(&raw, ii(i), ii(i) + 4) - avg(&raw, ii(i) - 2, ii(i));
            let mid = avg(&raw, ii(i), ii(i) + 8) - avg(&raw, ii(i) - 8, ii(i));
            let sub = avg(&bf.sub, ii(i), ii(i) + 8) - avg(&bf.sub, ii(i) - 4, ii(i));
            let long = avg(&raw, ii(i), ii(i) + 24) - avg(&raw, ii(i) - 24, ii(i));
            let v = 0.35 * short + 0.45 * mid + 0.5 * sub + 0.45 * long;
            if i % 4 == down { v * 1.12 + 0.1 } else { v * 0.9 }
        })
        .collect();

    // zone a piena potenza
    let mut zones: Vec<(usize, usize)> = Vec::new();
    let mut s: Option<usize> = None;
    for i in 0..=n {
        let on = i < n && smooth[i] >= thr;
        match (on, s) {
            (true, None) => s = Some(i),
            (false, Some(a)) => {
                match zones.last_mut() {
                    Some(l) if a - l.1 <= 9 => l.1 = i, // fill o stop breve: stessa zona
                    _ => zones.push((a, i)),
                }
                s = None;
            }
            _ => {}
        }
    }
    let mut drops: Vec<Drop> = Vec::new();
    let mut impacts: Vec<f64> = Vec::new();
    for (a, b) in zones {
        if b - a < 14 {
            continue;
        }
        let w0 = a.saturating_sub(10).max(1);
        let w1 = (a + 72).min(b.saturating_sub(12)).max(w0 + 1);
        // conta anche che dopo il botto si resti al livello pieno della zona
        let body = {
            let mut v = raw[a..b].to_vec();
            v.sort_by(|x, y| x.total_cmp(y));
            v[v.len() / 2]
        };
        let sc = |i: usize| hit[i] - 1.3 * (body - avg(&raw, ii(i), ii(i) + 14)).max(0.0);
        let peak = (w0..w1).map(sc).fold(0.0, f32::max);
        let mut start = (w0..w1).find(|&i| sc(i) >= peak * 0.82).unwrap_or(a);
        for i in start..(start + 4).min(w1) {
            if sc(i) > sc(start) {
                start = i;
            }
        }
        // un vuoto poco dopo, seguito da un botto altrettanto forte: il drop vero è quello
        for i in start + 8..(start + 40).min(w1) {
            let hole = avg(&raw, ii(i) - 3, ii(i));
            if i % 4 == down && hole < thr - 1.1 && sc(i) >= sc(start) * 0.9 {
                start = i;
                break;
            }
        }
        // a parità (quasi) di botto vince l'uno della battuta
        for i in start.saturating_sub(1)..=(start + 2).min(n - 1) {
            if start % 4 != down && i % 4 == down && sc(i) >= sc(start) * 0.8 {
                start = i;
                break;
            }
        }
        let power = (hit[start] / 5.5).clamp(0.0, 1.0);
        if power < 0.25 || b <= start + 12 {
            continue;
        }
        let end = if b < n { beats[b] } else { duration };
        drops.push(Drop { start: beats[start], end, power });
    }
    // una zona rumorosa che sfocia in un drop molto più forte era solo il suo build-up
    let period = (beats[n - 1] - beats[0]) / (n - 1) as f64;
    let mut i = 0;
    while i + 1 < drops.len() {
        if drops[i + 1].start - drops[i].end < 40.0 * period && drops[i].power < drops[i + 1].power * 0.8 && drops[i].end - drops[i].start < 64.0 * period {
            let d = drops.remove(i);
            impacts.retain(|t| *t < d.start || *t > d.end);
        } else {
            i += 1;
        }
    }
    (drops, impacts, energy)
}

/// Pause dentro i drop: il volume crolla per almeno mezzo battito e poi riparte.
fn find_breaks(f: &Features, beats: &[f64], drops: &[Drop]) -> Vec<(f64, f64)> {
    let loud = moving_avg(&f.loud, 8); // ±40 ms
    let mut out = Vec::new();
    let nb = beats.len();
    if nb < 4 {
        return out;
    }
    let per = (beats[nb - 1] - beats[0]) / (nb - 1) as f64;
    for d in drops {
        let (a, b) = (((d.start + per) * FPS) as usize, ((d.end * FPS) as usize).min(loud.len()));
        if b <= a + 100 {
            continue;
        }
        let mut v = loud[a..b].to_vec();
        v.sort_by(|x, y| x.total_cmp(y));
        let body = v[v.len() * 6 / 10];
        let (low, back) = (body - 11.0, body - 5.0);
        let mut i = a;
        while i < b {
            if loud[i] >= low {
                i += 1;
                continue;
            }
            let s = i;
            while i < b && loud[i] < back {
                i += 1;
            }
            let (t0, t1) = (s as f64 / FPS, i as f64 / FPS);
            let len = t1 - t0;
            // pausa vera: almeno un terzo di battito, al massimo 8 battiti (oltre, il drop è finito)
            if len >= (0.30 * per).max(0.12) && len <= 8.0 * per && i < b && t1 < d.end - 2.0 * per {
                // la ripartenza cade quasi sempre su un battito: se è lì vicino, ci si aggancia
                let k = beats.partition_point(|x| *x < t1);
                let near = [k.saturating_sub(1), k.min(nb - 1)].into_iter().map(|j| beats[j]).min_by(|x, y| (x - t1).abs().total_cmp(&(y - t1).abs())).unwrap();
                let t1 = if (near - t1).abs() < 0.07 { near } else { t1 };
                out.push((t0, t1));
            }
            i += 1;
        }
    }
    out
}

// ───────────────────────── colpi ─────────────────────────

/// Curva dei colpi: quanto sale, istante per istante, l'energia nelle varie bande.
/// Finestre molto corte, così due attacchi a 30-40 ms restano due picchi distinti.
fn hit_curve(tr: &Track) -> Vec<f32> {
    let sr = tr.sr as f64;
    let mono: Vec<f32> = tr.frames.iter().map(|f| (f[0] + f[1]) * 0.5).collect();
    let n = (tr.duration() * HIT_FPS) as usize;
    // livello del brano: la compressione logaritmica deve lavorare uguale su file forti e piano
    let mut rms: Vec<f32> = mono.chunks(4096).map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt()).collect();
    rms.sort_by(|a, b| a.total_cmp(b));
    let level = rms.get(rms.len() * 95 / 100).copied().unwrap_or(0.0);
    let gain = 300.0 * (0.3 / level.max(1e-4)).clamp(0.5, 10.0);
    let mut planner = RealFftPlanner::<f32>::new();
    // (finestra, distanza di confronto in fotogrammi, bande in Hz)
    let passes: [(usize, usize, &[(f64, f64)]); 2] = [
        (1024, 6, &[(35.0, 140.0)]),
        (512, 4, &[(170.0, 600.0), (600.0, 2200.0), (2200.0, 6500.0), (6500.0, 15000.0)]),
    ];
    let mut bands: Vec<Vec<f32>> = Vec::new();
    for (size, lag, hz) in passes {
        let fft = planner.plan_fft_forward(size);
        let win: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos()).collect();
        let nb = size / 2 + 1;
        let bin = |f: f64| ((f * size as f64 / sr).round() as usize).clamp(1, nb - 2);
        let edges: Vec<(usize, usize)> = hz.iter().map(|&(a, b)| (bin(a), bin(b))).collect();
        let mut flux = vec![vec![0.0f32; n]; hz.len()];
        let mut hist = vec![vec![0.0f32; nb]; lag + 1];
        let (mut buf, mut out) = (fft.make_input_vec(), fft.make_output_vec());
        let scale = 4.0 / size as f32;
        for f in 0..n {
            let c = (f as f64 / HIT_FPS * sr) as isize - (size / 2) as isize;
            for i in 0..size {
                let j = c + i as isize;
                buf[i] = if j >= 0 && (j as usize) < mono.len() { mono[j as usize] * win[i] } else { 0.0 };
            }
            fft.process(&mut buf, &mut out).ok();
            let (cur, old) = (f % (lag + 1), (f + 1) % (lag + 1));
            for k in 0..nb {
                hist[cur][k] = (1.0 + gain * out[k].norm() * scale).ln();
            }
            if f > lag {
                let p = &hist[old];
                for (b, &(lo, hi)) in edges.iter().enumerate() {
                    // confronto col massimo dei bin vicini: vibrati e glissati non contano
                    let s: f32 = (lo..=hi).map(|k| (hist[cur][k] - p[k - 1].max(p[k]).max(p[k + 1])).max(0.0)).sum();
                    flux[b][f] = s / (hi - lo + 1) as f32;
                }
            }
        }
        bands.extend(flux);
    }
    for b in bands.iter_mut() {
        normalize_with(b, HIT_FPS, 6);
    }
    // un colpo che riempie più bande pesa di più di un ticchettio in una sola
    let raw: Vec<f32> = (0..n)
        .map(|i| {
            let mut v = [bands[0][i], bands[1][i], bands[2][i], bands[3][i], bands[4][i]];
            v.sort_by(|a, b| b.total_cmp(a));
            0.55 * v[0] + 0.35 * v[1] + 0.2 * v[2]
        })
        .collect();
    (0..n).map(|i| 0.25 * raw[i.saturating_sub(1)] + 0.5 * raw[i] + 0.25 * raw[(i + 1).min(n - 1)]).collect()
}

/// Picchi della curva dei colpi: (tempo, forza).
fn find_hits(c: &[f32]) -> Vec<(f64, f32)> {
    let base = moving_avg(c, 30);
    let mut out: Vec<(usize, f64, f32)> = Vec::new();
    for i in 8..c.len().saturating_sub(8) {
        let v = c[i];
        if v < 0.13 || v < base[i] * 1.3 + 0.03 || c[i - 7..i].iter().any(|&x| x >= v) || c[i + 1..i + 8].iter().any(|&x| x > v) {
            continue;
        }
        if let Some(l) = out.last_mut() {
            let (j, w) = (l.0, l.2);
            let dip = c[j..i].iter().cloned().fold(f32::MAX, f32::min);
            // l'ondeggiare di un suono appena partito non è un colpo nuovo
            if i - j < 40 && (v < 0.30 * w || dip > 0.60 * v.min(w)) {
                if v <= w {
                    continue;
                }
                // due gradini della stessa salita: conta quello più netto
                out.pop();
            } else if i - j < 25 && (v < 0.55 * w || dip > 0.42 * v.min(w)) {
                // entro 50 ms servono due attacchi ben separati; altrimenti è un colpo solo,
                // che comincia dal primo (il "tic" di una cassa e poi il corpo)
                if w >= 0.5 * v {
                    l.2 = v.max(w);
                    continue;
                }
                out.pop();
            }
        }
        let (y0, y2) = (c[i - 1], c[i + 1]);
        let den = y0 - 2.0 * v + y2;
        let off = if den.abs() > 1e-6 { (0.5 * (y0 - y2) / den).clamp(-0.5, 0.5) } else { 0.0 };
        out.push((i, (i as f64 + off as f64) / HIT_FPS, v));
    }
    out.into_iter().map(|x| (x.1, x.2)).collect()
}

// ───────────────────────── eventi ─────────────────────────

/// Posizione nel battito → (posizione agganciata, tipo, distanza in secondi)
fn snap(frac: f64, period: f64, triplet: bool) -> (f64, u8, f64) {
    let mut best = (0.0, 0u8, f64::MAX);
    let straight: [(f64, u8); 5] = [(0.0, 0), (0.25, 2), (0.5, 1), (0.75, 2), (1.0, 0)];
    let trip: [(f64, u8); 5] = [(0.0, 0), (1.0 / 3.0, 3), (0.5, 1), (2.0 / 3.0, 3), (1.0, 0)];
    for (p, k) in if triplet { trip } else { straight } {
        let d = (frac - p).abs() * period;
        if d < best.2 {
            best = (p, k, d);
        }
    }
    best
}

fn find_events(f: &Features, hits: &[f32], beats: &[f64], duration: f64) -> Vec<Event> {
    let n = f.n;
    // prima passata: i colpi veri e propri
    let mut peaks = find_hits(hits);

    // Seconda passata sulla melodia: voci e synth dall'attacco morbido non fanno
    // "scattare" il flusso, ma si vedono come altezze nuove che compaiono e restano.
    let mb = moving_avg(&f.melody, 40);
    let mut soft: Vec<(f64, f32)> = Vec::new();
    for i in 12..n.saturating_sub(12) {
        let v = f.melody[i];
        if v < 0.34 || v < mb[i] * 1.15 {
            continue;
        }
        if f.melody[i - 12..i].iter().any(|&x| x >= v) || f.melody[i + 1..i + 13].iter().any(|&x| x > v) {
            continue;
        }
        // la novità tonale è larga: l'attacco vero è dove il flusso dei medi
        // o l'energia salgono di più, nei 50 ms attorno
        let (a, b) = (i - 10, (i + 10).min(n - 2));
        let mut best = (i, 0.0f32);
        for j in a..=b {
            let s = f.lead[j] + 0.08 * (f.mid[j + 1] - f.mid[j.saturating_sub(1)]).max(0.0);
            if s > best.1 {
                best = (j, s);
            }
        }
        let t = best.0 as f64 / FPS + if best.1 > 0.12 { ONSET_BIAS } else { 0.0 };
        let k = peaks.partition_point(|p| p.0 < t);
        let free = |j: usize| peaks.get(j).map(|p| (p.0 - t).abs() > 0.055).unwrap_or(true);
        if free(k) && (k == 0 || free(k - 1)) {
            soft.push((t, -v)); // segno meno = attacco morbido
        }
    }
    // terza passata: attacchi armonici precisi (sillabe, note di synth) coperti dalla batteria
    let hbase = moving_avg(&f.harm, 30);
    for i in 8..n.saturating_sub(8) {
        let v = f.harm[i];
        if v < 0.30 || v < hbase[i] * 1.3 {
            continue;
        }
        if f.harm[i - 8..i].iter().any(|&x| x >= v) || f.harm[i + 1..i + 9].iter().any(|&x| x > v) {
            continue;
        }
        let t = i as f64 / FPS + ONSET_BIAS;
        let k = peaks.partition_point(|p| p.0 < t);
        let near = |j: usize| peaks.get(j).map(|p| (p.0 - t).abs() < 0.045).unwrap_or(false);
        let ks = soft.partition_point(|p| p.0 < t);
        let near_s = |j: usize| soft.get(j).map(|p| (p.0 - t).abs() < 0.045).unwrap_or(false);
        if !near(k) && !(k > 0 && near(k - 1)) && !near_s(ks) && !(ks > 0 && near_s(ks - 1)) {
            soft.push((t, -(0.45 + 0.5 * v.min(1.0))));
        }
    }
    soft.sort_by(|a, b| a.0.total_cmp(&b.0));
    peaks.extend(soft);
    peaks.sort_by(|a, b| a.0.total_cmp(&b.0));

    // per ogni battito: dritto o terzinato? Si decide su finestre di 4 battiti
    let nb = beats.len();
    if nb < 2 {
        return vec![];
    }
    let per = |b: usize| if b + 1 < nb { beats[b + 1] - beats[b] } else { beats[nb - 1] - beats[nb - 2] };
    let mut sc = vec![(0.0f32, 0.0f32); nb];
    let mut bi = 0usize;
    let locate = |t: f64, bi: &mut usize| {
        while *bi + 1 < nb && beats[*bi + 1] <= t {
            *bi += 1;
        }
        *bi
    };
    for &(t, v) in &peaks {
        if t < beats[0] || v < 0.0 {
            continue;
        }
        let b = locate(t, &mut bi);
        let p = per(b);
        let fr = (t - beats[b]) / p;
        let g = |c: f64| (-0.5 * ((fr - c) * p / 0.012).powi(2)).exp() as f32 * v;
        sc[b].0 += g(0.25) + g(0.75);
        sc[b].1 += g(1.0 / 3.0) + g(2.0 / 3.0);
    }
    let trip: Vec<bool> = (0..nb)
        .map(|b| {
            let a = b.saturating_sub(1);
            let e = (b + 2).min(nb);
            let s: f32 = sc[a..e].iter().map(|x| x.0).sum();
            let t: f32 = sc[a..e].iter().map(|x| x.1).sum();
            t > s * 1.4 + 0.25
        })
        .collect();

    let mut ev: Vec<Event> = Vec::new();
    let mut bi = 0usize;
    for &(t, v) in &peaks {
        if t > duration - 0.2 {
            continue;
        }
        let b = if t < beats[0] { 0 } else { locate(t, &mut bi) };
        let p = per(b);
        let fr = (t - beats[b]) / p;
        let (whole, fr) = if fr < 0.0 { (fr.floor(), fr - fr.floor()) } else { (0.0, fr.min(1.0)) };
        let (pos, kind, dist) = snap(fr, p, trip[b]);
        // La nota segue SEMPRE il suono: si aggancia alla griglia solo se ci sta già
        // (entro il rumore della misura). La griglia serve a classificare, non a spostare:
        // swing, voci in anticipo e parlato restano dove sono davvero.
        let (time, beat, sub) = if dist <= 0.008 {
            (beats[b] + (whole + pos) * p, b as f64 + whole + pos, kind)
        } else if dist <= if v < 0.0 { 0.040 } else { 0.034 } {
            (t, b as f64 + whole + fr, kind)
        } else {
            (t, b as f64 + whole + fr, 4)
        };
        if time < 0.3 || (v < 0.0 && sub == 4 && v > -0.42) {
            continue;
        }
        let m = |c: &[f32]| max_around(c, t - ONSET_BIAS, 0.0151);
        // altezza stabile poco dopo l'attacco
        let i0 = ((t + 0.02) * FPS) as usize;
        let mut ps: Vec<f32> = f.pitch[i0.min(n)..(i0 + 12).min(n)].iter().cloned().filter(|x| *x >= 0.0).collect();
        ps.sort_by(|a, b| a.total_cmp(b));
        let pitch = if ps.len() >= 5 { ps[ps.len() / 2] } else { -1.0 };
        // durata: la banda media resta su finché non cala di 7 dB o arriva un altro attacco forte
        let i1 = (((t + 0.03) * FPS) as usize).min(n - 1);
        let refe = mean_between(&f.mid, t + 0.02, t + 0.08);
        let reft = f.tonal[i1];
        let mut j = i1;
        while j < n && j - i1 < (4.0 * FPS) as usize {
            let tonal_ok = reft > 0.8 && f.tonal[j] > reft * 0.45;
            if f.mid[j] < refe - 7.0 || refe < -32.0 || (!tonal_ok && f.mid[j] < refe - 4.0) {
                break;
            }
            j += 1;
        }
        let e = Event {
            time,
            beat,
            sub,
            // un attacco morbido vale poco come colpo: entra dove non c'è di meglio
            hit: if v > 0.0 { v } else { -0.5 * v },
            kick: m(&f.kick),
            snare: m(&f.snare),
            hat: m(&f.hat),
            lead: m(&f.lead).max(0.8 * max_around(&f.melody, t, 0.03)).max(max_around(&f.harm, t - ONSET_BIAS, 0.0151)),
            pitch,
            sustain: (j - i1) as f64 / FPS,
        };
        if let Some(l) = ev.last_mut() {
            if e.time - l.time < 0.022 {
                // doppione (o quasi): si fondono le forze
                let keep_new = e.hit > l.hit;
                let hit = l.hit.max(e.hit);
                let (k, s, h, d) = (l.kick.max(e.kick), l.snare.max(e.snare), l.hat.max(e.hat), l.lead.max(e.lead));
                if keep_new {
                    *l = e;
                }
                l.hit = hit;
                l.kick = k;
                l.snare = s;
                l.hat = h;
                l.lead = d;
                continue;
            }
        }
        ev.push(e);
    }
    ev
}

// ───────────────────────── ingresso ─────────────────────────

pub fn analyze(tr: &Track, progress: &dyn Fn(f32)) -> Analysis {
    let duration = tr.duration();
    let f = features(tr, progress);
    let env = sharpen(&f.onset);
    let segments = tempo_map(&env, duration);
    progress(0.92);
    let beats = beats_from(&segments, duration);
    let bf = beat_features(&f, &beats, duration);
    let downbeat = find_downbeat(&f, &bf, &beats);
    let (drops, impacts, energy) = find_drops(&bf, &beats, downbeat, duration);
    let breaks = find_breaks(&f, &beats, &drops);
    let hits = hit_curve(tr);
    let events = find_events(&f, &hits, &beats, duration);
    progress(1.0);
    Analysis { duration, segments, beats, downbeat, drops, impacts, energy, events, breaks }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_track(bpm: f64, offset: f64, secs: f64) -> Track {
        let sr = 44100u32;
        let mut frames = vec![[0.0f32; 2]; (secs * sr as f64) as usize];
        let mut t = offset;
        while t < secs - 0.2 {
            let s = (t * sr as f64) as usize;
            for i in 0..4000 {
                let x = i as f32 / sr as f32;
                let v = (-x * 45.0).exp() * ((x * 60.0 * 6.283).sin() * 0.5 + (x * 900.0 * 6.283).sin() * 0.2 + (x * 4100.0 * 6.283).sin() * 0.2);
                frames[s + i] = [v, v];
            }
            t += 60.0 / bpm;
        }
        Track { sr, frames }
    }

    /// Tempo e fase devono tornare entro pochi millisecondi.
    #[test]
    fn timing_bias() {
        for (bpm, off) in [(140.0, 0.35), (150.0, 0.212), (128.5, 0.4), (174.0 / 2.0, 0.5)] {
            let tr = click_track(bpm, off, 60.0);
            let a = analyze(&tr, &|_| {});
            let s = &a.segments[0];
            let p = 60.0 / s.bpm;
            let d = (s.offset - off) / p;
            let err = (d - d.round()) * p * 1000.0;
            println!("bpm {bpm} -> {:.3}  errore fase {err:.2} ms", s.bpm);
            assert!((s.bpm - bpm).abs() < 0.05);
            assert!(err.abs() < 4.0);
        }
    }
}
