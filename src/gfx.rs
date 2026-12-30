//! Grafica di base: spazio virtuale, testo nitido, forme morbide e post-effetti
//! (bloom, aberrazione cromatica, onda d'urto, scossa, vignettatura).

use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation, PipelineParams};
use macroquad::prelude::*;

pub const VW_MIN: f32 = 800.0;
pub const VH_MIN: f32 = 1200.0;

#[derive(Clone, Copy)]
pub struct Post {
    pub aberration: f32,
    pub shake: Vec2,
    pub zoom: f32,
    pub flash: f32,
    pub desat: f32,
    pub vignette: f32,
    pub bloom: f32,
    /// centro in uv, raggio, forza
    pub shock: [f32; 4],
    pub tint: [f32; 4],
}

impl Default for Post {
    fn default() -> Self {
        Post {
            aberration: 0.0,
            shake: Vec2::ZERO,
            zoom: 1.0,
            flash: 0.0,
            desat: 0.0,
            vignette: 0.45,
            bloom: 0.9,
            shock: [0.5, 0.5, 0.0, 0.0],
            tint: [0.0; 4],
        }
    }
}

struct Targets {
    scene: RenderTarget,
    a: RenderTarget,
    b: RenderTarget,
    c: RenderTarget,
    d: RenderTarget,
    w: f32,
    h: f32,
}

pub struct Gfx {
    pub ui: Font,
    pub title: Font,
    pub glow: Texture2D,
    add: Material,
    bright: Material,
    blur: Material,
    post: Material,
    t: Option<Targets>,
    pub vw: f32,
    pub vh: f32,
    pub scale: f32,
}

const VS: &str = "#version 100
attribute vec3 position; attribute vec2 texcoord; attribute vec4 color0;
varying highp vec2 uv; varying lowp vec4 color;
uniform mat4 Model; uniform mat4 Projection;
void main(){ gl_Position = Projection * Model * vec4(position,1.0); color = color0/255.0; uv = texcoord; }";

const FS_PLAIN: &str = "#version 100
precision mediump float; varying highp vec2 uv; varying lowp vec4 color; uniform sampler2D Texture;
void main(){ gl_FragColor = color * texture2D(Texture, uv); }";

const FS_BRIGHT: &str = "#version 100
precision highp float; varying highp vec2 uv; varying lowp vec4 color; uniform sampler2D Texture; uniform vec2 px;
void main(){
  vec3 c = vec3(0.0);
  c += texture2D(Texture, uv+px*vec2(-1.0,-1.0)).rgb; c += texture2D(Texture, uv+px*vec2(1.0,-1.0)).rgb;
  c += texture2D(Texture, uv+px*vec2(-1.0,1.0)).rgb;  c += texture2D(Texture, uv+px*vec2(1.0,1.0)).rgb;
  c *= 0.25;
  float l = max(c.r, max(c.g, c.b));
  c *= smoothstep(0.32, 0.95, l);
  gl_FragColor = vec4(c, 1.0);
}";

const FS_BLUR: &str = "#version 100
precision highp float; varying highp vec2 uv; varying lowp vec4 color; uniform sampler2D Texture; uniform vec2 px;
void main(){
  vec3 c = texture2D(Texture, uv).rgb * 0.1964;
  c += (texture2D(Texture, uv+px*1.411).rgb + texture2D(Texture, uv-px*1.411).rgb) * 0.2969;
  c += (texture2D(Texture, uv+px*3.294).rgb + texture2D(Texture, uv-px*3.294).rgb) * 0.0945;
  c += (texture2D(Texture, uv+px*5.176).rgb + texture2D(Texture, uv-px*5.176).rgb) * 0.0104;
  gl_FragColor = vec4(c, 1.0);
}";

