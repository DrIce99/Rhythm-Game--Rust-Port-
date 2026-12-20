//! Motore audio: un solo stream, brano + effetti mixati insieme.
//! Il tempo di gioco nasce dai campioni effettivamente consegnati alla scheda
//! audio, non da un timer: per questo non va mai fuori sincrono.

use crate::decode::Track;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sfx {
    Kick,
    Snare,
    Hat,
    Lead,
    Impact,
    Miss,
    Move,
    Ok,
    Shimmer,
}
const SFX_COUNT: usize = 9;

enum Cmd {
    Play { track: Arc<Track>, from: f64, fade: f32 },
    Pause,
    Stop(f32),
    Sfx(Sfx, f32, f32),
    Volumes(f32, f32),
    Muffle(f32),
    TapeStop(f32),
}

#[derive(Clone, Copy)]
struct Clock {
    pos: f64,
    at: Instant,
    playing: bool,
    ended: bool,
    latency: f64,
    generation: u64,
}

pub struct Audio {
    tx: Sender<Cmd>,
    clock: Arc<Mutex<Clock>>,
    _stream: Option<cpal::Stream>,
    pub silent: bool,
    generation: u64,
}

struct Voice {
    s: usize,
    i: usize,
    l: f32,
    r: f32,
}

struct Mixer {
    sr: f64,
    rx: Receiver<Cmd>,
    clock: Arc<Mutex<Clock>>,
    track: Option<Arc<Track>>,
    pos: f64,
    playing: bool,
    ended: bool,
    gain: f32,
    gain_to: f32,
    gain_step: f32,
    stop_at_zero: bool,
    music: f32,
    sfx: f32,
    bank: Vec<Vec<f32>>,
    voices: Vec<Voice>,
    muffle: f32,
    lp: [[f32; 2]; 2],
    latency: f64,
    generation: u64,
    rate: f64,
    rate_step: f64,
}

impl Mixer {
    fn new(sr: f64, rx: Receiver<Cmd>, clock: Arc<Mutex<Clock>>) -> Self {
        Mixer {
            sr,
            rx,
            clock,
            track: None,
            pos: 0.0,
            playing: false,
            ended: false,
            gain: 0.0,
            gain_to: 0.0,
            gain_step: 0.0,
            stop_at_zero: false,
            music: 0.8,
            sfx: 0.5,
            bank: synth_bank(sr as f32),
            voices: Vec::with_capacity(32),
            muffle: 0.0,
            lp: [[0.0; 2]; 2],
            latency: 0.0,
            generation: 0,
            rate: 1.0,
            rate_step: 0.0,
        }
    }

    fn publish(&self, at: Instant) {
        if let Ok(mut c) = self.clock.lock() {
            *c = Clock {
                pos: self.pos,
                at,
                playing: self.playing,
                ended: self.ended,
                latency: self.latency,
                generation: self.generation,
            };
        }
    }

