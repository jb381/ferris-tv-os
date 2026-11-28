use crate::catalog::{CatalogEntry, RgbaIcon};
use crate::gles::*;
use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::ffi::{c_void, CString};

pub const WIDTH: f32 = 1920.0;
pub const HEIGHT: f32 = 1080.0;
pub const CATALOG_COLS: usize = 2;

static FERRIS_PNG_BYTES: &[u8] = include_bytes!("../../assets/ferris.png");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FocusZone {
    TopBar(usize), // 0 = + Add Repo, 1 = Refresh
    Catalog(usize),
}

#[derive(Clone, Copy)]
pub struct FocusRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

impl FocusRect {
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self {
            x: a.x + (b.x - a.x) * t,
            y: a.y + (b.y - a.y) * t,
            w: a.w + (b.w - a.w) * t,
            h: a.h + (b.h - a.h) * t,
            radius: a.radius + (b.radius - a.radius) * t,
        }
    }
}

#[derive(Clone)]
pub struct DownloadProgress {
    pub entry_id: String,
    pub stage: String,
    pub fraction: f32,
}

#[derive(Clone)]
pub enum AppAction {
    Open(String),
    Install(usize),
    Uninstall(String),
    AppInfo(String),
    RemoveRepo(usize),
}

pub struct AppActionOption {
    pub label: String,
    pub destructive: bool,
    pub action: AppAction,
}

pub struct AppActionModal {
    pub title: String,
    pub subtitle: String,
    pub options: Vec<AppActionOption>,
    pub selected: usize,
}

pub const KB_ROWS: [&[&str]; 4] = [
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "_"],
    &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p", "/", "."],
    &[
        "a", "s", "d", "f", "g", "h", "j", "k", "l", "DEL", "CLR", "",
    ],
    &[
        "z", "x", "c", "v", "b", "n", "m", "ADD", "CANCEL", "", "", "",
    ],
];

pub struct AddRepoModal {
    pub input: String,
    pub error: Option<&'static str>,
    pub row: usize,
    pub col: usize,
}

pub fn focus_rect_for(focus: FocusZone, scroll_row: usize) -> FocusRect {
    match focus {
        FocusZone::TopBar(idx) => {
            let x = if idx == 0 { 1348.0 } else { 1612.0 };
            FocusRect {
                x,
                y: 66.0,
                w: if idx == 0 { 244.0 } else { 212.0 },
                h: 48.0,
                radius: 24.0,
            }
        }
        FocusZone::Catalog(idx) => {
            let row = idx / CATALOG_COLS;
            let col = idx % CATALOG_COLS;
            let vis_row = row.saturating_sub(scroll_row);
            let gap_x = 28.0;
            let gap_y = 24.0;
            let card_w = (WIDTH - 192.0 - gap_x) * 0.5;
            let card_h = 164.0;
            FocusRect {
                x: 96.0 + col as f32 * (card_w + gap_x),
                y: 196.0 + vis_row as f32 * (card_h + gap_y),
                w: card_w,
                h: card_h,
                radius: 22.0,
            }
        }
    }
}

fn load_system_font(paths: &[&str]) -> Option<Font> {
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                return Some(font);
            }
        }
    }
    None
}

/// Generates a crisp 48x48 anti-aliased white checkmark texture in pure Rust.
fn build_checkmark_texture() -> GLuint {
    let s = 48usize;
    let mut data = vec![0u8; s * s * 4];
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let pax = px - ax;
        let pay = py - ay;
        let bax = bx - ax;
        let bay = by - ay;
        let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
        let dx = pax - bax * h;
        let dy = pay - bay * h;
        (dx * dx + dy * dy).sqrt()
    };
    for y in 0..s {
        for x in 0..s {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d1 = seg(px, py, 12.0, 25.0, 20.5, 33.5);
            let d2 = seg(px, py, 20.5, 33.5, 36.5, 15.5);
            let d = d1.min(d2);
            let a = (1.0 - ((d - 2.6) / 1.4).clamp(0.0, 1.0)) * 255.0;
            let idx = (y * s + x) * 4;
            data[idx] = 255;
            data[idx + 1] = 255;
            data[idx + 2] = 255;
            data[idx + 3] = a as u8;
        }
    }
    upload_rgba_texture(s as u32, s as u32, &data)
}

const VERT_SRC: &str = r#"
attribute vec2 a_pos;
uniform vec4 u_rect;
uniform vec2 u_screen;
varying vec2 v_uv;
varying vec2 v_px;
void main() {
    v_uv = a_pos;
    v_px = a_pos * u_rect.zw;
    vec2 px = u_rect.xy + v_px;
    vec2 ndc = (px / u_screen) * 2.0 - 1.0;
    gl_Position = vec4(ndc.x, -ndc.y, 0.0, 1.0);
}
"#;

const BG_FRAG_SRC: &str = r#"
precision mediump float;
varying vec2 v_px;
void main() {
    float t = clamp(v_px.y / 1080.0, 0.0, 1.0);
    vec3 top = vec3(0.055, 0.060, 0.075);
    vec3 bot = vec3(0.032, 0.035, 0.044);
    gl_FragColor = vec4(mix(top, bot, t), 1.0);
}
"#;

const RECT_FRAG_SRC: &str = r#"
precision mediump float;
varying vec2 v_px;
uniform vec2 u_size;
uniform float u_radius;
uniform float u_border;
uniform vec4 u_fill;
uniform vec4 u_stroke;