const FS_POST: &str = "#version 100
precision highp float; varying highp vec2 uv; varying lowp vec4 color;
uniform sampler2D Texture; uniform sampler2D Bloom1; uniform sampler2D Bloom2;
uniform vec4 fxa; uniform vec4 fxb; uniform vec4 shock; uniform vec4 tint; uniform float aspect;
vec2 mirror(vec2 p){ return 1.0 - abs(1.0 - abs(p)); }
void main(){
  vec2 p = uv;
  p = (p - 0.5) / fxa.w + 0.5 + fxa.yz;
  vec2 d = (uv - shock.xy) * vec2(aspect, 1.0);
  float r = length(d) + 0.0001;
  float w = exp(-pow((r - shock.z) * 9.0, 2.0)) * shock.w;
  p -= d / r * w * vec2(1.0/aspect, 1.0);
  vec2 ca = (uv - 0.5) * (fxa.x + w * 0.35);
  vec3 c;
  c.r = texture2D(Texture, mirror(p + ca)).r;
  c.g = texture2D(Texture, mirror(p)).g;
  c.b = texture2D(Texture, mirror(p - ca)).b;
  vec3 bl = texture2D(Bloom1, mirror(p)).rgb * 0.75 + texture2D(Bloom2, mirror(p)).rgb * 0.95;
  c += bl * fxb.w;
  c = mix(c, tint.rgb * dot(c, vec3(0.6)), tint.a);
  float g = dot(c, vec3(0.3, 0.55, 0.15));
  c = mix(c, vec3(g), fxb.y);
  vec2 v = uv - 0.5;
  c *= 1.0 - fxb.z * smoothstep(0.12, 0.62, dot(v, v) * 1.5);
  c += fxb.x * vec3(1.0, 0.95, 0.98);
  c = c / (1.0 + max(max(c.r, max(c.g, c.b)) - 1.0, 0.0) * 0.6);
  gl_FragColor = vec4(c, 1.0);
}";

fn mat(fs: &str, uniforms: Vec<UniformDesc>, textures: Vec<String>, add: bool) -> Material {
    let blend = add.then(|| BlendState::new(Equation::Add, BlendFactor::Value(BlendValue::SourceAlpha), BlendFactor::One));
    load_material(
        ShaderSource::Glsl { vertex: VS, fragment: fs },
        MaterialParams {
            pipeline_params: PipelineParams { color_blend: blend, ..Default::default() },
            uniforms,
            textures,
        },
    )
    .expect("shader")
}

impl Gfx {
    pub fn new() -> Gfx {
        let ui = load_ttf_font_from_bytes(include_bytes!("../assets/ui.ttf")).expect("font");
        let title = load_ttf_font_from_bytes(include_bytes!("../assets/title.ttf")).expect("font");
        let n = 128usize;
        let mut px = Vec::with_capacity(n * n * 4);
        for y in 0..n {
            for x in 0..n {
                let dx = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                let dy = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                let r = (dx * dx + dy * dy).sqrt().min(1.0);
                let a = (1.0 - r).powi(2) * (1.0 - r * 0.3);
                px.extend_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
            }
        }
        let glow = Texture2D::from_rgba8(n as u16, n as u16, &px);
        glow.set_filter(FilterMode::Linear);
        let u = |n: &str, t| UniformDesc::new(n, t);
        Gfx {
            ui,
            title,
            glow,
            add: mat(FS_PLAIN, vec![], vec![], true),
            bright: mat(FS_BRIGHT, vec![u("px", UniformType::Float2)], vec![], false),
            blur: mat(FS_BLUR, vec![u("px", UniformType::Float2)], vec![], false),
            post: mat(
                FS_POST,
                vec![
                    u("fxa", UniformType::Float4),
                    u("fxb", UniformType::Float4),
                    u("shock", UniformType::Float4),
                    u("tint", UniformType::Float4),
                    u("aspect", UniformType::Float1),
                ],
                vec!["Bloom1".into(), "Bloom2".into()],
                false,
            ),
            t: None,
            vw: VW_MIN,
            vh: VH_MIN,
            scale: 1.0,
        }
    }

    fn cam(rt: &RenderTarget, w: f32, h: f32) -> Camera2D {
        Camera2D {
            target: vec2(w / 2.0, h / 2.0),
            zoom: vec2(2.0 / w, 2.0 / h),
            render_target: Some(rt.clone()),
            ..Default::default()
        }
    }

