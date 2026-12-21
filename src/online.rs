//! Brani online: catalogo su GitHub Releases, download con verifica e pubblicazione.
//!
//! La release contiene `catalog.json` più, per ogni brano, il file audio e il livello già
//! generato. Il gioco scarica il catalogo, mostra licenze e stelle e installa i brani
//! nelle cartelle `audio/` e `maps/`.

use crate::chart::{SongMap, MAP_VERSION};
use crate::game::{diff_color, C_GOLD};
use crate::gfx::*;
use crate::store::Settings;
use crate::ui::{backdrop, button, click};
use crate::{analysis, chart, decode};
use macroquad::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

pub const DEFAULT_CATALOG: &str = "https://github.com/DrIce99/Rhythm-Game--Rust-Port-/releases/download/songs/catalog.json";

#[derive(Clone, Serialize, Deserialize)]
pub struct Asset {
    /// nome del file nella release (senza spazi)
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct OnlineSong {
    /// nome con cui il brano viene salvato in locale ("Artista - Titolo")
    pub name: String,
    pub artist: String,
    pub title: String,
    pub license: String,
    #[serde(default)]
    pub license_url: String,
    #[serde(default)]
    pub source_url: String,
    pub duration: f64,
    pub bpm: f64,
    pub stars: Vec<f32>,
    pub map_version: u32,
    pub audio: Asset,
    pub map: Asset,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub songs: Vec<OnlineSong>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(30))
        .user_agent("RhythmBlast")
        .try_proxy_from_env(true)
        .build()
}