float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    vec2 p = v_px - u_size * 0.5;
    float d = sdRoundBox(p, u_size * 0.5, u_radius);
    float outer_a = 1.0 - smoothstep(-0.75, 0.75, d);
    if (outer_a <= 0.001) discard;
    vec4 col = u_fill;
    if (u_border > 0.0) {
        float inner_mask = 1.0 - smoothstep(-0.75, 0.75, d + u_border);
        col = mix(u_stroke, u_fill, inner_mask);
    }
    gl_FragColor = vec4(col.rgb, col.a * outer_a);
}
"#;

const TEX_FRAG_SRC: &str = r#"
precision mediump float;
varying vec2 v_uv;
varying vec2 v_px;
uniform sampler2D u_tex;
uniform vec2 u_size;
uniform float u_radius;
uniform vec4 u_tint;

float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    float mask = 1.0;
    if (u_radius > 0.0) {
        vec2 p = v_px - u_size * 0.5;
        float d = sdRoundBox(p, u_size * 0.5, u_radius);
        mask = 1.0 - smoothstep(-0.75, 0.75, d);
        if (mask <= 0.001) discard;
    }
    vec4 t = texture2D(u_tex, v_uv);
    gl_FragColor = vec4(t.rgb * u_tint.rgb, t.a * u_tint.a * mask);
}
"#;

struct TextTex {
    used: u64,
    tex: GLuint,
    w: f32,
    h: f32,
}

struct RectProg {
    prog: GLuint,
    u_rect: GLint,
    u_screen: GLint,
    u_size: GLint,
    u_radius: GLint,
    u_border: GLint,
    u_fill: GLint,
    u_stroke: GLint,
}

struct TexProg {
    prog: GLuint,
    u_rect: GLint,
    u_screen: GLint,
    u_tex: GLint,
    u_size: GLint,
    u_radius: GLint,
    u_tint: GLint,
}

struct BgProg {
    prog: GLuint,
    u_rect: GLint,
    u_screen: GLint,
}

const QUAD_VERTS: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];

pub struct StoreRenderer {
    display: EGLDisplay,
    config: EGLConfig,
    context: EGLContext,
    surface: EGLSurface,
    surface_w: i32,
    surface_h: i32,
    bg_prog: BgProg,
    rect_prog: RectProg,
    tex_prog: TexProg,
    font_reg: Font,
    font_bold: Font,
    ferris_tex: Option<(GLuint, f32, f32)>,
    check_tex: GLuint,
    repo_icons: HashMap<String, GLuint>,
    text_use: u64,
    text_cache: HashMap<(bool, u16, String), TextTex>,
}

fn compile_shader(ty: GLenum, src: &str) -> GLuint {
    unsafe {
        let s = glCreateShader(ty);
        let cstr = CString::new(src).unwrap();
        let ptr = cstr.as_ptr();
        glShaderSource(s, 1, &ptr, std::ptr::null());
        glCompileShader(s);
        let mut ok = 0;
        glGetShaderiv(s, GL_COMPILE_STATUS, &mut ok);
        if ok == 0 {
            log_info("Shader compile failed!");
        }
        s
    }
}

fn link_program(vert_src: &str, frag_src: &str) -> GLuint {
    unsafe {
        let vs = compile_shader(GL_VERTEX_SHADER, vert_src);
        let fs = compile_shader(GL_FRAGMENT_SHADER, frag_src);
        let prog = glCreateProgram();
        glAttachShader(prog, vs);
        glAttachShader(prog, fs);
        let attr = CString::new("a_pos").unwrap();
        glBindAttribLocation(prog, 0, attr.as_ptr());
        glLinkProgram(prog);
        let mut ok = 0;
        glGetProgramiv(prog, GL_LINK_STATUS, &mut ok);
        if ok == 0 {
            log_info("Program link failed!");
        }
        glDeleteShader(vs);
        glDeleteShader(fs);
        prog
    }
}

fn uloc(prog: GLuint, name: &str) -> GLint {
    let c = CString::new(name).unwrap();
    unsafe { glGetUniformLocation(prog, c.as_ptr()) }
}

fn upload_rgba_texture(w: u32, h: u32, data: &[u8]) -> GLuint {
    upload_texture(w, h, GL_RGBA, data)
}

fn upload_texture(w: u32, h: u32, format: GLenum, data: &[u8]) -> GLuint {
    unsafe {
        let mut tex: GLuint = 0;
        glGenTextures(1, &mut tex);
        glBindTexture(GL_TEXTURE_2D, tex);
        glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        glTexImage2D(
            GL_TEXTURE_2D,
            0,
            format as GLint,
            w as GLsizei,
            h as GLsizei,
            0,
            format,
            GL_UNSIGNED_BYTE,
            data.as_ptr() as *const c_void,
        );
        tex
    }
}

fn decode_embedded_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Some((info.width, info.height, raw.to_vec())),
        _ => None,
    }
}

