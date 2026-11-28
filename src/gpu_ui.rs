use crate::android_bridge::{HdmiInput, TvApp};
use crate::gles::*;
use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::ffi::{c_void, CString};

pub const WIDTH: f32 = 1920.0;
pub const HEIGHT: f32 = 1080.0;
pub const APP_COLS: usize = 4;

static FERRIS_PNG_BYTES: &[u8] = include_bytes!("../assets/ferris.png");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FocusZone {
    Quick(usize),
    Apps(usize),
}

#[derive(Clone)]
pub enum QuickAction {
    DirectHdmi { id: String, connected: bool },
    Inputs,
    Picture,
    Settings,
}

#[derive(Clone)]
pub struct QuickItem {
    pub title: String,
    pub subtitle: String,
    pub detail: String,
    pub accent: [f32; 3],
    pub action: QuickAction,
}

#[derive(Clone)]
pub enum ModalAction {
    LaunchApp(usize),
    UninstallApp { package: String, label: String },
    AppInfo(String),
    HideApp { package: String, label: String },
    UnhideAll,
    Reload,
}

pub struct ModalMenu {
    pub title: String,
    pub subtitle: String,
    pub options: Vec<(String, ModalAction)>,
    pub selected: usize,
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

pub fn build_quick_items(hdmi_inputs: &[HdmiInput]) -> Vec<QuickItem> {
    let mut items = Vec::with_capacity(hdmi_inputs.len() + 3);
    for hdmi in hdmi_inputs {
        let sub = if hdmi.connected {
            "HDMI · Connected"
        } else {
            "HDMI · Direct"
        };
        items.push(QuickItem {
            title: hdmi.label.clone(),
            subtitle: sub.to_string(),
            detail: format!("Direct HDMI passthrough to {}", hdmi.label),
            accent: [56.0 / 255.0, 189.0 / 255.0, 248.0 / 255.0],
            action: QuickAction::DirectHdmi {
                id: hdmi.id.clone(),
                connected: hdmi.connected,
            },
        });
    }
    items.push(QuickItem {
        title: "Inputs".to_string(),
        subtitle: "HDMI & Sources".to_string(),
        detail: "Open TV input & source switcher".to_string(),
        accent: [52.0 / 255.0, 211.0 / 255.0, 153.0 / 255.0],
        action: QuickAction::Inputs,
    });
    items.push(QuickItem {
        title: "Picture".to_string(),
        subtitle: "Display & HDR".to_string(),
        detail: "Open display & picture settings".to_string(),
        accent: [251.0 / 255.0, 191.0 / 255.0, 36.0 / 255.0],
        action: QuickAction::Picture,
    });
    items.push(QuickItem {
        title: "Settings".to_string(),
        subtitle: "Android TV System".to_string(),
        detail: "Open system, network & developer settings".to_string(),
        accent: [161.0 / 255.0, 161.0 / 255.0, 170.0 / 255.0],
        action: QuickAction::Settings,
    });
    items
}

pub fn focus_rect_for(focus: FocusZone, quick_count: usize) -> FocusRect {
    match focus {
        FocusZone::Quick(idx) => {
            let n = quick_count.max(1);
            let gap = 24.0;
            let card_w = (WIDTH - 192.0 - gap * (n as f32 - 1.0)) / n as f32;
            FocusRect {
                x: 96.0 + idx as f32 * (card_w + gap),
                y: 190.0,
                w: card_w,
                h: 104.0,
                radius: 18.0,
            }
        }
        FocusZone::Apps(idx) => {
            let gap_x = 28.0;
            let gap_y = 58.0;
            let card_w = (WIDTH - 192.0 - gap_x * (APP_COLS as f32 - 1.0)) / APP_COLS as f32;
            let card_h = 224.0;
            let row = idx / APP_COLS;
            let col = idx % APP_COLS;
            let start_row = row.saturating_sub(1);
            let vis_row = row - start_row;
            FocusRect {
                x: 96.0 + col as f32 * (card_w + gap_x),
                y: 374.0 + vis_row as f32 * (card_h + gap_y),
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
                log_info(&format!("Loaded system font: {}", path));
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
    vec3 hi = vec3(0.094, 0.118, 0.180);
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

pub struct GpuRenderer {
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
    app_textures: Vec<Option<GLuint>>,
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
    let rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in raw.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        _ => return None,
    };
    Some((info.width, info.height, rgba))
}

impl GpuRenderer {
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

            // Load Android system Roboto fonts directly (saves ~800 KB APK size!)
            let font_reg = load_system_font(&[
                "/system/fonts/Roboto-Regular.ttf",
                "/system/fonts/NotoSans-Regular.ttf",
                "/system/fonts/DroidSans.ttf",
            ])?;
            let font_bold = load_system_font(&[
                "/system/fonts/Roboto-Bold.ttf",
                "/system/fonts/Roboto-Medium.ttf",
                "/system/fonts/NotoSans-Bold.ttf",
                "/system/fonts/DroidSans-Bold.ttf",
                "/system/fonts/Roboto-Regular.ttf",
            ])?;

            let ferris_tex = decode_embedded_png(FERRIS_PNG_BYTES)
                .map(|(w, h, rgba)| (upload_rgba_texture(w, h, &rgba), w as f32, h as f32));

            log_info(&format!(
                "GLES2 EGL {}.{} initialized ({}x{})",
                maj, min, win_w, win_h
            ));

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
                app_textures: Vec::new(),
                text_cache: HashMap::with_capacity(96),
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

    /// Uploads app banners to Mali GPU textures and IMMEDIATELY frees the CPU RGBA buffers.
    pub fn sync_app_textures(&mut self, apps: &mut [TvApp]) {
        unsafe {
            for t in self.app_textures.drain(..).flatten() {
                glDeleteTextures(1, &t);
            }
        }
        for app in apps.iter_mut() {
            let tex = app
                .banner
                .take()
                .map(|img| upload_rgba_texture(img.width, img.height, &img.data));
            self.app_textures.push(tex);
        }
    }

    pub fn render_splash(&mut self, progress: f32) {
        if self.surface == EGL_NO_SURFACE {
            return;
        }
        let alpha = if progress < 0.22 {
            progress / 0.22
        } else if progress > 0.78 {
            ((1.0 - progress) / 0.22).max(0.0)
        } else {
            1.0
        };
        let scale = 0.94 + 0.06 * (progress.min(0.4) / 0.4);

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

        let halo = 420.0 * scale;
        self.draw_rect(
            (WIDTH - halo) * 0.5,
            (HEIGHT - halo) * 0.5 - 36.0,
            halo,
            halo,
            halo * 0.5,
            0.0,
            [247.0 / 255.0, 76.0 / 255.0, 0.0, 0.11 * alpha],
            [0.0; 4],
        );

        if let Some((tex, fw, fh)) = self.ferris_tex {
            let w = 360.0 * scale;
            let h = w * (fh / fw);
            self.draw_tex(
                tex,
                (WIDTH - w) * 0.5,
                (HEIGHT - h) * 0.5 - 40.0,
                w,
                h,
                0.0,
                [1.0, 1.0, 1.0, alpha],
            );
        }

        let (ttex, tw, th) = self.get_or_build_text("FERRIS TV OS", 38.0, true);
        self.draw_tex(
            ttex,
            (WIDTH - tw) * 0.5,
            HEIGHT * 0.5 + 116.0,
            tw,
            th,
            0.0,
            [0.96, 0.97, 0.99, alpha],
        );

        let (stex, sw, sh) =
            self.get_or_build_text("PURE RUST  ·  GLES2  ·  ZERO TRACKING", 17.0, false);
        self.draw_tex(
            stex,
            (WIDTH - sw) * 0.5,
            HEIGHT * 0.5 + 168.0,
            sw,
            sh,
            0.0,
            [0.52, 0.57, 0.66, alpha * 0.9],
        );

        unsafe {
            eglSwapBuffers(self.display, self.surface);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        quick_items: &[QuickItem],
        apps: &[TvApp],
        focus: FocusZone,
        glide_rect: FocusRect,
        clock_str: &str,
        date_str: &str,
        status_badge: &str,
        status_toast: Option<&str>,
        modal: Option<&ModalMenu>,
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

        self.draw_top_bar(clock_str, date_str, status_badge);
        self.draw_quick_row(quick_items, focus);
        self.draw_apps_grid(apps, focus);

        // Smoothly gliding 60 FPS focus ring + subtle ambient halo
        if modal.is_none() {
            self.draw_rect(
                glide_rect.x - 7.0,
                glide_rect.y - 7.0,
                glide_rect.w + 14.0,
                glide_rect.h + 14.0,
                glide_rect.radius + 5.0,
                0.0,
                [1.0, 1.0, 1.0, 0.11],
                [0.0; 4],
            );
            self.draw_rect(
                glide_rect.x,
                glide_rect.y,
                glide_rect.w,
                glide_rect.h,
                glide_rect.radius,
                3.4,
                [0.0; 4],
                [0.98, 0.99, 1.0, 1.0],
            );
            if matches!(focus, FocusZone::Apps(_)) {
                self.draw_rect(
                    glide_rect.x + glide_rect.w * 0.5 - 32.0,
                    glide_rect.y + glide_rect.h - 8.0,
                    64.0,
                    4.0,
                    2.0,
                    0.0,
                    [247.0 / 255.0, 76.0 / 255.0, 0.0, 1.0],
                    [0.0; 4],
                );
            }
        }

        self.draw_footer(quick_items, apps, focus, status_toast);

        if let Some(m) = modal {
            self.draw_modal(m);
        }

        unsafe {
            eglSwapBuffers(self.display, self.surface);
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
        if let Some(entry) = self.text_cache.get(&key) {
            return (entry.tex, entry.w, entry.h);
        }

        if self.text_cache.len() > 140 {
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
        self.draw_tex(tex, x, y_top, w, h, 0.0, color);
        w
    }

    fn draw_top_bar(&mut self, clock_str: &str, date_str: &str, status_badge: &str) {
        let left_x = 96.0;
        let top_y = 64.0;

        let title_x = if let Some((ftex, fw, fh)) = self.ferris_tex {
            let icon_w = 46.0;
            let icon_h = icon_w * (fh / fw);
            self.draw_tex(
                ftex,
                left_x,
                top_y + (40.0 - icon_h) * 0.5,
                icon_w,
                icon_h,
                0.0,
                [1.0, 1.0, 1.0, 1.0],
            );
            left_x + icon_w + 14.0
        } else {
            left_x
        };

        let title_w = self.draw_text(
            "FERRIS TV OS",
            title_x,
            top_y + 6.0,
            28.0,
            true,
            [0.96, 0.97, 0.98, 1.0],
        );

        let pill_x = title_x + title_w + 26.0;
        let pill_y = top_y + 2.0;
        let (badge_tex, bw, bh) = self.get_or_build_text(status_badge, 17.5, false);
        let pill_w = (bw + 30.0).max(200.0);
        self.draw_rect(
            pill_x,
            pill_y,
            pill_w,
            36.0,
            18.0,
            1.2,
            [0.078, 0.094, 0.133, 0.90],
            [0.165, 0.188, 0.251, 1.0],
        );
        self.draw_tex(
            badge_tex,
            pill_x + 15.0,
            pill_y + (36.0 - bh) * 0.5,
            bw,
            bh,
            0.0,
            [0.58, 0.63, 0.72, 1.0],
        );

        let right_x = WIDTH - 96.0;
        let (ctex, cw, ch) = self.get_or_build_text(clock_str, 46.0, true);
        self.draw_tex(
            ctex,
            right_x - cw,
            top_y - 4.0,
            cw,
            ch,
            0.0,
            [0.97, 0.98, 0.99, 1.0],
        );

        let (dtex, dw, dh) = self.get_or_build_text(date_str, 22.0, false);
        self.draw_tex(
            dtex,
            right_x - cw - 24.0 - dw,
            top_y + 10.0,
            dw,
            dh,
            0.0,
            [0.52, 0.57, 0.65, 1.0],
        );

        self.draw_rect(
            96.0,
            134.0,
            WIDTH - 192.0,
            1.0,
            0.0,
            0.0,
            [0.125, 0.145, 0.196, 1.0],
            [0.0; 4],
        );
    }

    fn draw_quick_row(&mut self, quick_items: &[QuickItem], focus: FocusZone) {
        self.draw_text(
            "INPUTS & SYSTEM",
            96.0,
            156.0,
            16.0,
            true,
            [0.45, 0.50, 0.58, 1.0],
        );

        let n = quick_items.len().max(1);
        let start_x = 96.0;
        let y = 190.0;
        let gap = 24.0;
        let card_w = (WIDTH - 192.0 - gap * (n as f32 - 1.0)) / n as f32;
        let card_h = 104.0;

        for (idx, item) in quick_items.iter().enumerate() {
            let x = start_x + idx as f32 * (card_w + gap);
            let focused = focus == FocusZone::Quick(idx);

            let bg = if focused {
                [0.105, 0.125, 0.176, 1.0]
            } else {
                [0.067, 0.078, 0.114, 0.96]
            };
            self.draw_rect(
                x,
                y,
                card_w,
                card_h,
                18.0,
                1.5,
                bg,
                [0.135, 0.158, 0.220, 1.0],
            );

            let [ar, ag, ab] = item.accent;
            let bx = x + 22.0;
            let by = y + 24.0;
            self.draw_rect(
                bx,
                by,
                56.0,
                56.0,
                14.0,
                1.5,
                [ar, ag, ab, 0.15],
                [ar, ag, ab, 0.55],
            );

            self.draw_quick_icon(&item.action, bx, by, [ar, ag, ab, 1.0]);

            // Green live status dot on connected HDMI inputs
            if let QuickAction::DirectHdmi { connected: true, .. } = item.action {
                self.draw_rect(
                    x + card_w - 28.0,
                    y + 20.0,
                    10.0,
                    10.0,
                    5.0,
                    0.0,
                    [52.0 / 255.0, 211.0 / 255.0, 153.0 / 255.0, 1.0],
                    [0.0; 4],
                );
            }

            let title_col = if focused {
                [0.99, 0.99, 1.0, 1.0]
            } else {
                [0.84, 0.87, 0.91, 1.0]
            };
            let sub_col = if focused {
                [0.67, 0.72, 0.81, 1.0]
            } else {
                [0.44, 0.49, 0.57, 1.0]
            };

            let title = truncate_label(&item.title, 18);
            self.draw_text(&title, x + 96.0, y + 22.0, 26.0, true, title_col);
            self.draw_text(&item.subtitle, x + 96.0, y + 58.0, 18.0, false, sub_col);
        }
    }

    fn draw_quick_icon(&mut self, action: &QuickAction, bx: f32, by: f32, col: [f32; 4]) {
        match action {
            QuickAction::DirectHdmi { .. } => {
                let (t, tw, th) = self.get_or_build_text("TV", 20.0, true);
                self.draw_tex(
                    t,
                    bx + (56.0 - tw) * 0.5,
                    by + (56.0 - th) * 0.5,
                    tw,
                    th,
                    0.0,
                    col,
                );
            }
            QuickAction::Inputs => {
                self.draw_rect(bx + 14.0, by + 16.0, 28.0, 18.0, 4.0, 2.4, [0.0; 4], col);
                self.draw_rect(bx + 21.0, by + 38.0, 14.0, 2.6, 1.3, 0.0, col, [0.0; 4]);
            }
            QuickAction::Picture => {
                self.draw_rect(bx + 16.0, by + 16.0, 24.0, 24.0, 12.0, 2.4, [0.0; 4], col);
                self.draw_rect(bx + 24.0, by + 24.0, 8.0, 8.0, 4.0, 0.0, col, [0.0; 4]);
            }
            QuickAction::Settings => {
                for (row, knob_x) in [(18.0, 32.0), (27.0, 20.0), (36.0, 34.0)] {
                    self.draw_rect(
                        bx + 15.0,
                        by + row,
                        26.0,
                        2.2,
                        1.1,
                        0.0,
                        [col[0], col[1], col[2], 0.5],
                        [0.0; 4],
                    );
                    self.draw_rect(
                        bx + knob_x,
                        by + row - 2.4,
                        7.0,
                        7.0,
                        3.5,
                        0.0,
                        col,
                        [0.0; 4],
                    );
                }
            }
        }
    }

    fn draw_apps_grid(&mut self, apps: &[TvApp], focus: FocusZone) {
        self.draw_text(
            "APPLICATIONS",
            96.0,
            334.0,
            16.0,
            true,
            [0.45, 0.50, 0.58, 1.0],
        );

        let count_label = format!("{} installed", apps.len());
        let (ctex, cw, ch) = self.get_or_build_text(&count_label, 16.0, false);
        self.draw_tex(
            ctex,
            WIDTH - 96.0 - cw,
            334.0,
            cw,
            ch,
            0.0,
            [0.36, 0.40, 0.49, 1.0],
        );

        if apps.is_empty() {
            self.draw_text(
                "No visible apps. Press MENU to unhide or reload.",
                96.0,
                420.0,
                24.0,
                false,
                [0.55, 0.59, 0.67, 1.0],
            );
            return;
        }

        let start_x = 96.0;
        let start_y = 374.0;
        let gap_x = 28.0;
        let gap_y = 58.0;
        let card_w = (WIDTH - 192.0 - gap_x * (APP_COLS as f32 - 1.0)) / APP_COLS as f32;
        let card_h = 224.0;

        let focused_row = match focus {
            FocusZone::Apps(idx) => idx / APP_COLS,
            FocusZone::Quick(_) => 0,
        };
        let start_row = focused_row.saturating_sub(1);

        for (idx, app) in apps.iter().enumerate() {
            let row = idx / APP_COLS;
            let col = idx % APP_COLS;
            if row < start_row || row >= start_row + 2 {
                continue;
            }
            let vis_row = row - start_row;
            let x = start_x + col as f32 * (card_w + gap_x);
            let y = start_y + vis_row as f32 * (card_h + gap_y);
            let focused = focus == FocusZone::Apps(idx);

            self.draw_rect(
                x,
                y,
                card_w,
                card_h,
                18.0,
                0.0,
                [0.082, 0.098, 0.138, 1.0],
                [0.0; 4],
            );

            if let Some(Some(tex)) = self.app_textures.get(idx) {
                let tint = if focused {
                    [1.0, 1.0, 1.0, 1.0]
                } else {
                    [0.86, 0.87, 0.90, 1.0]
                };
                if app.is_wide_banner {
                    self.draw_tex(*tex, x, y, card_w, card_h, 18.0, tint);
                } else {
                    let s = 112.0;
                    self.draw_tex(
                        *tex,
                        x + (card_w - s) * 0.5,
                        y + (card_h - s) * 0.5,
                        s,
                        s,
                        16.0,
                        tint,
                    );
                }
            }

            if !focused {
                self.draw_rect(
                    x,
                    y,
                    card_w,
                    card_h,
                    18.0,
                    1.5,
                    [0.0; 4],
                    [0.165, 0.188, 0.251, 0.85],
                );
            }

            let label = truncate_label(&app.label, 26);
            let label_col = if focused {
                [0.97, 0.98, 0.99, 1.0]
            } else {
                [0.53, 0.57, 0.65, 1.0]
            };
            self.draw_text(&label, x + 6.0, y + card_h + 12.0, 22.0, focused, label_col);
        }
    }

    fn draw_modal(&mut self, modal: &ModalMenu) {
        // Dimmed backdrop
        self.draw_rect(0.0, 0.0, WIDTH, HEIGHT, 0.0, 0.0, [0.02, 0.025, 0.04, 0.72], [0.0; 4]);

        let row_h = 64.0;
        let row_gap = 12.0;
        let mw = 580.0;
        let mh = 152.0 + modal.options.len() as f32 * (row_h + row_gap) + 28.0;
        let mx = (WIDTH - mw) * 0.5;
        let my = (HEIGHT - mh) * 0.5;

        // Modal surface
        self.draw_rect(
            mx,
            my,
            mw,
            mh,
            24.0,
            1.8,
            [0.075, 0.088, 0.125, 0.98],
            [0.24, 0.28, 0.38, 1.0],
        );

        let title = truncate_label(&modal.title, 28);
        self.draw_text(&title, mx + 36.0, my + 32.0, 28.0, true, [0.97, 0.98, 1.0, 1.0]);
        let sub = truncate_label(&modal.subtitle, 44);
        self.draw_text(&sub, mx + 36.0, my + 70.0, 17.0, false, [0.50, 0.55, 0.65, 1.0]);

        self.draw_rect(
            mx + 36.0,
            my + 110.0,
            mw - 72.0,
            1.0,
            0.0,
            0.0,
            [0.18, 0.21, 0.29, 1.0],
            [0.0; 4],
        );

        let opt_x = mx + 36.0;
        let opt_w = mw - 72.0;
        let mut oy = my + 132.0;

        for (idx, (label, action)) in modal.options.iter().enumerate() {
            let sel = idx == modal.selected;
            let destructive = matches!(action, ModalAction::UninstallApp { .. });
            if sel {
                let (fill, stroke, bar_col) = if destructive {
                    (
                        [0.32, 0.10, 0.12, 1.0],
                        [0.95, 0.35, 0.35, 1.0],
                        [0.95, 0.32, 0.32, 1.0],
                    )
                } else {
                    (
                        [0.14, 0.17, 0.24, 1.0],
                        [0.97, 0.98, 1.0, 1.0],
                        [247.0 / 255.0, 76.0 / 255.0, 0.0, 1.0],
                    )
                };
                self.draw_rect(opt_x, oy, opt_w, row_h, 14.0, 2.6, fill, stroke);
                self.draw_rect(
                    opt_x + 14.0,
                    oy + 18.0,
                    5.0,
                    28.0,
                    2.5,
                    0.0,
                    bar_col,
                    [0.0; 4],
                );
            } else {
                let (fill, stroke) = if destructive {
                    ([0.15, 0.09, 0.11, 0.95], [0.32, 0.15, 0.18, 1.0])
                } else {
                    ([0.095, 0.11, 0.155, 0.95], [0.16, 0.19, 0.26, 1.0])
                };
                self.draw_rect(opt_x, oy, opt_w, row_h, 14.0, 1.2, fill, stroke);
            }

            let col = match (sel, destructive) {
                (true, _) => [0.99, 0.99, 1.0, 1.0],
                (false, true) => [0.95, 0.48, 0.48, 1.0],
                (false, false) => [0.72, 0.77, 0.85, 1.0],
            };
            self.draw_text(label, opt_x + 32.0, oy + 19.0, 22.0, sel, col);
            oy += row_h + row_gap;
        }
    }

    fn draw_footer(
        &mut self,
        quick_items: &[QuickItem],
        apps: &[TvApp],
        focus: FocusZone,
        status_toast: Option<&str>,
    ) {
        self.draw_rect(
            96.0,
            976.0,
            WIDTH - 192.0,
            1.0,
            0.0,
            0.0,
            [0.118, 0.137, 0.188, 1.0],
            [0.0; 4],
        );

        let left_text = if let Some(toast) = status_toast {
            toast.to_string()
        } else {
            match focus {
                FocusZone::Quick(i) => quick_items
                    .get(i)
                    .map(|q| q.detail.clone())
                    .unwrap_or_default(),
                FocusZone::Apps(i) => apps
                    .get(i)
                    .map(|a| format!("{}  ·  {}", a.label, a.package))
                    .unwrap_or_default(),
            }
        };

        let left_col = if status_toast.is_some() {
            [0.97, 0.51, 0.29, 1.0]
        } else {
            [0.50, 0.55, 0.64, 1.0]
        };
        self.draw_text(&left_text, 96.0, 998.0, 19.0, false, left_col);

        let hints = "D-PAD Navigate   ·   OK Launch   ·   MENU Options";
        let (htex, hw, hh) = self.get_or_build_text(hints, 18.0, false);
        self.draw_tex(
            htex,
            WIDTH - 96.0 - hw,
            999.0,
            hw,
            hh,
            0.0,
            [0.38, 0.42, 0.51, 1.0],
        );
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        unsafe {
            if let Some((t, _, _)) = self.ferris_tex {
                glDeleteTextures(1, &t);
            }
            for t in self.app_textures.drain(..).flatten() {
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

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", collected.trim_end())
    } else {
        collected
    }
}
