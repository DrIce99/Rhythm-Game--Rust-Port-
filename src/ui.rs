//! Schermate fuori dalla partita: scelta brano, risultati, impostazioni, calibrazione.

use crate::audio::{Audio, GameClock, Sfx};
use crate::chart::{Diff, SongMap};
use crate::decode::{self, Track};
use crate::game::{diff_color, thousands, Judge, Stats, C_BLUE, C_GOLD, C_MAGENTA, C_RED};
use crate::gfx::*;
use crate::input::{key_index, Input, KEYS};
use crate::mods::{self, Mods};
use crate::store::{arrange, Library, MapState, Scores, Settings, Song, SortBy};
use macroquad::prelude::*;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub struct Click {
    pub pos: Vec2,
    pub down: bool,
    pub held: bool,
}

pub fn click(g: &Gfx) -> Click {
    Click { pos: g.mouse(), down: is_mouse_button_pressed(MouseButton::Left), held: is_mouse_button_down(MouseButton::Left) }
}

pub fn button(g: &Gfx, c: &Click, r: Rect, label: &str, col: Color, size: f32) -> bool {
    let on = r.contains(c.pos);
    round_rect(r, 12.0, al(col, if on { 0.85 } else { 0.30 }));
    g.text(label, r.x + r.w / 2.0, r.y + r.h / 2.0 + size * 0.33, size, 0.5, WHITE, false);
    on && c.down
}

pub fn backdrop(g: &Gfx, time: f32, pulse: f32, hue: Color) {
    let (w, h) = (g.vw, g.vh);
    let (a, b) = (rgb(13, 7, 32), rgb(5, 3, 12));
    quad([vec2(0.0, 0.0), vec2(w, 0.0), vec2(w, h), vec2(0.0, h)], [a, a, b, b]);
    g.additive(|| {
        g.glow_at(w * 0.5, 60.0, 620.0 + 80.0 * pulse, al(hue, 0.16 + 0.16 * pulse));
        g.glow_at(w * (0.15 + 0.05 * (time * 0.3).sin()), h * 0.85, 520.0, al(C_BLUE, 0.10));
        g.glow_at(w * (0.88 + 0.04 * (time * 0.23).cos()), h * 0.7, 480.0, al(C_RED, 0.08));
        for i in 0..16 {
            // linee di fuga verso l'alto, come la pista
            let x = (i as f32 / 15.0 - 0.5) * w * 2.6;
            draw_line(w / 2.0 + x * 0.12, 150.0, w / 2.0 + x, h, 1.5, al(hue, 0.05 + 0.05 * pulse));
        }
    });
}

/// Caricamento dei brani in secondo piano, con l'ultimo tenuto in memoria.
pub struct Loader {
    tx: Sender<(PathBuf, Result<Track, String>)>,
    rx: Receiver<(PathBuf, Result<Track, String>)>,
    pub ready: Option<(PathBuf, Arc<Track>)>,
    pending: Option<PathBuf>,
    pub error: Option<String>,
}

impl Loader {
    pub fn new() -> Loader {
        let (tx, rx) = channel();
        Loader { tx, rx, ready: None, pending: None, error: None }
    }
    pub fn request(&mut self, p: &PathBuf) {
        if self.ready.as_ref().map(|r| &r.0 == p).unwrap_or(false) || self.pending.as_ref() == Some(p) {
            return;
        }
        self.pending = Some(p.clone());
        self.error = None;
        let (tx, p) = (self.tx.clone(), p.clone());
        std::thread::spawn(move || {
            let r = decode::load(&p);
            tx.send((p, r)).ok();
        });
    }
    pub fn get(&mut self, p: &PathBuf) -> Option<Arc<Track>> {
        while let Ok((q, r)) = self.rx.try_recv() {
            if self.pending.as_ref() == Some(&q) {
                self.pending = None;
                match r {
                    Ok(t) => self.ready = Some((q, Arc::new(t))),
                    Err(e) => self.error = Some(e),
                }
            }
        }
        self.ready.as_ref().filter(|r| &r.0 == p).map(|r| r.1.clone())
    }
}

pub enum Go {
    Stay,
    Play { song: Song, map: Arc<SongMap>, diff: Diff, mods: Mods },
    Settings,
    Online,
    Stats,
}

pub struct Select {
    /// nome del brano scelto: resta lo stesso se l'elenco cambia ordine
    sel: String,
    query: String,
    /// si sta scrivendo nella casella di ricerca
    typing: bool,
    sort_menu: bool,
    /// riporta l'elenco sul brano scelto
    reveal: bool,
    pub diff: usize,
    pub mods: Mods,
    stars: Option<(String, u8, Vec<(f32, usize)>)>,
    scroll: f32,
    preview: Option<String>,
    preview_t: f32,
    time: f32,
    rescan: f32,
    toast: Option<(String, f32)>,
    clock: GameClock,
    drag: Option<(f32, f32, bool)>,
}

impl Select {
    pub fn new() -> Select {
        Select {
            sel: String::new(),
            query: String::new(),
            typing: false,
            sort_menu: false,
            reveal: true,
            diff: 1,
            mods: Mods::default(),
            stars: None,
            scroll: 0.0,
            preview: None,
            preview_t: 0.0,
            time: 0.0,
            rescan: 0.0,
            toast: None,
            clock: GameClock::new(0.0),
            drag: None,
        }
    }
    /// Da chiamare rientrando nella schermata: l'anteprima riparte.
    pub fn enter(&mut self) {
        self.preview = None;
        self.preview_t = 0.0;
        self.typing = false;
        self.sort_menu = false;
        show_mouse(true);
    }
    pub fn say(&mut self, s: String) {
        self.toast = Some((s, 4.0));
    }