impl StoreRenderer {
    pub fn new(win_ptr: EGLNativeWindowType, win_w: i32, win_h: i32) -> Option<Self> {
        let font_reg = load_system_font(&[
            "/system/fonts/Roboto-Regular.ttf",
            "/system/fonts/NotoSans-Regular.ttf",
            "/system/fonts/DroidSans.ttf",
        ])?;
        let font_bold = load_system_font(&[
            "/system/fonts/Roboto-Bold.ttf",
            "/system/fonts/Roboto-Medium.ttf",
            "/system/fonts/Roboto-Regular.ttf",
        ])?;

        unsafe {
            let display = eglGetDisplay(EGL_DEFAULT_DISPLAY);
            if display == EGL_NO_DISPLAY {
                return None;
            }
            let mut maj = 0;
            let mut min = 0;
            if eglInitialize(display, &mut maj, &mut min) == 0 {
                return None;
            }
            let attribs = [
                EGL_SURFACE_TYPE,
                EGL_WINDOW_BIT,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES2_BIT,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_ALPHA_SIZE,
                8,
                EGL_NONE,
            ];
            let mut config: EGLConfig = std::ptr::null_mut();
            let mut num_cfg = 0;
            if eglChooseConfig(display, attribs.as_ptr(), &mut config, 1, &mut num_cfg) == 0
                || num_cfg == 0
            {
                eglTerminate(display);
                return None;
            }
            let ctx_attribs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
            let context = eglCreateContext(display, config, EGL_NO_CONTEXT, ctx_attribs.as_ptr());
            if context == EGL_NO_CONTEXT {
                eglTerminate(display);
                return None;
            }
            let surface = eglCreateWindowSurface(display, config, win_ptr, std::ptr::null());
            if surface == EGL_NO_SURFACE {
                eglDestroyContext(display, context);
                eglTerminate(display);
                return None;
            }
            if eglMakeCurrent(display, surface, surface, context) == 0 {
                eglDestroySurface(display, surface);
                eglDestroyContext(display, context);
                eglTerminate(display);
                return None;
            }
            eglSwapInterval(display, 1);

            glEnable(GL_BLEND);
            glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            glEnableVertexAttribArray(0);
            glVertexAttribPointer(0, 2, GL_FLOAT, 0, 0, QUAD_VERTS.as_ptr() as *const c_void);

            let bg_p = link_program(VERT_SRC, BG_FRAG_SRC);
            let rect_p = link_program(VERT_SRC, RECT_FRAG_SRC);
            let tex_p = link_program(VERT_SRC, TEX_FRAG_SRC);

            if [bg_p, rect_p, tex_p].contains(&0) {
                eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
                eglDestroySurface(display, surface);
                eglDestroyContext(display, context);
                eglTerminate(display);
                return None;
            }
            let ferris_tex = decode_embedded_png(FERRIS_PNG_BYTES)
                .map(|(w, h, rgba)| (upload_rgba_texture(w, h, &rgba), w as f32, h as f32));
            let check_tex = build_checkmark_texture();

            Some(Self {
                display,
                config,
                context,
                surface,
                surface_w: win_w.max(1),
                surface_h: win_h.max(1),
                bg_prog: BgProg {
                    prog: bg_p,
                    u_rect: uloc(bg_p, "u_rect"),
                    u_screen: uloc(bg_p, "u_screen"),
                },
                rect_prog: RectProg {
                    prog: rect_p,
                    u_rect: uloc(rect_p, "u_rect"),
                    u_screen: uloc(rect_p, "u_screen"),
                    u_size: uloc(rect_p, "u_size"),
                    u_radius: uloc(rect_p, "u_radius"),
                    u_border: uloc(rect_p, "u_border"),
                    u_fill: uloc(rect_p, "u_fill"),
                    u_stroke: uloc(rect_p, "u_stroke"),
                },
                tex_prog: TexProg {
                    prog: tex_p,
                    u_rect: uloc(tex_p, "u_rect"),
                    u_screen: uloc(tex_p, "u_screen"),
                    u_tex: uloc(tex_p, "u_tex"),
                    u_size: uloc(tex_p, "u_size"),
                    u_radius: uloc(tex_p, "u_radius"),
                    u_tint: uloc(tex_p, "u_tint"),
                },
                font_reg,
                font_bold,
                ferris_tex,
                check_tex,
                repo_icons: HashMap::new(),
                text_use: 0,
                text_cache: HashMap::with_capacity(140),
            })
        }
    }

    pub fn upload_repo_icon(&mut self, entry_id: String, icon: RgbaIcon) {
        let tex = upload_rgba_texture(icon.width, icon.height, &icon.data);
        if let Some(old) = self.repo_icons.insert(entry_id, tex) {
            unsafe {
                glDeleteTextures(1, &old);
            }
        }
    }

    pub fn remove_icon(&mut self, entry_id: &str) {
        if let Some(texture) = self.repo_icons.remove(entry_id) {
            unsafe {
                glDeleteTextures(1, &texture);
            }
        }
    }

    pub fn has_icon(&self, entry_id: &str) -> bool {
        self.repo_icons.contains_key(entry_id)
    }