fn fetch_catalog(url: &str) -> Result<Catalog, String> {
    let r = agent().get(url).call().map_err(|e| match e {
        ureq::Error::Status(404, _) => "Catalogo non ancora pubblicato".to_string(),
        ureq::Error::Status(c, _) => format!("Il server ha risposto con l'errore {c}"),
        ureq::Error::Transport(t) => format!("Connessione non riuscita: {}", t.message().unwrap_or(&t.kind().to_string())),
    })?;
    let mut s = String::new();
    r.into_reader().take(8 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?;
    serde_json::from_str(&s).map_err(|e| format!("Catalogo non valido: {e}"))
}

/// Scarica `url` in `dest`, controllando dimensione e impronta SHA-256.
fn download(url: &str, a: &Asset, dest: &Path, progress: &dyn Fn(u64)) -> Result<(), String> {
    let r = agent().get(url).call().map_err(|e| format!("Download non riuscito: {e}"))?;
    let tmp = dest.with_extension("part");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut rd = r.into_reader().take(a.size + 1);
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut got = 0u64;
    loop {
        let n = rd.read(&mut buf).map_err(|e| format!("Download interrotto: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        progress(got);
    }
    drop(f);
    let sum = hex(&h.finalize());
    if got != a.size || sum != a.sha256 {
        std::fs::remove_file(&tmp).ok();
        return Err("File danneggiato durante il download, riprova".into());
    }
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn base_of(url: &str) -> &str {
    &url[..url.rfind('/').map(|i| i + 1).unwrap_or(url.len())]
}

enum Msg {
    Catalog(Result<Catalog, String>),
    Progress(String, f32),
    Done(String, Result<(), String>),
}

#[derive(Clone)]
enum Dl {
    Running(f32),
    Failed(String),
}

pub struct OnlineUi {
    base: PathBuf,
    url: String,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    catalog: Option<Result<Catalog, String>>,
    dl: HashMap<String, Dl>,
    scroll: f32,
    time: f32,
}

impl OnlineUi {
    pub fn new(base: &Path, set: &Settings) -> OnlineUi {
        let (tx, rx) = channel();
        let mut o = OnlineUi { base: base.to_path_buf(), url: set.catalog_url.clone(), rx, tx, catalog: None, dl: HashMap::new(), scroll: 0.0, time: 0.0 };
        o.refresh();
        o
    }

    fn refresh(&mut self) {
        self.catalog = None;
        let (tx, url) = (self.tx.clone(), self.url.clone());
        std::thread::spawn(move || {
            tx.send(Msg::Catalog(fetch_catalog(&url))).ok();
        });
    }

    fn installed(&self, name: &str) -> bool {
        std::fs::read_dir(self.base.join("audio"))
            .map(|d| d.flatten().any(|e| decode::is_audio(&e.path()) && e.path().file_stem().and_then(|s| s.to_str()) == Some(name)))
            .unwrap_or(false)
    }

    fn start(&mut self, s: &OnlineSong) {
        self.dl.insert(s.name.clone(), Dl::Running(0.0));
        let (tx, s, base, root) = (self.tx.clone(), s.clone(), self.base.clone(), base_of(&self.url).to_string());
        std::thread::spawn(move || {
            let total = (s.audio.size + s.map.size).max(1) as f32;
            let ext = Path::new(&s.audio.file).extension().and_then(|e| e.to_str()).unwrap_or("ogg").to_string();
            let res = (|| {
                // il livello prima: se è di una versione vecchia, il gioco lo rigenera da solo
                if s.map_version == MAP_VERSION {
                    download(&format!("{root}{}", s.map.file), &s.map, &base.join("maps").join(format!("{}.json", s.name)), &|_| {})?;
                }
                download(&format!("{root}{}", s.audio.file), &s.audio, &base.join("audio").join(format!("{}.{ext}", s.name)), &|g| {
                    tx.send(Msg::Progress(s.name.clone(), (g + s.map.size) as f32 / total)).ok();
                })
            })();
            tx.send(Msg::Done(s.name.clone(), res)).ok();
        });
    }

    /// `true` = torna alla scelta dei brani
    pub fn frame(&mut self, g: &Gfx) -> (bool, Post) {
        let dt = get_frame_time().min(0.1);
        self.time += dt;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Catalog(c) => self.catalog = Some(c),
                Msg::Progress(n, p) => {
                    self.dl.insert(n, Dl::Running(p));
                }
                Msg::Done(n, Ok(())) => {
                    self.dl.remove(&n);
                }
                Msg::Done(n, Err(e)) => {
                    self.dl.insert(n, Dl::Failed(e));
                }
            }
        }
        let c = click(g);
        backdrop(g, self.time, 0.15, C_GOLD);
        let cx = g.vw / 2.0;
        let half = (g.vw / 2.0 - 30.0).min(520.0);
        let l = cx - half;
        g.text("BRANI ONLINE", cx, 96.0, 52.0, 0.5, WHITE, true);
        g.text("Musica libera e brani originali, con i livelli già pronti", cx, 140.0, 19.0, 0.5, al(WHITE, 0.6), false);
        let mut back = is_key_pressed(KeyCode::Escape);
        let (top, bottom) = (180.0, g.vh - 120.0);
        match &self.catalog {
            None => g.text("Carico il catalogo...", cx, 400.0, 26.0, 0.5, al(WHITE, 0.7), false),
            Some(Err(e)) => {
                g.text(&g.fit(e, 24.0, half * 2.0), cx, 400.0, 24.0, 0.5, rgb(255, 120, 120), false);
                g.text("Controlla la connessione e premi Aggiorna", cx, 440.0, 19.0, 0.5, al(WHITE, 0.6), false);
            }
            Some(Ok(cat)) => {
                let songs = cat.songs.clone();
                let rowh = 118.0;
                if c.pos.y > top && c.pos.y < bottom {
                    self.scroll -= mouse_wheel().1.signum() * rowh * 0.8;
                }
                self.scroll = self.scroll.clamp(0.0, (songs.len() as f32 * rowh - (bottom - top)).max(0.0));
                if songs.is_empty() {
                    g.text("Il catalogo è vuoto", cx, 400.0, 24.0, 0.5, al(WHITE, 0.7), false);
                }
                for (i, s) in songs.iter().enumerate() {
                    let y = top + i as f32 * rowh - self.scroll;
                    if y + rowh < top || y > bottom {
                        continue;
                    }
                    let rc = Rect::new(l, y + 5.0, half * 2.0, rowh - 10.0);
                    round_rect(rc, 14.0, al(rgb(120, 110, 190), 0.14));
                    let w = rc.w - 250.0;
                    g.text(&g.fit(&s.title, 26.0, w), rc.x + 20.0, rc.y + 34.0, 26.0, 0.0, WHITE, false);
                    g.text(&g.fit(&s.artist, 18.0, w), rc.x + 20.0, rc.y + 59.0, 18.0, 0.0, al(WHITE, 0.6), false);
                    g.text(&g.fit(&format!("Licenza: {}", s.license), 15.0, w), rc.x + 20.0, rc.y + 86.0, 15.0, 0.0, al(C_GOLD, 0.75), false);
                    // stelle per difficoltà
                    for (k, st) in s.stars.iter().enumerate().take(5) {
                        let x = rc.x + rc.w - 228.0 + k as f32 * 44.0;
                        g.text(&format!("{st:.1}"), x, rc.y + 30.0, 16.0, 0.5, diff_color(chart::Diff::ALL[k]), false);
                    }
                    let mb = s.audio.size as f32 / 1_048_576.0;
                    g.text(&format!("{:.0} BPM  {}:{:02}  {mb:.1} MB", s.bpm, s.duration as u32 / 60, s.duration as u32 % 60), rc.x + rc.w - 18.0, rc.y + 54.0, 15.0, 1.0, al(WHITE, 0.5), false);
                    let br = Rect::new(rc.x + rc.w - 170.0, rc.y + 64.0, 152.0, 38.0);
                    match self.dl.get(&s.name).cloned() {
                        Some(Dl::Running(p)) => {
                            round_rect(br, 10.0, al(WHITE, 0.12));
                            round_rect(Rect::new(br.x, br.y, (br.w * p).max(12.0), br.h), 10.0, al(C_GOLD, 0.7));
                            g.text(&format!("{:.0}%", p * 100.0), br.x + br.w / 2.0, br.y + 26.0, 18.0, 0.5, WHITE, false);
                        }
                        other => {
                            if let Some(Dl::Failed(e)) = &other {
                                g.text(&g.fit(e, 14.0, w), rc.x + rc.w - 190.0, rc.y + 86.0, 14.0, 1.0, rgb(255, 120, 120), false);
                            }
                            if self.installed(&s.name) {
                                round_rect(br, 10.0, al(rgb(60, 200, 120), 0.25));
                                g.text("Installato", br.x + br.w / 2.0, br.y + 26.0, 18.0, 0.5, al(WHITE, 0.8), false);
                            } else if button(g, &c, br, if other.is_some() { "Riprova" } else { "Scarica" }, rgb(60, 170, 230), 19.0) {
                                self.start(s);
                            }
                        }
                    }
                }
            }
        }
        let b = bottom + 30.0;
        if button(g, &c, Rect::new(cx - 290.0, b, 280.0, 60.0), "Indietro (ESC)", rgb(150, 70, 190), 24.0) {
            back = true;
        }
        if button(g, &c, Rect::new(cx + 10.0, b, 280.0, 60.0), "Aggiorna", rgb(70, 110, 230), 24.0) || is_key_pressed(KeyCode::F5) {
            self.refresh();
        }
        (back, Post { bloom: 0.4, vignette: 0.35, ..Default::default() })
    }
}

// ───────────────────────── pubblicazione ─────────────────────────

#[derive(Deserialize)]
struct Source {
    file: String,
    artist: String,
    title: String,
    license: String,
    #[serde(default)]
    license_url: String,
    #[serde(default)]
    source_url: String,
}

fn slug(s: &str) -> String {
    let mut o = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c);
        } else if !o.ends_with('-') {
            o.push('-');
        }
    }
    o.trim_matches('-').to_string()
}