    /// Tastiera della casella di ricerca. `true` se il testo è cambiato.
    fn type_query(&mut self) -> bool {
        let old = self.query.clone();
        // la coda si svuota sempre, o i tasti premuti altrove comparirebbero nella casella
        while let Some(ch) = get_char_pressed() {
            if !self.typing {
                continue;
            }
            match ch {
                '\u{8}' if cfg!(windows) => {
                    self.query.pop();
                }
                '\u{7f}' if cfg!(windows) => self.query.clear(), // CTRL+BACKSPACE
                _ if !ch.is_control() && self.query.chars().count() < 60 => self.query.push(ch),
                _ => {}
            }
        }
        if self.typing && !cfg!(windows) && is_key_pressed(KeyCode::Backspace) {
            self.query.pop();
        }
        if is_key_pressed(KeyCode::Escape) {
            self.query.clear();
            self.typing = false;
        }
        if is_key_pressed(KeyCode::F) && (is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl)) {
            self.typing = true;
        }
        old != self.query
    }

    pub fn frame(&mut self, g: &Gfx, lib: &mut Library, set: &mut Settings, scores: &Scores, audio: &mut Audio, loader: &mut Loader) -> (Go, Post) {
        let dt = get_frame_time().min(0.1);
        self.time += dt;
        let mut c = click(g);
        let mut go = Go::Stay;
        let cx = g.vw / 2.0;
        let half = (g.vw / 2.0 - 30.0).min(520.0);
        let (l, r) = (cx - half, cx + half);

        // ── ricerca e ordine ──
        let dir_box = Rect::new(r - 48.0, 198.0, 48.0, 48.0);
        let sort_box = Rect::new(dir_box.x - 238.0, 198.0, 230.0, 48.0);
        let find_box = Rect::new(l, 198.0, sort_box.x - 10.0 - l, 48.0);
        let option = |i: usize| Rect::new(sort_box.x, sort_box.y + 54.0 + i as f32 * 48.0, sort_box.w, 48.0);
        if self.sort_menu && c.down {
            // il clic serve solo al menu: ciò che sta sotto non lo riceve
            if let Some(i) = (0..SortBy::ALL.len()).find(|&i| option(i).contains(c.pos)) {
                set.sort = SortBy::ALL[i];
                self.reveal = true;
                audio.sfx(Sfx::Move, 0.8, 0.0);
            }
            self.sort_menu = false;
            c.down = false;
        }
        if is_key_pressed(KeyCode::Tab) {
            let i = SortBy::ALL.iter().position(|s| *s == set.sort).unwrap_or(0);
            set.sort = SortBy::ALL[(i + 1) % SortBy::ALL.len()];
            self.reveal = true;
            audio.sfx(Sfx::Move, 0.8, 0.0);
        }
        if c.down {
            self.typing = find_box.contains(c.pos);
            if self.typing && !self.query.is_empty() && c.pos.x > find_box.x + find_box.w - 44.0 {
                self.query.clear();
                self.reveal = true;
            }
        }
        if self.type_query() {
            self.reveal = true;
        }

        match lib.update() {
            Some(Ok(name)) => {
                self.sel = name;
                self.query.clear();
                self.reveal = true;
                self.say("Brano aggiunto: sto creando i livelli".into());
            }
            Some(Err(e)) => self.say(e),
            None => {}
        }
        self.rescan += dt;
        if self.rescan > 2.5 {
            self.rescan = 0.0;
            lib.scan();
        }
        if is_key_pressed(KeyCode::Right) {
            self.diff = (self.diff + 1).min(4);
            self.reveal |= set.sort == SortBy::Stars;
            audio.sfx(Sfx::Move, 0.7, 0.2);
        }
        if is_key_pressed(KeyCode::Left) {
            self.diff = self.diff.saturating_sub(1);
            self.reveal |= set.sort == SortBy::Stars;
            audio.sfx(Sfx::Move, 0.7, -0.2);
        }
        let order = arrange(&lib.songs, &self.query, set.sort, set.sort_desc, self.diff);
        let n = order.len();
        // posizione nell'elenco visibile; se il brano scelto non c'è più si passa al primo
        let mut pos = order.iter().position(|&i| lib.songs[i].name == self.sel).unwrap_or(0);
        let mut moved = false;
        if n > 0 {
            if is_key_pressed(KeyCode::Down) {
                pos = (pos + 1) % n;
                moved = true;
            }
            if is_key_pressed(KeyCode::Up) {
                pos = (pos + n - 1) % n;
                moved = true;
            }
        }
        if let Some(&i) = order.get(pos) {
            if self.sel != lib.songs[i].name {
                self.sel = lib.songs[i].name.clone();
                self.reveal = true;
                self.preview_t = 0.0;
            }
        }
        for (i, k) in [KeyCode::Key1, KeyCode::Key2, KeyCode::Key3, KeyCode::Key4, KeyCode::S, KeyCode::A].iter().enumerate() {
            if !self.typing && is_key_pressed(*k) {
                self.mods.toggle(i);
                audio.sfx(Sfx::Move, 0.8, 0.0);
            }
        }
        if is_key_pressed(KeyCode::F5) && n > 0 {
            lib.regenerate(order[pos]);
        }
        let mut start = false;
        if is_key_pressed(KeyCode::Enter) {
            // il primo INVIO conferma la ricerca, così tornano attivi i tasti delle mod
            start = !self.typing;
            self.typing = false;
        }

        // ── anteprima ──
        let cur = order.get(pos).map(|&i| lib.songs[i].clone());
        let map = cur.as_ref().and_then(|s| if let MapState::Ready(m) = &s.state { Some(m.clone()) } else { None });
        self.preview_t += dt;
        if let Some(s) = &cur {
            if self.preview.as_ref() != Some(&s.name) {
                if self.preview_t > 0.28 {
                    loader.request(&s.audio);
                    if let (Some(t), Some(m)) = (loader.get(&s.audio), &map) {
                        audio.play(&t, m.preview, 0.7);
                        self.clock.reset(m.preview);
                        self.preview = Some(s.name.clone());
                    }
                }
            } else if audio.ended() {
                self.preview = None;
            }
        }
        let t = self.clock.update(audio);
        let mut pulse = 0.0;
        if let (Some(m), true) = (&map, self.preview.is_some()) {
            let i = m.beats.partition_point(|x| *x <= t);
            if i > 0 {
                let e = m.energy.get(i - 1).copied().unwrap_or(0.0);
                pulse = (-(t - m.beats[i - 1]).max(0.0) as f32 * 7.0).exp() * (0.3 + 0.7 * e);
            }
        }

        backdrop(g, self.time, pulse, mix(C_MAGENTA, diff_color(Diff::ALL[self.diff]), 0.5));
        g.text_k("RHYTHM BLAST", cx, 96.0, 62.0, 1.0 + 0.025 * pulse, 0.5, WHITE, true);

        // ── elenco brani ──
        let (top, bottom) = (262.0, g.vh - 430.0);
        let rowh = 78.0;
        if c.pos.y > top && c.pos.y < bottom {
            let wheel = mouse_wheel().1;
            if wheel != 0.0 {
                self.scroll -= wheel.signum() * rowh * 1.5;
            }
            if c.down {
                self.drag = Some((c.pos.y, self.scroll, false));
            }
        }
        let mut tapped = false;
        if let Some((y0, s0, moved)) = &mut self.drag {
            if (c.pos.y - *y0).abs() > 8.0 {
                *moved = true;
            }
            if *moved {
                self.scroll = *s0 - (c.pos.y - *y0);
            }
            if !c.held {
                tapped = !*moved;
                self.drag = None;
            }
        }
        if moved {
            audio.sfx(Sfx::Move, 0.8, 0.0);
        }
        let view = bottom - top;
        if std::mem::take(&mut self.reveal) {
            let y = pos as f32 * rowh;
            self.scroll = self.scroll.clamp(y + rowh * 2.0 - view, (y - rowh).max(0.0));
        }
        self.scroll = self.scroll.clamp(0.0, (n as f32 * rowh - view).max(0.0));
        for (i, s) in order.iter().map(|&k| &lib.songs[k]).enumerate() {
            let y = top + i as f32 * rowh - self.scroll;
            if y + rowh < top || y > bottom {
                continue;
            }
            let on = i == pos;
            let rc = Rect::new(l + if on { 0.0 } else { 14.0 }, y + 4.0, half * 2.0 - if on { 0.0 } else { 28.0 }, rowh - 8.0);
            let over = rc.contains(c.pos) && c.pos.y > top && c.pos.y < bottom && !self.sort_menu;
            round_rect(rc, 12.0, if on { al(mix(C_MAGENTA, C_BLUE, 0.25), 0.50 + 0.12 * pulse) } else { al(rgb(120, 110, 190), if over { 0.26 } else { 0.13 }) });
            if over && tapped {
                if on {
                    start = true;
                } else {
                    self.sel = s.name.clone();
                    self.preview_t = 0.0;
                    audio.sfx(Sfx::Move, 0.8, 0.0);
                }
            }
            g.text(&g.fit(&s.title, 25.0, rc.w - 190.0), rc.x + 20.0, rc.y + 32.0, 25.0, 0.0, WHITE, false);
            let (artist, a) = if s.artist.is_empty() { ("Autore sconosciuto", 0.3) } else { (s.artist.as_str(), 0.55) };
            g.text(&g.fit(artist, 17.0, rc.w - 190.0), rc.x + 20.0, rc.y + 56.0, 17.0, 0.0, al(WHITE, a), false);
            let rx = rc.x + rc.w - 18.0;
            match &s.state {
                MapState::Ready(m) => {
                    for (k, d) in Diff::ALL.iter().enumerate() {
                        let x = rx - 92.0 + k as f32 * 22.0;
                        let best = scores.best(&s.name, *d);
                        draw_circle(x, rc.y + 24.0, 7.0, al(diff_color(*d), if best.is_some() { 1.0 } else { 0.22 }));
                    }
                    // con l'ordine per stelle si vede il valore su cui si ordina
                    let info = match m.charts.get(self.diff) {
                        Some(ch) if set.sort == SortBy::Stars => format!("{:.1} stelle", ch.stars),
                        _ => format!("{:.0} BPM", m.bpm),
                    };
                    g.text(&format!("{info}  {}:{:02}", m.duration as u32 / 60, m.duration as u32 % 60), rx, rc.y + 56.0, 16.0, 1.0, al(WHITE, 0.5), false);
                }
                MapState::Queued => g.text("in coda", rx, rc.y + 42.0, 17.0, 1.0, al(WHITE, 0.5), false),
                MapState::Working(p) => {
                    g.text(&format!("analisi {:.0}%", p * 100.0), rx, rc.y + 32.0, 17.0, 1.0, C_GOLD, false);
                    draw_rectangle(rx - 130.0, rc.y + 44.0, 130.0, 5.0, al(WHITE, 0.15));
                    draw_rectangle(rx - 130.0, rc.y + 44.0, 130.0 * p, 5.0, C_GOLD);
                }
                MapState::Failed(_) => g.text("errore", rx, rc.y + 42.0, 17.0, 1.0, Judge::Miss.color(), false),
            }
        }
        // sfumature che nascondono i bordi dell'elenco
        let (a, b) = (rgb(12, 7, 29), rgb(7, 4, 17));
        quad([vec2(0.0, bottom), vec2(g.vw, bottom), vec2(g.vw, bottom + 26.0), vec2(0.0, bottom + 26.0)], [al(b, 0.0), al(b, 0.0), b, b]);
        draw_rectangle(0.0, bottom + 26.0, g.vw, g.vh, b);
        draw_rectangle(0.0, 124.0, g.vw, top - 124.0, a);
        let bw = (half * 2.0 - 30.0) / 4.0;
        if button(g, &c, Rect::new(l + bw + 10.0, 134.0, bw, 54.0), "Brani online", rgb(210, 150, 30), 20.0) {
            go = Go::Online;
        }
        if button(g, &c, Rect::new(l, 134.0, bw, 54.0), "+ Aggiungi brani", rgb(220, 50, 130), 20.0) {
            lib.import_dialog();
        }
        if button(g, &c, Rect::new(l + 2.0 * (bw + 10.0), 134.0, bw, 54.0), "Statistiche", rgb(40, 170, 120), 20.0) {
            go = Go::Stats;
        }
        if button(g, &c, Rect::new(l + 3.0 * (bw + 10.0), 134.0, bw, 54.0), "Impostazioni", rgb(70, 110, 230), 20.0) {
            go = Go::Settings;
        }
        // ── casella di ricerca e ordine ──
        round_rect(find_box, 12.0, al(rgb(120, 110, 190), if self.typing { 0.38 } else if find_box.contains(c.pos) { 0.28 } else { 0.16 }));
        let (ix, iy) = (find_box.x + 24.0, find_box.y + 22.0);
        draw_circle_lines(ix, iy, 8.0, 2.5, al(WHITE, 0.7));
        draw_line(ix + 6.0, iy + 6.0, ix + 13.0, iy + 13.0, 3.0, al(WHITE, 0.7));
        let (tx, ty) = (find_box.x + 48.0, find_box.y + 31.0);
        if self.query.is_empty() && !self.typing {
            g.text("Cerca titolo o autore", tx, ty, 20.0, 0.0, al(WHITE, 0.45), false);
        } else {
            let count = format!("{n} di {}", lib.songs.len());
            let room = find_box.w - 48.0 - 54.0 - g.width(&count, 16.0, false);
            // se il testo è lungo si vede la fine, dove si sta scrivendo
            let mut shown = self.query.as_str();
            while g.width(shown, 20.0, false) > room {
                let mut it = shown.chars();
                it.next();
                shown = it.as_str();
            }
            g.text(shown, tx, ty, 20.0, 0.0, WHITE, false);
            if self.typing && self.time.fract() < 0.55 {
                draw_rectangle(tx + g.width(shown, 20.0, false) + 3.0, find_box.y + 12.0, 2.0, 24.0, WHITE);
            }
            let x = find_box.x + find_box.w - 24.0;
            g.text(&count, x - 20.0, ty - 1.0, 16.0, 1.0, al(WHITE, 0.5), false);
            if !self.query.is_empty() {
                let y = find_box.y + 24.0;
                draw_line(x - 6.0, y - 6.0, x + 6.0, y + 6.0, 2.5, al(WHITE, 0.8));
                draw_line(x - 6.0, y + 6.0, x + 6.0, y - 6.0, 2.5, al(WHITE, 0.8));
            }
        }
        if button(g, &c, sort_box, &format!("Ordina: {}", set.sort.name()), rgb(100, 90, 200), 20.0) {
            self.sort_menu = true;
        }
        if button(g, &c, dir_box, "", rgb(100, 90, 200), 20.0) {
            set.sort_desc = !set.sort_desc;
            self.reveal = true;
            audio.sfx(Sfx::Move, 0.8, 0.0);
        }
        let (ax, ay, k) = (dir_box.x + 24.0, dir_box.y + 24.0, if set.sort_desc { 1.0 } else { -1.0 });
        draw_triangle(vec2(ax - 9.0, ay - 5.0 * k), vec2(ax + 9.0, ay - 5.0 * k), vec2(ax, ay + 8.0 * k), WHITE);
        if n == 0 && !lib.songs.is_empty() {
            g.text(&g.fit(&format!("Nessun brano per \"{}\"", self.query.trim()), 26.0, half * 2.0), cx, 420.0, 26.0, 0.5, al(WHITE, 0.7), false);
            g.text("ESC cancella la ricerca", cx, 456.0, 20.0, 0.5, al(WHITE, 0.5), false);
        } else if n == 0 {
            g.text("Nessun brano: aggiungine uno, oppure", cx, 420.0, 26.0, 0.5, al(WHITE, 0.7), false);
            g.text("copia i file nella cartella audio", cx, 456.0, 26.0, 0.5, al(WHITE, 0.7), false);
        }

        // ── difficoltà ──
        let py = bottom + 34.0;
        if let Some(m) = &map {
            // stelle ricalcolate se una mod cambia le corsie
            let name = &cur.as_ref().unwrap().name;
            if self.stars.as_ref().map(|s| &s.0 != name || s.1 != self.mods.fingers).unwrap_or(true) {
                let v = m.charts.iter().map(|c| {
                    let o = mods::apply(c, self.mods);
                    (o.stars, o.notes.len())
                }).collect();
                self.stars = Some((name.clone(), self.mods.fingers, v));
            }
            let gap = 10.0;
            let cw = (half * 2.0 - gap * 4.0) / 5.0;
            for (i, ch) in m.charts.iter().enumerate() {
                let on = i == self.diff;
                let col = diff_color(ch.diff);
                let rc = Rect::new(l + i as f32 * (cw + gap), py + if on { 0.0 } else { 10.0 }, cw, if on { 158.0 } else { 138.0 });
                let over = rc.contains(c.pos);
                round_rect(rc, 14.0, al(col, if on { 0.50 + 0.15 * pulse } else if over { 0.30 } else { 0.14 }));
                if over && c.down {
                    if on {
                        start = true;
                    } else {
                        self.diff = i;
                        self.reveal |= set.sort == SortBy::Stars;
                        audio.sfx(Sfx::Move, 0.8, (i as f32 - 2.0) * 0.2);
                    }
                }
                let x = rc.x + cw / 2.0;
                g.text(ch.diff.name(), x, rc.y + 34.0, 23.0, 0.5, WHITE, false);
                let (st, nn) = self.stars.as_ref().and_then(|s| s.2.get(i).copied()).unwrap_or((ch.stars, ch.notes.len()));
                let s = format!("{:.1}", st);
                let tw = g.width(&s, 27.0, false);
                star(x - tw / 2.0 - 6.0, rc.y + 61.0, 11.0, C_GOLD);
                g.text(&s, x + 10.0, rc.y + 70.0, 27.0, 0.5, C_GOLD, false);
                g.text(&format!("{nn} note"), x, rc.y + 95.0, 16.0, 0.5, al(WHITE, 0.65), false);
                match scores.best(&cur.as_ref().unwrap().name, ch.diff) {
                    Some(b) => g.text(&format!("{}  {:.1}%", b.rank, b.acc), x, rc.y + 122.0, 18.0, 0.5, rank_color(&b.rank), false),
                    None => {
                        let k = match self.mods.fingers {
                            1 => 1,
                            2 => ch.keys.min(2),
                            _ => ch.keys,
                        };
                        g.text(&format!("{k} {}", if k == 1 { "tasto" } else { "tasti" }), x, rc.y + 122.0, 16.0, 0.5, al(WHITE, 0.4), false)
                    }
                }
            }
            if let Some(b) = scores.best(&cur.as_ref().unwrap().name, Diff::ALL[self.diff]) {
                let m = if b.mods.is_empty() { String::new() } else { format!("   [{}]", b.mods) };
                g.text(&format!("Record: {}   combo {}{m}", thousands(b.score), b.max_combo), cx, py + 188.0, 20.0, 0.5, al(WHITE, 0.75), false);
            } else {
                g.text("Ancora nessun punteggio", cx, py + 188.0, 20.0, 0.5, al(WHITE, 0.35), false);
            }
            // ── mod ──
            let mw = (half * 2.0 - 50.0) / 6.0;
            for (i, info) in Mods::list().iter().enumerate() {
                let on = self.mods.is_on(i);
                let rc = Rect::new(l + i as f32 * (mw + 10.0), py + 204.0, mw, 54.0);
                let over = rc.contains(c.pos);
                let col = [C_BLUE, C_BLUE, C_MAGENTA, C_MAGENTA, C_RED, C_GOLD][i];
                round_rect(rc, 12.0, al(col, if on { 0.80 } else if over { 0.28 } else { 0.12 }));
                if on {
                    draw_rectangle_lines(rc.x, rc.y, rc.w, rc.h, 2.0, al(WHITE, 0.7));
                }
                if over && c.down {
                    self.mods.toggle(i);
                    audio.sfx(Sfx::Move, 0.8, (i as f32 - 1.5) * 0.25);
                }
                let x = rc.x + mw / 2.0;
                g.text(&g.fit(info.name, 16.0, mw - 8.0), x, rc.y + 22.0, 16.0, 0.5, al(WHITE, if on { 1.0 } else { 0.8 }), false);
                g.text(&format!("{}  [{}]", info.effect, info.key), x, rc.y + 43.0, 13.0, 0.5, if on { WHITE } else { al(C_GOLD, 0.7) }, false);
            }
            if button(g, &c, Rect::new(cx - 160.0, py + 272.0, 320.0, 62.0), "GIOCA", diff_color(Diff::ALL[self.diff]), 34.0) {
                start = true;
            }
            let info = if !self.mods.ranked() {
                ("Punti non salvati".to_string(), al(WHITE, 0.55))
            } else if self.mods.any() {
                (format!("Punti x{:.2}", self.mods.mult()), C_GOLD)
            } else {
                ("Nessuna mod".to_string(), al(WHITE, 0.4))
            };
            g.text(&info.0, r, py + 310.0, 20.0, 1.0, info.1, false);
            if button(g, &c, Rect::new(l, py + 280.0, 150.0, 48.0), "Rigenera", rgb(120, 110, 190), 19.0) {
                lib.regenerate(order[pos]);
            }
            if start {
                audio.sfx(Sfx::Ok, 1.0, 0.0);
                audio.stop(0.25);
                go = Go::Play { song: cur.clone().unwrap(), map: m.clone(), diff: Diff::ALL[self.diff], mods: self.mods };
            }
        } else if let Some(s) = &cur {
            let msg = match &s.state {
                MapState::Failed(e) => g.fit(e, 22.0, half * 2.0),
                MapState::Working(_) => "Sto ascoltando il brano e creando le 5 difficoltà...".into(),
                _ => "In coda per l'analisi...".to_string(),
            };
            g.text(&msg, cx, py + 90.0, 22.0, 0.5, al(WHITE, 0.75), false);
        }
        if self.sort_menu {
            let last = option(SortBy::ALL.len() - 1);
            round_rect(Rect::new(sort_box.x - 4.0, sort_box.y + 50.0, sort_box.w + 8.0, last.y + last.h - sort_box.y - 46.0), 14.0, rgb(34, 26, 70));
            for (i, s) in SortBy::ALL.iter().enumerate() {
                let rc = option(i);
                if *s == set.sort || rc.contains(c.pos) {
                    round_rect(rc, 11.0, al(rgb(130, 115, 230), if *s == set.sort { 0.75 } else { 0.35 }));
                }
                g.text(s.name(), rc.x + rc.w / 2.0, rc.y + 31.0, 20.0, 0.5, WHITE, false);
            }
        }
        g.text("Frecce: brano e difficoltà   INVIO: gioca   CTRL+F: cerca   TAB: ordina   1-4, S, A: mod   F5: rigenera", cx, g.vh - 22.0, 16.0, 0.5, al(WHITE, 0.4), false);
        if let Some((s, t)) = &mut self.toast {
            *t -= dt;
            let w = g.width(s, 21.0, false) + 50.0;
            round_rect(Rect::new(cx - w / 2.0, 270.0, w, 46.0), 12.0, al(rgb(30, 22, 60), t.min(1.0) * 0.96));
            g.text(s, cx, 300.0, 21.0, 0.5, al(WHITE, t.min(1.0)), false);
            if *t <= 0.0 {
                self.toast = None;
            }
        }
        (go, Post { bloom: 0.45 + 0.1 * pulse, vignette: 0.4, ..Default::default() })
    }
}

