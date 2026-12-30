//! RHYTHM BLAST: rhythm game che costruisce i livelli ascoltando la tua musica.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod analysis;
mod audio;
mod chart;
mod decode;
mod game;
mod gfx;
mod input;
mod mods;
mod names;
mod online;
mod stats;
mod store;
mod ui;

use chart::{Diff, SongMap};
use game::{Game, Outcome};
use macroquad::prelude::*;
use std::sync::Arc;
use store::{Library, MapState, Score, Scores, Settings, Song};
use ui::{Calibration, Go, Loader, ResultGo, Results, Select, SetGo, SettingsUi};

struct Run {
    song: Song,
    map: Arc<SongMap>,
    diff: Diff,
    mods: mods::Mods,
}

enum Screen {
    Select,
    Loading,
    Play(Box<Game>),
    /// Play of the Game, poi i risultati
    Potg(Box<Game>, Box<Results>),
    Results(Box<Results>),
    Settings(SettingsUi),
    Online(online::OnlineUi),
    Stats(stats::StatsUi),
    Calibrate(Box<Calibration>),
}

fn conf() -> Conf {
    let s = Settings::load(&store::base_dir());
    Conf {
        window_title: "RHYTHM BLAST".into(),
        window_width: s.window_w,
        window_height: s.window_h,
        fullscreen: s.fullscreen,
        high_dpi: true,
        window_resizable: true,
        platform: miniquad::conf::Platform { swap_interval: Some(s.vsync as i32), ..Default::default() },
        ..Default::default()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.first().map(|a| a.starts_with("--")).unwrap_or(false) {
        // l'eseguibile non ha una console sua: per i comandi usa quella da cui è lanciato
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
        }
    }
    if args.first().map(|a| a == "--publish").unwrap_or(false) && args.len() >= 3 {
        if let Err(e) = online::publish(std::path::Path::new(&args[1]), std::path::Path::new(&args[2])) {
            eprintln!("Errore: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().map(|a| a == "--analyze").unwrap_or(false) {
        return analyze_cli(&args[1..]);
    }
    macroquad::Window::from_config(conf(), run());
}

/// `RhythmBlast --analyze file...`: crea i livelli senza aprire la finestra.
fn analyze_cli(files: &[String]) {
    let dir = store::base_dir().join("maps");
    std::fs::create_dir_all(&dir).ok();
    for f in files {
        let p = std::path::Path::new(f);
        let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("brano").to_string();
        match decode::load(p) {
            Ok(t) => {
                let an = analysis::analyze(&t, &|_| {});
                if let Ok(d) = std::env::var("RB_DUMP") {
                    let v: Vec<[f64; 8]> = an.events.iter().map(|e| [e.time, e.kick as f64, e.snare as f64, e.hat as f64, e.lead as f64, e.pitch as f64, e.sub as f64, e.hit as f64]).collect();
                    std::fs::write(format!("{d}/{name}.json"), serde_json::to_string(&v).unwrap_or_default()).ok();
                }
                if std::env::var("RB_BRK").is_ok() {
                    println!("  drop {:?}\n  pause {:?}", an.drops.iter().map(|d| (d.start, d.end)).collect::<Vec<_>>(), an.breaks.iter().map(|b| (format!("{:.2}", b.0), format!("{:.2}", b.1 - b.0))).collect::<Vec<_>>());
                }
                let m = chart::build(&an);
                println!("{name}\n  {:.2} BPM, drop: {}", m.bpm, m.drops.iter().map(|d| format!("{:.1}s", d.start)).collect::<Vec<_>>().join(", "));
                for c in &m.charts {
                    println!("  {:<7} {:>4.1} stelle  {:>5} note", c.diff.name(), c.stars, c.notes.len());
                }
                if let Err(e) = m.save(&dir.join(format!("{name}.json"))) {
                    println!("  {e}");
                }
            }
            Err(e) => println!("{name}\n  {e}"),
        }
    }
}

/// Prova automatica: `--demo "brano" Diff secondi cartella t1,t2,...`
/// gioca da solo e salva un'immagine ai tempi indicati.
struct Demo {
    start: f64,
    dir: String,
    shots: Vec<f64>,
    begun: bool,
    frames: Vec<f32>,
    manual: bool,
}

async fn run() {
    let base = store::base_dir();
    let mut set = Settings::load(&base);
    set.save(&base);
    let mut scores = Scores::load(&base);
    let mut history = stats::History::load(&base, &scores);
    let mut lib = Library::new(&base);
    let mut audio = audio::Audio::new();
    audio.volumes(set.music, set.sfx);
    let mut input = input::Input::new();
    let mut g = gfx::Gfx::new();
    let mut loader = Loader::new();
    let mut select = Select::new();
    let mut screen = Screen::Select;
    let mut cur: Option<Run> = None;
    macroquad::rand::srand(miniquad::date::now() as u64);
    if audio.silent {
        select.say("Nessuna uscita audio trovata: si gioca senza suono".into());
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut demo = None;
    // prova automatica: `--stats immagine.png` apre le statistiche, le fotografa ed esce
    let mut shot = (args.len() >= 2 && args[0] == "--stats").then(|| (args[1].clone(), 20));
    if shot.is_some() {
        screen = Screen::Stats(stats::StatsUi::new(&history, &scores, &set));
    }
    if args.len() >= 6 && args[0].starts_with("--demo") {
        let diff = Diff::ALL.iter().copied().find(|d| d.name() == args[2]).unwrap_or(Diff::Hard);
        if let Some(s) = lib.songs.iter().find(|s| s.name.contains(&args[1])) {
            if let MapState::Ready(m) = &s.state {
                cur = Some(Run { song: s.clone(), map: m.clone(), diff, mods: {
                    let mut m = mods::Mods::parse(args.get(6).map(|s| s.as_str()).unwrap_or(""));
                    m.auto |= args[0] == "--demo";
                    m
                } });
                screen = Screen::Loading;
            }
        }
        demo = Some(Demo {
            start: args[3].parse().unwrap_or(0.0),
            dir: args[4].clone(),
            shots: args[5].split(',').filter_map(|x| x.parse().ok()).collect(),
            begun: false,
            frames: vec![],
            manual: args[0] != "--demo",
        });
    }

    loop {
        g.begin(BLACK);
        let mut next: Option<Screen> = None;
        let post = match &mut screen {
            Screen::Select => {
                let sort = (set.sort, set.sort_desc);
                let (go, post) = select.frame(&g, &mut lib, &mut set, &scores, &mut audio, &mut loader);
                if sort != (set.sort, set.sort_desc) {
                    set.save(&base);
                }
                match go {
                    Go::Stay => {}
                    Go::Settings => next = Some(Screen::Settings(SettingsUi::default())),
                    Go::Online => next = Some(Screen::Online(online::OnlineUi::new(&base, &set))),
                    Go::Stats => next = Some(Screen::Stats(stats::StatsUi::new(&history, &scores, &set))),
                    Go::Play { song, map, diff, mods } => {
                        cur = Some(Run { song, map, diff, mods });
                        next = Some(Screen::Loading);
                    }
                }
                post
            }
            Screen::Loading => {
                let r = cur.as_ref().unwrap();
                ui::backdrop(&g, 0.0, 0.0, game::diff_color(r.diff));
                g.text("Caricamento...", g.vw / 2.0, g.vh / 2.0, 30.0, 0.5, WHITE, false);
                loader.request(&r.song.audio);
                if let Some(t) = loader.get(&r.song.audio) {
                    show_mouse(false);
                    next = Some(Screen::Play(Box::new(Game::new(&r.song.label(), r.map.clone(), r.diff, t, &set, &mut audio, &mut input, r.mods))));
                } else if let Some(e) = loader.error.take() {
                    select.say(e);
                    select.enter();
                    next = Some(Screen::Select);
                }
                gfx::Post::default()
            }
            Screen::Play(p) => {
                let out = p.update(&g, &set, &mut audio, &mut input);
                show_mouse(p.paused);
                let post = p.draw(&g, &set);
                match out {
                    Outcome::Continue => {}
                    Outcome::Quit => {
                        audio.stop(0.1);
                        select.enter();
                        next = Some(Screen::Select);
                    }
                    Outcome::Restart => next = Some(Screen::Loading),
                    Outcome::Finished(s) => {
                        let r = cur.as_ref().unwrap();
                        // una partita senza un solo colpo è una partita abbandonata
                        if !s.auto && !s.offsets.is_empty() {
                            history.add(&base, stats::Rec::new(&r.song.name, r.diff, &s, set.offset));
                        }
                        let place = (s.mods.ranked() && !s.failed).then(|| {
                            let sc = Score { score: s.score, acc: s.acc, max_combo: s.max_combo, rank: s.rank().into(), mods: s.mods.short() };
                            scores.add(&base, &r.song.name, r.diff, sc)
                        });
                        let rep = s.potg.clone();
                        let res = Box::new(Results::new(s, &r.song, r.diff, place));
                        next = Some(match (rep, loader.ready.clone()) {
                            (Some(rep), Some((_, t))) => {
                                let mut m = r.mods;
                                m.survival = false;
                                let mut gm = Game::new(&r.song.label(), r.map.clone(), r.diff, t, &set, &mut audio, &mut input, m);
                                gm.start_replay(&rep, &set, &mut audio, &mut input);
                                Screen::Potg(Box::new(gm), res)
                            }
                            _ => {
                                show_mouse(true);
                                Screen::Results(res)
                            }
                        });
                    }
                }
                post
            }
            Screen::Potg(p, _) => {
                let out = p.update(&g, &set, &mut audio, &mut input);
                let post = p.draw(&g, &set);
                if !matches!(out, Outcome::Continue) {
                    show_mouse(true);
                    if let Screen::Potg(_, res) = std::mem::replace(&mut screen, Screen::Loading) {
                        next = Some(Screen::Results(res));
                    }
                }
                post
            }
            Screen::Results(r) => {
                let (go, post, dirty) = r.frame(&g, &mut set, &audio);
                if dirty {
                    set.save(&base);
                }
                match go {
                    ResultGo::Stay => {}
                    ResultGo::Retry => next = Some(Screen::Loading),
                    ResultGo::Replay => {
                        let run = cur.as_ref().unwrap();
                        if let (Some(rep), Some((_, t))) = (r.stats.potg.clone(), loader.ready.clone()) {
                            let mut m = run.mods;
                            m.survival = false;
                            let mut gm = Game::new(&run.song.label(), run.map.clone(), run.diff, t, &set, &mut audio, &mut input, m);
                            gm.start_replay(&rep, &set, &mut audio, &mut input);
                            show_mouse(false);
                            if let Screen::Results(res) = std::mem::replace(&mut screen, Screen::Loading) {
                                next = Some(Screen::Potg(Box::new(gm), res));
                            }
                        }
                    }
                    ResultGo::Menu => {
                        select.enter();
                        next = Some(Screen::Select);
                    }
                }
                post
            }
            Screen::Online(o) => {
                let (back, post) = o.frame(&g);
                if back {
                    lib.scan();
                    select.enter();
                    next = Some(Screen::Select);
                }
                post
            }
            Screen::Stats(s) => {
                let (back, post) = s.frame(&g, &history, &scores, &set);
                if back {
                    select.enter();
                    next = Some(Screen::Select);
                }
                post
            }
            Screen::Settings(s) => {
                let (go, post) = s.frame(&g, &mut set, &audio);
                match go {
                    SetGo::Stay => {}
                    SetGo::Back => {
                        set.save(&base);
                        next = Some(Screen::Select);
                    }
                    SetGo::Calibrate => {
                        set.save(&base);
                        next = Some(Screen::Calibrate(Box::new(Calibration::new(&mut audio, &mut input))));
                    }
                }
                post
            }
            Screen::Calibrate(c) => {
                let (out, post) = c.frame(&g, &mut audio, &mut input);
                if let Some(o) = out {
                    if let Some(x) = o {
                        set.offset = x.clamp(-0.3, 0.3);
                        set.save(&base);
                    }
                    select.enter();
                    next = Some(Screen::Settings(SettingsUi::default()));
                }
                post
            }
        };
        g.end(&post);
        if let Some((file, n)) = &mut shot {
            *n -= 1;
            if *n == 0 {
                get_screen_data().export_png(file);
                std::process::exit(0);
            }
        }

        if let (Some(d), Screen::Play(p)) = (&mut demo, &mut screen) {
            if !d.begun {
                d.begun = true;
                if d.start > 0.0 {
                    p.seek(d.start, &set, &mut audio, &mut input);
                }
            } else {
                d.frames.push(get_frame_time());
            }
            if let Some(&t) = d.shots.first() {
                if p.t >= t {
                    d.shots.remove(0);
                    get_screen_data().export_png(&format!("{}/{:07.2}.png", d.dir, t));
                }
            } else {
                let s = p.stats();
                let m = d.frames.iter().sum::<f32>() / d.frames.len().max(1) as f32;
                println!("punti {} acc {:.2} combo {} conteggi {:?} drop {}/{} ms/frame {:.1} manuale {} mods {:?} game over {}", s.score, s.acc, s.max_combo, s.counts, s.drops_hit, s.drops_total, m * 1000.0, d.manual, s.mods, s.failed);
                if s.offsets.len() > 3 {
                    let mut o = s.offsets.clone();
                    o.sort_by(|a, b| a.total_cmp(b));
                    println!("scarto mediano {:.1} ms", o[o.len() / 2] * 1000.0);
                }
                std::process::exit(0);
            }
        }
        if let Some(n) = next {
            screen = n;
        }
        next_frame().await
    }
}
