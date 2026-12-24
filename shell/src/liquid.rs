//! The liquid background: ui/index.html's WebGL canvas, ported verbatim
//! (domain-warped sine fields, pointer ripple, `t = ms/1000 + 8`) as a
//! glow `PaintCallback` behind the translucent chrome. Light theme
//! applies the stylesheet's `invert(1) hue-rotate(180deg)` at .45
//! opacity over `--ink` in-shader.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use egui::{Color32, CornerRadius, PaintCallback, Painter, Rect, Vec2};
use egui_glow::{glow, CallbackFn};

const VERT: &str = "#version 150 core
in vec2 a;void main(){gl_Position=vec4(a,0.,1.);}";

const FRAG: &str = r#"#version 150 core
uniform vec2 r,m;uniform float t;uniform float l;
out vec4 frag_color;
void main(){vec2 uv=(gl_FragCoord.xy*2.-r)/min(r.x,r.y);vec2 q=uv*.85;
float d=length(uv-m);q+=.12*exp(-d*d*5.)*sin(d*18.-t*3.);
for(float i=1.;i<5.;i++){q+=.55/i*vec2(sin(i*q.y+t*.21+i),cos(i*q.x-t*.17+i*1.7));}
float a=.5+.5*sin(q.x*1.6+q.y);float b=.5+.5*sin(q.y*2.1-q.x+2.);
float edge=pow(1.-abs(sin(q.x+q.y*1.3)),7.);
vec3 col=vec3(.012,.015,.04);
col+=vec3(.20,.09,.55)*pow(a,3.)*.75;col+=vec3(.02,.34,.50)*pow(b,4.)*.6;
col+=mix(vec3(.25,.75,1.),vec3(1.,.35,.8),a)*edge*.32;
col*=1.-.28*dot(uv*.5,uv*.5);
if(l>.5){vec3 inv=vec3(1.)-clamp(col,0.,1.);
vec3 hue=vec3(dot(inv,vec3(-.574,1.43,.144)),dot(inv,vec3(.426,.43,.144)),dot(inv,vec3(.426,1.43,-.856)));
col=mix(vec3(.933,.941,1.),clamp(hue,0.,1.),.45);}
frag_color=vec4(col,1.);}"#;

/// `location.search.includes('still')` in the design; here an env flag
/// freezes the field (and the repaint loop) for captures.
pub fn still() -> bool {
    static STILL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STILL.get_or_init(|| {
        let Some(value) = std::env::var_os("FENOVIA_STILL") else {
            return false;
        };
        let normalized = value.to_string_lossy().trim().to_ascii_lowercase();
        !matches!(normalized.as_str(), "" | "0" | "false" | "no" | "off")
    })
}

struct GlState {
    program: glow::Program,
    vao: glow::VertexArray,
    _buffer: glow::Buffer,
    u_r: Option<glow::UniformLocation>,
    u_m: Option<glow::UniformLocation>,
    u_t: Option<glow::UniformLocation>,
    u_l: Option<glow::UniformLocation>,
}

thread_local! {
    static LIQUID_GL: RefCell<Option<GlState>> = const { RefCell::new(None) };
    static LIQUID_FAILED: Cell<bool> = const { Cell::new(false) };
}

fn build(gl: &glow::Context) -> Option<GlState> {
    use glow::HasContext as _;
    unsafe {
        let compile = |ty: u32, src: &str| -> Option<glow::Shader> {
            let shader = gl.create_shader(ty).ok()?;
            gl.shader_source(shader, src);
            gl.compile_shader(shader);
            if gl.get_shader_compile_status(shader) {
                Some(shader)
            } else {
                eprintln!(
                    "[fenovia] liquid shader: {}",
                    gl.get_shader_info_log(shader)
                );
                gl.delete_shader(shader);
                None
            }
        };
        let Some(vs) = compile(glow::VERTEX_SHADER, VERT) else {
            return None;
        };
        let Some(fs) = compile(glow::FRAGMENT_SHADER, FRAG) else {
            gl.delete_shader(vs);
            return None;
        };
        let Some(program) = gl.create_program().ok() else {
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            return None;
        };
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            eprintln!(
                "[fenovia] liquid link: {}",
                gl.get_program_info_log(program)
            );
            gl.detach_shader(program, vs);
            gl.detach_shader(program, fs);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            gl.delete_program(program);
            return None;
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);

        let Some(vao) = gl.create_vertex_array().ok() else {
            gl.delete_program(program);
            return None;
        };
        let Some(buffer) = gl.create_buffer().ok() else {
            gl.delete_vertex_array(vao);
            gl.delete_program(program);
            return None;
        };
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        let mut bytes = Vec::with_capacity(24);
        for v in [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
        let Some(loc) = gl.get_attrib_location(program, "a") else {
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.delete_buffer(buffer);
            gl.delete_vertex_array(vao);
            gl.delete_program(program);
            return None;
        };
        gl.enable_vertex_attrib_array(loc);
        gl.vertex_attrib_pointer_f32(loc, 2, glow::FLOAT, false, 0, 0);
        gl.bind_vertex_array(None);
        let u_r = gl.get_uniform_location(program, "r");
        let u_m = gl.get_uniform_location(program, "m");
        let u_t = gl.get_uniform_location(program, "t");
        let u_l = gl.get_uniform_location(program, "l");
        Some(GlState {
            program,
            vao,
            _buffer: buffer,
            u_r,
            u_m,
            u_t,
            u_l,
        })
    }
}

