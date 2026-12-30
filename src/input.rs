//! Tastiera. Su Windows i tasti di gioco vengono letti da un thread dedicato
//! ogni millisecondo: il giudizio non dipende più dai fotogrammi al secondo.

use macroquad::prelude::KeyCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// nome, tasto macroquad, codice virtuale Windows
pub const KEYS: &[(&str, KeyCode, u16)] = &[
    ("A", KeyCode::A, 0x41), ("B", KeyCode::B, 0x42), ("C", KeyCode::C, 0x43), ("D", KeyCode::D, 0x44),
    ("E", KeyCode::E, 0x45), ("F", KeyCode::F, 0x46), ("G", KeyCode::G, 0x47), ("H", KeyCode::H, 0x48),
    ("I", KeyCode::I, 0x49), ("J", KeyCode::J, 0x4A), ("K", KeyCode::K, 0x4B), ("L", KeyCode::L, 0x4C),
    ("M", KeyCode::M, 0x4D), ("N", KeyCode::N, 0x4E), ("O", KeyCode::O, 0x4F), ("P", KeyCode::P, 0x50),
    ("Q", KeyCode::Q, 0x51), ("R", KeyCode::R, 0x52), ("S", KeyCode::S, 0x53), ("T", KeyCode::T, 0x54),
    ("U", KeyCode::U, 0x55), ("V", KeyCode::V, 0x56), ("W", KeyCode::W, 0x57), ("X", KeyCode::X, 0x58),
    ("Y", KeyCode::Y, 0x59), ("Z", KeyCode::Z, 0x5A),
    ("0", KeyCode::Key0, 0x30), ("1", KeyCode::Key1, 0x31), ("2", KeyCode::Key2, 0x32), ("3", KeyCode::Key3, 0x33),
    ("4", KeyCode::Key4, 0x34), ("5", KeyCode::Key5, 0x35), ("6", KeyCode::Key6, 0x36), ("7", KeyCode::Key7, 0x37),
    ("8", KeyCode::Key8, 0x38), ("9", KeyCode::Key9, 0x39),
    ("SPACE", KeyCode::Space, 0x20), (",", KeyCode::Comma, 0xBC), (".", KeyCode::Period, 0xBE),
    ("SX", KeyCode::Left, 0x25), ("SU", KeyCode::Up, 0x26), ("DX", KeyCode::Right, 0x27), ("GIU", KeyCode::Down, 0x28),
    ("NUM0", KeyCode::Kp0, 0x60), ("NUM1", KeyCode::Kp1, 0x61), ("NUM2", KeyCode::Kp2, 0x62), ("NUM3", KeyCode::Kp3, 0x63),
    ("NUM4", KeyCode::Kp4, 0x64), ("NUM5", KeyCode::Kp5, 0x65), ("NUM6", KeyCode::Kp6, 0x66),
];

pub fn key_index(name: &str) -> Option<usize> {
    KEYS.iter().position(|k| k.0 == name)
}

#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub lane: usize,
    /// posizione del tasto nell'elenco passato a `begin`: dice quale dito ha suonato
    pub bind: usize,
    pub down: bool,
    pub at: Instant,
}

pub struct Input {
    rx: Receiver<KeyEvent>,
    #[allow(dead_code)]
    tx: Sender<KeyEvent>,
    active: Arc<AtomicBool>,
    binds: Arc<Mutex<Vec<(usize, usize)>>>, // (indice tasto, corsia)
    threaded: bool,
    state: Vec<bool>,
}

impl Input {
    pub fn new() -> Input {
        let (tx, rx) = channel();
        let active = Arc::new(AtomicBool::new(false));
        let binds = Arc::new(Mutex::new(Vec::new()));
        let threaded = start_thread(tx.clone(), active.clone(), binds.clone());
        Input { rx, tx, active, binds, threaded, state: Vec::new() }
    }

    /// Attiva la lettura dei soli tasti di gioco (si spegne nei menu e in pausa).
    pub fn begin(&mut self, binds: &[(usize, usize)]) {
        *self.binds.lock().unwrap() = binds.to_vec();
        self.state = vec![false; binds.len()];
        while self.rx.try_recv().is_ok() {}
        self.active.store(true, Ordering::Relaxed);
    }
    pub fn end(&mut self) {
        self.active.store(false, Ordering::Relaxed);
        while self.rx.try_recv().is_ok() {}
    }

    pub fn poll(&mut self) -> Vec<KeyEvent> {
        if !self.threaded && self.active.load(Ordering::Relaxed) {
            let now = Instant::now();
            let b = self.binds.lock().unwrap().clone();
            for (i, (k, lane)) in b.iter().enumerate() {
                let code = KEYS[*k].1;
                let d = macroquad::input::is_key_down(code);
                // una pressione più breve di un fotogramma non va persa
                if macroquad::input::is_key_pressed(code) && !d && !self.state[i] {
                    self.tx.send(KeyEvent { lane: *lane, bind: i, down: true, at: now }).ok();
                    self.tx.send(KeyEvent { lane: *lane, bind: i, down: false, at: now }).ok();
                } else if d != self.state[i] {
                    self.state[i] = d;
                    self.tx.send(KeyEvent { lane: *lane, bind: i, down: d, at: now }).ok();
                }
            }
        }
        self.rx.try_iter().collect()
    }
}

#[cfg(windows)]
fn start_thread(tx: Sender<KeyEvent>, active: Arc<AtomicBool>, binds: Arc<Mutex<Vec<(usize, usize)>>>) -> bool {
    use windows_sys::Win32::Media::timeBeginPeriod;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    std::thread::Builder::new()
        .name("input".into())
        .spawn(move || unsafe {
            timeBeginPeriod(1);
            let me = GetCurrentProcessId();
            let mut cur: Vec<(usize, usize)> = Vec::new();
            let mut state: Vec<bool> = Vec::new();
            loop {
                if !active.load(Ordering::Relaxed) {
                    cur.clear();
                    std::thread::sleep(std::time::Duration::from_millis(8));
                    continue;
                }
                if cur.is_empty() {
                    cur = binds.lock().map(|b| b.clone()).unwrap_or_default();
                    // chi è già premuto all'avvio non conta come pressione
                    state = cur.iter().map(|(k, _)| GetAsyncKeyState(KEYS[*k].2 as i32) < 0).collect();
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
                let focused = pid == me;
                for (i, (k, lane)) in cur.iter().enumerate() {
                    let r = GetAsyncKeyState(KEYS[*k].2 as i32);
                    let d = focused && r < 0;
                    // pressione più breve di un millisecondo: Windows la segnala col bit basso
                    if focused && !d && !state[i] && r & 1 != 0 {
                        let now = Instant::now();
                        tx.send(KeyEvent { lane: *lane, bind: i, down: true, at: now }).ok();
                        tx.send(KeyEvent { lane: *lane, bind: i, down: false, at: now }).ok();
                        continue;
                    }
                    if d != state[i] {
                        state[i] = d;
                        if tx.send(KeyEvent { lane: *lane, bind: i, down: d, at: Instant::now() }).is_err() {
                            return;
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        })
        .is_ok()
}

#[cfg(not(windows))]
fn start_thread(_: Sender<KeyEvent>, _: Arc<AtomicBool>, _: Arc<Mutex<Vec<(usize, usize)>>>) -> bool {
    false
}