pub fn rank_color(r: &str) -> Color {
    match r {
        "SS" | "S" => C_GOLD,
        "A" => rgb(110, 240, 130),
        "B" => rgb(90, 180, 255),
        "C" => rgb(230, 120, 255),
        _ => rgb(255, 90, 90),
    }
}

// ───────────────────────── risultati ─────────────────────────

pub enum ResultGo {
    Stay,
    Retry,
    Menu,
    Replay,
}

pub struct Results {
    pub stats: Stats,
    pub artist: String,
    pub title: String,
    pub diff: Diff,
    pub place: Option<usize>,
    pub windows: (f64, f64, f64),
    time: f32,
    applied: bool,
    boomed: bool,
}

impl Results {
    pub fn new(stats: Stats, song: &Song, diff: Diff, place: Option<usize>) -> Results {
        Results { stats, artist: song.artist.clone(), title: song.title.clone(), diff, place, windows: diff.windows(), time: 0.0, applied: false, boomed: false }
    }

    pub fn frame(&mut self, g: &Gfx, set: &mut Settings, audio: &Audio) -> (ResultGo, Post, bool) {
        let dt = get_frame_time().min(0.05);
        self.time += dt;
        let c = click(g);
        let s = &self.stats;
        let rk = s.rank();
        let rc = rank_color(rk);
        let mut dirty = false;
        backdrop(g, self.time, 0.25 + 0.15 * (self.time * 2.0).sin(), rc);
        let cx = g.vw / 2.0;
        g.text(&g.fit(&self.title, 32.0, g.vw - 60.0), cx, 70.0, 32.0, 0.5, WHITE, false);
        g.text(&g.fit(&self.artist, 20.0, g.vw - 60.0), cx, 100.0, 20.0, 0.5, al(WHITE, 0.55), false);
        let dl = if s.mods.any() { format!("{}   {}", self.diff.name(), s.mods.short()) } else { self.diff.name().to_string() };
        g.text(&dl, cx, 134.0, 24.0, 0.5, diff_color(self.diff), false);

        let k = (self.time / 0.75).min(1.0);
        let e = 1.0 - (1.0 - k).powi(3);
        g.text(&thousands((s.score as f32 * e) as u32), cx, 250.0, 78.0, 0.5, WHITE, true);
        let show = ((self.time - 0.75) / 0.14).clamp(0.0, 1.0);
        if show > 0.0 {
            if !self.boomed {
                self.boomed = true;
                audio.sfx(Sfx::Impact, if s.acc >= 90.0 { 0.9 } else { 0.5 }, 0.0);
                if s.acc >= 95.0 {
                    audio.sfx(Sfx::Shimmer, 1.0, 0.0);
                }
            }
            g.additive(|| g.glow_at(cx, 420.0, 300.0, al(rc, 0.45 * show)));
            g.text_k(rk, cx, 490.0, 210.0, lerp(3.0, 1.0, show), 0.5, al(rc, show), true);
        }
        let mut y = 560.0;
        if s.failed && show > 0.0 {
            g.text("GAME OVER", cx, 178.0, 28.0, 0.5, al(rgb(255, 70, 80), show), true);
        }
        let mut sub = format!("{:.2}%   combo max {}", s.acc, s.max_combo);
        if s.full_combo {
            sub += "   FULL COMBO";
        }
        g.text(&sub, cx, y, 30.0, 0.5, WHITE, false);
        y += 34.0;
        if s.drops_total > 0 {
            g.text(&format!("Drop presi in pieno: {} su {}", s.drops_hit, s.drops_total), cx, y, 21.0, 0.5, C_GOLD, false);
        }
        y += 30.0;
        for (i, j) in [Judge::Perfect, Judge::Good, Judge::Ok, Judge::Miss].iter().enumerate() {
            let x = cx + (i as f32 - 1.5) * 170.0;
            round_rect(Rect::new(x - 78.0, y, 156.0, 84.0), 12.0, al(j.color(), 0.13));
            g.text(&s.counts[i].to_string(), x, y + 42.0, 34.0, 0.5, WHITE, false);
            g.text(j.label(), x, y + 70.0, 17.0, 0.5, j.color(), false);
        }
        y += 118.0;

        // distribuzione dei colpi: dice subito se si tende ad anticipare o ritardare
        if !s.offsets.is_empty() && !s.auto {
            let (bw, bh) = (620.0f32, 110.0);
            let x0 = cx - bw / 2.0;
            round_rect(Rect::new(x0 - 12.0, y - 8.0, bw + 24.0, bh + 46.0), 12.0, al(WHITE, 0.05));
            let nb = 41;
            let mut hist = vec![0u32; nb];
            let w = self.windows.2 as f32;
            for o in &s.offsets {
                let i = ((o / w * 0.5 + 0.5) * nb as f32).clamp(0.0, nb as f32 - 1.0) as usize;
                hist[i] += 1;
            }
            let mx = *hist.iter().max().unwrap() as f32;
            for (i, h) in hist.iter().enumerate() {
                let off = ((i as f32 + 0.5) / nb as f32 * 2.0 - 1.0).abs() * w;
                let j = if off <= self.windows.0 as f32 { Judge::Perfect } else if off <= self.windows.1 as f32 { Judge::Good } else { Judge::Ok };
                let hh = *h as f32 / mx * bh * e;
                draw_rectangle(x0 + i as f32 * bw / nb as f32 + 1.0, y + bh - hh, bw / nb as f32 - 2.0, hh, al(j.color(), 0.85));
            }
            draw_rectangle(cx - 1.0, y, 2.0, bh + 6.0, al(WHITE, 0.7));
            let mut v = s.offsets.clone();
            v.sort_by(|a, b| a.total_cmp(b));
            let med = v[v.len() / 2];
            let ms = (med * 1000.0).round() as i32;
            let txt = match ms {
                -4..=4 => "In media sei perfettamente a tempo".to_string(),
                m if m < 0 => format!("In media suoni {} ms in anticipo", -m),
                m => format!("In media suoni {m} ms in ritardo"),
            };
            g.text(&txt, cx, y + bh + 28.0, 19.0, 0.5, al(WHITE, 0.8), false);
            y += bh + 54.0;
            if ms.abs() > 7 && v.len() > 30 {
                let lab = if self.applied { "Correzione applicata".to_string() } else { format!("Correggi l'offset di {ms:+} ms") };
                if button(g, &c, Rect::new(cx - 190.0, y, 380.0, 46.0), &lab, rgb(70, 110, 230), 20.0) && !self.applied {
                    set.offset = (set.offset + med as f64).clamp(-0.3, 0.3);
                    self.applied = true;
                    dirty = true;
                }
            }
        }
        match self.place {
            Some(1) => g.text("NUOVO RECORD", cx, g.vh - 220.0, 28.0, 0.5, al(C_GOLD, 0.7 + 0.3 * (self.time * 5.0).sin()), true),
            Some(p) => g.text(&format!("Classifica personale: {p}°"), cx, g.vh - 220.0, 23.0, 0.5, al(WHITE, 0.7), false),
            None => g.text(if s.failed { "Game over: punteggio non salvato" } else { "Auto: punteggio non salvato" }, cx, g.vh - 220.0, 21.0, 0.5, al(WHITE, 0.5), false),
        }
        let mut go = ResultGo::Stay;
        if s.potg.is_some() && (button(g, &c, Rect::new(cx - 200.0, g.vh - 196.0, 400.0, 50.0), "Rivedi il Play of the Game (P)", rgb(200, 150, 40), 21.0) || is_key_pressed(KeyCode::P)) {
            go = ResultGo::Replay;
        }
        if button(g, &c, Rect::new(cx - 290.0, g.vh - 108.0, 280.0, 66.0), "Rigioca (R)", rgb(40, 150, 210), 27.0) || is_key_pressed(KeyCode::R) {
            go = ResultGo::Retry;
        }
        if button(g, &c, Rect::new(cx + 10.0, g.vh - 108.0, 280.0, 66.0), "Brani (INVIO)", rgb(220, 110, 50), 27.0)
            || is_key_pressed(KeyCode::Enter)
            || is_key_pressed(KeyCode::Escape)
        {
            go = ResultGo::Menu;
        }
        let post = Post {
            bloom: 0.55,
            vignette: 0.4,
            flash: if self.time > 0.75 { 0.5 * (-(self.time - 0.75) * 7.0).exp() * set.effects } else { 0.0 },
            ..Default::default()
        };
        (go, post, dirty)
    }
}