    fn render(&mut self, out: &mut [[f32; 2]]) {
        let now = Instant::now();
        while let Ok(c) = self.rx.try_recv() {
            match c {
                Cmd::Play { track, from, fade } => {
                    self.track = Some(track);
                    self.pos = from;
                    self.playing = true;
                    self.ended = false;
                    self.gain = 0.0;
                    self.gain_to = 1.0;
                    self.gain_step = 1.0 / (fade.max(0.004) * self.sr as f32);
                    self.stop_at_zero = false;
                    self.muffle = 0.0;
                    self.rate = 1.0;
                    self.rate_step = 0.0;
                    self.generation += 1;
                }
                Cmd::Pause => {
                    self.playing = false;
                    self.generation += 1;
                }
                Cmd::Stop(fade) => {
                    self.gain_to = 0.0;
                    self.gain_step = 1.0 / (fade.max(0.004) * self.sr as f32);
                    self.stop_at_zero = true;
                    self.generation += 1;
                }
                Cmd::Sfx(s, vol, pan) => {
                    if self.voices.len() >= 28 {
                        self.voices.remove(0);
                    }
                    let p = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
                    self.voices.push(Voice { s: s as usize, i: 0, l: vol * p.cos() * 1.3, r: vol * p.sin() * 1.3 });
                }
                Cmd::Volumes(m, s) => {
                    self.music = m;
                    self.sfx = s;
                }
                Cmd::Muffle(v) => self.muffle = self.muffle.max(v),
                // il nastro rallenta fino a fermarsi: l'orologio di gioco rallenta con lui
                Cmd::TapeStop(s) => self.rate_step = 1.0 / (s.max(0.05) as f64 * self.sr),
            }
        }
        self.publish(now);
        for o in out.iter_mut() {
            *o = [0.0; 2];
        }
        if self.playing {
            if let Some(t) = &self.track {
                let base = t.sr as f64 / self.sr;
                let dt = 1.0 / self.sr;
                let n = t.frames.len();
                let mut x = self.pos * t.sr as f64;
                let decay = (-1.0 / (0.16 * self.sr as f32)).exp();
                for o in out.iter_mut() {
                    if self.gain < self.gain_to {
                        self.gain = (self.gain + self.gain_step).min(self.gain_to);
                    } else if self.gain > self.gain_to {
                        self.gain = (self.gain - self.gain_step).max(self.gain_to);
                    }
                    if x >= 0.0 {
                        let i = x as usize;
                        if i + 2 >= n {
                            self.playing = false;
                            self.ended = true;
                            break;
                        }
                        let f = (x - i as f64) as f32;
                        let im = i.saturating_sub(1);
                        for c in 0..2 {
                            // interpolazione di Hermite: il ricampionamento non si sente
                            let (a, b, d, e) = (t.frames[im][c], t.frames[i][c], t.frames[i + 1][c], t.frames[i + 2][c]);
                            let c1 = 0.5 * (d - a);
                            let c2 = a - 2.5 * b + 2.0 * d - 0.5 * e;
                            let c3 = 0.5 * (e - a) + 1.5 * (b - d);
                            let mut v = ((c3 * f + c2) * f + c1) * f + b;
                            if self.muffle > 0.004 {
                                // nota mancata: il brano si "chiude" per un attimo
                                let k = 0.045 + (1.0 - self.muffle.min(1.0)) * 0.9;
                                self.lp[0][c] += (v - self.lp[0][c]) * k;
                                self.lp[1][c] += (self.lp[0][c] - self.lp[1][c]) * k;
                                v = self.lp[1][c] * (1.0 - 0.25 * self.muffle.min(1.0));
                            } else {
                                self.lp[0][c] = v;
                                self.lp[1][c] = v;
                            }
                            o[c] = v * self.gain * self.music;
                        }
                        self.muffle *= decay;
                    }
                    x += base * self.rate;
                    self.pos += dt * self.rate;
                    if self.rate_step > 0.0 {
                        // curva morbida: prima scende piano, poi crolla
                        self.rate -= self.rate_step * (0.35 + 1.3 * (1.0 - self.rate));
                        if self.rate <= 0.0 {
                            self.rate = 0.0;
                            self.playing = false;
                            break;
                        }
                    }
                }
                if self.stop_at_zero && self.gain <= 0.0 {
                    self.playing = false;
                }
            }
        }
        let sfx = self.sfx;
        for v in self.voices.iter_mut() {
            let b = &self.bank[v.s];
            for o in out.iter_mut() {
                if v.i >= b.len() {
                    break;
                }
                let s = b[v.i] * sfx;
                o[0] += s * v.l;
                o[1] += s * v.r;
                v.i += 1;
            }
        }
        let bank = &self.bank;
        self.voices.retain(|v| v.i < bank[v.s].len());
        for o in out.iter_mut() {
            for s in o.iter_mut() {
                // limiter morbido: brano a volume pieno + effetti senza distorsione dura
                let a = s.abs();
                if a > 0.9 {
                    *s = s.signum() * (0.9 + 0.1 * (1.0 - (-(a - 0.9) * 6.0).exp()));
                }
            }
        }
    }
}