fn asset(path: &Path, file: String) -> Result<Asset, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Asset { file, size: b.len() as u64, sha256: hex(&Sha256::digest(&b)) })
}

/// `RhythmBlast --publish elenco.json cartella_uscita`: analizza i brani dell'elenco e prepara
/// i file della release (audio, livelli, catalog.json) con nomi adatti a GitHub.
pub fn publish(list: &Path, out: &Path) -> Result<(), String> {
    let txt = std::fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?;
    let src: Vec<Source> = serde_json::from_str(&txt).map_err(|e| format!("Elenco non valido: {e}"))?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let dir = list.parent().unwrap_or(Path::new("."));
    let mut songs = Vec::new();
    for s in src {
        let p = dir.join(&s.file);
        let name = format!("{} - {}", s.artist, s.title);
        println!("{name}");
        let tr = decode::load(&p)?;
        let m: SongMap = chart::build(&analysis::analyze(&tr, &|_| {}));
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("ogg").to_lowercase();
        let id = slug(&name);
        let (fa, fm) = (format!("{id}.{ext}"), format!("{id}.json"));
        std::fs::copy(&p, out.join(&fa)).map_err(|e| e.to_string())?;
        m.save(&out.join(&fm))?;
        songs.push(OnlineSong {
            name,
            artist: s.artist,
            title: s.title,
            license: s.license,
            license_url: s.license_url,
            source_url: s.source_url,
            duration: (m.duration * 10.0).round() / 10.0,
            bpm: m.bpm,
            stars: m.charts.iter().map(|c| c.stars).collect(),
            map_version: MAP_VERSION,
            audio: asset(&out.join(&fa), fa)?,
            map: asset(&out.join(&fm), fm)?,
        });
        let st: Vec<String> = m.charts.iter().map(|c| format!("{:.1}", c.stars)).collect();
        println!("  {:.0} BPM, stelle {}", m.bpm, st.join(" / "));
    }
    let cat = Catalog { version: 1, songs };
    std::fs::write(out.join("catalog.json"), serde_json::to_string_pretty(&cat).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    println!("\nRelease pronta in {}", out.display());
    Ok(())
}