// ───────────────────────── impostazioni ─────────────────────────

pub enum SetGo {
    Stay,
    Back,
    Calibrate,
}

#[derive(Default)]
pub struct SettingsUi {
    time: f32,
    drag: Option<usize>,
    rebind: Option<(usize, usize)>,
}

const SIZES: [(i32, i32); 6] = [(600, 900), (800, 1200), (900, 1350), (1080, 1620), (1280, 720), (1600, 900)];

impl SettingsUi {
    pub fn frame(&mut self, g: &Gfx, set: &mut Settings, audio: &Audio) -> (SetGo, Post) {
        self.time += get_frame_time();
        backdrop(g, self.time, 0.2, C_BLUE);
        let c = click(g);
        let cx = g.vw / 2.0;
        let (l, r) = (cx - 350.0, cx + 350.0);
        g.text("IMPOSTAZIONI", cx, 92.0, 48.0, 0.5, WHITE, true);
        let mut go = SetGo::Stay;
        if !c.held {
            self.drag = None;
        }
        let mut y = 160.0;
        let step = 58.0;
        let mut slider = |i: usize, label: &str, v: f32, txt: String, y: f32| -> f32 {
            g.text(label, l, y, 24.0, 0.0, al(WHITE, 0.85), false);
            let b = Rect::new(l + 290.0, y - 14.0, 290.0, 10.0);
            let hot = Rect::new(b.x - 12.0, b.y - 16.0, b.w + 24.0, b.h + 32.0);
            if c.down && hot.contains(c.pos) {
                self.drag = Some(i);
            }
            let mut v = v;
            if self.drag == Some(i) {
                v = ((c.pos.x - b.x) / b.w).clamp(0.0, 1.0);
            }
            round_rect(b, 5.0, al(WHITE, 0.15));
            round_rect(Rect::new(b.x, b.y, (b.w * v).max(10.0), b.h), 5.0, C_MAGENTA);
            draw_circle(b.x + b.w * v, b.y + 5.0, 13.0, WHITE);
            g.text(&txt, r, y, 22.0, 1.0, C_GOLD, false);
            v
        };
        let m = slider(0, "Volume musica", set.music, format!("{:.0}%", set.music * 100.0), y);
        let s = slider(1, "Volume effetti", set.sfx, format!("{:.0}%", set.sfx * 100.0), y + step);
        if m != set.music || s != set.sfx {
            set.music = m;
            set.sfx = s;
            audio.volumes(m, s);
        }
        let v = slider(2, "Velocità note", ((set.speed - 0.5) / 2.0) as f32, format!("{:.2}x", set.speed), y + step * 2.0);
        set.speed = ((0.5 + v as f64 * 2.0) * 20.0).round() / 20.0;
        set.effects = slider(3, "Effetti (lampi, scosse)", set.effects, format!("{:.0}%", set.effects * 100.0), y + step * 3.0);
        let v = slider(4, "Offset audio", ((set.offset + 0.2) / 0.4) as f32, format!("{:+.0} ms", set.offset * 1000.0), y + step * 4.0);
        if self.drag == Some(4) {
            set.offset = ((v as f64 * 0.4 - 0.2) * 1000.0).round() / 1000.0;
        }
        y += step * 4.0 + 28.0;
        if button(g, &c, Rect::new(l + 290.0, y, 410.0, 46.0), "Calibrazione guidata dell'offset", rgb(40, 170, 120), 20.0) {
            go = SetGo::Calibrate;
        }
        y += 80.0;
        let row = |label: &str, val: &str, y: f32| -> bool {
            g.text(label, l, y, 24.0, 0.0, al(WHITE, 0.85), false);
            button(g, &c, Rect::new(r - 240.0, y - 32.0, 240.0, 46.0), val, rgb(100, 90, 200), 21.0)
        };
        if row("Brano ovattato quando sbagli", if set.muffle_on_miss { "Attivo" } else { "Spento" }, y) {
            set.muffle_on_miss = !set.muffle_on_miss;
        }
        if row("Schermo intero", if set.fullscreen { "Sì" } else { "No" }, y + 52.0) || is_key_pressed(KeyCode::F11) {
            set.fullscreen = !set.fullscreen;
            set_fullscreen(set.fullscreen);
        }
        if row("Dimensione finestra", &format!("{} x {}", set.window_w, set.window_h), y + 104.0) && !set.fullscreen {
            let i = SIZES.iter().position(|s| *s == (set.window_w, set.window_h)).map(|i| (i + 1) % SIZES.len()).unwrap_or(0);
            (set.window_w, set.window_h) = SIZES[i];
            request_new_screen_size(set.window_w as f32, set.window_h as f32);
        }
        if row("VSync (dal prossimo avvio)", if set.vsync { "Attivo" } else { "Spento" }, y + 156.0) {
            set.vsync = !set.vsync;
        }
        y += 212.0;

        // ── tasti ──
        g.text("Tasti: clicca una casella e premi il tasto nuovo", cx, y, 20.0, 0.5, al(WHITE, 0.6), false);
        y += 20.0;
        let rows = [(2usize, "Easy, 2 Fingers"), (3, "Normal"), (4, "Hard, Insane, Expert"), (1, "1 Finger"), (5, "1 Finger x2"), (6, "2 Fingers x2")];
        for (q, (n, lab)) in rows.iter().enumerate() {
            let ry = y + q as f32 * 54.0;
            g.text(lab, l, ry + 34.0, 21.0, 0.0, al(WHITE, 0.85), false);
            let cnt = set.keys(*n).len();
            for i in 0..cnt {
                let rc = Rect::new(r - (cnt - i) as f32 * 104.0 + 8.0, ry + 4.0, 96.0, 46.0);
                let wait = self.rebind == Some((*n, i));
                let name = if wait { "...".to_string() } else { set.keys(*n)[i].clone() };
                // colore = pulsante a cui il tasto appartiene
                let col = match n {
                    5 => crate::game::lane_color(0, 1),
                    6 => crate::game::lane_color(i / 2, 2),
                    _ => crate::game::lane_color(i, *n),
                };
                if button(g, &c, rc, &name, if wait { C_GOLD } else { col }, 21.0) {
                    self.rebind = Some((*n, i));
                }
            }
        }
        if let Some((n, i)) = self.rebind {
            if is_key_pressed(KeyCode::Escape) {
                self.rebind = None;
                return (SetGo::Stay, Post { bloom: 0.4, vignette: 0.35, ..Default::default() });
            }
            if let Some(k) = KEYS.iter().find(|k| is_key_pressed(k.1)) {
                let v = set.keys_mut(n);
                // se il tasto era già usato in questa riga, i due si scambiano
                if let Some(j) = v.iter().position(|x| x == k.0) {
                    v.swap(i, j);
                } else {
                    v[i] = k.0.to_string();
                }
                self.rebind = None;
            }
        }
        if button(g, &c, Rect::new(cx - 170.0, g.vh - 92.0, 340.0, 62.0), "Salva e torna (ESC)", rgb(150, 70, 190), 24.0) || is_key_pressed(KeyCode::Escape) {
            go = SetGo::Back;
        }
        (go, Post { bloom: 0.4, vignette: 0.35, ..Default::default() })
    }
}

