//! The liquid background: ui/index.html's WebGL canvas, ported verbatim
//! (domain-warped sine fields, pointer ripple, `t = ms/1000 + 8`) as a
//! glow `PaintCallback` behind the translucent chrome. Light theme
//! applies the stylesheet's `invert(1) hue-rotate(180deg)` at .45
//! opacity over `--ink` in-shader.

use std::cell::RefCell;
use std::sync::Arc;

use egui::{Color32, CornerRadius, PaintCallback, Painter, Rect, Vec2};
use egui_glow::{glow, CallbackFn};

const VERT: &str = "attribute vec2 a;void main(){gl_Position=vec4(a,0.,1.);}";

const FRAG: &str = r#"precision mediump float;uniform vec2 r,m;uniform float t;uniform float l;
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
gl_FragColor=vec4(col,1.);}"#;

/// `location.search.includes('still')` in the design; here an env flag
/// freezes the field (and the repaint loop) for captures.
pub fn still() -> bool {
    std::env::var_os("FENOVIA_STILL").is_some()
}

struct GlState {
    program: glow::Program,
    vao: glow::VertexArray,
}

thread_local! {
    static LIQUID_GL: RefCell<Option<GlState>> = const { RefCell::new(None) };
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
                None
            }
        };
        let vs = compile(glow::VERTEX_SHADER, VERT)?;
        let fs = compile(glow::FRAGMENT_SHADER, FRAG)?;
        let program = gl.create_program().ok()?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            eprintln!(
                "[fenovia] liquid link: {}",
                gl.get_program_info_log(program)
            );
            return None;
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);

        let vao = gl.create_vertex_array().ok()?;
        gl.bind_vertex_array(Some(vao));
        let buffer = gl.create_buffer().ok()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        let mut bytes = Vec::with_capacity(24);
        for v in [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
        let loc = gl.get_attrib_location(program, "a")?;
        gl.enable_vertex_attrib_array(loc);
        gl.vertex_attrib_pointer_f32(loc, 2, glow::FLOAT, false, 0, 0);
        gl.bind_vertex_array(None);
        Some(GlState { program, vao })
    }
}

/// Paint the field over `rect` on `painter` (a background-layer painter).
/// `mouse` is the stylesheet's normalised pointer position.
pub fn paint(painter: &Painter, rect: Rect, ink: Color32, light: bool, t: f32, mouse: Vec2) {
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
                    *slot = build(gl);
                }
                let Some(state) = slot.as_ref() else {
                    return;
                };
                unsafe {
                    gl.bind_vertex_array(Some(state.vao));
                    gl.use_program(Some(state.program));
                    gl.uniform_2_f32(
                        gl.get_uniform_location(state.program, "r").as_ref(),
                        vp.width_px as f32,
                        vp.height_px as f32,
                    );
                    gl.uniform_2_f32(
                        gl.get_uniform_location(state.program, "m").as_ref(),
                        mouse.x,
                        mouse.y,
                    );
                    gl.uniform_1_f32(gl.get_uniform_location(state.program, "t").as_ref(), t);
                    gl.uniform_1_f32(
                        gl.get_uniform_location(state.program, "l").as_ref(),
                        light_f,
                    );
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    gl.bind_vertex_array(None);
                }
            });
        })),
    });
}