fn start_device(clock: Arc<Mutex<Clock>>, rx: Receiver<Cmd>) -> Result<cpal::Stream, (String, Receiver<Cmd>)> {
    let host = cpal::default_host();
    let Some(dev) = host.default_output_device() else { return Err(("nessuna uscita audio".into(), rx)) };
    let cfg = match dev.default_output_config() {
        Ok(c) => c,
        Err(e) => return Err((e.to_string(), rx)),
    };
    let fmt = cfg.sample_format();
    let config: cpal::StreamConfig = cfg.into();
    let ch = config.channels as usize;
    let mut mx = Mixer::new(config.sample_rate.0 as f64, rx, clock);
    let mut tmp: Vec<[f32; 2]> = Vec::new();
    let err = |e| eprintln!("audio: {e}");
    macro_rules! build {
        ($t:ty, $conv:expr) => {
            dev.build_output_stream(
                &config,
                move |data: &mut [$t], info: &cpal::OutputCallbackInfo| {
                    let ts = info.timestamp();
                    if let Some(d) = ts.playback.duration_since(&ts.callback) {
                        let d = d.as_secs_f64().clamp(0.0, 0.25);
                        mx.latency += (d - mx.latency) * if mx.latency == 0.0 { 1.0 } else { 0.05 };
                    }
                    let n = data.len() / ch;
                    tmp.resize(n, [0.0; 2]);
                    mx.render(&mut tmp);
                    for (fr, s) in data.chunks_mut(ch).zip(&tmp) {
                        for (i, d) in fr.iter_mut().enumerate() {
                            let v: f32 = if ch == 1 { 0.5 * (s[0] + s[1]) } else if i < 2 { s[i] } else { 0.0 };
                            *d = $conv(v);
                        }
                    }
                },
                err,
                None,
            )
        };
    }
    let st = match fmt {
        cpal::SampleFormat::F32 => build!(f32, |v: f32| v),
        cpal::SampleFormat::I16 => build!(i16, |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
        cpal::SampleFormat::I32 => build!(i32, |v: f32| (v.clamp(-1.0, 1.0) as f64 * 2147483647.0) as i32),
        cpal::SampleFormat::U16 => build!(u16, |v: f32| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16),
        _ => return Err(("formato audio non gestito".into(), channel().1)),
    };
    match st {
        Ok(s) => match s.play() {
            Ok(()) => Ok(s),
            Err(e) => Err((e.to_string(), channel().1)),
        },
        Err(e) => Err((e.to_string(), channel().1)),
    }
}

impl Audio {
    pub fn new() -> Audio {
        let clock = Arc::new(Mutex::new(Clock {
            pos: 0.0,
            at: Instant::now(),
            playing: false,
            ended: false,
            latency: 0.0,
            generation: 0,
        }));
        let (tx, rx) = channel();
        match start_device(clock.clone(), rx) {
            Ok(s) => Audio { tx, clock, _stream: Some(s), silent: false, generation: 0 },
            Err((e, _)) => {
                // Nessuna scheda audio: il gioco parte lo stesso, muto, con un orologio simulato.
                eprintln!("Audio non disponibile ({e}): si continua senza suono.");
                let (tx, rx) = channel();
                let c = clock.clone();
                std::thread::spawn(move || {
                    let mut m = Mixer::new(48000.0, rx, c);
                    let mut buf = vec![[0.0f32; 2]; 480];
                    let t0 = Instant::now();
                    let mut k = 0u64;
                    loop {
                        m.render(&mut buf);
                        k += 1;
                        let due = t0 + Duration::from_micros(k * 10_000);
                        if let Some(d) = due.checked_duration_since(Instant::now()) {
                            std::thread::sleep(d);
                        }
                    }
                });
                Audio { tx, clock, _stream: None, silent: true, generation: 0 }
            }
        }
    }

    pub fn play(&mut self, track: &Arc<Track>, from: f64, fade: f32) {
        self.generation += 1;
        self.tx.send(Cmd::Play { track: track.clone(), from, fade }).ok();
    }
    pub fn pause(&mut self) {
        self.generation += 1;
        self.tx.send(Cmd::Pause).ok();
    }
    pub fn stop(&mut self, fade: f32) {
        self.generation += 1;
        self.tx.send(Cmd::Stop(fade)).ok();
    }
    pub fn sfx(&self, s: Sfx, vol: f32, pan: f32) {
        self.tx.send(Cmd::Sfx(s, vol, pan)).ok();
    }
    pub fn volumes(&self, music: f32, sfx: f32) {
        // curva quadratica: lo slider "suona" lineare all'orecchio
        self.tx.send(Cmd::Volumes(music * music, sfx * sfx)).ok();
    }
    pub fn tape_stop(&self, secs: f32) {
        self.tx.send(Cmd::TapeStop(secs)).ok();
    }
    pub fn muffle(&self, v: f32) {
        self.tx.send(Cmd::Muffle(v)).ok();
    }

    /// Posizione grezza che si sta SENTENDO adesso (latenza della scheda già tolta).
    /// `None` finché l'ultimo comando non è stato eseguito dal motore.
    pub fn position(&self) -> Option<f64> {
        let c = *self.clock.lock().ok()?;
        if c.generation != self.generation {
            return None;
        }
        let run = if c.playing { c.at.elapsed().as_secs_f64().min(0.25) } else { 0.0 };
        Some(c.pos + run - c.latency)
    }
    pub fn ended(&self) -> bool {
        self.clock.lock().map(|c| c.generation == self.generation && c.ended).unwrap_or(false)
    }
}

/// Orologio di gioco: segue l'audio ma scorre liscio come i fotogrammi.
pub struct GameClock {
    est: f64,
    at: Instant,
    locked: bool,
}

impl GameClock {
    pub fn new(start: f64) -> Self {
        GameClock { est: start, at: Instant::now(), locked: false }
    }
    pub fn reset(&mut self, start: f64) {
        *self = GameClock::new(start);
    }
    pub fn update(&mut self, audio: &Audio) -> f64 {
        let now = Instant::now();
        let dt = (now - self.at).as_secs_f64();
        self.at = now;
        if let Some(p) = audio.position() {
            if !self.locked {
                self.est = p;
                self.locked = true;
            } else {
                self.est += dt;
                let e = p - self.est;
                if e.abs() > 0.06 {
                    self.est = p;
                } else {
                    self.est += e * (dt * 3.0).min(0.5);
                }
            }
        }
        self.est
    }
    /// Tempo del brano nell'istante esatto in cui un tasto è stato premuto.
    pub fn at(&self, t: Instant) -> f64 {
        if t >= self.at {
            self.est + (t - self.at).as_secs_f64()
        } else {
            self.est - (self.at - t).as_secs_f64()
        }
    }
}

// ───────────────────────── suoni sintetizzati ─────────────────────────

fn synth_bank(sr: f32) -> Vec<Vec<f32>> {
    let tau = std::f32::consts::TAU;
    let mut seed = 0x1234_5678u32;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let mk = |dur: f32, f: &mut dyn FnMut(f32) -> f32| -> Vec<f32> {
        (0..(dur * sr) as usize).map(|i| f(i as f32 / sr)).collect()
    };
    let mut bank = vec![Vec::new(); SFX_COUNT];
    let mut ph = 0.0f32;
    bank[Sfx::Kick as usize] = mk(0.11, &mut |t| {
        ph += (55.0 + 190.0 * (-t * 60.0).exp()) / sr;
        (ph * tau).sin() * (-t * 34.0).exp() * 0.85 + noise() * (-t * 700.0).exp() * 0.35
    });
    let (mut lp, mut hp) = (0.0f32, 0.0f32);
    bank[Sfx::Snare as usize] = mk(0.10, &mut |t| {
        let n = noise();
        lp += (n - lp) * 0.55;
        hp += (lp - hp) * 0.12;
        (lp - hp) * (-t * 48.0).exp() * 0.75 + (t * 210.0 * tau).sin() * (-t * 60.0).exp() * 0.35
    });
    let mut h2 = 0.0f32;
    bank[Sfx::Hat as usize] = mk(0.05, &mut |t| {
        let n = noise();
        h2 += (n - h2) * 0.4;
        (n - h2) * (-t * 110.0).exp() * 0.45
    });
    // il "lead" è un tick legnoso senza intonazione precisa, per non stonare col brano
    bank[Sfx::Lead as usize] = mk(0.07, &mut |t| {
        ((t * 1150.0 * tau).sin() * 0.4 + (t * 1830.0 * tau).sin() * 0.25) * (-t * 95.0).exp() + noise() * (-t * 500.0).exp() * 0.25
    });
    let (mut p1, mut l1, mut l2) = (0.0f32, 0.0f32, 0.0f32);
    bank[Sfx::Impact as usize] = mk(1.5, &mut |t| {
        p1 += (30.0 + 95.0 * (-t * 9.0).exp()) / sr;
        let k = 0.04 + 0.5 * (-t * 7.0).exp();
        l1 += (noise() - l1) * k;
        l2 += (l1 - l2) * k;
        let boom = ((p1 * tau).sin() * 1.6).tanh() * (-t * 3.2).exp();
        boom * 0.9 + l2 * (-t * 3.4).exp() * 1.1
    });
    let mut pm = 0.0f32;
    bank[Sfx::Miss as usize] = mk(0.14, &mut |t| {
        pm += (130.0 - 450.0 * t) / sr;
        (pm * tau).sin() * (-t * 26.0).exp() * 0.5
    });
    bank[Sfx::Move as usize] = mk(0.035, &mut |t| (t * 620.0 * tau).sin() * (-t * 130.0).exp() * 0.35);
    bank[Sfx::Ok as usize] = mk(0.20, &mut |t| {
        let f = if t < 0.06 { 520.0 } else { 780.0 };
        (t * f * tau).sin() * (-(t % 0.06).max(t - 0.06) * 22.0).exp() * 0.35
    });
    bank[Sfx::Shimmer as usize] = mk(0.7, &mut |t| {
        let mut s = 0.0;
        for (i, f) in [1046.5f32, 1318.5, 1568.0, 2093.0].iter().enumerate() {
            let d = t - i as f32 * 0.045;
            if d > 0.0 {
                s += (d * f * tau).sin() * (-d * 7.0).exp();
            }
        }
        s * 0.13
    });
    bank
}