// ───────────────────────── calibrazione ─────────────────────────

pub struct Calibration {
    track: Arc<Track>,
    clock: GameClock,
    taps: Vec<f64>,
    flash: f32,
    time: f32,
}

const CLICK: f64 = 0.5;

impl Calibration {
    pub fn new(audio: &mut Audio, input: &mut Input) -> Calibration {
        let sr = 48000u32;
        let mut f = vec![[0.0f32; 2]; sr as usize * 90];
        let mut t = 1.0;
        while t < 89.0 {
            let s = (t * sr as f64) as usize;
            for i in 0..1800 {
                let x = i as f32 / sr as f32;
                let v = (x * 1300.0 * std::f32::consts::TAU).sin() * (-x * 70.0).exp() * 0.8;
                f[s + i] = [v, v];
            }
            t += CLICK;
        }
        let track = Arc::new(Track { sr, frames: f });
        audio.play(&track, 0.0, 0.01);
        let b: Vec<(usize, usize)> = ["F", "J", "SPACE"].iter().filter_map(|k| key_index(k)).map(|k| (k, 0)).collect();
        input.begin(&b);
        Calibration { track, clock: GameClock::new(0.0), taps: vec![], flash: 0.0, time: 0.0 }
    }

    fn result(&self) -> Option<f64> {
        if self.taps.len() < 8 {
            return None;
        }
        let mut v = self.taps[2..].to_vec(); // i primi due colpi servono a prendere il tempo
        v.sort_by(|a, b| a.total_cmp(b));
        Some((v[v.len() / 2] * 1000.0).round() / 1000.0)
    }

