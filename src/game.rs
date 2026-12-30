//! La partita: giudizio delle note, punteggio, regia visiva dei drop.

use crate::audio::{Audio, GameClock, Sfx};
use crate::chart::{Chart, Diff, Note, SongMap};
use crate::decode::Track;
use crate::gfx::*;
use crate::input::{key_index, Input};
use crate::mods::{self, Mods};
use crate::stats::{Fingers, Tracker};
use crate::store::Settings;
use macroquad::prelude::*;
use macroquad::rand::gen_range;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

const VANISH: f32 = 170.0;
const HIT: f32 = 930.0;
const DEPTH: f32 = 2.6;
const BANDS: usize = 32;


pub const C_BLUE: Color = Color::new(0.16, 0.62, 1.0, 1.0);
pub const C_VIOLET: Color = Color::new(0.50, 0.38, 1.0, 1.0);
pub const C_MAGENTA: Color = Color::new(0.88, 0.20, 1.0, 1.0);
pub const C_RED: Color = Color::new(1.0, 0.22, 0.30, 1.0);
pub const C_GOLD: Color = Color::new(1.0, 0.84, 0.28, 1.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Judge {
    Perfect,
    Good,
    Ok,
    Miss,
}

impl Judge {
    pub fn label(self) -> &'static str {
        match self {
            Judge::Perfect => "PERFECT",
            Judge::Good => "GOOD",
            Judge::Ok => "OK",
            Judge::Miss => "MISS",
        }
    }
    pub fn color(self) -> Color {
        match self {
            Judge::Perfect => C_GOLD,
            Judge::Good => rgb(100, 255, 130),
            Judge::Ok => rgb(200, 200, 215),
            Judge::Miss => rgb(255, 70, 70),
        }
    }
    pub fn weight(self) -> f64 {
        match self {
            Judge::Perfect => 1.0,
            Judge::Good => 0.67,
            Judge::Ok => 0.33,
            Judge::Miss => 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum St {
    Wait,
    Hit,
    Missed,
    Holding,
    Done,
    Broken,
}

struct Spark {
    p: Vec2,
    v: Vec2,
    life: f32,
    decay: f32,
    r: f32,
    c: Color,
}
struct Ring {
    p: Vec2,
    r: f32,
    grow: f32,
    life: f32,
    decay: f32,
    w: f32,
    c: Color,
}
struct Star {
    a: f32,
    z: f32,
    s: f32,
}

#[derive(Clone)]
pub struct Stats {
    pub score: u32,
    pub acc: f32,
    pub max_combo: u32,
    pub counts: [u32; 4],
    pub offsets: Vec<f32>,
    pub drops_hit: u32,
    pub drops_total: u32,
    pub auto: bool,
    pub full_combo: bool,
    pub mods: Mods,
    pub failed: bool,
    pub potg: Option<Replay>,
    /// secondi di brano giocati
    pub played: f32,
    pub fingers: Fingers,
}

impl Stats {
    pub fn rank(&self) -> &'static str {
        if self.failed {
            return "F";
        }
        rank_of(self.acc)
    }
}

pub fn rank_of(acc: f32) -> &'static str {
    match acc {
        a if a >= 99.95 => "SS",
        a if a >= 95.0 => "S",
        a if a >= 90.0 => "A",
        a if a >= 80.0 => "B",
        a if a >= 70.0 => "C",
        _ => "D",
    }
}

/// Il momento migliore della partita, rigiocabile: tasti registrati col tempo del brano.
#[derive(Clone)]
pub struct Replay {
    pub t0: f64,
    pub t1: f64,
    pub keys: Vec<(f64, u8, bool)>,
    pub combo0: u32,
    pub flow0: f32,
    pub label: String,
}

pub enum Outcome {
    Continue,
    Quit,
    Restart,
    Finished(Stats),
}

pub struct Game {
    map: Arc<SongMap>,
    chart: Chart,
    track: Arc<Track>,
    st: Vec<St>,
    lanes: Vec<Vec<usize>>,
    next: Vec<usize>,
    clock: GameClock,
    pub t: f64,
    win: (f64, f64, f64),
    auto: bool,
    mods: Mods,
    labels: Vec<String>,
    resumed: f64,
    health: f32,
    hp_shown: f32,
    hp_hit: f32,
    failed: Option<f32>,
    down: Vec<u32>,
    flash_key: Vec<f32>,
    beam: Vec<(f32, Color)>,
    holding: Vec<Option<usize>>,
    // punteggio
    base: f64,
    combo_pts: f64,
    combo_max_pts: f64,
    elements: f64,
    judged: f64,
    weight: f64,
    bonus: u32,
    combo: u32,
    max_combo: u32,
    counts: [u32; 4],
    offsets: Vec<f32>,
    marks: Vec<(f32, f32, Color)>,
    // regia
    flow: f32,
    drop_i: f32,
    tension: f32,
    approach_k: f64,
    fired: Vec<bool>,
    events: Vec<(f64, f32, bool)>, // tempo, potenza, vero drop
    wall_hits: Vec<(u32, bool)>,
    drops_hit: u32,
    shake: f32,
    zoom: f32,
    flash: f32,
    aberr: f32,
    shock: Option<(f32, f32)>, // età, forza
    slam: Option<(f32, String, Color, f32)>,
    judge_fx: Option<(Judge, f32, f32)>,
    combo_bump: f32,
    miss_fx: f32,
    perfects: u32,
    sparks: Vec<Spark>,
    rings: Vec<Ring>,
    stars: Vec<Star>,
    ray_rot: f32,
    // spettro
    fft: Arc<dyn RealToComplex<f32>>,
    bars: [f32; BANDS],
    side_kick: [f32; 2],
    bass: f32,
    bass_slow: f32,
    pulse: f32,
    last_beat: i64,
    // stato
    pub paused: bool,
    rec: Vec<(f64, u8, bool)>,
    /// chi ha suonato cosa: finisce nelle statistiche
    log: Tracker,
    /// tempo, peso, tipo (0-3 giudizio, 4 muro, 5 traguardo combo), combo, flusso
    jlog: Vec<(f64, f32, u8, u32, f32)>,
    replay: Option<(Replay, usize)>,
    pause_sel: usize,
    finish: f32,
    fade: f32,
    time: f32,
    title: String,
}

pub fn lane_color(i: usize, k: usize) -> Color {
    match (k, i) {
        (1, _) => C_MAGENTA,
        (_, 0) => C_BLUE,
        (4, 1) => C_VIOLET,
        (4, 2) | (3, 1) => C_MAGENTA,
        _ => C_RED,
    }
}

fn persp(d: f32) -> f32 {
    1.0 / (1.0 + DEPTH * d).max(0.35)
}

impl Game {
    pub fn new(title: &str, map: Arc<SongMap>, diff: Diff, track: Arc<Track>, set: &Settings, audio: &mut Audio, input: &mut Input, mods: Mods) -> Game {
        let base = map.charts.iter().find(|c| c.diff == diff).unwrap_or(&map.charts[0]);
        let chart = mods::apply(base, mods);
        let auto = mods.auto;
        let k = chart.keys;
        let mut lanes = vec![Vec::new(); k];
        for (i, n) in chart.notes.iter().enumerate() {
            lanes[n.lane as usize % k].push(i);
        }
        let holds = chart.notes.iter().filter(|n| n.len > 0.0).count();
        let elements = (chart.notes.len() + holds).max(1) as f64;
        let combo_max_pts = (1..=elements as u32).map(|c| c.min(100) as f64).sum();
        let mut events: Vec<(f64, f32, bool)> = map.drops.iter().map(|d| (d.start, 0.55 + 0.45 * d.power, true)).collect();
        events.extend(map.impacts.iter().map(|t| (*t, 0.5, false)));
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut g = Game {
            st: vec![St::Wait; chart.notes.len()],
            next: vec![0; k],
            lanes,
            clock: GameClock::new(0.0),
            t: 0.0,
            win: diff.windows(),
            auto,
            mods,
            labels: Vec::new(),
            resumed: -1.0,
            health: 1.0,
            hp_shown: 1.0,
            hp_hit: 0.0,
            failed: None,
            down: vec![0; k],
            flash_key: vec![0.0; k],
            beam: vec![(0.0, WHITE); k],
            holding: vec![None; k],
            base: 0.0,
            combo_pts: 0.0,
            combo_max_pts,
            elements,
            judged: 0.0,
            weight: 0.0,
            bonus: 0,
            combo: 0,
            max_combo: 0,
            counts: [0; 4],
            offsets: vec![],
            marks: vec![],
            flow: 0.0,
            drop_i: 0.0,
            tension: 0.0,
            approach_k: 1.0,
            fired: vec![false; events.len()],
            wall_hits: vec![(0, false); events.len()],
            events,
            drops_hit: 0,
            shake: 0.0,
            zoom: 0.0,
            flash: 0.0,
            aberr: 0.0,
            shock: None,
            slam: None,
            judge_fx: None,
            combo_bump: 0.0,
            miss_fx: 0.0,
            perfects: 0,
            sparks: Vec::with_capacity(600),
            rings: vec![],
            stars: (0..150).map(|_| Star { a: gen_range(0.0, std::f32::consts::TAU), z: gen_range(0.05, 1.0), s: gen_range(0.6, 1.6) }).collect(),
            ray_rot: 0.0,
            fft: RealFftPlanner::<f32>::new().plan_fft_forward(2048),
            bars: [0.0; BANDS],
            side_kick: [0.0; 2],
            bass: 0.0,
            bass_slow: 0.0,
            pulse: 0.0,
            last_beat: -1,
            paused: false,
            rec: Vec::with_capacity(4096),
            // con le mod x2 non si può sapere quale delle due dita ha mancato una nota
            log: Tracker::new(&chart, !auto && !mods.dual),
            jlog: Vec::with_capacity(4096),
            replay: None,
            pause_sel: 0,
            finish: 0.0,
            fade: 0.0,
            time: 0.0,
            title: title.to_string(),
            map,
            chart,
            track,
        };
        let first = g.chart.notes.first().map(|n| n.t).unwrap_or(0.0);
        let from = (first - 3.0).min(-1.2);
        g.start_at(from, 0.02, set, audio, input);
        g
    }

    fn start_at(&mut self, from: f64, fade: f32, set: &Settings, audio: &mut Audio, input: &mut Input) {
        audio.play(&self.track, from, fade);
        self.clock.reset(from);
        self.t = from - set.offset;
        let k = self.chart.keys;
        let names = mods::bindings(set, k, self.mods);
        self.labels = mods::lane_labels(&names, k);
        self.log.bind(&names, k);
        let b: Vec<(usize, usize)> = names.iter().filter_map(|(n, l)| key_index(n).map(|i| (i, *l))).collect();
        input.begin(&b);
        for d in self.down.iter_mut() {
            *d = 0;
        }
    }

    /// Salta a un punto del brano (usato per l'intro e per le prove automatiche).
    /// Fa partire il replay di un momento registrato.
    pub fn start_replay(&mut self, r: &Replay, set: &Settings, audio: &mut Audio, input: &mut Input) {
        let i = r.keys.partition_point(|k| k.0 < r.t0 - 0.05);
        self.replay = Some((r.clone(), i));
        self.log.on = false;
        self.seek(r.t0, set, audio, input);
        self.combo = r.combo0;
        self.flow = r.flow0;
        self.fade = 0.0;
        self.time = 0.0;
    }

    /// Sceglie i ~9 secondi migliori: precisione, drop presi in pieno, traguardi di combo.
    fn potg(&self) -> Option<Replay> {
        let j = &self.jlog;
        if (self.auto && std::env::var("RB_POTG_AUTO").is_err()) || j.iter().filter(|x| x.2 <= 2).count() < 12 {
            return None;
        }
        const LEN: f64 = 9.0;
        let w = |x: &(f64, f32, u8, u32, f32)| {
            let d = self.map.drops.iter().any(|d| x.0 >= d.start && x.0 < d.end);
            x.1 * if d && x.1 > 0.0 { 1.5 } else { 1.0 } * (1.0 + x.3.min(200) as f32 / 400.0)
        };
        let (mut best, mut bi) = (f32::MIN, 0usize);
        let (mut b, mut sum) = (0usize, 0.0f32);
        for a in 0..j.len() {
            while b < j.len() && j[b].0 < j[a].0 + LEN {
                sum += w(&j[b]);
                b += 1;
            }
            if sum > best {
                best = sum;
                bi = a;
            }
            sum -= w(&j[a]);
        }
        let start = j[bi].0;
        let mut t0 = start - 1.6;
        // se poco dopo parte un drop, si comincia dal build-up: il botto fa parte dello spettacolo
        if let Some(d) = self.map.drops.iter().find(|d| d.start > t0 && d.start < t0 + 4.0) {
            t0 = d.start - 4.0;
        }
        let last = j.last().map(|x| x.0).unwrap_or(t0);
        let t1 = (t0 + LEN + 2.4).min(last + 0.8);
        let inside: Vec<_> = j.iter().filter(|x| x.0 >= t0 && x.0 <= t1).collect();
        let (mut run, mut top) = (0, 0);
        for x in &inside {
            match x.2 {
                0 => {
                    run += 1;
                    top = top.max(run);
                }
                1..=3 => run = 0,
                _ => {}
            }
        }
        let walls = inside.iter().filter(|x| x.2 == 4).count();
        let label = if walls > 0 {
            format!("Drop preso in pieno, {top} PERFECT di fila")
        } else {
            format!("{top} PERFECT di fila")
        };
        let prev = j.iter().take_while(|x| x.0 < t0).last();
        Some(Replay {
            t0,
            t1,
            keys: self.rec.iter().filter(|k| k.0 >= t0 - 1.0 && k.0 <= t1 + 0.5).copied().collect(),
            combo0: prev.map(|x| x.3).unwrap_or(0),
            flow0: prev.map(|x| x.4).unwrap_or(0.0),
            label,
        })
    }

    pub fn seek(&mut self, t: f64, set: &Settings, audio: &mut Audio, input: &mut Input) {
        self.start_at(t, 0.15, set, audio, input);
        for (i, n) in self.chart.notes.iter().enumerate() {
            if n.t < t && self.st[i] == St::Wait {
                self.st[i] = St::Done;
            }
        }
        for (i, e) in self.events.iter().enumerate() {
            if e.0 < t {
                self.fired[i] = true;
            }
        }
    }

    fn acc(&self) -> f32 {
        if self.judged <= 0.0 { 100.0 } else { (self.weight / self.judged * 100.0) as f32 }
    }
    fn score(&self) -> u32 {
let raw = self.base / self.elements * 750_000.0 + self.combo_pts / self.combo_max_pts * 250_000.0 + self.bonus as f64;
        (raw * self.mods.mult() as f64).round() as u32
    }

    fn lane_x(&self, lane: usize, cx: f32) -> f32 {
        let k = self.chart.keys;
        cx + (lane as f32 - (k as f32 - 1.0) / 2.0) * self.gap()
    }
    fn gap(&self) -> f32 {
        match self.chart.keys {
            1 => 300.0,
            2 => 250.0,
            3 => 190.0,
            _ => 150.0,
        }
    }
    fn road(&self) -> f32 {
        self.gap() * self.chart.keys as f32 / 2.0 + 6.0
    }

    fn hp(&mut self, d: f32) {
        if self.mods.survival && !self.auto && self.failed.is_none() {
            self.health = (self.health + d).clamp(0.0, 1.0);
            if d < 0.0 {
                self.hp_hit = 1.0;
            }
        }
    }

    fn register(&mut self, j: Judge) {
        self.hp(match j {
            Judge::Perfect => mods::HP_PERFECT,
            Judge::Good => mods::HP_GOOD,
            Judge::Ok => mods::HP_OK,
            Judge::Miss => mods::HP_MISS,
        });
        self.judged += 1.0;
        self.weight += j.weight();
        self.base += j.weight();
        self.counts[j as usize] += 1;
        if j == Judge::Miss {
            self.combo = 0;
            self.perfects = 0;
            self.flow *= 0.55;
        } else {
            self.combo += 1;
            self.max_combo = self.max_combo.max(self.combo);
            self.combo_pts += self.combo.min(100) as f64;
            self.combo_bump = 1.0;
            self.flow = (self.flow + match j { Judge::Perfect => 0.022, Judge::Good => 0.013, _ => 0.004 }).min(1.0);
            self.perfects = if j == Judge::Perfect { self.perfects + 1 } else { 0 };
        }
    }

    fn miss(&mut self, i: usize, set: &Settings, audio: &Audio) {
        let n = self.chart.notes[i];
        self.st[i] = St::Missed;
        self.log.miss(i);
        let had = self.combo;
        self.register(Judge::Miss);
        if n.len > 0.0 {
            self.register(Judge::Miss);
        }
        self.judge_fx = Some((Judge::Miss, 1.0, 0.0));
        self.jlog.push((n.t, -6.0, 3, 0, self.flow));
        self.miss_fx = 1.0;
        if set.muffle_on_miss {
            audio.muffle(0.8);
        }
        if had >= 20 {
            audio.sfx(Sfx::Miss, 0.9, 0.0);
        }
        if n.impact {
            self.wall(n, false, audio);
        }
    }

    /// Tiene il conto del "muro" che apre un drop: preso tutto = bonus.
    fn wall(&mut self, n: Note, good: bool, audio: &Audio) {
        let Some(e) = self.events.iter().position(|e| (e.0 - n.t).abs() < 0.08) else { return };
        if !good {
            self.wall_hits[e].1 = true;
            return;
        }
        self.wall_hits[e].0 += 1;
        if self.wall_hits[e].0 as usize >= self.chart.keys && !self.wall_hits[e].1 {
            let real = self.events[e].2;
            self.bonus += if real { 10_000 } else { 4_000 };
            self.jlog.push((n.t, if real { 18.0 } else { 9.0 }, 4, self.combo, self.flow));
            if real {
                self.drops_hit += 1;
            }
            self.flow = (self.flow + 0.25).min(1.0);
            self.flash = self.flash.max(0.35);
            self.shake = self.shake.max(if real { 20.0 } else { 12.0 });
            if real {
                self.slam = Some((0.0, "DROP!".into(), C_GOLD, 1.0));
            }
            audio.sfx(Sfx::Impact, if real { 1.0 } else { 0.6 }, 0.0);
        }
    }

    fn hit(&mut self, i: usize, diff: f64, cx: f32, set: &Settings, audio: &Audio) {
        let n = self.chart.notes[i];
        let a = diff.abs();
        let j = if a <= self.win.0 { Judge::Perfect } else if a <= self.win.1 { Judge::Good } else { Judge::Ok };
        let lane = n.lane as usize;
        self.st[i] = if n.len > 0.0 { St::Holding } else { St::Hit };
        if n.len > 0.0 {
            self.holding[lane] = Some(i);
        }
        self.register(j);
        self.log.hit(i, j, diff);
        self.offsets.push(diff as f32);
        self.marks.push((diff as f32, 1.0, j.color()));
        if self.marks.len() > 22 {
            self.marks.remove(0);
        }
        self.judge_fx = Some((j, 1.0, diff as f32));
        self.jlog.push((n.t, [3.0, 2.0, 0.5, 0.0][j as usize], j as u8, self.combo, self.flow));
        let x = self.lane_x(lane, cx);
        let side = (x - cx) / self.road();
        let s = [Sfx::Kick, Sfx::Snare, Sfx::Hat, Sfx::Lead][(n.layer as usize).min(3)];
        audio.sfx(s, match j { Judge::Perfect => 1.0, Judge::Good => 0.8, _ => 0.55 }, side * 0.4);

        // ── la ricompensa visiva cresce con precisione, flusso e drop ──
        let col = lane_color(lane, self.chart.keys);
        let hot = if j == Judge::Perfect { mix(col, WHITE, 0.45) } else { col };
        let e = set.effects;
        let power = (match j { Judge::Perfect => 1.0, Judge::Good => 0.7, _ => 0.4 }) * (0.75 + 0.5 * self.flow + 0.5 * self.drop_i);
        self.beam[lane] = (1.0, if j == Judge::Perfect { mix(col, C_GOLD, 0.35) } else { col });
        self.side_kick[(side > 0.0) as usize] = 1.0;
        if side.abs() < 0.05 {
            self.side_kick = [1.0; 2];
        }
        let p = vec2(x, HIT);
        self.rings.push(Ring { p, r: 40.0, grow: 520.0 * power, life: 1.0, decay: 3.6, w: 7.0 * power, c: hot });
        if j == Judge::Perfect {
            self.rings.push(Ring { p, r: 20.0, grow: 300.0, life: 1.0, decay: 4.5, w: 3.0, c: C_GOLD });
        }
        for _ in 0..(8.0 + 13.0 * power) as usize {
            let an = gen_range(-std::f32::consts::PI, 0.0);
            let sp = gen_range(160.0, 720.0) * (0.6 + 0.5 * power);
            self.sparks.push(Spark {
                p,
                v: vec2(an.cos() * sp, an.sin() * sp * 1.1),
                life: 1.0,
                decay: gen_range(1.6, 3.4),
                r: gen_range(2.0, 5.5),
                c: if j == Judge::Perfect && gen_range(0.0, 1.0) < 0.35 { C_GOLD } else { hot },
            });
        }
        let accent = matches!(n.layer, 0 | 1) as i32 as f32;
        self.zoom = self.zoom.max((0.006 + 0.010 * self.drop_i) * power * e * (0.6 + 0.4 * accent));
        self.shake = self.shake.max((1.5 + 5.0 * self.drop_i * accent) * power);
        if n.impact {
            self.wall(n, j != Judge::Ok, audio);
        }
        let c = self.combo;
        if c == 50 || (c > 0 && c % 100 == 0) {
            self.jlog.push((n.t, 6.0, 5, c, self.flow));
            let txt = format!("{c} COMBO");
            let cc = [C_BLUE, C_MAGENTA, C_RED, C_GOLD][((c / 100) as usize).min(3)];
            if self.slam.as_ref().map(|s| s.0 > 0.5).unwrap_or(true) {
                self.slam = Some((0.0, txt, cc, 0.6));
            }
            for q in 0..3 {
                self.rings.push(Ring { p: vec2(cx, HIT), r: 40.0 + 60.0 * q as f32, grow: 1500.0, life: 1.0, decay: 1.5, w: 10.0, c: cc });
            }
            audio.sfx(Sfx::Shimmer, 0.8, 0.0);
        }
    }

    fn press(&mut self, lane: usize, t: f64, cx: f32, set: &Settings, audio: &Audio) {
        self.flash_key[lane] = 1.0;
        let Some(&i) = self.lanes[lane].get(self.next[lane]) else { return };
        let d0 = t - self.chart.notes[i].t;
        if d0 < -self.win.2 || d0 > self.win.2 {
            // battere il tempo nelle pause non è un errore: conta solo se una nota è vicina
            if d0.abs() < 1.0 {
                self.log.empty(lane);
            }
            return;
        }
        let mut pick = i;
        // se la nota è già scappata e si sta chiaramente suonando la successiva, il colpo va a quella
        if d0 > self.win.1 {
            if let Some(&j) = self.lanes[lane].get(self.next[lane] + 1) {
                if (t - self.chart.notes[j].t).abs() < d0 * 0.6 {
                    self.miss(i, set, audio);
                    self.next[lane] += 1;
                    pick = j;
                }
            }
        }
        self.next[lane] += 1;
        let d = t - self.chart.notes[pick].t;
        self.hit(pick, d, cx, set, audio);
    }

    fn end_hold(&mut self, lane: usize, t: f64, cx: f32) {
        let Some(i) = self.holding[lane] else { return };
        let n = self.chart.notes[i];
        let end = n.t + n.len;
        self.holding[lane] = None;
        self.log.hold(lane, t >= end - self.win.2);
        if t >= end - self.win.2 {
            self.st[i] = St::Done;
            self.register(Judge::Perfect);
            let p = vec2(self.lane_x(lane, cx), HIT);
            let c = lane_color(lane, self.chart.keys);
            self.rings.push(Ring { p, r: 46.0, grow: 620.0, life: 1.0, decay: 3.2, w: 6.0, c: mix(c, WHITE, 0.5) });
            self.beam[lane] = (1.0, c);
        } else {
            // lasciata prima: si perde precisione, non la combo
            self.st[i] = St::Broken;
            self.judged += 1.0;
            self.weight += Judge::Ok.weight();
            self.base += Judge::Ok.weight();
            self.counts[Judge::Ok as usize] += 1;
            self.judge_fx = Some((Judge::Ok, 1.0, 0.0));
            self.hp(mods::HP_HOLD_BROKEN);
        }
    }

    fn beat_at(&self, t: f64) -> (i64, f32) {
        let b = &self.map.beats;
        let i = b.partition_point(|x| *x <= t) as i64 - 1;
        if i < 0 || i as usize + 1 >= b.len() {
            return (i, 0.0);
        }
        let (a, c) = (b[i as usize], b[i as usize + 1]);
        (i, ((t - a) / (c - a)).clamp(0.0, 1.0) as f32)
    }
    fn is_down(&self, i: i64) -> bool {
        (i - self.map.downbeat as i64).rem_euclid(4) == 0
    }

    fn spectrum(&mut self, dt: f32) {
        let sr = self.track.sr as f64;
        let c = (self.t * sr) as i64 - 1024;
        let mut buf = self.fft.make_input_vec();
        for (i, b) in buf.iter_mut().enumerate() {
            let k = c + i as i64;
            if k >= 0 && (k as usize) < self.track.frames.len() {
                let f = self.track.frames[k as usize];
                let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 2048.0).cos();
                *b = (f[0] + f[1]) * 0.5 * w;
            }
        }
        let mut out = self.fft.make_output_vec();
        self.fft.process(&mut buf, &mut out).ok();
        for i in 0..BANDS {
            let f0 = 38.0 * (12000.0f64 / 38.0).powf(i as f64 / BANDS as f64);
            let f1 = 38.0 * (12000.0f64 / 38.0).powf((i + 1) as f64 / BANDS as f64);
            let a = ((f0 * 2048.0 / sr) as usize).max(1);
            let b = ((f1 * 2048.0 / sr).ceil() as usize).max(a + 1).min(out.len());
            let m = out[a.min(b - 1)..b].iter().map(|x| x.norm()).fold(0.0, f32::max) / 512.0;
            let db = 20.0 * (m + 1e-6).log10() + i as f32 * 0.55;
            let v = ((db + 46.0) / 44.0).clamp(0.0, 1.0).powf(1.6);
            let k = if v > self.bars[i] { 28.0 } else { 9.0 };
            self.bars[i] += (v - self.bars[i]) * (k * dt).min(1.0);
        }
        let b = (self.bars[0] + self.bars[1] + self.bars[2] + self.bars[3]) / 4.0;
        self.bass = b;
        self.bass_slow += (b - self.bass_slow) * (3.0 * dt).min(1.0);
    }

    fn impact(&mut self, e: usize, cx: f32, set: &Settings) {
        let (_, p, real) = self.events[e];
        let k = p * set.effects;
        self.flash = self.flash.max(if real { 0.62 } else { 0.30 } * k);
        self.shake = self.shake.max(if real { 34.0 } else { 18.0 } * k);
        self.zoom = self.zoom.max(if real { 0.20 } else { 0.09 } * k);
        self.aberr = self.aberr.max(if real { 0.030 } else { 0.015 } * k);
        self.shock = Some((0.0, if real { 0.06 } else { 0.035 } * k));
        if real {
            self.slam = Some((0.0, "DROP".into(), WHITE, 1.0));
        }
        let n = if real { 170 } else { 80 };
        for i in 0..n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU + gen_range(-0.1, 0.1);
            let s = gen_range(250.0, 1500.0) * (0.6 + 0.4 * p);
            let c = [C_BLUE, C_MAGENTA, C_RED, C_GOLD][gen_range(0, 4)];
            self.sparks.push(Spark { p: vec2(cx, VANISH + 130.0), v: vec2(a.cos() * s, a.sin() * s), life: 1.0, decay: gen_range(0.7, 1.7), r: gen_range(2.5, 8.0), c });
        }
        for q in 0..if real { 5 } else { 2 } {
            self.rings.push(Ring {
                p: vec2(cx, VANISH + 130.0),
                r: 20.0 + 50.0 * q as f32,
                grow: 1700.0 - 160.0 * q as f32,
                life: 1.0,
                decay: 1.15,
                w: 18.0 - 2.0 * q as f32,
                c: [WHITE, C_MAGENTA, C_RED, C_BLUE, C_GOLD][q],
            });
        }
    }

    pub fn stats(&self) -> Stats {
        Stats {
            score: self.score(),
            acc: self.acc(),
            max_combo: self.max_combo,
            counts: self.counts,
            offsets: self.offsets.clone(),
            drops_hit: self.drops_hit,
            drops_total: self.map.drops.len() as u32,
            auto: self.auto,
            full_combo: self.counts[3] == 0 && self.failed.is_none(),
            potg: if self.replay.is_some() { None } else { self.potg() },
            mods: self.mods,
            failed: self.failed.is_some(),
            played: (self.t - self.chart.notes.first().map(|n| n.t).unwrap_or(0.0)).max(0.0) as f32,
            fingers: self.log.by.clone(),
        }
    }

    // ───────────────────────── aggiornamento ─────────────────────────

    pub fn update(&mut self, g: &Gfx, set: &Settings, audio: &mut Audio, input: &mut Input) -> Outcome {
        let dt = get_frame_time().min(0.05);
        self.time += dt;
        if self.paused {
            return self.update_pause(g, set, audio, input);
        }
        let alive = self.failed.is_none();
        if self.replay.is_some() {
            let skip = is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space) || is_mouse_button_pressed(MouseButton::Left);
            let over = self.replay.as_ref().map(|r| self.t > r.0.t1).unwrap_or(false);
            if (skip || over) && self.finish == 0.0 {
                audio.stop(if skip { 0.3 } else { 1.0 });
                self.finish = 0.0001;
            }
        } else if alive && is_key_pressed(KeyCode::Escape) {
            self.pause(audio, input);
            return Outcome::Continue;
        }
        let cx = g.vw / 2.0;
        self.t = if alive {
            self.clock.update(audio) - set.offset
        } else {
            // durante il game over il tempo segue il nastro che rallenta
            audio.position().map(|p| p - set.offset).unwrap_or(self.t)
        };
        let t = self.t;

        // intro lunga: la si può saltare
        let first = self.chart.notes.first().map(|n| n.t).unwrap_or(0.0);
        if alive && self.replay.is_none() && t < first - 5.0 && is_key_pressed(KeyCode::Enter) {
            self.start_at(first - 3.0, 0.2, set, audio, input);
            return Outcome::Continue;
        }

        // ── tasti ──
        let polled = input.poll();
        let evs: Vec<(usize, bool, f64, usize)> = match &mut self.replay {
            // replay: gli stessi tasti, agli stessi istanti del brano
            Some((r, i)) => {
                let mut v = Vec::new();
                while *i < r.keys.len() && r.keys[*i].0 <= t {
                    let k = r.keys[*i];
                    v.push((k.1 as usize, k.2, k.0, 0));
                    *i += 1;
                }
                v
            }
            None => polled.iter().map(|e| (e.lane, e.down, self.clock.at(e.at) - set.offset, e.bind)).collect(),
        };
        for (lane, down, te, bind) in evs {
            if lane >= self.down.len() || !alive {
                continue;
            }
            if self.replay.is_none() {
                self.rec.push((te, lane as u8, down));
            }
            if down {
                self.down[lane] += 1;
                self.log.touch(lane, bind);
                if !self.auto {
                    self.press(lane, te, cx, set, audio);
                }
            } else {
                self.down[lane] = self.down[lane].saturating_sub(1);
                if !self.auto && self.down[lane] == 0 {
                    self.end_hold(lane, te, cx);
                }
            }
        }
        for l in 0..self.lanes.len() {
            if !alive {
                break;
            }
            if self.auto {
                while let Some(&i) = self.lanes[l].get(self.next[l]) {
                    if self.chart.notes[i].t > t {
                        break;
                    }
                    self.next[l] += 1;
                    if self.st[i] == St::Wait {
                        self.flash_key[l] = 1.0;
                        self.hit(i, 0.0, cx, set, audio);
                    }
                }
            }
            while let Some(&i) = self.lanes[l].get(self.next[l]) {
                if self.st[i] != St::Wait {
                    self.next[l] += 1;
                } else if t - self.chart.notes[i].t > self.win.2 {
                    self.next[l] += 1;
                    self.miss(i, set, audio);
                } else {
                    break;
                }
            }
            if let Some(i) = self.holding[l] {
                let n = self.chart.notes[i];
                if t >= n.t + n.len {
                    self.end_hold(l, n.t + n.len, cx);
                } else {
                    self.beam[l].0 = self.beam[l].0.max(0.55);
                    self.beam[l].1 = lane_color(l, self.chart.keys);
                    if gen_range(0.0, 1.0) < 70.0 * dt {
                        let p = vec2(self.lane_x(l, cx) + gen_range(-18.0, 18.0), HIT);
                        self.sparks.push(Spark { p, v: vec2(gen_range(-130.0, 130.0), gen_range(-560.0, -200.0)), life: 1.0, decay: 2.8, r: gen_range(2.0, 4.5), c: mix(self.beam[l].1, WHITE, 0.4) });
                    }
                }
            }
        }

        // ── vita ──
        self.hp_shown += (self.health - self.hp_shown) * (1.0 - (-10.0 * dt).exp());
        self.hp_hit *= (-5.0 * dt).exp();
        if alive && self.mods.survival && self.health <= 0.0 {
            self.failed = Some(0.0);
            audio.tape_stop(1.5);
            audio.sfx(Sfx::Miss, 1.0, 0.0);
            audio.sfx(Sfx::Impact, 0.7, 0.0);
            input.end();
            self.holding.iter_mut().for_each(|h| *h = None);
            self.shake = 26.0 * set.effects;
            self.aberr = 0.04 * set.effects;
            self.flash = 0.0;
        }
        if let Some(f) = &mut self.failed {
            *f += dt;
            if *f > 3.0 {
                return Outcome::Finished(self.stats());
            }
        }

        // ── regia ──
        let in_drop = self.map.drops.iter().any(|d| t >= d.start && t < d.end);
        // pausa dentro il drop: la modalità drop si spegne e riparte dopo, da sola
        let paused = self.map.breaks.iter().any(|b| t >= b[0] && t < b[1]);
        let drop_now = in_drop && !paused;
        if let Some(b) = self.map.breaks.iter().find(|b| b[1] <= t && t - b[1] < 0.05) {
            if self.resumed != b[1] {
                self.resumed = b[1];
                // ripartenza: niente botti, solo un respiro di luce
                self.pulse = 1.0;
                self.side_kick = [1.0; 2];
                self.flash = self.flash.max(0.05 * set.effects);
            }
        }
        for e in 0..self.events.len() {
            if !self.fired[e] && t >= self.events[e].0 {
                self.fired[e] = true;
                if t - self.events[e].0 < 0.3 {
                    self.impact(e, cx, set);
                }
            }
        }
        let ease = |x: f32, to: f32, k: f32| x + (to - x) * (1.0 - (-k * dt).exp());
        self.drop_i = ease(self.drop_i, drop_now as i32 as f32, if drop_now { 9.0 } else if paused { 14.0 } else { 1.8 });
        // tensione: gli ultimi 16 battiti prima di un drop
        let mut tens = 0.0f32;
        if let Some(d) = self.map.drops.iter().find(|d| d.start > t) {
            let b = self.map.beats.partition_point(|x| *x < d.start - 0.01);
            let a = self.map.beats[b.saturating_sub(16)];
            if t > a && !drop_now {
                tens = ((t - a) / (d.start - a)) as f32;
            }
        }
        self.tension = if tens > self.tension { ease(self.tension, tens, 12.0) } else { ease(self.tension, tens, 18.0) };
        let want = if drop_now { 0.78 } else { 1.0 + 0.14 * tens as f64 };
        // in una pausa del drop le note rallentano subito, come fuori dal drop
        self.approach_k += (want - self.approach_k) * (1.0 - (-(if drop_now { 11.0 } else if paused { 10.0 } else { 3.0 }) * dt as f64).exp());

        self.spectrum(dt);
        let (bi, _) = self.beat_at(t);
        if bi != self.last_beat {
            self.last_beat = bi;
            let en = self.map.energy.get(bi.max(0) as usize).copied().unwrap_or(0.0);
            self.pulse = if self.is_down(bi) { 1.0 } else { 0.6 } * (0.35 + 0.65 * en);
            if self.drop_i > 0.5 {
                self.zoom = self.zoom.max(0.014 * self.pulse * set.effects);
            }
        }
        let k = |r: f32| (-r * dt).exp();
        self.pulse *= k(5.5);
        self.flash *= k(9.0);
        self.shake *= k(6.0);
        self.zoom *= k(7.0);
        self.aberr *= k(5.0);
        self.combo_bump *= k(10.0);
        self.miss_fx *= k(5.0);
        for x in self.side_kick.iter_mut() {
            *x *= k(7.0);
        }
        for i in 0..self.flash_key.len() {
            self.flash_key[i] *= k(9.0);
            self.beam[i].0 *= k(6.5);
        }
        if let Some(s) = &mut self.shock {
            s.0 += dt;
            if s.0 > 1.1 {
                self.shock = None;
            }
        }
        if let Some(s) = &mut self.slam {
            s.0 += dt;
            if s.0 > 1.5 {
                self.slam = None;
            }
        }
        if let Some(j) = &mut self.judge_fx {
            j.1 -= dt * 2.1;
            if j.1 <= 0.0 {
                self.judge_fx = None;
            }
        }
        for p in self.sparks.iter_mut() {
            p.p += p.v * dt;
            p.v.y += 900.0 * dt;
            p.v *= (-1.4 * dt).exp();
            p.life -= p.decay * dt;
        }
        self.sparks.retain(|p| p.life > 0.0);
        if self.sparks.len() > 700 {
            let n = self.sparks.len() - 700;
            self.sparks.drain(0..n);
        }
        for r in self.rings.iter_mut() {
            r.r += r.grow * dt;
            r.life -= r.decay * dt;
        }
        self.rings.retain(|r| r.life > 0.0);
        for m in self.marks.iter_mut() {
            m.1 -= dt * 0.55;
        }
        self.marks.retain(|m| m.1 > 0.0);
        let en = self.energy(t);
        let sp = (0.10 + 0.35 * en + 1.1 * self.drop_i + 0.25 * self.flow) * (1.0 - 0.75 * self.tension) + self.zoom * 4.0;
        for s in self.stars.iter_mut() {
            s.z -= sp * dt * s.s;
            if s.z <= 0.03 {
                s.z = 1.0;
                s.a = gen_range(0.0, std::f32::consts::TAU);
            }
        }
        self.ray_rot += dt * (0.08 + 0.5 * self.drop_i);
        self.fade = (self.fade + dt * 1.6).min(1.0);

        // ── fine ──
        if self.replay.is_some() && self.finish > 0.0 {
            self.finish += dt;
            if self.finish > 1.0 {
                input.end();
                return Outcome::Quit;
            }
            return Outcome::Continue;
        }
        let last = self.chart.notes.iter().map(|n| n.t + n.len).fold(0.0, f64::max);
        if alive && (t > last + 2.2 || audio.ended()) {
            if self.finish == 0.0 {
                audio.stop(1.4);
            }
            self.finish += dt;
            if self.finish > 1.4 {
                input.end();
                return Outcome::Finished(self.stats());
            }
        }
        Outcome::Continue
    }

    fn energy(&self, t: f64) -> f32 {
        let (i, f) = self.beat_at(t);
        let e = &self.map.energy;
        let g = |i: i64| e.get(i.max(0) as usize).copied().unwrap_or(0.0);
        lerp(g(i), g(i + 1), f)
    }

    pub fn pause(&mut self, audio: &mut Audio, input: &mut Input) {
        if !self.paused && self.finish == 0.0 {
            self.paused = true;
            self.pause_sel = 0;
            audio.pause();
            input.end();
            // le note tenute in corso si riprendono senza penalità
            for l in 0..self.holding.len() {
                if let Some(i) = self.holding[l].take() {
                    self.st[i] = St::Done;
                    self.register(Judge::Perfect);
                }
            }
        }
    }

    fn pause_rects(&self, g: &Gfx) -> [Rect; 3] {
        let y = g.vh / 2.0 - 60.0;
        [0.0, 1.0, 2.0].map(|i| Rect::new(g.vw / 2.0 - 170.0, y + i * 88.0, 340.0, 70.0))
    }

    fn update_pause(&mut self, g: &Gfx, set: &Settings, audio: &mut Audio, input: &mut Input) -> Outcome {
        let m = g.mouse();
        let mut go = None;
        for (i, r) in self.pause_rects(g).iter().enumerate() {
            if r.contains(m) {
                if mouse_delta_position().length() > 0.0 {
                    self.pause_sel = i;
                }
                if is_mouse_button_pressed(MouseButton::Left) {
                    go = Some(i);
                }
            }
        }
        if is_key_pressed(KeyCode::Down) {
            self.pause_sel = (self.pause_sel + 1) % 3;
        }
        if is_key_pressed(KeyCode::Up) {
            self.pause_sel = (self.pause_sel + 2) % 3;
        }
        if is_key_pressed(KeyCode::Enter) {
            go = Some(self.pause_sel);
        }
        if is_key_pressed(KeyCode::Escape) {
            go = Some(0);
        }
        match go {
            Some(0) => {
                self.paused = false;
                // si riparte un secondo e mezzo prima, per riprendere il ritmo
                let from = self.t + set.offset - 1.5;
                self.start_at(from, 0.6, set, audio, input);
                Outcome::Continue
            }
            Some(1) => Outcome::Restart,
            Some(_) => Outcome::Quit,
            None => Outcome::Continue,
        }
    }

    // ───────────────────────── disegno ─────────────────────────

    pub fn draw(&self, g: &Gfx, set: &Settings) -> Post {
        let (w, h) = (g.vw, g.vh);
        let cx = w / 2.0;
        let t = self.t;
        let di = self.drop_i;
        let tn = self.tension;
        let fl = self.flow;
        let k = self.chart.keys;
        let vy = VANISH + 26.0 * (self.bass - self.bass_slow).max(0.0) * di;
        let y_of = |s: f32| vy + (HIT - vy) * s;
        let road = self.road() * (1.0 + 0.10 * (self.bass - self.bass_slow).max(0.0) * di - 0.05 * tn);

        // ── cielo ──
        let top = mix(mix(rgb(9, 5, 24), rgb(34, 4, 40), di), rgb(3, 2, 8), tn * 0.8);
        let bot = mix(mix(rgb(5, 4, 13), rgb(16, 2, 20), di), rgb(1, 1, 3), tn * 0.8);
        let up = |c: Color, a: f32| Color::new(c.r + a, c.g + a * 0.6, c.b + a, 1.0);
        let bf = 0.035 * self.pulse * (0.4 + di);
        quad([vec2(0.0, 0.0), vec2(w, 0.0), vec2(w, h), vec2(0.0, h)], [up(top, bf), up(top, bf), up(bot, bf * 0.5), up(bot, bf * 0.5)]);

        let hue = mix(mix(C_BLUE, C_MAGENTA, fl), C_RED, di * 0.55);
        g.additive(|| {
            // raggi dietro al punto di fuga
            let rays = 14;
            let a = (0.020 + 0.03 * fl) * (1.0 - tn) + di * (0.075 + 0.10 * self.pulse);
            if a > 0.01 {
                for i in 0..rays {
                    let an = self.ray_rot + i as f32 / rays as f32 * std::f32::consts::TAU;
                    let wd = 0.075 + 0.05 * (i % 3) as f32 * di;
                    let len = h * 1.15;
                    let c = if i % 2 == 0 { C_MAGENTA } else { hue };
                    let o = vec2(cx, vy);
                    let v = |q: f32| o + vec2((an + q).cos(), (an + q).sin()) * len;
                    quad([o, v(-wd), v(0.0), v(wd)], [al(c, a), al(c, 0.0), al(c, a * 0.25), al(c, 0.0)]);
                }
            }
            // campo stellare: accelera con la musica
            for s in &self.stars {
                let r0 = 42.0 / s.z;
                let tail = 42.0 / (s.z + 0.018 + 0.075 * di + 0.02 * fl) ;
                let dir = vec2(s.a.cos(), s.a.sin());
                let o = vec2(cx, vy);
                let a = (1.0 - s.z).powf(1.5) * (0.35 + 0.4 * fl + 0.3 * di) * (1.0 - 0.6 * tn);
                let (p, q) = (o + dir * r0, o + dir * tail);
                draw_line(q.x, q.y, p.x, p.y, 1.3 + 1.6 * (1.0 - s.z), al(mix(hue, WHITE, 0.6), a));
            }
            // cuore pulsante
            let b = (self.bass * 0.7 + self.pulse * 0.5) * (1.0 - 0.5 * tn);
            g.glow_at(cx, vy, 190.0 + 190.0 * b + 160.0 * di, al(hue, 0.34 + 0.35 * b));
            g.glow_at(cx, vy, 60.0 + 80.0 * b, al(WHITE, 0.30 + 0.45 * b));
            if tn > 0.05 {
                // energia risucchiata verso il centro a ogni battito del build-up
                let (_, f) = self.beat_at(t);
                let r = lerp(620.0, 40.0, f.powf(0.7));
                draw_poly_lines(cx, vy, 48, r, 0.0, 2.0 + 6.0 * tn * f, al(mix(C_BLUE, WHITE, tn), 0.55 * tn * f));
            }
        });

        // ── pista ──
        let sf = persp(1.0) * 0.82;
        let yb = h + 40.0;
        let sb = (yb - vy) / (HIT - vy);
        let edge = |side: f32, s: f32| vec2(cx + side * road * s, y_of(s));
        let dark = al(rgb(6, 4, 16), 0.80);
        quad([edge(-1.0, sf), edge(1.0, sf), edge(1.0, sb), edge(-1.0, sb)], [al(dark, 0.0), al(dark, 0.0), dark, dark]);
        g.additive(|| {
            for l in 0..k {
                let c = lane_color(l, k);
                let gx = self.gap() / 2.0 * road / self.road();
                let x = cx + (self.lane_x(l, cx) - cx) * road / self.road();
                let p = |dx: f32, s: f32| vec2(cx + (x + dx - cx) * s, y_of(s));
                let (b, bc) = self.beam[l];
                let a = 0.035 + 0.05 * self.pulse * di + 0.16 * self.flash_key[l];
                quad([p(-gx, sf), p(gx, sf), p(gx, sb), p(-gx, sb)], [al(c, 0.0), al(c, 0.0), al(c, a), al(c, a)]);
                if b > 0.02 {
                    let s2 = lerp(0.95, 0.32, b);
                    quad([p(-gx * 0.82, s2), p(gx * 0.82, s2), p(gx * 0.82, 1.0), p(-gx * 0.82, 1.0)], [al(bc, 0.0), al(bc, 0.0), al(bc, 0.62 * b), al(bc, 0.62 * b)]);
                }
            }
        });
        for l in 1..k {
            let x = (l as f32 - k as f32 / 2.0) * self.gap() * road / self.road();
            let c = al(WHITE, 0.10);
            let p = |dx: f32, s: f32| vec2(cx + (x + dx) * s, y_of(s));
            quad([p(-1.0, sf), p(1.0, sf), p(1.5, sb), p(-1.5, sb)], [al(c, 0.0), al(c, 0.0), c, c]);
        }

        let ap = self.chart.diff.approach() / set.speed * self.approach_k;
        let depth = |time: f64| ((time - t) / ap) as f32;

        // linee dei battiti e portali: la griglia musicale corre insieme alle note
        let b0 = self.map.beats.partition_point(|x| *x < t - ap * 0.2);
        let b1 = self.map.beats.partition_point(|x| *x < t + ap);
        g.additive(|| {
            for i in (b0..b1).rev() {
                let d = depth(self.map.beats[i]);
                let s = persp(d);
                let dn = self.is_down(i as i64);
                let a = (1.0 - d).clamp(0.0, 1.0) * if d < 0.0 { (1.0 + d * 8.0).max(0.0) } else { 1.0 };
                let (l, r) = (edge(-1.0, s), edge(1.0, s));
                draw_line(l.x, l.y, r.x, r.y, (if dn { 3.2 } else { 1.4 }) * s, al(WHITE, a * if dn { 0.30 } else { 0.12 }));
                if dn {
                    let hh = 330.0 * s;
                    let c = al(hue, a * (0.16 + 0.30 * di + 0.18 * fl));
                    let o = 70.0 * s;
                    draw_line(l.x - o, l.y, l.x - o * 1.6, l.y - hh, 4.0 * s, c);
                    draw_line(r.x + o, r.y, r.x + o * 1.6, r.y - hh, 4.0 * s, c);
                }
            }
            // ripartenza dopo una pausa: una sola linea sottile che arriva con le note
            for b in &self.map.breaks {
                let d = depth(b[1]);
                if !(-0.05..1.0).contains(&d) {
                    continue;
                }
                let s = persp(d);
                let a = (1.0 - d).clamp(0.0, 1.0) * 0.55;
                let (l, r) = (edge(-1.0, s), edge(1.0, s));
                draw_line(l.x, l.y, r.x, r.y, 2.5 * s.max(0.5), al(mix(hue, WHITE, 0.55), a));
            }
            // il portale del drop in arrivo
            for e in &self.events {
                let d = depth(e.0);
                if !(-0.05..1.0).contains(&d) {
                    continue;
                }
                let s = persp(d);
                let a = (1.0 - d) * 0.95;
                let c = if e.2 { C_GOLD } else { C_MAGENTA };
                let (l, r) = (edge(-1.05, s), edge(1.05, s));
                let hh = if e.2 { 520.0 } else { 330.0 } * s;
                let th = 9.0 * s;
                draw_line(l.x, l.y, r.x, r.y, th * 1.6, al(c, a));
                draw_line(l.x, l.y, l.x, l.y - hh, th, al(c, a));
                draw_line(r.x, r.y, r.x, r.y - hh, th, al(c, a));
                draw_line(l.x, l.y - hh, r.x, r.y - hh, th, al(c, a));
            }
        });

        // ── spettro lungo i bordi ──
        g.additive(|| {
            for i in 0..BANDS {
                let q = i as f32 / (BANDS - 1) as f32;
                let s = lerp(0.30, 1.16, q.powf(1.35));
                for (si, side) in [(0usize, -1.0f32), (1, 1.0)] {
                    let v = (self.bars[i] * (0.72 + 0.35 * di + 0.25 * fl) + 0.35 * self.side_kick[si] * (1.0 - (q - 0.75).abs() * 1.6).max(0.0)) * (1.0 - 0.45 * tn);
                    let p = edge(side * 1.07, s);
                    let hh = (8.0 + v * 250.0) * s;
                    let ww = 13.0 * s;
                    let c = mix(mix(C_BLUE, C_RED, q), mix(C_MAGENTA, WHITE, v), di * 0.7);
                    let lean = side * hh * 0.22;
                    quad(
                        [vec2(p.x + lean, p.y - hh), vec2(p.x + side * ww + lean, p.y - hh), vec2(p.x + side * ww, p.y), p],
                        [al(c, 0.75), al(c, 0.75), al(c, 0.22), al(c, 0.22)],
                    );
                }
            }
            // bordi della pista: si accendono col flusso
            let c = mix(hue, C_GOLD, (fl - 0.75).max(0.0) * 2.0);
            let a = 0.35 + 0.5 * fl + 0.3 * self.pulse;
            for side in [-1.0f32, 1.0] {
                let wd = 3.0 + 4.0 * fl + 3.0 * di;
                let (p, q) = (edge(side, sf), edge(side, sb));
                quad([p, p + vec2(side * wd * sf, 0.0), q + vec2(side * wd * sb, 0.0), q], [al(c, 0.0), al(c, 0.0), al(c, a), al(c, a)]);
            }
        });

        self.draw_receptors(g, cx, set, hue);
        self.draw_notes(g, cx, &depth, &y_of);

        // ── scintille e onde ──
        g.additive(|| {
            for l in 0..k {
                let (b, c) = self.beam[l];
                if b > 0.03 {
                    let x = self.lane_x(l, cx);
                    g.glow_at(x, HIT, 70.0 + 95.0 * b, al(c, 0.75 * b));
                    g.glow_at(x, HIT, 34.0 + 30.0 * b, al(WHITE, 0.8 * b * b));
                }
            }
            for r in &self.rings {
                let a = r.life * r.life;
                draw_poly_lines(r.p.x, r.p.y, 64, r.r, 0.0, (r.w * r.life).max(0.8), al(r.c, a * 0.85));
            }
            for p in &self.sparks {
                let tail = p.v * 0.022;
                draw_line(p.p.x - tail.x, p.p.y - tail.y, p.p.x, p.p.y, p.r * p.life.max(0.25), al(p.c, p.life));
            }
        });

        self.draw_hud(g, cx, set);

        if self.paused {
            draw_rectangle(0.0, 0.0, w, h, Color::new(0.01, 0.0, 0.03, 0.78));
            g.text("PAUSA", cx, h / 2.0 - 130.0, 64.0, 0.5, WHITE, true);
            for (i, (r, s)) in self.pause_rects(g).iter().zip(["Riprendi", "Ricomincia", "Torna ai brani"]).enumerate() {
                let on = i == self.pause_sel;
                let c = [rgb(40, 190, 120), rgb(230, 160, 50), rgb(230, 60, 100)][i];
                round_rect(*r, 14.0, if on { al(c, 0.9) } else { al(c, 0.28) });
                g.text(s, cx, r.y + 46.0, 32.0, 0.5, WHITE, false);
            }
        }
        if self.fade < 1.0 || self.finish > 0.0 {
            let a = (1.0 - self.fade).max((self.finish - 0.6).max(0.0) / 0.8);
            draw_rectangle(0.0, 0.0, w, h, Color::new(0.0, 0.0, 0.0, a.min(1.0)));
        }

        if self.replay.is_some() {
            self.draw_potg(g);
        }
        if self.paused {
            return Post { bloom: 0.5, ..Default::default() };
        }
        let e = set.effects;
        let (age, f) = self.shock.unwrap_or((9.0, 0.0));
        let last_beat = ((tn - 0.94) / 0.06).clamp(0.0, 1.0); // il vuoto subito prima del botto
        let rumble = tn.powi(3) * 5.0;
        let sh = (self.shake + rumble) * e;
        let mut p = Post {
            aberration: (self.aberr + 0.004 * di * (0.4 + self.pulse) + 0.010 * self.miss_fx + 0.012 * tn.powi(2)) * e,
            shake: vec2(gen_range(-1.0, 1.0), gen_range(-1.0, 1.0)) * sh,
            zoom: 1.0 + self.zoom + (0.06 * tn.powi(2) + 0.010 * self.pulse * di) * e,
            flash: self.flash * (0.25 + 0.75 * e),
            desat: (0.75 * tn.powf(1.5)).min(0.8) + 0.25 * self.miss_fx,
            vignette: 0.50 + 0.45 * tn + 0.3 * last_beat - 0.15 * di,
            bloom: 0.58 + 0.25 * fl + 0.12 * di + 0.10 * self.pulse * di - 0.2 * tn - 0.35 * self.flash,
            shock: [0.5, (VANISH + 130.0) / h, age * 1.5, f * (1.0 - age / 1.1).max(0.0)],
            tint: if self.miss_fx > 0.02 { [1.0, 0.25, 0.3, 0.28 * self.miss_fx] } else { [0.0; 4] },
        };
        if self.mods.survival {
            // vita bassa: il bordo pulsa di rosso come un battito
            let low = ((0.3 - self.hp_shown) / 0.3).clamp(0.0, 1.0);
            let beat = (self.time * (5.0 + 6.0 * low)).sin().max(0.0).powi(6);
            p.vignette += 0.35 * low * (0.5 + 0.5 * beat);
            if low > 0.0 && p.tint[3] < 0.2 * low * beat {
                p.tint = [1.0, 0.1, 0.15, 0.2 * low * beat];
            }
        }
        if self.replay.is_some() {
            p.zoom += 0.035 * (self.time / 10.0).min(1.0);
            p.vignette += 0.1;
            if self.time < 0.3 {
                p.flash = p.flash.max(0.5 * (1.0 - self.time / 0.3));
            }
        }
        if let Some(f) = self.failed {
            p.desat = p.desat.max((f / 1.2).min(1.0) * 0.9);
            p.bloom *= 1.0 - (f / 1.5).min(0.7);
            p.zoom += 0.04 * (f / 1.5).min(1.0);
        }
        p
    }

    fn draw_receptors(&self, g: &Gfx, cx: f32, set: &Settings, hue: Color) {
        let k = self.chart.keys;
        let r = self.road();
        g.additive(|| {
            draw_line(cx - r, HIT, cx + r, HIT, 3.0, al(mix(hue, WHITE, 0.3), 0.55 + 0.3 * self.pulse));
        });
        for l in 0..k {
            let x = self.lane_x(l, cx);
            let c = lane_color(l, k);
            let f = self.flash_key[l].max(if self.down[l] > 0 { 0.6 } else { 0.0 }).max(if self.holding[l].is_some() { 0.8 } else { 0.0 });
            let rad = 47.0 + 5.0 * self.pulse - 6.0 * f;
            draw_circle(x, HIT, rad, al(rgb(8, 5, 20), 0.85));
            draw_circle(x, HIT, rad - 5.0, al(c, 0.10 + 0.55 * f));
            draw_poly_lines(x, HIT, 56, rad, 0.0, 4.0 + 2.5 * f, mix(al(c, 0.9), WHITE, 0.15 + 0.6 * f));
            let _ = set;
            let name = &self.labels[l];
            let sz = if name.len() > 2 { 17.0 } else { 25.0 };
            g.text(name, x, HIT + 84.0, sz, 0.5, al(mix(c, WHITE, 0.45), 0.85), false);
        }
    }

    fn draw_notes(&self, g: &Gfx, cx: f32, depth: &dyn Fn(f64) -> f32, y_of: &dyn Fn(f32) -> f32) {
        let k = self.chart.keys;
        let notes = &self.chart.notes;
        // prima le lontane, poi le vicine
        let a = notes.partition_point(|n| n.t < self.t - 6.0);
        let mut vis: Vec<usize> = Vec::new();
        for i in a..notes.len() {
            let d = depth(notes[i].t);
            if d > 1.0 {
                break;
            }
            vis.push(i);
        }
        for &i in vis.iter().rev() {
            let n = notes[i];
            let st = self.st[i];
            let col = lane_color(n.lane as usize, k);
            let lx = self.lane_x(n.lane as usize, cx) - cx;
            let d = depth(n.t);
            if n.len > 0.0 && st != St::Hit && st != St::Done {
                let dead = matches!(st, St::Missed | St::Broken);
                let d0 = if st == St::Holding { 0.0 } else { d };
                let d1 = depth(n.t + n.len).min(1.0);
                if d1 > -0.12 && d0 < 1.0 && d1 > d0 {
                    let (s0, s1) = (persp(d0.max(-0.12)), persp(d1));
                    let hw = if st == St::Holding { 27.0 + 3.0 * (self.time * 40.0).sin() } else { 24.0 };
                    let c = if dead { rgb(70, 66, 84) } else if st == St::Holding { mix(col, WHITE, 0.35) } else { col };
                    let f0 = (1.0 - d0).clamp(0.0, 1.0);
                    let f1 = (1.0 - d1).clamp(0.0, 1.0);
                    let p = |q: f32, s: f32| vec2(cx + lx * s + q * s, y_of(s));
                    quad([p(-hw, s1), p(hw, s1), p(hw, s0), p(-hw, s0)], [al(c, 0.25 + 0.35 * f1), al(c, 0.25 + 0.35 * f1), al(c, 0.30 + 0.45 * f0), al(c, 0.30 + 0.45 * f0)]);
                    let e = hw - 4.0;
                    for q in [-1.0f32, 1.0] {
                        quad([p(q * e, s1), p(q * hw, s1), p(q * hw, s0), p(q * e, s0)], [al(WHITE, 0.2 + 0.5 * f1); 4]);
                    }
                    let y = y_of(s1);
                    draw_line(cx + (lx - hw) * s1, y, cx + (lx + hw) * s1, y, 5.0 * s1, al(WHITE, 0.4 + 0.5 * f1));
                }
            }
            if matches!(st, St::Hit | St::Holding | St::Done | St::Broken) || d < -0.2 {
                continue;
            }
            let s = persp(d);
            let y = y_of(s);
            let x = cx + lx * s;
            let fade = ((1.0 - d) * 4.0).clamp(0.0, 1.0);
            // barra che unisce gli accordi
            if i + 1 < notes.len() && notes[i + 1].t == n.t && !n.impact {
                let x2 = cx + (self.lane_x(notes[i + 1].lane as usize, cx) - cx) * s;
                draw_line(x, y, x2, y, 10.0 * s, al(WHITE, 0.55 * fade));
            }
            let miss = st == St::Missed;
            let c = if miss { rgb(80, 74, 95) } else if n.impact { mix(col, C_GOLD, 0.55) } else { col };
            let r = (if n.impact { 47.0 } else { 42.0 }) * s;
            if !miss {
                g.additive(|| g.glow_at(x, y, r * (2.1 + 0.5 * self.pulse), al(c, 0.55 * fade)));
            }
            if n.impact && !miss {
                let gw = self.gap() / 2.0 * s;
                draw_rectangle(x - gw, y - 9.0 * s, gw * 2.0, 18.0 * s, al(C_GOLD, 0.8 * fade));
            }
            draw_circle(x, y, r, al(mix(c, BLACK, 0.45), fade));
            draw_circle(x, y - r * 0.06, r * 0.84, al(c, fade));
            draw_poly_lines(x, y, 40, r * 0.96, 0.0, 4.5 * s, al(WHITE, 0.95 * fade));
            match n.layer {
                // melodia: un rombo chiaro; rullante: un anello; cassa: pieno
                3 => draw_poly(x, y, 4, r * 0.42, 0.0, al(WHITE, 0.95 * fade)),
                1 => draw_poly_lines(x, y, 28, r * 0.40, 0.0, 4.0 * s, al(WHITE, 0.9 * fade)),
                2 => draw_circle(x, y, r * 0.16, al(WHITE, 0.9 * fade)),
                _ => draw_circle(x, y, r * 0.36, al(WHITE, 0.88 * fade)),
            }
        }
    }

    /// Cornice cinematografica del Play of the Game.
    fn draw_potg(&self, g: &Gfx) {
        let Some((r, _)) = &self.replay else { return };
        let (w, h, cx) = (g.vw, g.vh, g.vw / 2.0);
        let k = (self.time / 0.6).min(1.0);
        let e = 1.0 - (1.0 - k).powi(3);
        let bh = 110.0 * e;
        draw_rectangle(0.0, 0.0, w, bh, BLACK);
        draw_rectangle(0.0, h - bh, w, bh, BLACK);
        let a = e;
        g.text("PLAY OF THE GAME", cx, bh - 44.0, 30.0, 0.5, al(C_GOLD, a), true);
        g.text(&g.fit(&r.label, 19.0, w - 60.0), cx, bh - 16.0, 19.0, 0.5, al(WHITE, 0.75 * a), false);
        let blink = (self.time * 3.0).sin() > 0.0;
        if blink {
            draw_circle(30.0, h - bh + 52.0, 8.0, al(rgb(255, 50, 60), a));
        }
        g.text("REPLAY", 46.0, h - bh + 59.0, 19.0, 0.0, al(WHITE, 0.8 * a), false);
        g.text(&format!("{}  {}", self.chart.diff.name(), self.mods.short()), w - 24.0, h - bh + 59.0, 19.0, 1.0, al(diff_color(self.chart.diff), a), false);
        g.text("INVIO per saltare", cx, h - bh + 92.0, 16.0, 0.5, al(WHITE, 0.4 * a), false);
        // titolo d'apertura
        if self.time < 2.2 {
            let t = self.time;
            let inn = (t / 0.25).min(1.0);
            let out = ((2.2 - t) / 0.5).min(1.0);
            let s = lerp(1.8, 1.0, 1.0 - (1.0 - inn).powi(3));
            g.text_k("PLAY OF", cx, h * 0.36, 86.0, s, 0.5, al(WHITE, inn * out), true);
            g.text_k("THE GAME", cx, h * 0.36 + 96.0, 86.0, s, 0.5, al(C_GOLD, inn * out), true);
        }
    }

    /// Barra della vita (Survival), lungo il bordo sinistro.
    fn draw_health(&self, g: &Gfx) {
        let (x, y0, y1) = (18.0, 170.0, 1040.0);
        let hp = self.hp_shown.clamp(0.0, 1.0);
        let low = ((0.3 - hp) / 0.3).clamp(0.0, 1.0);
        let beat = (self.time * (5.0 + 6.0 * low)).sin().max(0.0).powi(6);
        round_rect(Rect::new(x - 7.0, y0 - 7.0, 14.0, y1 - y0 + 14.0), 7.0, al(BLACK, 0.55));
        let c = if hp > 0.5 { mix(C_GOLD, rgb(90, 240, 120), (hp - 0.5) * 2.0) } else { mix(rgb(255, 40, 60), C_GOLD, hp * 2.0) };
        let top = y1 - (y1 - y0) * hp;
        if hp > 0.002 {
            round_rect(Rect::new(x - 4.0, top, 8.0, y1 - top), 4.0, mix(c, WHITE, 0.6 * self.hp_hit + 0.4 * beat * low));
        }
        g.additive(|| g.glow_at(x, top, 30.0 + 30.0 * low * beat, al(c, 0.4 + 0.5 * low * beat)));
        g.text("VITA", x + 2.0, y1 + 34.0, 14.0, 0.5, al(c, 0.8), false);
    }

    fn draw_hud(&self, g: &Gfx, cx: f32, set: &Settings) {
        let (w, h) = (g.vw, g.vh);
        let t = self.t;
        let half = 400.0f32.min(w / 2.0);
        let (l, r) = (cx - half + 24.0, cx + half - 24.0);

        // avanzamento, con i drop segnati
        let dur = self.map.duration.max(1.0);
        let px = |t: f64| (t / dur).clamp(0.0, 1.0) as f32 * w;
        draw_rectangle(0.0, 0.0, w, 7.0, al(WHITE, 0.08));
        for d in &self.map.drops {
            draw_rectangle(px(d.start), 0.0, px(d.end) - px(d.start), 7.0, al(C_RED, 0.55));
        }
        draw_rectangle(0.0, 0.0, px(t), 7.0, al(WHITE, 0.75));

        g.text(&thousands(self.score()), l, 62.0, 42.0, 0.0, WHITE, false);
        g.text(&format!("{:.2}%", self.acc()), r, 62.0, 42.0, 1.0, WHITE, false);
        g.text(self.chart.diff.name(), r, 90.0, 20.0, 1.0, al(diff_color(self.chart.diff), 0.95), false);
        g.text(&g.fit(&self.title, 17.0, half - 60.0), l, 88.0, 17.0, 0.0, al(WHITE, 0.45), false);
        if self.mods.any() {
            let m = if self.mods.ranked() { format!("{}  x{:.2}", self.mods.short(), self.mods.mult()) } else { self.mods.short() };
            let a = if self.auto { 0.5 + 0.3 * (self.time * 4.0).sin() } else { 0.75 };
            g.text(&g.fit(&m, 20.0, half * 2.0 - 380.0), cx, 58.0, 20.0, 0.5, al(C_GOLD, a), false);
        }
        if self.mods.survival {
            self.draw_health(g);
        }
        if let Some(f) = self.failed {
            let k = ((f - 0.25) / 0.35).clamp(0.0, 1.0);
            draw_rectangle(0.0, 0.0, w, h, Color::new(0.06, 0.0, 0.01, 0.55 * k));
            g.text_k("GAME OVER", cx, 470.0, 96.0, lerp(1.6, 1.0, k), 0.5, al(rgb(255, 60, 70), k), true);
            g.text(&format!("{:.0}% del brano", (t / self.map.duration * 100.0).clamp(0.0, 100.0)), cx, 525.0, 24.0, 0.5, al(WHITE, 0.7 * k), false);
        }

        // combo al centro della pista
        if self.combo >= 5 {
            let c = match self.combo {
                0..=49 => WHITE,
                50..=99 => C_BLUE,
                100..=199 => C_MAGENTA,
                200..=299 => C_RED,
                _ => C_GOLD,
            };
            let k = 1.0 + 0.22 * self.combo_bump;
            let y = 560.0;
            g.text_k(&self.combo.to_string(), cx, y, 92.0, k, 0.5, al(mix(c, WHITE, 0.35 + 0.5 * self.combo_bump), 0.50 + 0.35 * self.combo_bump), true);
            g.text("COMBO", cx, y + 30.0, 18.0, 0.5, al(c, 0.6), false);
        }
        if let Some((j, life, off)) = self.judge_fx {
            let a = (life * 1.6).min(1.0);
            let pop = 1.0 + 0.35 * ((life - 0.82) / 0.18).max(0.0);
            let y = 800.0 - (1.0 - life) * 26.0;
            g.text_k(j.label(), cx, y, 46.0, pop, 0.5, al(j.color(), a), true);
            if j == Judge::Perfect && self.perfects >= 8 {
                g.text(&format!("x{}", self.perfects), cx, y + 28.0, 20.0, 0.5, al(C_GOLD, a * 0.8), false);
            } else if matches!(j, Judge::Good | Judge::Ok) && off.abs() > 0.001 {
                let (s, c) = if off < 0.0 { ("PRESTO", rgb(100, 180, 255)) } else { ("TARDI", rgb(255, 130, 100)) };
                g.text(s, cx, y + 26.0, 18.0, 0.5, al(c, a), false);
            }
        }

        // barra del tempo: dove cadono i colpi rispetto al centro
        let (bw, by) = (430.0f32, 1085.0);
        let z = |win: f64| (win / self.win.2) as f32 * bw;
        for (ww, c) in [(bw, rgb(52, 56, 84)), (z(self.win.1), rgb(36, 110, 78)), (z(self.win.0), rgb(170, 148, 46))] {
            round_rect(Rect::new(cx - ww / 2.0, by - 5.0, ww, 10.0), 5.0, al(c, 0.85));
        }
        draw_rectangle(cx - 1.0, by - 12.0, 2.0, 24.0, WHITE);
        g.text("PRESTO", cx - bw / 2.0 - 12.0, by + 6.0, 15.0, 1.0, al(rgb(100, 180, 255), 0.8), false);
        g.text("TARDI", cx + bw / 2.0 + 12.0, by + 6.0, 15.0, 0.0, al(rgb(255, 130, 100), 0.8), false);
        for (o, life, c) in &self.marks {
            let x = cx + (*o / self.win.2 as f32).clamp(-1.0, 1.0) * bw / 2.0;
            draw_rectangle(x - 2.0, by - 13.0, 4.0, 26.0, al(*c, *life));
        }
        // flusso
        let fw = 430.0;
        round_rect(Rect::new(cx - fw / 2.0, 1118.0, fw, 8.0), 4.0, al(WHITE, 0.10));
        if self.flow > 0.02 {
            let c = mix(mix(C_BLUE, C_MAGENTA, self.flow * 1.4), C_GOLD, (self.flow - 0.7).max(0.0) * 3.3);
            round_rect(Rect::new(cx - fw / 2.0, 1118.0, fw * self.flow, 8.0), 4.0, c);
        }
        g.text("FLOW", cx, 1148.0, 14.0, 0.5, al(WHITE, 0.4), false);

        // conto alla rovescia 3-2-1 sugli ultimi battiti
        if self.tension > 0.5 {
            if let Some(d) = self.map.drops.iter().find(|d| d.start > t) {
                let b = self.map.beats.partition_point(|x| *x < d.start - 0.01) as i64;
                let (i, f) = self.beat_at(t);
                let n = b - i;
                if (1..=3).contains(&n) {
                    g.text_k(&n.to_string(), cx, 430.0, 170.0, 1.35 - 0.45 * f, 0.5, al(WHITE, 0.85 * (1.0 - f * 0.8)), true);
                }
            }
        }
        if let Some((age, s, c, size)) = &self.slam {
            // schianto: da enorme a fermo in un decimo di secondo, poi svanisce
            let inn = (age / 0.11).min(1.0);
            let k = lerp(3.2, 1.0, 1.0 - (1.0 - inn).powi(3)) + 0.05 * age;
            let a = (inn * (1.5 - age) * 1.4).clamp(0.0, 1.0);
            let sz = 150.0 * size;
            let j = if *age < 0.5 { vec2(gen_range(-1.0, 1.0), gen_range(-1.0, 1.0)) * 9.0 * (0.5 - age) * set.effects } else { Vec2::ZERO };
            for (dx, cc) in [(-7.0, C_BLUE), (7.0, C_RED)] {
                g.text_k(s, cx + dx * (1.6 - age) + j.x, 400.0 + j.y, sz, k, 0.5, al(cc, a * 0.6), true);
            }
            g.text_k(s, cx + j.x, 400.0 + j.y, sz, k, 0.5, al(*c, a), true);
        }
        let first = self.chart.notes.first().map(|n| n.t).unwrap_or(0.0);
        if t < first - 5.0 {
            g.text("INVIO per saltare l'intro", cx, h - 24.0, 20.0, 0.5, al(WHITE, 0.45 + 0.25 * (self.time * 3.0).sin()), false);
        }
    }
}

pub fn diff_color(d: Diff) -> Color {
    match d {
        Diff::Easy => rgb(110, 220, 90),
        Diff::Normal => rgb(80, 190, 255),
        Diff::Hard => rgb(255, 205, 60),
        Diff::Insane => rgb(255, 90, 170),
        Diff::Expert => rgb(175, 110, 255),
    }
}

pub fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push('.');
        }
        o.push(c);
    }
    o
}