    /// Prepara il fotogramma: da qui in poi si disegna in coordinate virtuali
    /// (almeno 800x1200, allargate per riempire la finestra senza bande nere).
    pub fn begin(&mut self, clear: Color) {
        let (w, h) = (physical_w().max(64.0), physical_h().max(64.0));
        let stale = self.t.as_ref().map(|t| t.w != w || t.h != h).unwrap_or(true);
        if stale {
            let rt = |k: f32| {
                let r = render_target(((w / k) as u32).max(8), ((h / k) as u32).max(8));
                r.texture.set_filter(FilterMode::Linear);
                r
            };
            let scene = render_target_msaa(w as u32, h as u32);
            scene.texture.set_filter(FilterMode::Linear);
            self.t = Some(Targets { scene, a: rt(3.0), b: rt(3.0), c: rt(9.0), d: rt(9.0), w, h });
        }
        self.scale = (w / VW_MIN).min(h / VH_MIN);
        self.vw = w / self.scale;
        self.vh = h / self.scale;
        set_camera(&Self::cam(&self.t.as_ref().unwrap().scene, self.vw, self.vh));
        clear_background(clear);
    }

    pub fn end(&self, p: &Post) {
        gl_use_default_material();
        let t = self.t.as_ref().unwrap();
        let pass = |src: &Texture2D, dst: &RenderTarget, m: &Material, px: Vec2| {
            set_camera(&Self::cam(dst, 1.0, 1.0));
            gl_use_material(m);
            m.set_uniform("px", px);
            draw_texture_ex(src, 0.0, 0.0, WHITE, DrawTextureParams { dest_size: Some(vec2(1.0, 1.0)), ..Default::default() });
            gl_use_default_material();
        };
        let q = |r: &RenderTarget| vec2(1.0 / r.texture.width(), 1.0 / r.texture.height());
        let (pa, pc) = (q(&t.a), q(&t.c));
        pass(&t.scene.texture, &t.a, &self.bright, vec2(1.0 / t.w, 1.0 / t.h));
        pass(&t.a.texture, &t.b, &self.blur, vec2(pa.x, 0.0));
        pass(&t.b.texture, &t.a, &self.blur, vec2(0.0, pa.y));
        pass(&t.a.texture, &t.c, &self.blur, vec2(pc.x, 0.0));
        pass(&t.c.texture, &t.d, &self.blur, vec2(0.0, pc.y));
        pass(&t.d.texture, &t.c, &self.blur, vec2(pc.x * 1.7, 0.0));
        pass(&t.c.texture, &t.d, &self.blur, vec2(0.0, pc.y * 1.7));
        set_default_camera();
        clear_background(BLACK);
        let m = &self.post;
        gl_use_material(m);
        m.set_uniform("fxa", [p.aberration, p.shake.x / self.vw, p.shake.y / self.vh, p.zoom]);
        m.set_uniform("fxb", [p.flash, p.desat, p.vignette, p.bloom]);
        m.set_uniform("shock", p.shock);
        m.set_uniform("tint", p.tint);
        m.set_uniform("aspect", t.w / t.h);
        m.set_texture("Bloom1", t.a.texture.clone());
        m.set_texture("Bloom2", t.d.texture.clone());
        draw_texture_ex(
            &t.scene.texture,
            0.0,
            0.0,
            WHITE,
            DrawTextureParams { dest_size: Some(vec2(screen_width(), screen_height())), ..Default::default() },
        );
        gl_use_default_material();
    }

    /// Disegna in somma di luce (bagliori, scintille).
    pub fn additive(&self, f: impl FnOnce()) {
        gl_use_material(&self.add);
        f();
        gl_use_default_material();
    }

    pub fn mouse(&self) -> Vec2 {
        let (x, y) = mouse_position();
        vec2(x / screen_width() * self.vw, y / screen_height() * self.vh)
    }

    pub fn glow_at(&self, x: f32, y: f32, r: f32, c: Color) {
        draw_texture_ex(&self.glow, x - r, y - r, c, DrawTextureParams { dest_size: Some(vec2(r * 2.0, r * 2.0)), ..Default::default() });
    }

    fn font(&self, title: bool) -> &Font {
        if title { &self.title } else { &self.ui }
    }

    pub fn width(&self, s: &str, size: f32, title: bool) -> f32 {
        let px = (size * self.scale).round().clamp(6.0, 400.0);
        measure_text(s, Some(self.font(title)), px as u16, size / px).width
    }

    /// `align`: 0 sinistra, 0.5 centro, 1 destra. `y` è la linea di base.
    pub fn text(&self, s: &str, x: f32, y: f32, size: f32, align: f32, c: Color, title: bool) {
        self.text_k(s, x, y, size, 1.0, align, c, title)
    }

