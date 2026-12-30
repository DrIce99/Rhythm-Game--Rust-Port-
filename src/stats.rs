//! Statistiche: storico delle partite, resa di ogni dito e consigli.

use crate::chart::{Chart, Diff};
use crate::game::{diff_color, rank_of, thousands, Judge, Stats, C_BLUE, C_GOLD, C_VIOLET};
use crate::gfx::*;
use crate::store::{Scores, Settings};
use crate::ui::{backdrop, button, click, rank_color};
use macroquad::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Sotto questa distanza due note sullo stesso tasto sono una ripetizione veloce
/// (circa l'8% delle note in Hard, il 26% in Insane, il 41% in Expert).
const RAPID: f64 = 0.30;
/// I consigli guardano solo le partite recenti: ciò che si è già corretto non conta più.
const RECENT: usize = 20;

// ───────────────────────── dita ─────────────────────────

/// Da sinistra a destra, come le mani sulla tastiera.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Finger {
    MignoloSx,
    AnulareSx,
    MedioSx,
    IndiceSx,
    Pollice,
    IndiceDx,
    MedioDx,
    AnulareDx,
    MignoloDx,
}

impl Finger {
    pub const ALL: [Finger; 9] = [
        Finger::MignoloSx,
        Finger::AnulareSx,
        Finger::MedioSx,
        Finger::IndiceSx,
        Finger::Pollice,
        Finger::IndiceDx,
        Finger::MedioDx,
        Finger::AnulareDx,
        Finger::MignoloDx,
    ];

    fn short(self) -> &'static str {
        ["Mignolo", "Anulare", "Medio", "Indice", "Pollice", "Indice", "Medio", "Anulare", "Mignolo"][self as usize]
    }
    /// Con l'articolo, per cominciare una frase.
    fn name(self) -> &'static str {
        [
            "Il mignolo sinistro",
            "L'anulare sinistro",
            "Il medio sinistro",
            "L'indice sinistro",
            "Il pollice",
            "L'indice destro",
            "Il medio destro",
            "L'anulare destro",
            "Il mignolo destro",
        ][self as usize]
    }
}

/// Mano (true = destra) e distanza dal centro della tastiera; la barra spaziatrice è del pollice.
fn reach(key: &str) -> Option<(bool, usize)> {
    if key == "SPACE" {
        return None;
    }
    if let Some(i) = ["NUM0", "NUM1", "NUM4", "SX", "NUM2", "NUM5", "SU", "GIU", "NUM3", "NUM6", "DX"].iter().position(|k| *k == key) {
        return Some((true, 10 + i));
    }
    let col = ["1234567890", "QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM,."].iter().find_map(|r| r.find(key))?;
    Some(if col < 5 { (false, 4 - col) } else { (true, col - 5) })
}

/// Il dito di ogni tasto: per ciascuna mano il più interno è l'indice, poi medio, anulare, mignolo.
fn assign(keys: &[(String, usize)]) -> Vec<Finger> {
    let at: Vec<_> = keys.iter().map(|k| reach(&k.0)).collect();
    at.iter()
        .map(|p| {
            let Some((right, d)) = *p else { return Finger::Pollice };
            let inner = at.iter().flatten().filter(|o| o.0 == right && o.1 < d).count().min(3);
            Finger::ALL[if right { 5 + inner } else { 3 - inner }]
        })
        .collect()
}

// ───────────────────────── dati ─────────────────────────

/// Un gruppo di note in una certa situazione.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Slice {
    n: u32,
    w: f64,
}

impl Slice {
    fn add(&mut self, w: f64) {
        self.n += 1;
        self.w += w;
    }
    fn merge(&mut self, o: &Slice) {
        self.n += o.n;
        self.w += o.w;
    }
    fn minus(&self, o: &Slice) -> Slice {
        Slice { n: self.n - o.n.min(self.n), w: (self.w - o.w).max(0.0) }
    }
    fn acc(&self) -> f32 {
        if self.n == 0 { 0.0 } else { (self.w / self.n as f64 * 100.0) as f32 }
    }
}

/// Anticipi e ritardi in millisecondi, come somme: si uniscono senza tenere ogni colpo.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Timing {
    n: u32,
    sum: f64,
    sq: f64,
}