/// Paint the field over `rect` on `painter` (a background-layer painter).
/// `mouse` is the stylesheet's normalised pointer position. Only the
/// intersecting part of `visible` is rasterised (the callback stays full `rect`).
pub fn paint(
    painter: &Painter,
    rect: Rect,
    visible: Rect,
    ink: Color32,
    light: bool,
    t: f32,
    mouse: Vec2,
) {
    painter.rect_filled(rect, CornerRadius::ZERO, ink);
    let light_f = if light { 1.0 } else { 0.0 };
    painter.add(PaintCallback {
        rect,
        callback: Arc::new(CallbackFn::new(move |info, painter| {
            use glow::HasContext as _;
            let gl = painter.gl();
            let vp = info.viewport_in_pixels();
            LIQUID_GL.with(|cell| {
                let mut slot = cell.borrow_mut();
                if slot.is_none() {
                    if LIQUID_FAILED.with(|failed| failed.get()) {
                        return;
                    }
                    match build(gl) {
                        Some(state) => *slot = Some(state),
                        None => {
                            LIQUID_FAILED.with(|failed| failed.set(true));
                            return;
                        }
                    }
                }
                let Some(state) = slot.as_ref() else {
                    return;
                };
                unsafe {
                    let mut restore = None;
                    if visible != rect {
                        let [sw_u, sh_u] = info.screen_size_px;
                        let sw = sw_u as i32;
                        let sh = sh_u as i32;
                        if vp.left_px == 0
                            && vp.from_bottom_px == 0
                            && vp.width_px == sw
                            && vp.height_px == sh
                        {
                            let inter = visible.intersect(info.clip_rect);
                            if inter.width() <= 0.0 || inter.height() <= 0.0 {
                                return;
                            }
                            let ppp = info.pixels_per_point;
                            let x0 = ((inter.min.x * ppp).round() as i32).clamp(0, sw);
                            let x1 = ((inter.max.x * ppp).round() as i32).clamp(x0, sw);
                            let y0 = ((inter.min.y * ppp).round() as i32).clamp(0, sh);
                            let y1 = ((inter.max.y * ppp).round() as i32).clamp(y0, sh);
                            let w = x1 - x0;
                            let h = y1 - y0;
                            if w <= 0 || h <= 0 {
                                return;
                            }
                            let clip = info.clip_rect_in_pixels();
                            gl.scissor(x0, sh - y1, w, h);
                            restore = Some((
                                clip.left_px,
                                clip.from_bottom_px,
                                clip.width_px,
                                clip.height_px,
                            ));
                        }
                    }
                    gl.bind_vertex_array(Some(state.vao));
                    gl.use_program(Some(state.program));
                    gl.uniform_2_f32(state.u_r.as_ref(), vp.width_px as f32, vp.height_px as f32);
                    gl.uniform_2_f32(state.u_m.as_ref(), mouse.x, mouse.y);
                    gl.uniform_1_f32(state.u_t.as_ref(), t);
                    gl.uniform_1_f32(state.u_l.as_ref(), light_f);
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    gl.bind_vertex_array(None);
                    if let Some((x, y, w, h)) = restore {
                        gl.scissor(x, y, w, h);
                    }
                }
            });
        })),
    });
}