    /// Come `text`, ma con un ingrandimento animabile senza rigenerare i caratteri.
    #[allow(clippy::too_many_arguments)]
    pub fn text_k(&self, s: &str, x: f32, y: f32, size: f32, k: f32, align: f32, c: Color, title: bool) {
        let px = (size * self.scale).round().clamp(6.0, 400.0);
        let f = self.font(title);
        let fs = size * k / px;
        let w = if align > 0.0 { measure_text(s, Some(f), px as u16, fs).width } else { 0.0 };
        draw_text_ex(s, x - w * align, y, TextParams { font: Some(f), font_size: px as u16, font_scale: fs, color: c, ..Default::default() });
    }

    /// Va a capo tra le parole per stare in `max`.
    pub fn wrap(&self, s: &str, size: f32, max: f32) -> Vec<String> {
        let mut out = vec![String::new()];
        for w in s.split_whitespace() {
            let cur = out.last_mut().unwrap();
            let t = if cur.is_empty() { w.to_string() } else { format!("{cur} {w}") };
            if cur.is_empty() || self.width(&t, size, false) <= max {
                *cur = t;
            } else {
                out.push(w.to_string());
            }
        }
        out
    }

    /// Accorcia con "…" il testo che non ci sta.
    pub fn fit(&self, s: &str, size: f32, max: f32) -> String {
        if self.width(s, size, false) <= max {
            return s.to_string();
        }
        let mut t: Vec<char> = s.chars().collect();
        while t.len() > 3 {
            t.pop();
            let r = t.iter().collect::<String>().trim_end().to_string() + "...";
            if self.width(&r, size, false) <= max {
                return r;
            }
        }
        s.to_string()
    }
}

fn physical_w() -> f32 {
    screen_width() * screen_dpi_scale()
}
fn physical_h() -> f32 {
    screen_height() * screen_dpi_scale()
}

pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba(r, g, b, 255)
}
pub fn al(c: Color, a: f32) -> Color {
    Color::new(c.r, c.g, c.b, a.clamp(0.0, 1.0))
}
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::new(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t)
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Quadrilatero con un colore per vertice.
pub fn quad(p: [Vec2; 4], c: [Color; 4]) {
    let v = |i: usize| Vertex::new(p[i].x, p[i].y, 0.0, 0.0, 0.0, c[i]);
    draw_mesh(&Mesh { vertices: vec![v(0), v(1), v(2), v(3)], indices: vec![0, 1, 2, 0, 2, 3], texture: None });
}

pub fn round_rect(r: Rect, rad: f32, c: Color) {
    let k = rad.min(r.w / 2.0).min(r.h / 2.0);
    // un unico poligono: nessuna sovrapposizione visibile con i colori trasparenti
    let mut v = vec![Vertex::new(r.x + r.w / 2.0, r.y + r.h / 2.0, 0.0, 0.0, 0.0, c)];
    let corners = [(r.x + r.w - k, r.y + k, -90.0f32), (r.x + r.w - k, r.y + r.h - k, 0.0), (r.x + k, r.y + r.h - k, 90.0), (r.x + k, r.y + k, 180.0)];
    for (cx, cy, a0) in corners {
        for i in 0..=8 {
            let a = (a0 + i as f32 * 11.25).to_radians();
            v.push(Vertex::new(cx + a.cos() * k, cy + a.sin() * k, 0.0, 0.0, 0.0, c));
        }
    }
    let n = v.len() as u16 - 1;
    let mut ix = Vec::with_capacity(n as usize * 3);
    for i in 0..n {
        ix.extend_from_slice(&[0, 1 + i, 1 + (i + 1) % n]);
    }
    draw_mesh(&Mesh { vertices: v, indices: ix, texture: None });
}

pub fn star(x: f32, y: f32, r: f32, c: Color) {
    let p = |i: i32| {
        let a = (i as f32 * 36.0 - 90.0).to_radians();
        let q = if i % 2 == 0 { r } else { r * 0.45 };
        vec2(x + a.cos() * q, y + a.sin() * q)
    };
    for i in 0..10 {
        draw_triangle(vec2(x, y), p(i), p(i + 1), c);
    }
}