    pub fn rebind_window(&mut self, win_ptr: EGLNativeWindowType, win_w: i32, win_h: i32) -> bool {
        unsafe {
            eglMakeCurrent(self.display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
            if self.surface != EGL_NO_SURFACE {
                eglDestroySurface(self.display, self.surface);
                self.surface = EGL_NO_SURFACE;
            }
            let surface =
                eglCreateWindowSurface(self.display, self.config, win_ptr, std::ptr::null());
            if surface == EGL_NO_SURFACE {
                return false;
            }
            if eglMakeCurrent(self.display, surface, surface, self.context) == 0 {
                eglDestroySurface(self.display, surface);
                return false;
            }
            eglSwapInterval(self.display, 1);
            self.surface = surface;
            self.surface_w = win_w.max(1);
            self.surface_h = win_h.max(1);
            true
        }
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        self.surface_w = width.max(1);
        self.surface_h = height.max(1);
    }

    pub fn detach_window(&mut self) {
        unsafe {
            eglMakeCurrent(self.display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
            if self.surface != EGL_NO_SURFACE {
                eglDestroySurface(self.display, self.surface);
                self.surface = EGL_NO_SURFACE;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        abi_label: &str,
        catalog: &[CatalogEntry],
        focus: FocusZone,
        scroll_row: usize,
        glide_rect: FocusRect,
        progress: Option<&DownloadProgress>,
        status_msg: &str,
        add_modal: Option<&AddRepoModal>,
        action_modal: Option<&AppActionModal>,
    ) -> Result<(), EGLint> {
        let modal_open = add_modal.is_some() || action_modal.is_some();
        if self.surface == EGL_NO_SURFACE {
            return Err(0x300D); // EGL_BAD_SURFACE
        }
        unsafe {
            glViewport(0, 0, self.surface_w, self.surface_h);
            glClearColor(0.032, 0.035, 0.044, 1.0);
            glClear(GL_COLOR_BUFFER_BIT);
            glEnableVertexAttribArray(0);
            glVertexAttribPointer(0, 2, GL_FLOAT, 0, 0, QUAD_VERTS.as_ptr() as *const c_void);
            glDisable(GL_BLEND);
            glUseProgram(self.bg_prog.prog);
            glUniform4f(self.bg_prog.u_rect, 0.0, 0.0, WIDTH, HEIGHT);
            glUniform2f(self.bg_prog.u_screen, WIDTH, HEIGHT);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
            glEnable(GL_BLEND);
        }

        // Clean editorial header (no pill clutter)
        let left_x = 96.0;
        let top_y = 66.0;
        let title_x = if let Some((ftex, fw, fh)) = self.ferris_tex {
            let icon_w = 50.0;
            let icon_h = icon_w * (fh / fw);
            self.draw_tex(
                ftex,
                left_x,
                top_y + (48.0 - icon_h) * 0.5,
                icon_w,
                icon_h,
                0.0,
                [1.0; 4],
            );
            left_x + icon_w + 16.0
        } else {
            left_x
        };

        self.draw_text(
            "Apps",
            title_x,
            top_y - 2.0,
            34.0,
            true,
            [0.98, 0.98, 0.99, 1.0],
        );

        let installed_count = catalog
            .iter()
            .filter(|c| c.installed_version.is_some())
            .count();
        let meta = format!(
            "GitHub Releases  ·  {}  ·  {} installed",
            abi_label, installed_count
        );
        self.draw_text(
            &meta,
            title_x,
            top_y + 40.0,
            17.5,
            false,
            [0.50, 0.54, 0.62, 1.0],
        );

        // Right-aligned quiet top action pills (only crisp white when focused)
        let top_btns = [("+ Add Repo", 1348.0, 244.0), ("Refresh", 1612.0, 212.0)];
        for (i, (lbl, bx, bw)) in top_btns.iter().enumerate() {
            let focused = focus == FocusZone::TopBar(i) && !modal_open;
            let fill = if focused {
                [0.96, 0.97, 0.99, 1.0]
            } else {
                [0.11, 0.12, 0.15, 1.0]
            };
            let tcol = if focused {
                [0.05, 0.06, 0.08, 1.0]
            } else {
                [0.78, 0.81, 0.87, 1.0]
            };
            self.draw_rect(*bx, 66.0, *bw, 48.0, 24.0, 0.0, fill, [0.0; 4]);
            let (lt, lw, lh) = self.get_or_build_text(lbl, 20.0, true);
            self.draw_tex(
                lt,
                *bx + (*bw - lw) * 0.5,
                66.0 + (48.0 - lh) * 0.5,
                lw,
                lh,
                0.0,
                tcol,
            );
        }

        // Hairline divider
        self.draw_rect(
            96.0,
            152.0,
            WIDTH - 192.0,
            1.0,
            0.0,
            0.0,
            [0.14, 0.16, 0.20, 1.0],
            [0.0; 4],
        );

        // 2-column spacious tvOS-style App Store cards (4 visible rows)
        let gap_x = 28.0;
        let gap_y = 24.0;
        let card_w = (WIDTH - 192.0 - gap_x) * 0.5;
        let card_h = 164.0;

        for (idx, item) in catalog.iter().enumerate() {
            let row = idx / CATALOG_COLS;
            let col = idx % CATALOG_COLS;
            if row < scroll_row || row >= scroll_row + 4 {
                continue;
            }
            let vis_row = row - scroll_row;
            let x = 96.0 + col as f32 * (card_w + gap_x);
            let y = 196.0 + vis_row as f32 * (card_h + gap_y);
            let focused = focus == FocusZone::Catalog(idx) && !modal_open;
            let is_installed = item.installed_version.is_some();
            let is_up_to_date = item.is_up_to_date();

            // Clean borderless elevated card surface (subtle emerald tint for installed apps!)
            let card_bg = match (focused, is_installed) {
                (true, true) => [0.10, 0.17, 0.14, 1.0],
                (true, false) => [0.135, 0.145, 0.185, 1.0],
                (false, true) => [0.078, 0.125, 0.105, 1.0],
                (false, false) => [0.088, 0.094, 0.118, 1.0],
            };
            self.draw_rect(x, y, card_w, card_h, 22.0, 0.0, card_bg, [0.0; 4]);

            // 96x96 rounded app artwork on left
            let ix = x + 28.0;
            let iy = y + (card_h - 96.0) * 0.5;
            self.draw_rect(
                ix,
                iy,
                96.0,
                96.0,
                22.0,
                0.0,
                [0.13, 0.14, 0.18, 1.0],
                [0.0; 4],
            );

            if item.use_ferris_icon {
                if let Some((ftex, fw, fh)) = self.ferris_tex {
                    let w = 74.0;
                    let h = w * (fh / fw);
                    self.draw_tex(
                        ftex,
                        ix + (96.0 - w) * 0.5,
                        iy + (96.0 - h) * 0.5,
                        w,
                        h,
                        0.0,
                        [1.0; 4],
                    );
                }
            } else if let Some(&tex) = self.repo_icons.get(&item.id) {
                self.draw_tex(tex, ix, iy, 96.0, 96.0, 22.0, [1.0; 4]);
            } else {
                // Clean letter monogram while icon loads
                let ch: String = item
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "?".into());
                let (mt, mw, mh) = self.get_or_build_text(&ch, 40.0, true);
                self.draw_tex(
                    mt,
                    ix + (96.0 - mw) * 0.5,
                    iy + (96.0 - mh) * 0.5,
                    mw,
                    mh,
                    0.0,
                    [0.65, 0.70, 0.80, 1.0],
                );
            }

            // Unmistakable solid emerald checkmark badge on corner of installed app icon!
            if is_installed {
                let bx = ix + 68.0;
                let by = iy + 68.0;
                // Dark cutout ring around badge for separation
                self.draw_rect(bx - 3.0, by - 3.0, 38.0, 38.0, 19.0, 0.0, card_bg, [0.0; 4]);
                self.draw_rect(
                    bx,
                    by,
                    32.0,
                    32.0,
                    16.0,
                    0.0,
                    [0.16, 0.82, 0.52, 1.0],
                    [0.0; 4],
                );
                self.draw_tex(
                    self.check_tex,
                    bx + 3.0,
                    by + 3.0,
                    26.0,
                    26.0,
                    0.0,
                    [0.02, 0.14, 0.08, 1.0],
                );
            }

            // Center text block
            let tx = ix + 122.0;
            self.draw_text(
                &truncate(&item.name, 22),
                tx,
                y + 30.0,
                27.0,
                true,
                [0.98, 0.99, 1.0, 1.0],
            );

            if let Some(p) = progress.filter(|p| p.entry_id == item.id) {
                self.draw_text(
                    &truncate(&p.stage, 44),
                    tx,
                    y + 72.0,
                    18.0,
                    false,
                    [0.98, 0.62, 0.34, 1.0],
                );
                let bar_w = card_w - (tx - x) - 32.0;
                self.draw_rect(
                    tx,
                    y + 110.0,
                    bar_w,
                    8.0,
                    4.0,
                    0.0,
                    [0.18, 0.21, 0.27, 1.0],
                    [0.0; 4],
                );
                let fill_w = (bar_w * p.fraction.clamp(0.06, 1.0)).max(14.0);
                self.draw_rect(
                    tx,
                    y + 110.0,
                    fill_w,
                    8.0,
                    4.0,
                    0.0,
                    [0.97, 0.35, 0.08, 1.0],
                    [0.0; 4],
                );
            } else {
                self.draw_text(
                    &truncate(&item.description, 46),
                    tx,
                    y + 68.0,
                    18.5,
                    false,
                    [0.64, 0.68, 0.76, 1.0],
                );
                let sub = if let Some(ref inst) = item.installed_version {
                    if !is_up_to_date {
                        format!(
                            "Installed v{}  ·  Latest {}",
                            inst.trim_start_matches('v'),
                            item.latest_tag().unwrap_or("")
                        )
                    } else {
                        format!("{}  ·  v{}", item.repo, inst.trim_start_matches('v'))
                    }
                } else if item.apk_size() > 0 {
                    format!(
                        "{}  ·  {:.1} MB",
                        item.repo,
                        item.apk_size() as f64 / (1024.0 * 1024.0)
                    )
                } else {
                    item.repo.clone()
                };
                self.draw_text(
                    &truncate(&sub, 48),
                    tx,
                    y + 106.0,
                    16.0,
                    false,
                    [0.44, 0.49, 0.58, 1.0],
                );

                // Right-side bold action CTA pill (high contrast!)
                let btn_w = 152.0;
                let btn_h = 44.0;
                let btn_x = x + card_w - btn_w - 26.0;
                let btn_y = y + (card_h - btn_h) * 0.5 - 10.0;

                if is_installed && is_up_to_date {
                    // Solid vivid emerald INSTALLED pill — unmistakable from across the room!
                    self.draw_rect(
                        btn_x,
                        btn_y,
                        btn_w,
                        btn_h,
                        22.0,
                        0.0,
                        [0.18, 0.83, 0.55, 1.0],
                        [0.0; 4],
                    );
                    let (bt, bw, bh) = self.get_or_build_text("INSTALLED", 16.5, true);
                    self.draw_tex(
                        bt,
                        btn_x + (btn_w - bw) * 0.5,
                        btn_y + (btn_h - bh) * 0.5,
                        bw,
                        bh,
                        0.0,
                        [0.02, 0.14, 0.08, 1.0],
                    );
                    let ver = format!(
                        "v{}",
                        item.installed_version
                            .as_deref()
                            .unwrap_or("")
                            .trim_start_matches('v')
                    );
                    let (vt, vw, vh) = self.get_or_build_text(&ver, 15.0, false);
                    self.draw_tex(
                        vt,
                        btn_x + (btn_w - vw) * 0.5,
                        btn_y + btn_h + 10.0,
                        vw,
                        vh,
                        0.0,
                        [0.42, 0.80, 0.62, 1.0],
                    );
                } else if is_installed {
                    // Solid Rust-orange UPDATE pill
                    self.draw_rect(
                        btn_x,
                        btn_y,
                        btn_w,
                        btn_h,
                        22.0,
                        0.0,
                        [0.95, 0.36, 0.08, 1.0],
                        [0.0; 4],
                    );
                    let (bt, bw, bh) = self.get_or_build_text("UPDATE", 17.5, true);
                    self.draw_tex(
                        bt,
                        btn_x + (btn_w - bw) * 0.5,
                        btn_y + (btn_h - bh) * 0.5,
                        bw,
                        bh,
                        0.0,
                        [1.0, 1.0, 1.0, 1.0],
                    );
                    if let Some(lat) = item.latest_tag() {
                        let (vt, vw, vh) = self.get_or_build_text(&truncate(lat, 12), 15.0, false);
                        self.draw_tex(
                            vt,
                            btn_x + (btn_w - vw) * 0.5,
                            btn_y + btn_h + 10.0,
                            vw,
                            vh,
                            0.0,
                            [0.96, 0.65, 0.45, 1.0],
                        );
                    }
                } else {
                    // Apple tvOS-style GET button (solid white when focused!)
                    let (bfill, btext) = if focused {
                        ([0.98, 0.99, 1.0, 1.0], [0.05, 0.06, 0.08, 1.0])
                    } else {
                        ([0.16, 0.18, 0.23, 1.0], [0.85, 0.88, 0.94, 1.0])
                    };
                    self.draw_rect(btn_x, btn_y, btn_w, btn_h, 22.0, 0.0, bfill, [0.0; 4]);
                    let (bt, bw, bh) = self.get_or_build_text("GET", 18.0, true);
                    self.draw_tex(
                        bt,
                        btn_x + (btn_w - bw) * 0.5,
                        btn_y + (btn_h - bh) * 0.5,
                        bw,
                        bh,
                        0.0,
                        btext,
                    );
                    if let Some(lat) = item.latest_tag() {
                        let (vt, vw, vh) = self.get_or_build_text(&truncate(lat, 12), 15.0, false);
                        self.draw_tex(
                            vt,
                            btn_x + (btn_w - vw) * 0.5,
                            btn_y + btn_h + 10.0,
                            vw,
                            vh,
                            0.0,
                            [0.46, 0.51, 0.60, 1.0],
                        );
                    }
                }
            }
        }

        // Gliding 60 FPS focus ring ONLY on catalog cards (top buttons already invert to solid white!)
        if !modal_open && matches!(focus, FocusZone::Catalog(_)) {
            self.draw_rect(
                glide_rect.x - 6.0,
                glide_rect.y - 6.0,
                glide_rect.w + 12.0,
                glide_rect.h + 12.0,
                glide_rect.radius + 4.0,
                0.0,
                [1.0, 1.0, 1.0, 0.09],
                [0.0; 4],
            );
            self.draw_rect(
                glide_rect.x,
                glide_rect.y,
                glide_rect.w,
                glide_rect.h,
                glide_rect.radius,
                3.2,
                [0.0; 4],
                [0.98, 0.99, 1.0, 1.0],
            );
        }

        // Subtle right-edge scroll indicator when >4 rows (>8 apps) exist
        let total_rows = catalog.len().div_ceil(CATALOG_COLS);
        if total_rows > 4 {
            let track_x = WIDTH - 48.0;
            let track_y = 204.0;
            let track_h = 4.0 * 164.0 + 3.0 * 24.0 - 16.0;
            self.draw_rect(
                track_x,
                track_y,
                6.0,
                track_h,
                3.0,
                0.0,
                [0.14, 0.16, 0.21, 1.0],
                [0.0; 4],
            );
            let thumb_h = (track_h * (4.0 / total_rows as f32)).max(64.0);
            let max_scroll = (total_rows - 4) as f32;
            let frac = (scroll_row as f32 / max_scroll).clamp(0.0, 1.0);
            let thumb_y = track_y + frac * (track_h - thumb_h);
            self.draw_rect(
                track_x,
                thumb_y,
                6.0,
                thumb_h,
                3.0,
                0.0,
                [0.86, 0.89, 0.96, 0.85],
                [0.0; 4],
            );
        }

        // Clean minimal footer
        self.draw_rect(
            96.0,
            976.0,
            WIDTH - 192.0,
            1.0,
            0.0,
            0.0,
            [0.13, 0.15, 0.19, 1.0],
            [0.0; 4],
        );
        self.draw_text(
            &truncate(status_msg, 72),
            96.0,
            998.0,
            18.5,
            false,
            [0.56, 0.61, 0.70, 1.0],
        );
        let hint = if progress.is_some() {
            "Downloading...   ·   BACK Cancel Download"
        } else {
            "D-PAD Navigate   ·   OK Install / Manage   ·   MENU Options   ·   BACK Exit"
        };
        let (ht, hw, hh) = self.get_or_build_text(hint, 17.0, false);
        self.draw_tex(
            ht,
            WIDTH - 96.0 - hw,
            999.0,
            hw,
            hh,
            0.0,
            [0.38, 0.42, 0.50, 1.0],
        );

        if let Some(m) = add_modal {
            self.draw_add_modal(m);
        } else if let Some(m) = action_modal {
            self.draw_action_modal(m);
        }

        unsafe {
            if eglSwapBuffers(self.display, self.surface) == 0 {
                return Err(eglGetError());
            }
        }
        Ok(())
    }

    fn draw_action_modal(&mut self, modal: &AppActionModal) {
        self.draw_rect(
            0.0,
            0.0,
            WIDTH,
            HEIGHT,
            0.0,
            0.0,
            [0.02, 0.025, 0.035, 0.80],
            [0.0; 4],
        );
        let row_h = 62.0;
        let row_gap = 12.0;
        let mw = 580.0;
        let mh = 154.0 + modal.options.len() as f32 * (row_h + row_gap) + 22.0;
        let mx = (WIDTH - mw) * 0.5;
        let my = (HEIGHT - mh) * 0.5;

        self.draw_rect(
            mx,
            my,
            mw,
            mh,
            24.0,
            0.0,
            [0.095, 0.105, 0.135, 0.98],
            [0.0; 4],
        );

        self.draw_text(
            &truncate(&modal.title, 28),
            mx + 36.0,
            my + 32.0,
            28.0,
            true,
            [0.98, 0.99, 1.0, 1.0],
        );
        self.draw_text(
            &truncate(&modal.subtitle, 46),
            mx + 36.0,
            my + 70.0,
            17.5,
            false,
            [0.52, 0.57, 0.66, 1.0],
        );

        self.draw_rect(
            mx + 36.0,
            my + 110.0,
            mw - 72.0,
            1.0,
            0.0,
            0.0,
            [0.17, 0.19, 0.25, 1.0],
            [0.0; 4],
        );

        let ox = mx + 36.0;
        let ow = mw - 72.0;
        let mut oy = my + 132.0;

        for (idx, opt) in modal.options.iter().enumerate() {
            let sel = idx == modal.selected;
            let (fill, text_col) = match (sel, opt.destructive) {
                (true, true) => ([0.88, 0.24, 0.24, 1.0], [1.0, 1.0, 1.0, 1.0]),
                (true, false) => ([0.97, 0.98, 1.0, 1.0], [0.05, 0.06, 0.08, 1.0]),
                (false, true) => ([0.18, 0.10, 0.12, 1.0], [0.95, 0.45, 0.45, 1.0]),
                (false, false) => ([0.14, 0.155, 0.195, 1.0], [0.85, 0.88, 0.94, 1.0]),
            };
            self.draw_rect(ox, oy, ow, row_h, 14.0, 0.0, fill, [0.0; 4]);
            let (lt, lw, lh) = self.get_or_build_text(&opt.label, 21.0, sel);
            let _ = lw;
            self.draw_tex(
                lt,
                ox + 26.0,
                oy + (row_h - lh) * 0.5,
                lw,
                lh,
                0.0,
                text_col,
            );
            oy += row_h + row_gap;
        }
    }

    fn draw_add_modal(&mut self, modal: &AddRepoModal) {
        self.draw_rect(
            0.0,
            0.0,
            WIDTH,
            HEIGHT,
            0.0,
            0.0,
            [0.02, 0.025, 0.035, 0.80],
            [0.0; 4],
        );
        let mw = 1040.0;
        let mh = 510.0;
        let mx = (WIDTH - mw) * 0.5;
        let my = (HEIGHT - mh) * 0.5;
        self.draw_rect(
            mx,
            my,
            mw,
            mh,
            24.0,
            1.5,
            [0.085, 0.095, 0.125, 0.98],
            [0.22, 0.26, 0.34, 1.0],
        );
        self.draw_text(
            "Add GitHub Repository",
            mx + 40.0,
            my + 32.0,
            28.0,
            true,
            [0.98, 0.98, 1.0, 1.0],
        );
        self.draw_text(
            modal
                .error
                .unwrap_or("Enter owner/repo (example: videolan/vlc-android)"),
            mx + 40.0,
            my + 70.0,
            18.0,
            false,
            [0.54, 0.59, 0.68, 1.0],
        );

        self.draw_rect(
            mx + 40.0,
            my + 112.0,
            mw - 80.0,
            62.0,
            14.0,
            1.5,
            [0.045, 0.052, 0.072, 1.0],
            [0.24, 0.30, 0.42, 1.0],
        );
        let disp = format!("github.com/{}_", modal.input);
        self.draw_text(
            &disp,
            mx + 60.0,
            my + 129.0,
            24.0,
            true,
            [0.96, 0.97, 1.0, 1.0],
        );

        let key_w = 72.0;
        let key_h = 62.0;
        let gap = 8.0;
        let start_x = mx + 40.0;
        let start_y = my + 198.0;

        for (r, row) in KB_ROWS.iter().enumerate() {
            for (c, &label) in row.iter().enumerate() {
                if label.is_empty() {
                    continue;
                }
                let x = start_x + c as f32 * (key_w + gap);
                let y = start_y + r as f32 * (key_h + gap);
                let w = if label == "ADD" || label == "CANCEL" {
                    key_w * 2.0 + gap
                } else {
                    key_w
                };
                let adj_x = if label == "CANCEL" {
                    x + key_w + gap
                } else {
                    x
                };
                let sel = modal.row == r && modal.col == c;
                let (fill, text_col) = if sel {
                    ([0.97, 0.98, 1.0, 1.0], [0.05, 0.06, 0.08, 1.0])
                } else if label == "ADD" {
                    ([0.90, 0.34, 0.08, 1.0], [1.0, 1.0, 1.0, 1.0])
                } else {
                    ([0.13, 0.145, 0.185, 1.0], [0.90, 0.92, 0.96, 1.0])
                };
                self.draw_rect(adj_x, y, w, key_h, 10.0, 0.0, fill, [0.0; 4]);
                let (kt, kw, kh) = self.get_or_build_text(label, 21.0, sel || label.len() > 1);
                self.draw_tex(
                    kt,
                    adj_x + (w - kw) * 0.5,
                    y + (key_h - kh) * 0.5,
                    kw,
                    kh,
                    0.0,
                    text_col,
                );
            }
        }
    }

    fn draw_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        border: f32,
        fill: [f32; 4],
        stroke: [f32; 4],
    ) {
        unsafe {
            glUseProgram(self.rect_prog.prog);
            glUniform4f(self.rect_prog.u_rect, x, y, w, h);
            glUniform2f(self.rect_prog.u_screen, WIDTH, HEIGHT);
            glUniform2f(self.rect_prog.u_size, w, h);
            glUniform1f(self.rect_prog.u_radius, radius);
            glUniform1f(self.rect_prog.u_border, border);
            glUniform4f(self.rect_prog.u_fill, fill[0], fill[1], fill[2], fill[3]);
            glUniform4f(
                self.rect_prog.u_stroke,
                stroke[0],
                stroke[1],
                stroke[2],
                stroke[3],
            );
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    fn draw_tex(&self, tex: GLuint, x: f32, y: f32, w: f32, h: f32, radius: f32, tint: [f32; 4]) {
        unsafe {
            glUseProgram(self.tex_prog.prog);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, tex);
            glUniform1i(self.tex_prog.u_tex, 0);
            glUniform4f(self.tex_prog.u_rect, x, y, w, h);
            glUniform2f(self.tex_prog.u_screen, WIDTH, HEIGHT);
            glUniform2f(self.tex_prog.u_size, w, h);
            glUniform1f(self.tex_prog.u_radius, radius);
            glUniform4f(self.tex_prog.u_tint, tint[0], tint[1], tint[2], tint[3]);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    fn get_or_build_text(&mut self, text: &str, size: f32, bold: bool) -> (GLuint, f32, f32) {
        let key = (bold, (size * 2.0) as u16, text.to_string());
        self.text_use += 1;
        if let Some(entry) = self.text_cache.get_mut(&key) {
            entry.used = self.text_use;
            return (entry.tex, entry.w, entry.h);
        }
        if self.text_cache.len() >= 240 {
            let oldest = self
                .text_cache
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone());
            if let Some(entry) = oldest.and_then(|key| self.text_cache.remove(&key)) {
                unsafe {
                    glDeleteTextures(1, &entry.tex);
                }
            }
        }

        let font = if bold {
            &self.font_bold
        } else {
            &self.font_reg
        };
        let glyphs: Vec<(fontdue::Metrics, Vec<u8>)> =
            text.chars().map(|ch| font.rasterize(ch, size)).collect();
        let mut total_w: f32 = 0.0;
        let mut max_ascent: i32 = 1;
        let mut max_descent: i32 = 1;
        for (m, _) in &glyphs {
            total_w += m.advance_width;
            let top = m.height as i32 + m.ymin;
            let bot = -m.ymin;
            if top > max_ascent {
                max_ascent = top;
            }
            if bot > max_descent {
                max_descent = bot;
            }
        }
        let w = (total_w.ceil() as i32 + 4).max(2) as usize;
        let h = (max_ascent + max_descent + 4).max(2) as usize;
        let baseline = max_ascent + 2;
        let mut ink = vec![0u8; w * h * 2];
        let mut pen_x: f32 = 2.0;
        for (m, bmp) in &glyphs {
            let gx = pen_x.round() as i32 + m.xmin;
            let gy = baseline - m.height as i32 - m.ymin;
            for row in 0..m.height {
                let dy = gy + row as i32;
                if dy < 0 || dy >= h as i32 {
                    continue;
                }
                let ro = row * m.width;
                for col in 0..m.width {
                    let dx = gx + col as i32;
                    if dx < 0 || dx >= w as i32 {
                        continue;
                    }
                    let cov = bmp[ro + col];
                    if cov == 0 {
                        continue;
                    }
                    let idx = (dy as usize * w + dx as usize) * 2;
                    ink[idx] = 255;
                    ink[idx + 1] = ink[idx + 1].max(cov);
                }
            }
            pen_x += m.advance_width;
        }
        let tex = upload_texture(w as u32, h as u32, GL_LUMINANCE_ALPHA, &ink);
        let entry = TextTex {
            used: self.text_use,
            tex,
            w: w as f32,
            h: h as f32,
        };
        let ret = (entry.tex, entry.w, entry.h);
        self.text_cache.insert(key, entry);
        ret
    }

    fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y_top: f32,
        size: f32,
        bold: bool,
        color: [f32; 4],
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let (tex, w, h) = self.get_or_build_text(text, size, bold);
        self.draw_tex(tex, x, y_top, w, h, 0.0, color);
        w
    }
}

impl Drop for StoreRenderer {
    fn drop(&mut self) {
        // Destroying the context releases its textures and programs even if it
        // was detached or lost. glDelete* would require a current context.
        unsafe {
            eglMakeCurrent(self.display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
            if self.surface != EGL_NO_SURFACE {
                eglDestroySurface(self.display, self.surface);
            }
            if self.context != EGL_NO_CONTEXT {
                eglDestroyContext(self.display, self.context);
            }
            if self.display != EGL_NO_DISPLAY {
                eglTerminate(self.display);
            }
        }
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", collected.trim_end())
    } else {
        collected
    }
}
