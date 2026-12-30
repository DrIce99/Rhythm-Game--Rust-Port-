//! Cartelle, impostazioni, punteggi e libreria dei brani.

use crate::analysis;
use crate::chart::{self, Diff, SongMap};
use crate::decode;
use crate::names;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Cartella del gioco: quella con Cargo.toml (cargo run) o quella dell'eseguibile.
pub fn base_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    for a in dir.ancestors().take(4) {
        if a.join("audio").is_dir() || a.join("Cargo.toml").is_file() {
            return a.to_path_buf();
        }
    }
    dir
}

/// Ordine dell'elenco dei brani.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum SortBy {
    Title,
    Artist,
    Bpm,
    Duration,
    Stars,
    Recent,
}

impl SortBy {
    pub const ALL: [SortBy; 6] = [SortBy::Title, SortBy::Artist, SortBy::Bpm, SortBy::Duration, SortBy::Stars, SortBy::Recent];

    pub fn name(self) -> &'static str {
        match self {
            SortBy::Title => "Titolo",
            SortBy::Artist => "Autore",
            SortBy::Bpm => "BPM",
            SortBy::Duration => "Durata",
            SortBy::Stars => "Stelle",
            SortBy::Recent => "Più recenti",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub window_w: i32,
    pub window_h: i32,
    pub fullscreen: bool,
    pub vsync: bool,
    pub music: f32,
    pub sfx: f32,
    /// correzione personale in secondi (la latenza della scheda è già compensata)
    pub offset: f64,
    pub speed: f64,
    /// 0..1: lampi, scosse, aberrazioni
    pub effects: f32,
    pub muffle_on_miss: bool,
    pub keys2: Vec<String>,
    pub keys3: Vec<String>,
    pub keys4: Vec<String>,
    /// tasto della mod Just One Finger
    pub keys1: Vec<String>,
    /// One Finger x2: due tasti per l'unico pulsante
    pub keys1d: Vec<String>,
    /// Two Fingers x2: i primi due per il pulsante sinistro, gli altri per il destro
    pub keys2d: Vec<String>,
    /// indirizzo del catalogo dei brani online
    pub catalog_url: String,
    pub sort: SortBy,
    pub sort_desc: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Settings {
            window_w: 900,
            window_h: 1350,
            fullscreen: false,
            vsync: true,
            music: 0.85,
            sfx: 0.55,
            offset: 0.0,
            speed: 1.0,
            effects: 1.0,
            muffle_on_miss: true,
            keys2: s(&["F", "J"]),
            keys3: s(&["F", "SPACE", "J"]),
            keys4: s(&["D", "F", "J", "K"]),
            keys1: s(&["SPACE"]),
            keys1d: s(&["F", "J"]),
            keys2d: s(&["D", "F", "J", "K"]),
            catalog_url: crate::online::DEFAULT_CATALOG.into(),
            sort: SortBy::Title,
            sort_desc: false,
        }
    }
}