impl Timing {
    fn add(&mut self, ms: f64) {
        self.n += 1;
        self.sum += ms;
        self.sq += ms * ms;
    }
    fn merge(&mut self, o: &Timing) {
        self.n += o.n;
        self.sum += o.sum;
        self.sq += o.sq;
    }
    /// Gli stessi colpi, giudicati con un offset diverso di `d` ms.
    fn shifted(&self, d: f64) -> Timing {
        let n = self.n as f64;
        Timing { n: self.n, sum: self.sum + n * d, sq: self.sq + 2.0 * d * self.sum + n * d * d }
    }
    fn mean(&self) -> f64 {
        if self.n == 0 { 0.0 } else { self.sum / self.n as f64 }
    }
    fn dev(&self) -> f64 {
        if self.n == 0 { 0.0 } else { (self.sq / self.n as f64 - self.mean().powi(2)).max(0.0).sqrt() }
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct FingerRec {
    /// ultimo tasto usato
    key: String,
    counts: [u32; 4],
    all: Slice,
    timing: Timing,
    /// ripetizioni veloci sullo stesso tasto
    rapid: Slice,
    /// note insieme ad altre
    chord: Slice,
    /// seconda metà del brano
    late: Slice,
    /// note tenute: finite, lasciate prima
    holds: [u32; 2],
    /// pressioni senza una nota a tiro
    empty: u32,
}

impl FingerRec {
    fn merge(&mut self, o: &FingerRec, shift: f64) {
        if !o.key.is_empty() {
            self.key = o.key.clone();
        }
        for i in 0..4 {
            self.counts[i] += o.counts[i];
        }
        self.all.merge(&o.all);
        self.timing.merge(&o.timing.shifted(shift));
        self.rapid.merge(&o.rapid);
        self.chord.merge(&o.chord);
        self.late.merge(&o.late);
        self.holds[0] += o.holds[0];
        self.holds[1] += o.holds[1];
        self.empty += o.empty;
    }
}

pub type Fingers = BTreeMap<Finger, FingerRec>;

/// Segue la partita e attribuisce ogni nota al dito che l'ha suonata (o doveva suonarla).
pub struct Tracker {
    pub on: bool,
    pub by: Fingers,
    fingers: Vec<(Finger, String)>,
    /// ultimo dito visto su ogni corsia: con due tasti (F e SPAZIO in Easy) una nota mancata è sua
    lane: Vec<Option<Finger>>,
    /// per ogni nota: corsia, ripetizione veloce, accordo, seconda metà
    notes: Vec<(usize, bool, bool, bool)>,
}

impl Tracker {
    pub fn new(c: &Chart, on: bool) -> Tracker {
        let mid = match (c.notes.first(), c.notes.last()) {
            (Some(a), Some(b)) => (a.t + b.t) / 2.0,
            _ => 0.0,
        };
        let mut last = vec![f64::MIN; c.keys.max(1)];
        let same = |i: usize, j: Option<usize>| j.and_then(|j| c.notes.get(j)).map(|o| (o.t - c.notes[i].t).abs() < 0.002).unwrap_or(false);
        let notes = (0..c.notes.len())
            .map(|i| {
                let n = &c.notes[i];
                let l = n.lane as usize % c.keys;
                let rapid = n.t - last[l] <= RAPID;
                last[l] = n.t;
                (l, rapid, same(i, i.checked_sub(1)) || same(i, Some(i + 1)), n.t > mid)
            })
            .collect();
        Tracker { on, by: Fingers::new(), fingers: vec![], lane: vec![None; c.keys], notes }
    }

    /// Tasti e corsie nello stesso ordine passato alla tastiera.
    pub fn bind(&mut self, keys: &[(String, usize)], lanes: usize) {
        self.fingers = assign(keys).into_iter().zip(keys.iter().map(|k| k.0.clone())).collect();
        self.lane = (0..lanes).map(|l| keys.iter().position(|k| k.1 == l).map(|i| self.fingers[i].0)).collect();
    }

    pub fn touch(&mut self, lane: usize, bind: usize) {
        if let (true, Some(f)) = (self.on, self.fingers.get(bind)) {
            self.lane[lane] = Some(f.0);
        }
    }

    fn rec(&mut self, lane: usize) -> Option<&mut FingerRec> {
        let f = self.lane.get(lane).copied().flatten().filter(|_| self.on)?;
        let r = self.by.entry(f).or_default();
        if r.key.is_empty() {
            r.key = self.fingers.iter().find(|x| x.0 == f)?.1.clone();
        }
        Some(r)
    }

    fn note(&mut self, i: usize, j: Judge) -> Option<&mut FingerRec> {
        let (lane, rapid, chord, late) = self.notes[i];
        let r = self.rec(lane)?;
        let w = j.weight();
        r.counts[j as usize] += 1;
        r.all.add(w);
        for (s, on) in [(&mut r.rapid, rapid), (&mut r.chord, chord), (&mut r.late, late)] {
            if on {
                s.add(w);
            }
        }
        Some(r)
    }

    pub fn hit(&mut self, i: usize, j: Judge, diff: f64) {
        if let Some(r) = self.note(i, j) {
            r.timing.add(diff * 1000.0);
        }
    }
    pub fn miss(&mut self, i: usize) {
        self.note(i, Judge::Miss);
    }
    pub fn hold(&mut self, lane: usize, kept: bool) {
        if let Some(r) = self.rec(lane) {
            r.holds[!kept as usize] += 1;
        }
    }
    pub fn empty(&mut self, lane: usize) {
        if let Some(r) = self.rec(lane) {
            r.empty += 1;
        }
    }
}

/// Una partita finita (o persa in Survival).
#[derive(Clone, Serialize, Deserialize)]
pub struct Rec {
    /// secondi dal 1970; 0 = partita di prima delle statistiche: si conoscono solo punti, precisione e combo
    at: u64,
    song: String,
    diff: Diff,
    mods: String,
    score: u32,
    acc: f32,
    max_combo: u32,
    #[serde(default)]
    secs: f32,
    #[serde(default)]
    counts: [u32; 4],
    #[serde(default)]
    full_combo: bool,
    #[serde(default)]
    failed: bool,
    /// presi in pieno, totali
    #[serde(default)]
    drops: [u32; 2],
    /// offset in uso, in ms
    #[serde(default)]
    offset: f64,
    #[serde(default)]
    timing: Timing,
    #[serde(default)]
    fingers: Fingers,
}

impl Rec {
    pub fn new(song: &str, diff: Diff, s: &Stats, offset: f64) -> Rec {
        let mut timing = Timing::default();
        s.offsets.iter().for_each(|o| timing.add(*o as f64 * 1000.0));
        Rec {
            at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(1),
            song: song.into(),
            diff,
            mods: s.mods.short(),
            score: s.score,
            acc: s.acc,
            max_combo: s.max_combo,
            secs: s.played,
            counts: s.counts,
            full_combo: s.full_combo,
            failed: s.failed,
            drops: [s.drops_hit, s.drops_total],
            offset: offset * 1000.0,
            timing,
            fingers: s.fingers.clone(),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct History(Vec<Rec>);

impl History {
    pub fn load(base: &Path, scores: &Scores) -> History {
        let p = base.join("stats.json");
        if let Ok(t) = std::fs::read_to_string(&p) {
            match serde_json::from_str(&t) {
                Ok(h) => return h,
                // illeggibile: si mette da parte invece di sovrascriverlo
                Err(_) => std::fs::rename(&p, base.join("stats.json.bak")).unwrap_or(()),
            }
        }
        History::from_scores(scores)
    }

    /// Primo avvio: si parte dai punteggi già salvati.
    fn from_scores(scores: &Scores) -> History {
        let mut v: Vec<Rec> = scores
            .entries()
            .flat_map(|(song, diff, s)| {
                s.iter().map(move |s| Rec {
                    at: 0,
                    song: song.into(),
                    diff,
                    mods: s.mods.clone(),
                    score: s.score,
                    acc: s.acc,
                    max_combo: s.max_combo,
                    secs: 0.0,
                    counts: [0; 4],
                    full_combo: false,
                    failed: false,
                    drops: [0; 2],
                    offset: 0.0,
                    timing: Timing::default(),
                    fingers: Fingers::new(),
                })
            })
            .collect();
        v.sort_by(|a, b| a.song.cmp(&b.song).then(b.score.cmp(&a.score)));
        History(v)
    }

    pub fn add(&mut self, base: &Path, r: Rec) {
        self.0.push(r);
        // si scrive a parte e poi si sostituisce: un'interruzione a metà non rovina lo storico
        let tmp = base.join("stats.json.tmp");
        if let Ok(t) = serde_json::to_string(self) {
            if std::fs::write(&tmp, t).is_ok() {
                std::fs::rename(&tmp, base.join("stats.json")).ok();
            }
        }
    }
}

/// Somma di più partite. I tempi sono riportati all'offset attuale.
#[derive(Default)]
struct Total {
    games: usize,
    old: usize,
    failed: usize,
    songs: usize,
    secs: f64,
    accs: Vec<f32>,
    combo: u32,
    full: usize,
    counts: [u32; 4],
    drops: [u32; 2],
    timing: Timing,
    fingers: Fingers,
}

impl Total {
    fn of(recs: &[&Rec], offset: f64) -> Total {
        let mut t = Total { games: recs.len(), ..Default::default() };
        let mut songs: Vec<&str> = recs.iter().map(|r| r.song.as_str()).collect();
        songs.sort_unstable();
        songs.dedup();
        t.songs = songs.len();
        for r in recs {
            let d = r.offset - offset * 1000.0;
            t.old += (r.at == 0) as usize;
            t.failed += r.failed as usize;
            t.full += r.full_combo as usize;
            t.secs += r.secs as f64;
            if !r.failed {
                t.accs.push(r.acc);
            }
            t.combo = t.combo.max(r.max_combo);
            for i in 0..4 {
                t.counts[i] += r.counts[i];
            }
            t.drops[0] += r.drops[0];
            t.drops[1] += r.drops[1];
            t.timing.merge(&r.timing.shifted(d));
            for (f, x) in &r.fingers {
                t.fingers.entry(*f).or_default().merge(x, d);
            }
        }
        t
    }
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

// ───────────────────────── consigli ─────────────────────────

struct Tip {
    finger: Option<Finger>,
    head: String,
    body: String,
    /// quanto supera la soglia: i più gravi vanno in cima
    weight: f32,
}

/// Le regole scattano solo con abbastanza note da non scambiare il caso per un difetto
/// (300 note per dito sono circa un brano in Hard).
fn tips(recs: &[&Rec], offset: f64) -> Vec<Tip> {
    let t = Total::of(recs, offset);
    let mut v: Vec<Tip> = Vec::new();
    let mut tip = |finger: Option<Finger>, weight: f32, head: String, body: String| v.push(Tip { finger, head, body, weight });

    // ── tutta la mano: offset e difficoltà ──
    let m = t.timing.mean();
    if t.timing.n >= 200 && m.abs() >= 8.0 {
        let to = (offset * 1000.0 + m).clamp(-200.0, 200.0);
        tip(
            None,
            2.0 + m.abs() as f32 / 8.0,
            format!("Suoni in {} di {:.0} ms su tutte le note", if m < 0.0 { "anticipo" } else { "ritardo" }, m.abs()),
            format!("Più che le dita è la regolazione: nelle Impostazioni porta l'offset audio a {to:+.0} ms, oppure rifai la calibrazione guidata."),
        );
    }
    for d in Diff::ALL.iter().rev() {
        let a: Vec<f32> = recs.iter().filter(|r| r.diff == *d && !r.failed && !r.mods.contains("FINGER")).map(|r| r.acc).collect();
        if a.len() < 5 {
            continue;
        }
        let (i, m) = (*d as usize, mean(&a));
        if m >= 95.0 && i < 4 {
            let up = Diff::ALL[i + 1].name();
            tip(None, 1.5, format!("Sei pronto per {up}"), format!("In {} fai in media il {m:.1}%: comincia {up} dai brani che conosci già, con meno stelle.", d.name()));
        } else if m < 80.0 && i > 0 {
            let down = Diff::ALL[i - 1].name();
            tip(None, 1.5, format!("{} per ora è un po' troppo", d.name()), format!("Sei al {m:.1}% di media: torna su {down} finché non superi il 90%, si impara di più sbagliando meno."));
        }
        break; // conta solo la difficoltà più alta che si gioca davvero
    }

    // ── un dito alla volta ──
    for (f, r) in &t.fingers {
        if r.all.n < 300 {
            continue;
        }
        let f = *f;
        let (who, some) = (f.name(), Some(f));
        let mut rest = FingerRec::default();
        t.fingers.iter().filter(|x| *x.0 != f).for_each(|x| rest.merge(x.1, 0.0));
        if rest.all.n >= 300 {
            let gap = rest.all.acc() - r.all.acc();
            if gap >= 3.0 {
                tip(some, gap / 3.0, format!("{who} è il punto debole: {:.1}% contro {:.1}%", r.all.acc(), rest.all.acc()), "Guarda soprattutto la sua corsia per qualche brano lento, tenendo il dito già appoggiato sul tasto.".into());
            }
            let d = r.timing.mean() - rest.timing.mean();
            if d.abs() >= 7.0 {
                let (what, how) = if d < 0.0 {
                    ("anticipa", "Aspetta il suono invece della nota che arriva: è un dito che ha fretta.")
                } else {
                    ("ritarda", "Tienilo a contatto col tasto e premi con meno corsa: spesso il ritardo è tutto lì.")
                };
                tip(some, d.abs() as f32 / 7.0, format!("{who} {what} di {:.0} ms rispetto alle altre dita", d.abs()), how.into());
            }
            let (a, b) = (r.timing.dev(), rest.timing.dev());
            if a >= b * 1.2 && a - b >= 4.0 {
                tip(some, (a / b.max(1.0)) as f32, format!("{who} è poco regolare: oscilla di ±{a:.0} ms, le altre di ±{b:.0}"), "Pochi minuti in una difficoltà più bassa, puntando solo ai PERFECT, valgono più di tanti brani veloci.".into());
            }
        }
        let other = r.all.minus(&r.rapid);
        if r.rapid.n >= 80 && other.n >= 80 && other.acc() - r.rapid.acc() >= 6.0 {
            tip(
                some,
                (other.acc() - r.rapid.acc()) / 6.0,
                format!("{who} soffre le ripetizioni veloci: {:.1}% contro {:.1}%", r.rapid.acc(), other.acc()),
                // le mod concentrano le note solo su queste dita
                format!(
                    "Muovi il dito e non il braccio, a mano morbida: se si irrigidisce rallenta.{}",
                    match f {
                        Finger::IndiceSx | Finger::IndiceDx => " La mod 2 Fingers allena proprio questo.",
                        Finger::Pollice => " La mod 1 Finger allena proprio questo.",
                        _ => "",
                    }
                ),
            );
        }
        let other = r.all.minus(&r.chord);
        if r.chord.n >= 80 && other.n >= 80 && other.acc() - r.chord.acc() >= 5.0 {
            tip(
                some,
                (other.acc() - r.chord.acc()) / 5.0,
                format!("{who} perde colpo negli accordi: {:.1}% contro {:.1}%", r.chord.acc(), other.acc()),
                "Quando arrivano più note insieme pensa a un colpo solo con tutta la mano, non a tante dita separate.".into(),
            );
        }
        let first = r.all.minus(&r.late);
        if r.late.n >= 150 && first.n >= 150 && first.acc() - r.late.acc() >= 4.0 {
            tip(
                some,
                (first.acc() - r.late.acc()) / 4.0,
                format!("{who} cala nella seconda metà dei brani: da {:.1}% a {:.1}%", first.acc(), r.late.acc()),
                "Può essere stanchezza: premi più leggero e fai una pausa ogni 3 o 4 brani.".into(),
            );
        }
        let h = r.holds[0] + r.holds[1];
        if h >= 15 && r.holds[1] as f32 / h as f32 >= 0.15 {
            let p = r.holds[1] as f32 / h as f32;
            tip(some, p / 0.15, format!("{who} lascia presto {} note tenute su {h}", r.holds[1]), "Tieni premuto finché la coda della nota non è passata: lasciare tardi non costa nulla.".into());
        }
        let p = r.empty as f32 / r.all.n as f32;
        if p >= 0.15 {
            tip(some, p / 0.15, format!("{who} batte a vuoto: {} volte ogni 100 note", (p * 100.0).round()), "Un tasto premuto troppo presto non prende la nota: premi solo quando tocca la linea.".into());
        }
    }
    v.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    v
}

// ───────────────────────── schermata ─────────────────────────

pub struct StatsUi {
    time: f32,
    diff: Option<Diff>,
    recent: bool,
    sel: Option<Finger>,
    total: Total,
    tips: Vec<Tip>,
    /// brano, difficoltà, precisione: solo partite di cui si conosce l'ordine
    trend: Vec<(String, Diff, f32)>,
    /// record per voto, da SS a D
    ranks: [u32; 6],
}

const RANKS: [&str; 6] = ["SS", "S", "A", "B", "C", "D"];

impl StatsUi {
    pub fn new(h: &History, scores: &Scores, set: &Settings) -> StatsUi {
        let mut s = StatsUi { time: 0.0, diff: None, recent: false, sel: None, total: Total::default(), tips: vec![], trend: vec![], ranks: [0; 6] };
        s.refresh(h, scores, set);
        s
    }

    fn refresh(&mut self, h: &History, scores: &Scores, set: &Settings) {
        let all: Vec<&Rec> = h.0.iter().filter(|r| self.diff.map(|d| d == r.diff).unwrap_or(true)).collect();
        let last = &all[all.len().saturating_sub(RECENT)..];
        self.total = Total::of(if self.recent { last } else { &all }, set.offset);
        self.tips = tips(last, set.offset);
        let known: Vec<&&Rec> = all.iter().filter(|r| r.at > 0 && !r.failed).collect();
        let n = if self.recent { RECENT } else { 40 };
        self.trend = known[known.len().saturating_sub(n)..].iter().map(|r| (r.song.clone(), r.diff, r.acc)).collect();
        self.ranks = [0; 6];
        for (_, d, s) in scores.entries() {
            if self.diff.map(|x| x == d).unwrap_or(true) {
                if let Some(i) = s.first().and_then(|b| RANKS.iter().position(|r| *r == b.rank)) {
                    self.ranks[i] += 1;
                }
            }
        }
        // si apre sul dito che ha più bisogno di attenzione
        let f = &self.total.fingers;
        if self.sel.map(|s| !f.contains_key(&s)).unwrap_or(true) {
            self.sel = self.tips.iter().find_map(|t| t.finger).filter(|x| f.contains_key(x)).or_else(|| f.iter().min_by(|a, b| a.1.all.acc().total_cmp(&b.1.all.acc())).map(|x| *x.0));
        }
    }

    /// `true` se si torna ai brani.
    pub fn frame(&mut self, g: &Gfx, h: &History, scores: &Scores, set: &Settings) -> (bool, Post) {
        self.time += get_frame_time().min(0.1);
        let c = click(g);
        backdrop(g, self.time, 0.15, C_VIOLET);
        let cx = g.vw / 2.0;
        let half = (g.vw / 2.0 - 30.0).min(520.0);
        let l = cx - half;
        let dim = al(WHITE, 0.55);
        let panel = al(rgb(120, 110, 190), 0.13);
        g.text("STATISTICHE", cx, 78.0, 48.0, 0.5, WHITE, true);

        // ── filtri ──
        let before = (self.diff, self.recent);
        let opts: Vec<Option<Diff>> = std::iter::once(None).chain(Diff::ALL.into_iter().map(Some)).collect();
        let pw = 150.0;
        let w = (half * 2.0 - pw - 6.0 * 8.0) / 6.0;
        for (i, o) in opts.iter().enumerate() {
            let rc = Rect::new(l + i as f32 * (w + 8.0), 100.0, w, 40.0);
            if chip(g, rc, o.map(|d| d.name()).unwrap_or("Tutte"), o.map(diff_color).unwrap_or(C_VIOLET), *o == self.diff, c.pos) && c.down {
                self.diff = *o;
            }
        }
        let i = opts.iter().position(|o| *o == self.diff).unwrap_or(0);
        if is_key_pressed(KeyCode::Right) {
            self.diff = opts[(i + 1) % opts.len()];
        }
        if is_key_pressed(KeyCode::Left) {
            self.diff = opts[(i + opts.len() - 1) % opts.len()];
        }
        let period = if self.recent { format!("Ultime {RECENT} partite") } else { "Da sempre".to_string() };
        if button(g, &c, Rect::new(l + half * 2.0 - pw, 100.0, pw, 40.0), &period, rgb(100, 90, 200), 16.0) {
            self.recent = !self.recent;
        }
        if before != (self.diff, self.recent) {
            self.refresh(h, scores, set);
        }

        // ── riquadri ──
        let t = &self.total;
        let known = t.games > t.old;
        let none = || "-".to_string();
        let notes: u32 = t.counts.iter().sum();
        let pc = |n: u32| n as f32 / notes.max(1) as f32 * 100.0;
        let min = (t.secs / 60.0).round() as u32;
        let tiles: [(&str, String, String); 8] = [
            ("Partite", t.games.to_string(), if t.failed > 0 { format!("{} brani, {} game over", t.songs, t.failed) } else { format!("su {} brani", t.songs) }),
            ("Precisione media", if t.accs.is_empty() { none() } else { format!("{:.1}%", mean(&t.accs)) }, if notes > 0 { format!("{:.0}% PERFECT", pc(t.counts[0])) } else { String::new() }),
            ("Combo massima", if t.games > 0 { thousands(t.combo) } else { none() }, String::new()),
            ("Anticipo o ritardo", if t.timing.n > 0 { format!("{:+.0} ms", t.timing.mean()) } else { none() }, if t.timing.n > 0 { format!("oscilli di ±{:.0} ms", t.timing.dev()) } else { String::new() }),
            (
                "Tempo di gioco",
                if !known { none() } else if min >= 60 { format!("{} h {:02} min", min / 60, min % 60) } else { format!("{min} min") },
                if known && t.old > 0 { format!("senza {} partite vecchie", t.old) } else { String::new() },
            ),
            ("Note", if notes > 0 { thousands(notes) } else { none() }, if notes > 0 { format!("{:.1}% mancate", pc(t.counts[3])) } else { String::new() }),
            ("Full combo", if known { t.full.to_string() } else { none() }, String::new()),
            ("Drop presi in pieno", if t.drops[1] > 0 { format!("{} su {}", t.drops[0], t.drops[1]) } else { none() }, String::new()),
        ];
        let tw = (half * 2.0 - 24.0) / 4.0;
        for (i, (name, val, sub)) in tiles.iter().enumerate() {
            let rc = Rect::new(l + (i % 4) as f32 * (tw + 8.0), 152.0 + (i / 4) as f32 * 82.0, tw, 74.0);
            round_rect(rc, 12.0, panel);
            g.text(name, rc.x + 12.0, rc.y + 19.0, 14.0, 0.0, dim, false);
            g.text(val, rc.x + 12.0, rc.y + 46.0, 25.0, 0.0, WHITE, false);
            g.text(&g.fit(sub, 13.0, tw - 20.0), rc.x + 12.0, rc.y + 65.0, 13.0, 0.0, dim, false);
        }

        // ── andamento e voti ──
        let lw = (half * 2.0 - 8.0) * 0.6;
        self.draw_trend(g, Rect::new(l, 316.0, lw, 122.0), c.pos, panel);
        let rc = Rect::new(l + lw + 8.0, 316.0, half * 2.0 - lw - 8.0, 122.0);
        round_rect(rc, 12.0, panel);
        g.text("Voti dei tuoi record", rc.x + 12.0, rc.y + 20.0, 14.0, 0.0, dim, false);
        let top = (*self.ranks.iter().max().unwrap()).max(1) as f32;
        let sw = (rc.w - 24.0) / 6.0;
        for (i, n) in self.ranks.iter().enumerate() {
            let x = rc.x + 12.0 + (i as f32 + 0.5) * sw;
            let bh = *n as f32 / top * 46.0;
            draw_rectangle(x - 11.0, rc.y + 96.0 - bh, 22.0, bh.max(1.0), al(rank_color(RANKS[i]), if *n > 0 { 0.9 } else { 0.25 }));
            if *n > 0 {
                g.text(&n.to_string(), x, rc.y + 91.0 - bh, 14.0, 0.5, WHITE, false);
            }
            g.text(RANKS[i], x, rc.y + 114.0, 14.0, 0.5, al(WHITE, 0.75), false);
        }

        // ── dita ──
        g.text("LE TUE DITA", l, 470.0, 20.0, 0.0, WHITE, true);
        let floor = 616.0;
        if t.fingers.is_empty() {
            round_rect(Rect::new(l, 484.0, half * 2.0, 356.0), 12.0, panel);
            g.text("Ancora nessun dato sulle dita", cx, 650.0, 24.0, 0.5, al(WHITE, 0.8), false);
            g.text("Finisci una partita e qui vedrai come va ogni dito", cx, 682.0, 18.0, 0.5, dim, false);
        } else {
            g.text("clicca un dito per i dettagli", l + half * 2.0, 470.0, 14.0, 1.0, dim, false);
            // due mani viste dall'alto, coi pollici riuniti sulla barra spaziatrice
            let u = half * 2.0 / 9.6;
            for (i, f) in Finger::ALL.iter().enumerate() {
                let gap = if i > 4 { 0.6 } else if i == 4 { 0.3 } else { 0.0 };
                let x = l + (i as f32 + gap) * u;
                let fh = [96.0, 118.0, 130.0, 116.0, 72.0, 116.0, 130.0, 118.0, 96.0][i];
                let rc = Rect::new(x + 5.0, floor - fh, u - 10.0, fh);
                let mid = x + u / 2.0;
                let Some(r) = t.fingers.get(f) else {
                    round_rect(rc, 20.0, al(WHITE, 0.04));
                    g.text(f.short(), mid, floor + 20.0, 14.0, 0.5, al(WHITE, 0.25), false);
                    continue;
                };
                let (on, over) = (self.sel == Some(*f), rc.contains(c.pos));
                let col = rank_color(rank_of(r.all.acc()));
                if on {
                    round_rect(Rect::new(rc.x - 3.0, rc.y - 3.0, rc.w + 6.0, rc.h + 6.0), 23.0, al(WHITE, 0.85));
                    round_rect(rc, 20.0, rgb(16, 10, 34));
                }
                round_rect(rc, 20.0, al(col, if on { 0.50 } else if over { 0.40 } else { 0.24 }));
                if over && c.down {
                    self.sel = Some(*f);
                }
                g.text(&r.key, mid, rc.y + 27.0, if r.key.len() > 2 { 14.0 } else { 19.0 }, 0.5, al(WHITE, 0.75), false);
                g.text(&format!("{:.1}%", r.all.acc()), mid, floor - 14.0, 18.0, 0.5, WHITE, false);
                g.text(f.short(), mid, floor + 20.0, 14.0, 0.5, al(WHITE, if on { 1.0 } else { 0.7 }), false);
                g.text(&format!("{:+.0} ms", r.timing.mean()), mid, floor + 39.0, 13.0, 0.5, dim, false);
            }
            if let Some((f, r)) = self.sel.and_then(|f| t.fingers.get(&f).map(|r| (f, r))) {
                draw_detail(g, Rect::new(l, 668.0, half * 2.0, 172.0), f, r, panel);
            }
        }

        // ── consigli ──
        g.text("CONSIGLI", l, 872.0, 20.0, 0.0, WHITE, true);
        g.text(&format!("dalle ultime {RECENT} partite"), l + half * 2.0, 872.0, 14.0, 1.0, dim, false);
        let end = g.vh - 104.0;
        let mut y = 884.0;
        let mut card = |head: &str, body: &str, col: Color| -> Option<Rect> {
            let lines = g.wrap(body, 15.0, half * 2.0 - 44.0);
            let rc = Rect::new(l, y, half * 2.0, 34.0 + lines.len() as f32 * 19.0);
            if rc.y + rc.h > end {
                return None;
            }
            round_rect(rc, 10.0, panel);
            round_rect(Rect::new(rc.x + 10.0, rc.y + 10.0, 5.0, rc.h - 20.0), 2.5, col);
            g.text(&g.fit(head, 17.0, rc.w - 44.0), rc.x + 28.0, rc.y + 22.0, 17.0, 0.0, WHITE, false);
            for (i, s) in lines.iter().enumerate() {
                g.text(s, rc.x + 28.0, rc.y + 42.0 + i as f32 * 19.0, 15.0, 0.0, al(WHITE, 0.7), false);
            }
            y += rc.h + 6.0;
            Some(rc)
        };
        for p in &self.tips {
            let Some(rc) = card(&p.head, &p.body, if p.finger.is_some() { C_GOLD } else { C_BLUE }) else { break };
            if p.finger.is_some_and(|f| t.fingers.contains_key(&f)) && c.down && rc.contains(c.pos) {
                self.sel = p.finger;
            }
        }
        if self.tips.is_empty() {
            if t.fingers.values().any(|r| r.all.n >= 300) {
                card("Nessun punto debole evidente", "Le dita vanno tutte allo stesso passo: per migliorare ancora punta a più PERFECT o a brani con più stelle.", rgb(110, 240, 130));
            } else {
                card("Servono ancora un po' di note", "I consigli arrivano dopo circa 300 note per dito: uno o due brani in Hard bastano.", C_BLUE);
            }
        }

        let back = button(g, &c, Rect::new(cx - 170.0, g.vh - 88.0, 340.0, 60.0), "Indietro (ESC)", rgb(150, 70, 190), 24.0) || is_key_pressed(KeyCode::Escape);
        (back, Post { bloom: 0.3, vignette: 0.3, ..Default::default() })
    }

    fn draw_trend(&self, g: &Gfx, rc: Rect, mouse: Vec2, panel: Color) {
        let dim = al(WHITE, 0.55);
        round_rect(rc, 12.0, panel);
        g.text("Precisione, partita dopo partita", rc.x + 12.0, rc.y + 20.0, 14.0, 0.0, dim, false);
        let v = &self.trend;
        if v.len() < 2 {
            g.text("Servono almeno due partite nuove", rc.x + rc.w / 2.0, rc.y + 66.0, 17.0, 0.5, al(WHITE, 0.7), false);
            if self.total.old > 0 {
                let s = format!("Le {} già salvate contano per precisione, combo e voti", self.total.old);
                g.text(&g.fit(&s, 14.0, rc.w - 20.0), rc.x + rc.w / 2.0, rc.y + 90.0, 14.0, 0.5, dim, false);
            }
            return;
        }
        let low = v.iter().map(|x| x.2).fold(100.0, f32::min);
        let lo = ((low / 10.0).floor() * 10.0).clamp(0.0, 90.0);
        let b = Rect::new(rc.x + 50.0, rc.y + 34.0, rc.w - 68.0, rc.h - 48.0);
        let y_of = |a: f32| b.y + b.h * (1.0 - (a - lo) / (100.0 - lo));
        for a in [lo, (lo + 100.0) / 2.0, 100.0] {
            draw_line(b.x, y_of(a), b.x + b.w, y_of(a), 1.0, al(WHITE, 0.12));
            g.text(&format!("{a:.0}%"), b.x - 8.0, y_of(a) + 4.0, 12.0, 1.0, dim, false);
        }
        let p = |i: usize| vec2(b.x + b.w * i as f32 / (v.len() - 1) as f32, y_of(v[i].2));
        for i in 1..v.len() {
            draw_line(p(i - 1).x, p(i - 1).y, p(i).x, p(i).y, 2.0, al(WHITE, 0.45));
        }
        let near = rc.contains(mouse).then(|| (((mouse.x - b.x) / b.w * (v.len() - 1) as f32).round().max(0.0) as usize).min(v.len() - 1));
        for (i, x) in v.iter().enumerate() {
            draw_circle(p(i).x, p(i).y, if near == Some(i) { 7.0 } else { 4.5 }, diff_color(x.1));
        }
        if let Some(i) = near {
            let s = format!("{:.1}%  {}  {}", v[i].2, v[i].1.name(), v[i].0);
            let s = g.fit(&s, 14.0, rc.w - 24.0);
            let w = g.width(&s, 14.0, false) + 20.0;
            let x = (p(i).x - w / 2.0).clamp(rc.x, rc.x + rc.w - w);
            round_rect(Rect::new(x, rc.y + 2.0, w, 26.0), 8.0, rgb(44, 34, 84));
            g.text(&s, x + 10.0, rc.y + 20.0, 14.0, 0.0, WHITE, false);
        }
    }
}

fn chip(g: &Gfx, r: Rect, label: &str, col: Color, on: bool, mouse: Vec2) -> bool {
    let over = r.contains(mouse);
    round_rect(r, 10.0, al(col, if on { 0.65 } else if over { 0.35 } else { 0.14 }));
    g.text(label, r.x + r.w / 2.0, r.y + 26.0, 17.0, 0.5, al(WHITE, if on { 1.0 } else { 0.75 }), false);
    over
}

fn draw_detail(g: &Gfx, rc: Rect, f: Finger, r: &FingerRec, panel: Color) {
    let dim = al(WHITE, 0.55);
    round_rect(rc, 12.0, panel);
    let (x, w) = (rc.x + 16.0, rc.w * 0.5 - 30.0);
    g.text(f.name(), x, rc.y + 28.0, 21.0, 0.0, WHITE, false);
    g.text(&format!("{} note", thousands(r.all.n)), x + w, rc.y + 28.0, 15.0, 1.0, dim, false);

    // giudizi: una barra sola, con i valori sotto
    let mut bx = x;
    for (i, j) in [Judge::Perfect, Judge::Good, Judge::Ok, Judge::Miss].iter().enumerate() {
        let p = r.counts[i] as f32 / r.all.n.max(1) as f32;
        if p > 0.0 {
            draw_rectangle(bx, rc.y + 42.0, (p * w - 2.0).max(1.0), 14.0, al(j.color(), 0.9));
        }
        bx += p * w;
        let lx = x + i as f32 * w / 4.0;
        draw_rectangle(lx, rc.y + 65.0, 9.0, 9.0, j.color());
        g.text(j.label(), lx + 13.0, rc.y + 74.0, 12.0, 0.0, al(WHITE, 0.7), false);
        g.text(&format!("{:.1}%", p * 100.0), lx + 13.0, rc.y + 91.0, 14.0, 0.0, WHITE, false);
    }

    // tempo: punto = media, fascia = quanto oscilla
    let (m, d) = (r.timing.mean() as f32, r.timing.dev() as f32);
    let (mid, ty) = (x + w / 2.0, rc.y + 122.0);
    let px = |ms: f32| mid + (ms / 80.0).clamp(-1.0, 1.0) * w / 2.0;
    round_rect(Rect::new(x, ty - 3.0, w, 6.0), 3.0, al(WHITE, 0.10));
    if r.timing.n > 0 {
        round_rect(Rect::new(px(m - d), ty - 7.0, (px(m + d) - px(m - d)).max(4.0), 14.0), 7.0, al(C_BLUE, 0.55));
    }
    draw_rectangle(mid - 1.0, ty - 12.0, 2.0, 24.0, al(WHITE, 0.6));
    if r.timing.n > 0 {
        draw_circle(px(m), ty, 6.0, WHITE);
    }
    g.text("anticipo", x, ty + 29.0, 13.0, 0.0, dim, false);
    g.text("ritardo", x + w, ty + 29.0, 13.0, 1.0, dim, false);
    let s = match m.round() as i32 {
        0 => format!("a tempo, oscilla di ±{d:.0} ms"),
        k => format!("{k:+} ms, oscilla di ±{d:.0}"),
    };
    g.text(&s, mid, ty + 29.0, 14.0, 0.5, WHITE, false);

    // precisione per situazione
    let (x, w) = (rc.x + rc.w * 0.5 + 14.0, rc.w * 0.5 - 30.0);
    let rows = [
        ("Ripetizioni veloci", r.rapid),
        ("Accordi", r.chord),
        ("Prima metà", r.all.minus(&r.late)),
        ("Seconda metà", r.late),
    ];
    g.text("Precisione per situazione", x, rc.y + 26.0, 14.0, 0.0, dim, false);
    let b = Rect::new(x + 150.0, 0.0, w - 150.0 - 58.0, 10.0);
    for (i, (name, s)) in rows.iter().enumerate() {
        let y = rc.y + 50.0 + i as f32 * 23.0;
        g.text(name, x, y, 15.0, 0.0, al(WHITE, 0.8), false);
        draw_rectangle(b.x, y - 10.0, b.w, b.h, al(WHITE, 0.08));
        if s.n > 0 {
            draw_rectangle(b.x, y - 10.0, b.w * s.acc() / 100.0, b.h, al(C_VIOLET, 0.95));
            g.text(&format!("{:.1}%", s.acc()), x + w, y, 15.0, 1.0, WHITE, false);
        } else {
            g.text("-", x + w, y, 15.0, 1.0, dim, false);
        }
    }
    let h = r.holds[0] + r.holds[1];
    let holds = if h > 0 { format!("{} su {h}", r.holds[0]) } else { "-".into() };
    for (i, (name, val)) in [("Note tenute fino in fondo", holds), ("Pressioni a vuoto", thousands(r.empty))].iter().enumerate() {
        let y = rc.y + 143.0 + i as f32 * 18.0;
        g.text(name, x, y, 14.0, 0.0, al(WHITE, 0.7), false);
        g.text(val, x + w, y, 14.0, 1.0, WHITE, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::Note;

    fn keys(v: &[(&str, usize)]) -> Vec<(String, usize)> {
        v.iter().map(|k| (k.0.to_string(), k.1)).collect()
    }

    #[test]
    fn dita_dei_tasti() {
        use Finger::*;
        let f = |v: &[&str]| assign(&v.iter().map(|k| (k.to_string(), 0)).collect::<Vec<_>>());
        assert_eq!(f(&["D", "F", "J", "K"]), [MedioSx, IndiceSx, IndiceDx, MedioDx]);
        assert_eq!(f(&["F", "SPACE", "J"]), [IndiceSx, Pollice, IndiceDx]);
        assert_eq!(f(&["A", "S", "D", "F"]), [MignoloSx, AnulareSx, MedioSx, IndiceSx]);
        assert_eq!(f(&["NUM1", "NUM2"]), [IndiceDx, MedioDx]);
        // ogni tasto assegnabile ha una mano
        for k in crate::input::KEYS {
            assert!(k.0 == "SPACE" || reach(k.0).is_some(), "{}", k.0);
        }
    }

    fn chart(keys: usize, notes: &[(f64, u8)]) -> Chart {
        Chart { diff: Diff::Easy, keys, stars: 1.0, notes: notes.iter().map(|n| Note { t: n.0, lane: n.1, len: 0.0, layer: 0, impact: false }).collect() }
    }

    #[test]
    fn note_al_dito_giusto() {
        let c = chart(2, &[(1.0, 0), (1.2, 0), (2.0, 0), (2.0, 1), (3.0, 1), (4.0, 0)]);
        let mut t = Tracker::new(&c, true);
        t.bind(&keys(&[("F", 0), ("J", 1), ("SPACE", 0)]), 2);
        t.miss(0); // nessun tasto ancora premuto: la corsia è dell'indice
        t.touch(0, 2);
        t.hit(1, Judge::Perfect, 0.010);
        t.miss(2); // la corsia ora la suona il pollice
        t.touch(1, 1);
        t.hit(3, Judge::Good, -0.050);
        t.hit(4, Judge::Perfect, -0.010);
        t.empty(1);
        let (i, p, d) = (&t.by[&Finger::IndiceSx], &t.by[&Finger::Pollice], &t.by[&Finger::IndiceDx]);
        assert_eq!((i.counts, i.key.as_str()), ([0, 0, 0, 1], "F"));
        assert_eq!((p.counts, p.rapid.n, p.chord.n), ([1, 0, 0, 1], 1, 1));
        assert_eq!((d.counts, d.chord.n, d.late.n, d.empty), ([1, 1, 0, 0], 1, 1, 1));
        assert!((d.timing.mean() + 30.0).abs() < 1e-9 && (d.timing.dev() - 20.0).abs() < 1e-9);
        // spento (Auto, replay, mod x2) non registra nulla
        let mut off = Tracker::new(&c, false);
        off.bind(&keys(&[("F", 0), ("J", 1)]), 2);
        off.touch(0, 0);
        off.hit(0, Judge::Perfect, 0.0);
        off.hold(0, true);
        assert!(off.by.is_empty());
    }

    /// Una partita con 400 note per dito; `edit` introduce il difetto.
    fn game(edit: impl Fn(Finger, &mut FingerRec)) -> Rec {
        let mut fingers = Fingers::new();
        let mut timing = Timing::default();
        for f in [Finger::MedioSx, Finger::IndiceSx, Finger::IndiceDx, Finger::MedioDx] {
            let mut r = FingerRec { counts: [340, 40, 10, 10], all: Slice { n: 400, w: 370.0 }, rapid: Slice { n: 100, w: 92.0 }, chord: Slice { n: 100, w: 92.0 }, late: Slice { n: 200, w: 184.0 }, holds: [20, 1], empty: 8, ..Default::default() };
            (0..390).for_each(|i| r.timing.add(if i % 2 == 0 { 20.0 } else { -20.0 }));
            edit(f, &mut r);
            timing.merge(&r.timing);
            fingers.insert(f, r);
        }
        Rec { at: 1, song: "x".into(), diff: Diff::Hard, mods: String::new(), score: 1, acc: 92.5, max_combo: 9, secs: 60.0, counts: [0; 4], full_combo: false, failed: false, drops: [0; 2], offset: 0.0, timing, fingers }
    }

    fn heads(r: &Rec, offset: f64) -> Vec<String> {
        tips(&[r], offset).into_iter().map(|t| t.head).collect()
    }

    #[test]
    fn consigli_solo_se_servono() {
        assert!(heads(&game(|_, _| ()), 0.0).is_empty());
        let only = |f: Finger, g: fn(&mut FingerRec)| heads(&game(move |x, r| if x == f { g(r) }), 0.0);
        let check = |h: Vec<String>, a: &str| assert!(h.len() == 1 && h[0].contains(a), "{h:?}");
        check(only(Finger::MedioSx, |r| r.timing = r.timing.shifted(-12.0)), "Il medio sinistro anticipa di 12 ms");
        check(only(Finger::IndiceDx, |r| r.rapid.w = 80.0), "L'indice destro soffre le ripetizioni");
        check(only(Finger::IndiceDx, |r| r.holds = [15, 5]), "lascia presto 5 note tenute su 20");
        check(only(Finger::MedioDx, |r| r.empty = 80), "batte a vuoto: 20 volte");
        assert!(only(Finger::MedioDx, |r| (r.all.w, r.late.w) = (340.0, 169.0))[0].contains("punto debole"));
    }

    #[test]
    fn offset_corretto_consiglio_sparito() {
        let g = game(|_, r| r.timing = r.timing.shifted(14.0));
        let h = heads(&g, 0.0);
        assert!(h.len() == 1 && h[0].contains("ritardo di 14 ms"), "{h:?}");
        assert!(tips(&[&g], 0.0)[0].body.contains("+14 ms"));
        assert!(heads(&g, 0.014).is_empty());
    }

    #[test]
    fn storico_su_disco() {
        let dir = std::env::temp_dir().join(format!("rb-stats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("scores.json"), r#"{"A [b] [Hard]":[{"score":9,"acc":95.0,"max_combo":7,"rank":"S"}]}"#).unwrap();
        let sc = Scores::load(&dir);
        let mut h = History::load(&dir, &sc);
        assert_eq!((h.0.len(), h.0[0].song.as_str(), h.0[0].at), (1, "A [b]", 0));
        h.add(&dir, game(|_, _| ()));
        let h = History::load(&dir, &sc);
        assert_eq!((h.0.len(), h.0[1].fingers[&Finger::MedioSx].all.n), (2, 400));
        // un file rovinato si conserva
        std::fs::write(dir.join("stats.json"), "{").unwrap();
        assert_eq!(History::load(&dir, &sc).0.len(), 1);
        assert!(dir.join("stats.json.bak").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }
}
