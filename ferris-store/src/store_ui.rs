use crate::catalog::CatalogEntry;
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
    TopBar(usize), // 0 = + Add Repo, 1 = Check Updates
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

pub struct DownloadProgress {
    pub repo: String,
    pub stage: String,
    pub fraction: f32, // 0.0..=1.0
}

pub const KB_ROWS: [&[&str]; 4] = [
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "_"],
    &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p", "/", "."],
    &["a", "s", "d", "f", "g", "h", "j", "k", "l", "DEL", "CLR", ""],
    &["z", "x", "c", "v", "b", "n", "m", "ADD", "CANCEL", "", "", ""],
];

pub struct AddRepoModal {
    pub input: String,
    pub row: usize,
    pub col: usize,
}

pub fn focus_rect_for(focus: FocusZone, scroll_row: usize) -> FocusRect {
    match focus {
        FocusZone::TopBar(idx) => {
            let x = if idx == 0 { 96.0 } else { 376.0 };
            FocusRect {
                x,
                y: 164.0,
                w: 256.0,
                h: 58.0,
                radius: 14.0,
            }
        }
        FocusZone::Catalog(idx) => {
            let row = idx / CATALOG_COLS;
            let col = idx % CATALOG_COLS;
            let vis_row = row.saturating_sub(scroll_row);
            let gap_x = 28.0;
            let gap_y = 22.0;
            let card_w = (WIDTH - 192.0 - gap_x) * 0.5;
            let card_h = 152.0;
            FocusRect {
                x: 96.0 + col as f32 * (card_w + gap_x),
                y: 266.0 + vis_row as f32 * (card_h + gap_y),
                w: card_w,
                h: card_h,
                radius: 18.0,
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
    vec2 d = (v_px - vec2(960.0, 40.0)) / 1050.0;
    float dist = clamp(length(d), 0.0, 1.0);
    float glow = (1.0 - dist) * (1.0 - dist);
    vec3 base = vec3(0.031, 0.035, 0.051);
    vec3 hi = vec3(0.068, 0.112, 0.185);
    gl_FragColor = vec4(mix(base, hi, glow * 0.65), 1.0);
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

void main() {
    vec4 t = texture2D(u_tex, v_uv);
    gl_FragColor = vec4(t.rgb * u_tint.rgb, t.a * u_tint.a);
}
"#;

struct TextTex {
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
    text_cache: HashMap<(bool, u16, String), TextTex>,
}

fn compile_shader(ty: GLenum, src: &str) -> GLuint {
    unsafe {
        let s = glCreateShader(ty);
        let cstr = CString::new(src).unwrap();
        let ptr = cstr.as_ptr();
        glShaderSource(s, 1, &ptr, std::ptr::null());
        glCompileShader(s);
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
            GL_RGBA as GLint,
            w as GLsizei,
            h as GLsizei,
            0,
            GL_RGBA,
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
                return None;
            }
            let ctx_attribs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
            let context = eglCreateContext(display, config, EGL_NO_CONTEXT, ctx_attribs.as_ptr());
            if context == EGL_NO_CONTEXT {
                return None;
            }
            let surface = eglCreateWindowSurface(display, config, win_ptr, std::ptr::null());
            if surface == EGL_NO_SURFACE {
                eglDestroyContext(display, context);
                return None;
            }
            if eglMakeCurrent(display, surface, surface, context) == 0 {
                eglDestroySurface(display, surface);
                eglDestroyContext(display, context);
                return None;
            }
            eglSwapInterval(display, 1);

            glEnable(GL_BLEND);
            glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
            glEnableVertexAttribArray(0);
            glVertexAttribPointer(
                0,
                2,
                GL_FLOAT,
                0,
                0,
                QUAD_VERTS.as_ptr() as *const c_void,
            );

            let bg_p = link_program(VERT_SRC, BG_FRAG_SRC);
            let rect_p = link_program(VERT_SRC, RECT_FRAG_SRC);
            let tex_p = link_program(VERT_SRC, TEX_FRAG_SRC);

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

            let ferris_tex = decode_embedded_png(FERRIS_PNG_BYTES)
                .map(|(w, h, rgba)| (upload_rgba_texture(w, h, &rgba), w as f32, h as f32));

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
                text_cache: HashMap::with_capacity(128),
            })
        }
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
        clock_str: &str,
        catalog: &[CatalogEntry],
        focus: FocusZone,
        scroll_row: usize,
        glide_rect: FocusRect,
        progress: Option<&DownloadProgress>,
        status_msg: &str,
        add_modal: Option<&AddRepoModal>,
    ) {
        if self.surface == EGL_NO_SURFACE {
            return;
        }
        unsafe {
            glViewport(0, 0, self.surface_w, self.surface_h);
            glClearColor(0.031, 0.035, 0.051, 1.0);
            glClear(GL_COLOR_BUFFER_BIT);
            glEnableVertexAttribArray(0);
            glVertexAttribPointer(
                0,
                2,
                GL_FLOAT,
                0,
                0,
                QUAD_VERTS.as_ptr() as *const c_void,
            );
            glUseProgram(self.bg_prog.prog);
            glUniform4f(self.bg_prog.u_rect, 0.0, 0.0, WIDTH, HEIGHT);
            glUniform2f(self.bg_prog.u_screen, WIDTH, HEIGHT);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }

        // Top header
        let left_x = 96.0;
        let top_y = 60.0;
        let title_x = if let Some((ftex, fw, fh)) = self.ferris_tex {
            let icon_w = 46.0;
            let icon_h = icon_w * (fh / fw);
            self.draw_tex(
                ftex,
                left_x,
                top_y + (40.0 - icon_h) * 0.5,
                icon_w,
                icon_h,
                [1.0; 4],
            );
            left_x + icon_w + 14.0
        } else {
            left_x
        };

        let tw = self.draw_text(
            "FERRIS STORE",
            title_x,
            top_y + 6.0,
            28.0,
            true,
            [0.96, 0.97, 0.99, 1.0],
        );

        let pill = format!("GITHUB RELEASES  ·  {}", abi_label.to_uppercase());
        let pill_x = title_x + tw + 24.0;
        let (ptex, pw, ph) = self.get_or_build_text(&pill, 17.0, false);
        self.draw_rect(
            pill_x,
            top_y + 2.0,
            pw + 30.0,
            36.0,
            18.0,
            1.2,
            [0.08, 0.11, 0.17, 0.92],
            [0.18, 0.25, 0.36, 1.0],
        );
        self.draw_tex(
            ptex,
            pill_x + 15.0,
            top_y + 2.0 + (36.0 - ph) * 0.5,
            pw,
            ph,
            [0.56, 0.72, 0.92, 1.0],
        );

        let (ctex, cw, ch) = self.get_or_build_text(clock_str, 42.0, true);
        self.draw_tex(ctex, WIDTH - 96.0 - cw, top_y - 2.0, cw, ch, [0.97, 0.98, 1.0, 1.0]);

        self.draw_rect(
            96.0,
            128.0,
            WIDTH - 192.0,
            1.0,
            0.0,
            0.0,
            [0.13, 0.16, 0.22, 1.0],
            [0.0; 4],
        );

        // Top action buttons
        let buttons = [("+ Add GitHub Repo", 96.0), ("Check Updates", 376.0)];
        for (i, (label, bx)) in buttons.iter().enumerate() {
            let focused = focus == FocusZone::TopBar(i) && add_modal.is_none();
            let bg = if focused {
                [0.12, 0.16, 0.24, 1.0]
            } else {
                [0.07, 0.085, 0.125, 0.95]
            };
            self.draw_rect(*bx, 164.0, 256.0, 58.0, 14.0, 1.5, bg, [0.16, 0.20, 0.29, 1.0]);
            let (lt, lw, lh) = self.get_or_build_text(label, 21.0, focused);
            let col = if focused {
                [0.98, 0.99, 1.0, 1.0]
            } else {
                [0.74, 0.80, 0.88, 1.0]
            };
            self.draw_tex(lt, *bx + (256.0 - lw) * 0.5, 164.0 + (58.0 - lh) * 0.5, lw, lh, col);
        }

        // Catalog count right-aligned on button row
        let cnt = format!("{} repositories", catalog.len());
        let (nt, nw, nh) = self.get_or_build_text(&cnt, 18.0, false);
        self.draw_tex(nt, WIDTH - 96.0 - nw, 182.0, nw, nh, [0.46, 0.52, 0.62, 1.0]);

        // 2-column catalog grid (4 visible rows max)
        let gap_x = 28.0;
        let gap_y = 22.0;
        let card_w = (WIDTH - 192.0 - gap_x) * 0.5;
        let card_h = 152.0;

        for (idx, item) in catalog.iter().enumerate() {
            let row = idx / CATALOG_COLS;
            let col = idx % CATALOG_COLS;
            if row < scroll_row || row >= scroll_row + 4 {
                continue;
            }
            let vis_row = row - scroll_row;
            let x = 96.0 + col as f32 * (card_w + gap_x);
            let y = 266.0 + vis_row as f32 * (card_h + gap_y);
            let focused = focus == FocusZone::Catalog(idx) && add_modal.is_none();

            let bg = if focused {
                [0.105, 0.128, 0.185, 1.0]
            } else {
                [0.068, 0.080, 0.118, 0.96]
            };
            self.draw_rect(
                x,
                y,
                card_w,
                card_h,
                18.0,
                1.5,
                bg,
                [0.145, 0.175, 0.245, 1.0],
            );

            // Left accent stripe
            let [ar, ag, ab] = item.accent;
            self.draw_rect(x + 18.0, y + 24.0, 6.0, card_h - 48.0, 3.0, 0.0, [ar, ag, ab, 0.95], [0.0; 4]);

            // App name + repo
            self.draw_text(
                &truncate(&item.name, 26),
                x + 42.0,
                y + 24.0,
                27.0,
                true,
                [0.98, 0.99, 1.0, 1.0],
            );
            self.draw_text(
                &truncate(&item.repo, 42),
                x + 42.0,
                y + 62.0,
                17.5,
                false,
                [0.52, 0.62, 0.78, 1.0],
            );

            // Active download progress bar OR description
            if let Some(p) = progress.filter(|p| p.repo == item.repo) {
                self.draw_text(
                    &truncate(&p.stage, 50),
                    x + 42.0,
                    y + 94.0,
                    17.5,
                    false,
                    [0.97, 0.62, 0.36, 1.0],
                );
                let bar_w = card_w - 84.0;
                self.draw_rect(
                    x + 42.0,
                    y + 124.0,
                    bar_w,
                    8.0,
                    4.0,
                    0.0,
                    [0.16, 0.20, 0.28, 1.0],
                    [0.0; 4],
                );
                let fill_w = (bar_w * p.fraction.clamp(0.05, 1.0)).max(12.0);
                self.draw_rect(
                    x + 42.0,
                    y + 124.0,
                    fill_w,
                    8.0,
                    4.0,
                    0.0,
                    [247.0 / 255.0, 76.0 / 255.0, 0.0, 1.0],
                    [0.0; 4],
                );
            } else {
                self.draw_text(
                    &truncate(&item.description, 56),
                    x + 42.0,
                    y + 98.0,
                    18.5,
                    false,
                    [0.58, 0.63, 0.72, 1.0],
                );
            }

            // Right-side version / install status pill
            let (badge_txt, b_fill, b_stroke, b_col) = match (&item.installed_version, &item.latest_tag) {
                (Some(inst), Some(lat)) => {
                    let norm_i = inst.trim_start_matches('v');
                    let norm_l = lat.trim_start_matches('v');
                    if norm_l.contains(norm_i) || norm_i.contains(norm_l) {
                        (
                            format!("INSTALLED {}", inst),
                            [0.08, 0.22, 0.16, 0.95],
                            [0.20, 0.72, 0.50, 0.8],
                            [0.45, 0.92, 0.70, 1.0],
                        )
                    } else {
                        (
                            format!("UPDATE {}", lat),
                            [0.28, 0.12, 0.05, 0.95],
                            [0.97, 0.40, 0.12, 0.9],
                            [0.99, 0.70, 0.45, 1.0],
                        )
                    }
                }
                (Some(inst), None) => (
                    format!("INSTALLED {}", inst),
                    [0.08, 0.22, 0.16, 0.95],
                    [0.20, 0.72, 0.50, 0.8],
                    [0.45, 0.92, 0.70, 1.0],
                ),
                (None, Some(lat)) => {
                    let mb = if item.apk_size > 0 {
                        format!("{} · {:.1} MB", lat, item.apk_size as f64 / (1024.0 * 1024.0))
                    } else {
                        format!("INSTALL {}", lat)
                    };
                    (
                        mb,
                        [0.09, 0.18, 0.28, 0.95],
                        [0.25, 0.62, 0.95, 0.8],
                        [0.65, 0.86, 1.0, 1.0],
                    )
                }
                (None, None) => (
                    "INSTALL".into(),
                    [0.10, 0.15, 0.24, 0.95],
                    [0.28, 0.44, 0.68, 0.8],
                    [0.72, 0.84, 0.98, 1.0],
                ),
            };

            let (bt, bw, bh) = self.get_or_build_text(&badge_txt, 16.5, true);
            let pill_w = bw + 26.0;
            let pill_x = x + card_w - pill_w - 22.0;
            let pill_y = y + 24.0;
            self.draw_rect(pill_x, pill_y, pill_w, 34.0, 17.0, 1.3, b_fill, b_stroke);
            self.draw_tex(bt, pill_x + 13.0, pill_y + (34.0 - bh) * 0.5, bw, bh, b_col);
        }

        // Gliding 60 FPS focus ring
        if add_modal.is_none() {
            self.draw_rect(
                glide_rect.x - 6.0,
                glide_rect.y - 6.0,
                glide_rect.w + 12.0,
                glide_rect.h + 12.0,
                glide_rect.radius + 4.0,
                0.0,
                [1.0, 1.0, 1.0, 0.10],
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

        // Footer
        self.draw_rect(
            96.0,
            976.0,
            WIDTH - 192.0,
            1.0,
            0.0,
            0.0,
            [0.12, 0.14, 0.20, 1.0],
            [0.0; 4],
        );
        self.draw_text(
            &truncate(status_msg, 82),
            96.0,
            998.0,
            19.0,
            false,
            [0.62, 0.68, 0.78, 1.0],
        );
        let hint = "D-PAD Navigate   ·   OK Download & Install   ·   BACK Exit";
        let (ht, hw, hh) = self.get_or_build_text(hint, 18.0, false);
        self.draw_tex(ht, WIDTH - 96.0 - hw, 999.0, hw, hh, [0.38, 0.43, 0.52, 1.0]);

        if let Some(m) = add_modal {
            self.draw_add_modal(m);
        }

        unsafe {
            eglSwapBuffers(self.display, self.surface);
        }
    }

    fn draw_add_modal(&mut self, modal: &AddRepoModal) {
        self.draw_rect(0.0, 0.0, WIDTH, HEIGHT, 0.0, 0.0, [0.02, 0.025, 0.04, 0.78], [0.0; 4]);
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
            1.8,
            [0.075, 0.09, 0.13, 0.98],
            [0.26, 0.32, 0.44, 1.0],
        );
        self.draw_text(
            "Add GitHub Repository",
            mx + 40.0,
            my + 32.0,
            28.0,
            true,
            [0.97, 0.98, 1.0, 1.0],
        );
        self.draw_text(
            "Enter owner/repo (example: videolan/vlc-android)",
            mx + 40.0,
            my + 70.0,
            18.0,
            false,
            [0.52, 0.58, 0.68, 1.0],
        );

        // Input box
        self.draw_rect(
            mx + 40.0,
            my + 112.0,
            mw - 80.0,
            62.0,
            14.0,
            1.6,
            [0.045, 0.055, 0.082, 1.0],
            [0.24, 0.36, 0.54, 1.0],
        );
        let disp = format!("github.com/{}_", modal.input);
        self.draw_text(&disp, mx + 60.0, my + 129.0, 24.0, true, [0.95, 0.97, 1.0, 1.0]);

        // On-TV QWERTY D-pad keyboard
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
                let adj_x = if label == "CANCEL" { x + key_w + gap } else { x };
                let sel = modal.row == r && modal.col == c;
                let (fill, stroke) = if sel {
                    ([0.16, 0.22, 0.34, 1.0], [0.98, 0.99, 1.0, 1.0])
                } else if label == "ADD" {
                    ([0.28, 0.12, 0.05, 1.0], [0.95, 0.40, 0.12, 0.9])
                } else {
                    ([0.10, 0.12, 0.17, 1.0], [0.18, 0.22, 0.30, 1.0])
                };
                self.draw_rect(adj_x, y, w, key_h, 10.0, if sel { 2.6 } else { 1.2 }, fill, stroke);
                let (kt, kw, kh) = self.get_or_build_text(label, 21.0, sel || label.len() > 1);
                self.draw_tex(
                    kt,
                    adj_x + (w - kw) * 0.5,
                    y + (key_h - kh) * 0.5,
                    kw,
                    kh,
                    [0.96, 0.97, 1.0, 1.0],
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

    fn draw_tex(&self, tex: GLuint, x: f32, y: f32, w: f32, h: f32, tint: [f32; 4]) {
        unsafe {
            glUseProgram(self.tex_prog.prog);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, tex);
            glUniform1i(self.tex_prog.u_tex, 0);
            glUniform4f(self.tex_prog.u_rect, x, y, w, h);
            glUniform2f(self.tex_prog.u_screen, WIDTH, HEIGHT);
            glUniform2f(self.tex_prog.u_size, w, h);
            glUniform1f(self.tex_prog.u_radius, 0.0);
            glUniform4f(self.tex_prog.u_tint, tint[0], tint[1], tint[2], tint[3]);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    fn get_or_build_text(&mut self, text: &str, size: f32, bold: bool) -> (GLuint, f32, f32) {
        let key = (bold, (size * 2.0) as u16, text.to_string());
        if let Some(entry) = self.text_cache.get(&key) {
            return (entry.tex, entry.w, entry.h);
        }
        if self.text_cache.len() > 220 {
            let old: Vec<GLuint> = self.text_cache.values().map(|v| v.tex).collect();
            self.text_cache.clear();
            unsafe {
                if !old.is_empty() {
                    glDeleteTextures(old.len() as GLsizei, old.as_ptr());
                }
            }
        }
        let font = if bold { &self.font_bold } else { &self.font_reg };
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
        let mut rgba = vec![0u8; w * h * 4];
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
                    let idx = (dy as usize * w + dx as usize) * 4;
                    rgba[idx] = 255;
                    rgba[idx + 1] = 255;
                    rgba[idx + 2] = 255;
                    if cov > rgba[idx + 3] {
                        rgba[idx + 3] = cov;
                    }
                }
            }
            pen_x += m.advance_width;
        }
        let tex = upload_rgba_texture(w as u32, h as u32, &rgba);
        let entry = TextTex {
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
        self.draw_tex(tex, x, y_top, w, h, color);
        w
    }
}

impl Drop for StoreRenderer {
    fn drop(&mut self) {
        unsafe {
            if let Some((t, _, _)) = self.ferris_tex {
                glDeleteTextures(1, &t);
            }
            for v in self.text_cache.values() {
                glDeleteTextures(1, &v.tex);
            }
            glDeleteProgram(self.bg_prog.prog);
            glDeleteProgram(self.rect_prog.prog);
            glDeleteProgram(self.tex_prog.prog);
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