impl Settings {
    pub fn load(base: &Path) -> Settings {
        let mut s: Settings = std::fs::read_to_string(base.join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let d = Settings::default();
        let ok = |v: &Vec<String>, n: usize| v.len() == n && v.iter().all(|k| crate::input::key_index(k).is_some());
        if !ok(&s.keys2, 2) {
            s.keys2 = d.keys2;
        }
        if !ok(&s.keys3, 3) {
            s.keys3 = d.keys3;
        }
        if !ok(&s.keys4, 4) {
            s.keys4 = d.keys4;
        }
        if !ok(&s.keys1, 1) {
            s.keys1 = d.keys1;
        }
        if !ok(&s.keys1d, 2) {
            s.keys1d = d.keys1d;
        }
        if !ok(&s.keys2d, 4) {
            s.keys2d = d.keys2d;
        }
        s.speed = s.speed.clamp(0.5, 2.5);
        s.offset = s.offset.clamp(-0.3, 0.3);
        s
    }
    pub fn save(&self, base: &Path) {
        if let Ok(t) = serde_json::to_string_pretty(self) {
            std::fs::write(base.join("settings.json"), t).ok();
        }
    }
    pub fn keys(&self, n: usize) -> &Vec<String> {
        match n {
            1 => &self.keys1,
            5 => &self.keys1d,
            6 => &self.keys2d,
            2 => &self.keys2,
            3 => &self.keys3,
            _ => &self.keys4,
        }
    }
    pub fn keys_mut(&mut self, n: usize) -> &mut Vec<String> {
        match n {
            1 => &mut self.keys1,
            5 => &mut self.keys1d,
            6 => &mut self.keys2d,
            2 => &mut self.keys2,
            3 => &mut self.keys3,
            _ => &mut self.keys4,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Score {
    pub score: u32,
    pub acc: f32,
    pub max_combo: u32,
    pub rank: String,
    #[serde(default)]
    pub mods: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Scores(HashMap<String, Vec<Score>>);

impl Scores {
    fn key(song: &str, d: Diff) -> String {
        format!("{song} [{}]", d.name())
    }
    pub fn load(base: &Path) -> Scores {
        std::fs::read_to_string(base.join("scores.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn best(&self, song: &str, d: Diff) -> Option<&Score> {
        self.0.get(&Self::key(song, d)).and_then(|v| v.first())
    }
    /// Brano, difficoltà e punteggi dal migliore al peggiore.
    pub fn entries(&self) -> impl Iterator<Item = (&str, Diff, &[Score])> {
        self.0.iter().filter_map(|(k, v)| {
            let (song, d) = k.strip_suffix(']')?.rsplit_once(" [")?;
            Some((song, Diff::ALL.into_iter().find(|x| x.name() == d)?, v.as_slice()))
        })
    }
    /// Salva e restituisce la posizione in classifica personale (1 = record).
    pub fn add(&mut self, base: &Path, song: &str, d: Diff, s: Score) -> usize {
        let v = self.0.entry(Self::key(song, d)).or_default();
        let pos = v.partition_point(|x| x.score > s.score);
        v.insert(pos, s);
        v.truncate(20);
        if let Ok(t) = serde_json::to_string_pretty(self) {
            std::fs::write(base.join("scores.json"), t).ok();
        }
        pos + 1
    }
}

#[derive(Clone)]
pub enum MapState {
    Ready(Arc<SongMap>),
    Queued,
    Working(f32),
    Failed(String),
}

#[derive(Clone)]
pub struct Song {
    /// nome del file senza estensione: identifica livello e punteggi, non si mostra
    pub name: String,
    /// vuoto se sconosciuto
    pub artist: String,
    pub title: String,
    pub audio: PathBuf,
    pub state: MapState,
    added: SystemTime,
    key_artist: String,
    key_title: String,
    key_search: String,
}

impl Song {
    fn new(name: String, audio: PathBuf, state: MapState) -> Song {
        let (artist, title) = names::resolve(&name, &decode::tags(&audio));
        let added = std::fs::metadata(&audio).and_then(|m| m.created().or_else(|_| m.modified())).unwrap_or(SystemTime::UNIX_EPOCH);
        Song {
            key_artist: names::sort_key(&artist),
            key_title: names::sort_key(&title),
            key_search: names::fold(&format!("{artist} {title} {name}")),
            name,
            artist,
            title,
            audio,
            state,
            added,
        }
    }

    /// "Autore - Titolo", o solo il titolo se l'autore è sconosciuto.
    pub fn label(&self) -> String {
        if self.artist.is_empty() { self.title.clone() } else { format!("{} - {}", self.artist, self.title) }
    }

    fn map(&self) -> Option<&SongMap> {
        if let MapState::Ready(m) = &self.state { Some(m) } else { None }
    }
}

/// Indici dei brani che contengono tutte le parole cercate, nell'ordine scelto.
/// Chi non ha il dato su cui si ordina finisce in fondo in entrambi i versi.
pub fn arrange(songs: &[Song], query: &str, sort: SortBy, desc: bool, diff: usize) -> Vec<usize> {
    let q = names::fold(query);
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut v: Vec<usize> = (0..songs.len()).filter(|&i| words.iter().all(|w| songs[i].key_search.contains(w))).collect();
    let num = |s: &Song| -> Option<f64> {
        let m = s.map()?;
        Some(match sort {
            // arrotondati come si leggono nell'elenco: a pari valore visibile decide il titolo
            SortBy::Bpm => m.bpm.round(),
            SortBy::Duration => m.duration.floor(),
            _ => (m.charts.get(diff)?.stars as f64 * 10.0).round(),
        })
    };
    v.sort_by(|&a, &b| {
        let (a, b) = (&songs[a], &songs[b]);
        let (missing, o) = match sort {
            SortBy::Title => (Ordering::Equal, a.key_title.cmp(&b.key_title)),
            SortBy::Artist => (a.artist.is_empty().cmp(&b.artist.is_empty()), a.key_artist.cmp(&b.key_artist)),
            SortBy::Recent => (Ordering::Equal, b.added.cmp(&a.added)),
            _ => {
                let (x, y) = (num(a), num(b));
                (x.is_none().cmp(&y.is_none()), x.unwrap_or(0.0).total_cmp(&y.unwrap_or(0.0)))
            }
        };
        missing
            .then(if desc { o.reverse() } else { o })
            .then_with(|| a.key_title.cmp(&b.key_title))
            .then_with(|| a.key_artist.cmp(&b.key_artist))
            .then_with(|| a.name.cmp(&b.name))
    });
    v
}

enum Msg {
    Progress(String, f32),
    Done(String, Result<SongMap, String>),
}

pub struct Library {
    base: PathBuf,
    pub songs: Vec<Song>,
    jobs: Sender<(String, PathBuf, PathBuf)>,
    rx: Receiver<Msg>,
    tx_import: Sender<Result<PathBuf, String>>,
    rx_import: Receiver<Result<PathBuf, String>>,
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    dialog_open: Arc<Mutex<bool>>,
}

impl Library {
    pub fn new(base: &Path) -> Library {
        std::fs::create_dir_all(base.join("audio")).ok();
        std::fs::create_dir_all(base.join("maps")).ok();
        let (jobs, jrx) = channel::<(String, PathBuf, PathBuf)>();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for (name, audio, map) in jrx {
                let (n2, t2) = (name.clone(), tx.clone());
                let res = std::panic::catch_unwind(|| {
                    let tr = decode::load(&audio)?;
                    let a = analysis::analyze(&tr, &|p| {
                        t2.send(Msg::Progress(n2.clone(), p)).ok();
                    });
                    let m = chart::build(&a);
                    if m.charts.iter().all(|c| c.notes.len() < 10) {
                        return Err("Non ho trovato abbastanza ritmo in questo brano".to_string());
                    }
                    m.save(&map)?;
                    Ok(m)
                })
                .unwrap_or_else(|_| Err("Errore durante l'analisi".into()));
                tx.send(Msg::Done(name, res)).ok();
            }
        });
        let (tx_import, rx_import) = channel();
        let mut l = Library {
            base: base.to_path_buf(),
            songs: vec![],
            jobs,
            rx,
            tx_import,
            rx_import,
            dialog_open: Arc::new(Mutex::new(false)),
        };
        l.scan();
        l
    }

    /// Cerca brani nuovi nella cartella audio; chi non ha un livello finisce in coda.
    pub fn scan(&mut self) {
        let Ok(dir) = std::fs::read_dir(self.base.join("audio")) else { return };
        let mut seen = Vec::new();
        for e in dir.flatten() {
            let p = e.path();
            if !decode::is_audio(&p) {
                continue;
            }
            let Some(name) = p.file_stem().and_then(|s| s.to_str()).map(|s| s.to_string()) else { continue };
            seen.push(name.clone());
            if self.songs.iter().any(|s| s.name == name) {
                continue;
            }
            let map = self.map_path(&name);
            let state = match SongMap::load(&map) {
                Some(m) => MapState::Ready(Arc::new(m)),
                None => {
                    self.jobs.send((name.clone(), p.clone(), map)).ok();
                    MapState::Queued
                }
            };
            self.songs.push(Song::new(name, p, state));
        }
        self.songs.retain(|s| seen.contains(&s.name));
    }

    fn map_path(&self, name: &str) -> PathBuf {
        self.base.join("maps").join(format!("{name}.json"))
    }

    pub fn regenerate(&mut self, i: usize) {
        let Some(s) = self.songs.get(i) else { return };
        if matches!(s.state, MapState::Queued | MapState::Working(_)) {
            return;
        }
        let (n, a, m) = (s.name.clone(), s.audio.clone(), self.map_path(&s.name));
        self.jobs.send((n, a, m)).ok();
        self.songs[i].state = MapState::Queued;
    }

    /// Da chiamare a ogni fotogramma. Restituisce il brano appena importato o un errore.
    pub fn update(&mut self) -> Option<Result<String, String>> {
        while let Ok(m) = self.rx.try_recv() {
            let (name, st) = match m {
                Msg::Progress(n, p) => (n, MapState::Working(p)),
                Msg::Done(n, Ok(m)) => (n, MapState::Ready(Arc::new(m))),
                Msg::Done(n, Err(e)) => (n, MapState::Failed(e)),
            };
            if let Some(s) = self.songs.iter_mut().find(|s| s.name == name) {
                s.state = st;
            }
        }
        match self.rx_import.try_recv() {
            Ok(Ok(p)) => {
                self.scan();
                p.file_stem().and_then(|s| s.to_str()).map(|s| Ok(s.to_string()))
            }
            Ok(Err(e)) => Some(Err(e)),
            Err(_) => None,
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn import_dialog(&self) {
        let open = self.dialog_open.clone();
        if std::mem::replace(&mut *open.lock().unwrap(), true) {
            return;
        }
        let (tx, dir) = (self.tx_import.clone(), self.base.join("audio"));
        std::thread::spawn(move || {
            let files = rfd::FileDialog::new()
                .set_title("Scegli uno o più brani")
                .add_filter("Audio", &decode::AUDIO_EXT)
                .pick_files()
                .unwrap_or_default();
            for f in files {
                let Some(n) = f.file_name() else { continue };
                let dest = dir.join(n);
                let r = if dest.exists() {
                    Ok(dest)
                } else {
                    std::fs::copy(&f, &dest).map(|_| dest).map_err(|e| format!("Copia non riuscita: {e}"))
                };
                tx.send(r).ok();
            }
            *open.lock().unwrap() = false;
        });
    }

    #[cfg(target_os = "linux")]
    pub fn import_dialog(&self) {
        self.tx_import.send(Err("Copia i brani nella cartella audio: compaiono da soli".into())).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(q: &str, sort: SortBy, desc: bool) -> Vec<String> {
        let names = ["Zedd - Clarity", "Geoxor - Nana", "Ping! 2", "[House] - Air Crew - Élan", "Geoxor - Low"];
        let songs: Vec<Song> = names.iter().map(|n| Song::new(n.to_string(), PathBuf::new(), MapState::Queued)).collect();
        arrange(&songs, q, sort, desc, 1).into_iter().map(|i| songs[i].title.clone()).collect()
    }

    #[test]
    fn ordine_e_ricerca() {
        assert_eq!(titles("", SortBy::Title, false), ["Clarity", "Élan", "Low", "Nana", "Ping! 2"]);
        assert_eq!(titles("", SortBy::Title, true), ["Ping! 2", "Nana", "Low", "Élan", "Clarity"]);
        // chi non ha autore resta in fondo in entrambi i versi
        assert_eq!(titles("", SortBy::Artist, false), ["Élan", "Low", "Nana", "Clarity", "Ping! 2"]);
        assert_eq!(titles("", SortBy::Artist, true), ["Clarity", "Low", "Nana", "Élan", "Ping! 2"]);
        assert_eq!(titles("GEO  na", SortBy::Title, false), ["Nana"]);
        assert_eq!(titles("elan", SortBy::Title, false), ["Élan"]);
        assert!(titles("xyz", SortBy::Title, false).is_empty());
    }
}