    /// `Some(None)` = annullata, `Some(Some(x))` = nuovo offset
    pub fn frame(&mut self, g: &Gfx, audio: &mut Audio, input: &mut Input) -> (Option<Option<f64>>, Post) {
        let dt = get_frame_time().min(0.05);
        self.time += dt;
        let t = self.clock.update(audio);
        if audio.ended() {
            audio.play(&self.track.clone(), 0.0, 0.01);
            self.clock.reset(0.0);
        }
        for e in input.poll() {
            if e.down {
                let te = self.clock.at(e.at);
                let d = te / CLICK;
                if te > 0.9 {
                    self.taps.push((d - d.round()) * CLICK);
                    self.flash = 1.0;
                }
            }
        }
        self.flash *= (-7.0 * dt).exp();
        let ph = (t / CLICK).rem_euclid(1.0) as f32;
        let p = if t > 0.9 { (-ph * 5.0).exp() } else { 0.0 };
        backdrop(g, self.time, p * 0.6, C_MAGENTA);
        let cx = g.vw / 2.0;
        g.text("CALIBRAZIONE", cx, 130.0, 46.0, 0.5, WHITE, true);
        g.text("Premi F, J o SPAZIO insieme a ogni click.", cx, 190.0, 24.0, 0.5, al(WHITE, 0.8), false);
        g.text("Segui l'orecchio, non lo schermo.", cx, 222.0, 24.0, 0.5, al(WHITE, 0.8), false);
        g.additive(|| g.glow_at(cx, 480.0, 190.0 + 160.0 * self.flash, al(mix(C_BLUE, C_GOLD, self.flash), 0.5 + 0.4 * self.flash)));
        draw_circle(cx, 480.0, 92.0 + 14.0 * self.flash, mix(rgb(52, 40, 96), C_GOLD, self.flash * 0.8));
        g.text(&self.taps.len().to_string(), cx, 500.0, 60.0, 0.5, WHITE, true);
        let bw = 560.0;
        draw_rectangle(cx - bw / 2.0, 690.0, bw, 4.0, al(WHITE, 0.25));
        draw_rectangle(cx - 1.0, 660.0, 2.0, 64.0, WHITE);
        for (i, o) in self.taps.iter().rev().take(24).enumerate() {
            let x = cx + (*o as f32 / 0.25).clamp(-1.0, 1.0) * bw / 2.0;
            draw_rectangle(x - 2.0, 670.0, 4.0, 44.0, al(C_GOLD, 1.0 - i as f32 / 26.0));
        }
        let mut out = None;
        match self.result() {
            Some(r) => {
                g.text(&format!("Offset: {:+.0} ms", r * 1000.0), cx, 800.0, 40.0, 0.5, C_GOLD, false);
                g.text("INVIO per applicare, oppure continua per maggiore precisione", cx, 842.0, 20.0, 0.5, al(WHITE, 0.7), false);
                if is_key_pressed(KeyCode::Enter) {
                    out = Some(Some(r));
                }
            }
            None => g.text(&format!("Ancora {} colpi", 8 - self.taps.len()), cx, 800.0, 30.0, 0.5, al(WHITE, 0.8), false),
        }
        g.text("ESC annulla", cx, 890.0, 18.0, 0.5, al(WHITE, 0.5), false);
        if is_key_pressed(KeyCode::Escape) {
            out = Some(None);
        }
        if out.is_some() {
            audio.stop(0.05);
            input.end();
        }
        (out, Post { bloom: 0.5, vignette: 0.4, ..Default::default() })
    }
}
