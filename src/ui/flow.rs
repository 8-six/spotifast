//! The flowing backdrop of the full-screen lyrics and the Now Playing view:
//! the playing cover, already blurred, bent by slow waves on the GPU.
//!
//! One triangle and one fragment shader sample the small blurred texture, so
//! the cost does not grow with the artwork. It moves only while a song plays
//! in a focused window and motion is not reduced; otherwise the last frame
//! holds and nothing asks for another. Without OpenGL, or when the shader
//! does not build, the caller paints its still backdrop instead.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use egui::{Rect, TextureHandle};

/// How long one cover takes to melt into the next, in seconds.
const MELT: f32 = 1.0;
/// The time between frames while the backdrop flows: 30 a second, and half
/// of that while saving energy.
const FRAME: Duration = Duration::from_millis(33);
const SAVING_FRAME: Duration = Duration::from_millis(66);
/// The longest step the flow takes in one frame, so a stalled or hidden
/// window resumes where it stopped rather than jumping.
const LONGEST_STEP: f32 = 0.1;

/// Whether, and how fast, the backdrop may move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pace {
    /// Paused, unfocused or out of sight: hold the frame.
    Held,
    /// Reduced motion: hold, and change covers at once.
    Instant,
    Flowing,
    Saving,
}

/// Where the flow and the melt between covers have got to.
#[derive(Default)]
struct Timeline {
    /// Seconds the backdrop has flowed.
    phase: f32,
    /// How far the new cover has replaced the old, from 0 to 1.
    melt: f32,
    last: Option<f64>,
}

impl Timeline {
    /// Moves to `now` and returns when the next frame is wanted.
    fn advance(&mut self, now: f64, pace: Pace) -> Option<Duration> {
        let step = self
            .last
            .map_or(0.0, |last| ((now - last) as f32).clamp(0.0, LONGEST_STEP));
        let frame = match pace {
            Pace::Flowing => Some(FRAME),
            Pace::Saving => Some(SAVING_FRAME),
            Pace::Held | Pace::Instant => None,
        };
        if frame.is_some() {
            self.phase += step;
            self.last = Some(now);
        } else {
            // Time spent held is not flowed through on resuming.
            self.last = None;
        }
        if frame.is_none() {
            self.melt = 1.0;
        } else if self.melt < 1.0 {
            self.melt = (self.melt + step / MELT).min(1.0);
        }
        frame
    }
}

#[derive(Default)]
pub struct Flow {
    /// Set once the window has an OpenGL context.
    gpu: Option<Arc<Gpu>>,
    now: Option<TextureHandle>,
    before: Option<TextureHandle>,
    timeline: Timeline,
}

impl Flow {
    /// The window draws with OpenGL, so the backdrop can flow.
    pub fn enable(&mut self) {
        self.gpu = Some(Arc::default());
    }

    /// Frees the GPU objects before their context goes.
    pub fn destroy(&mut self, gl: &glow::Context) {
        if let Some(gpu) = self.gpu.take()
            && let Ok(mut program) = gpu.program.lock()
            && let Some(program) = program.take()
        {
            program.destroy(gl);
        }
        self.now = None;
        self.before = None;
    }

    /// Paints `cover`, flowing, over `rect`, and asks for the next frame.
    /// `false` when the GPU cannot, and the caller paints something still.
    pub(crate) fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        cover: &TextureHandle,
        opacity: f32,
        pace: Pace,
    ) -> bool {
        let Some(gpu) = &self.gpu else {
            return false;
        };
        if gpu.failed.load(Ordering::Relaxed) {
            return false;
        }
        if self.now.as_ref().map(TextureHandle::id) != Some(cover.id()) {
            self.before = self.now.replace(cover.clone());
            self.timeline.melt = if self.before.is_some() { 0.0 } else { 1.0 };
        }
        let frame = self.timeline.advance(ui.input(|input| input.time), pace);
        if self.timeline.melt >= 1.0 {
            self.before = None;
        }
        if let Some(frame) = frame
            && ui.is_rect_visible(rect)
        {
            ui.ctx().request_repaint_after(frame);
        }
        let image = cover.resolution_vec2();
        let scale = crate::ui::lyrics::cover_uv(rect.size(), image).size();
        let draw = Draw {
            now: cover.id(),
            before: self.before.as_ref().map_or(cover.id(), TextureHandle::id),
            melt: self.timeline.melt,
            phase: self.timeline.phase,
            opacity,
            scale: [scale.x, scale.y],
        };
        let gpu = Arc::clone(gpu);
        let ctx = ui.ctx().clone();
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_, painter| {
                if !gpu.draw(painter, draw) {
                    // Painted still from the next frame on.
                    ctx.request_repaint();
                }
            })),
        });
        true
    }
}

#[derive(Clone, Copy)]
struct Draw {
    now: egui::TextureId,
    before: egui::TextureId,
    melt: f32,
    phase: f32,
    opacity: f32,
    scale: [f32; 2],
}

/// What the paint callback shares with the app.
#[derive(Default)]
struct Gpu {
    program: Mutex<Option<Program>>,
    failed: AtomicBool,
}

impl Gpu {
    fn draw(&self, painter: &egui_glow::Painter, draw: Draw) -> bool {
        let gl = painter.gl();
        let (Some(now), Some(before)) = (painter.texture(draw.now), painter.texture(draw.before))
        else {
            return true;
        };
        let Ok(mut program) = self.program.lock() else {
            return true;
        };
        if program.is_none() {
            match Program::new(gl) {
                Ok(built) => *program = Some(built),
                Err(error) => {
                    log::warn!("the flowing backdrop cannot be drawn: {error}");
                    self.failed.store(true, Ordering::Relaxed);
                    return false;
                }
            }
        }
        if let Some(program) = program.as_ref() {
            program.draw(gl, now, before, draw);
        }
        true
    }
}

struct Program {
    program: glow::Program,
    buffer: glow::Buffer,
    /// Absent on OpenGL 2 without vertex array objects.
    array: Option<glow::VertexArray>,
    position: u32,
    melt: Option<glow::UniformLocation>,
    phase: Option<glow::UniformLocation>,
    opacity: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
}

const VERTEX: &str = r"
#if NEW_SHADER_INTERFACE
in vec2 a_position;
out vec2 v_uv;
#else
attribute vec2 a_position;
varying vec2 v_uv;
#endif
void main() {
    v_uv = vec2(a_position.x + 1.0, 1.0 - a_position.y) * 0.5;
    gl_Position = vec4(a_position, 0.0, 1.0);
}
";

/// The cover is bent by two layers of slow waves, made a little more
/// saturated, held dark enough for white words over any art (luminance is
/// capped), shaded downwards, and dithered so the dark gradients do not band.
const FRAGMENT: &str = r"
#if defined(GL_ES)
#if defined(GL_FRAGMENT_PRECISION_HIGH)
precision highp float;
#else
precision mediump float;
#endif
#endif
uniform sampler2D u_now;
uniform sampler2D u_before;
uniform float u_melt;
uniform float u_phase;
uniform float u_opacity;
uniform vec2 u_scale;
#if NEW_SHADER_INTERFACE
in vec2 v_uv;
out vec4 f_color;
#define COLOR f_color
#define SAMPLE texture
#else
varying vec2 v_uv;
#define COLOR gl_FragColor
#define SAMPLE texture2D
#endif
vec3 art(sampler2D cover, vec2 uv) {
    vec4 texel = SAMPLE(cover, uv);
    return texel.rgb + vec3(0.07) * (1.0 - texel.a);
}
void main() {
    float t = u_phase;
    vec2 p = v_uv;
    p += 0.11 * vec2(sin(p.y * 3.1 + t * 0.23), cos(p.x * 2.7 - t * 0.19));
    p += 0.07 * vec2(sin((p.x + p.y) * 4.3 - t * 0.31), cos((p.x - p.y) * 3.7 + t * 0.27));
    vec2 uv = (p - 0.5) * u_scale * 0.82 + 0.5;
    uv = 1.0 - abs(1.0 - mod(uv, 2.0));
    vec3 color = mix(art(u_before, uv), art(u_now, uv), u_melt);
    vec3 weights = vec3(0.2126, 0.7152, 0.0722);
    color = clamp(mix(vec3(dot(color, weights)), color, 1.35), 0.0, 1.0) * 0.62;
    color *= min(1.0, 0.28 / max(dot(color, weights), 0.001));
    color *= mix(1.0, 0.66, v_uv.y);
    float grain = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    color += (grain - 0.5) / 255.0;
    COLOR = vec4(color * u_opacity, u_opacity);
}
";

impl Program {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        let version = egui_glow::ShaderVersion::get(gl);
        let header = format!(
            "{}#define NEW_SHADER_INTERFACE {}\n",
            version.version_declaration(),
            i32::from(version.is_new_shader_interface())
        );
        // SAFETY: called from egui's paint callback or painter thread, with
        // its context current; every object made here is kept or deleted.
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, &format!("{header}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    let error = gl.get_shader_info_log(shader);
                    gl.delete_shader(shader);
                    gl.delete_program(program);
                    return Err(error);
                }
                gl.attach_shader(program, shader);
                shaders.push(shader);
            }
            gl.link_program(program);
            for shader in shaders {
                gl.detach_shader(program, shader);
                gl.delete_shader(shader);
            }
            if !gl.get_program_link_status(program) {
                let error = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(error);
            }
            let position = gl
                .get_attrib_location(program, "a_position")
                .ok_or("no vertex attribute")?;
            gl.use_program(Some(program));
            for (name, unit) in [("u_now", 0), ("u_before", 1)] {
                gl.uniform_1_i32(gl.get_uniform_location(program, name).as_ref(), unit);
            }
            // One triangle that covers the viewport.
            let corners: [f32; 6] = [-1.0, -1.0, 3.0, -1.0, -1.0, 3.0];
            let bytes: Vec<u8> = corners.iter().flat_map(|v| v.to_ne_bytes()).collect();
            let buffer = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            let arrays = gl.version().major >= 3
                || gl
                    .supported_extensions()
                    .iter()
                    .any(|name| name.ends_with("_vertex_array_object"));
            let array = if arrays {
                let array = gl.create_vertex_array()?;
                gl.bind_vertex_array(Some(array));
                gl.enable_vertex_attrib_array(position);
                gl.vertex_attrib_pointer_f32(position, 2, glow::FLOAT, false, 8, 0);
                gl.bind_vertex_array(None);
                Some(array)
            } else {
                None
            };
            Ok(Self {
                program,
                buffer,
                array,
                position,
                melt: gl.get_uniform_location(program, "u_melt"),
                phase: gl.get_uniform_location(program, "u_phase"),
                opacity: gl.get_uniform_location(program, "u_opacity"),
                scale: gl.get_uniform_location(program, "u_scale"),
            })
        }
    }

    /// egui sets its own program, buffers and texture unit again after every
    /// callback, so nothing here is restored for it.
    fn draw(&self, gl: &glow::Context, now: glow::Texture, before: glow::Texture, draw: Draw) {
        // SAFETY: the objects belong to this context, which is current.
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_1_f32(self.melt.as_ref(), draw.melt);
            gl.uniform_1_f32(self.phase.as_ref(), draw.phase);
            gl.uniform_1_f32(self.opacity.as_ref(), draw.opacity);
            gl.uniform_2_f32(self.scale.as_ref(), draw.scale[0], draw.scale[1]);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(before));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(now));
            if let Some(array) = self.array {
                gl.bind_vertex_array(Some(array));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.bind_vertex_array(None);
            } else {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.buffer));
                gl.enable_vertex_attrib_array(self.position);
                gl.vertex_attrib_pointer_f32(self.position, 2, glow::FLOAT, false, 8, 0);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.disable_vertex_attrib_array(self.position);
            }
        }
    }

    fn destroy(self, gl: &glow::Context) {
        // SAFETY: called with the context that made these still current.
        unsafe {
            gl.delete_program(self.program);
            gl.delete_buffer(self.buffer);
            if let Some(array) = self.array {
                gl.delete_vertex_array(array);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_runs_only_while_it_may_and_resumes_where_it_stopped() {
        let mut timeline = Timeline {
            melt: 1.0,
            ..Timeline::default()
        };
        assert_eq!(timeline.advance(10.0, Pace::Flowing), Some(FRAME));
        timeline.advance(10.05, Pace::Flowing);
        let held_at = timeline.phase;
        assert!(held_at > 0.0);
        assert_eq!(timeline.advance(10.1, Pace::Held), None, "asks for nothing");
        assert_eq!(timeline.advance(20.0, Pace::Held), None);
        timeline.advance(60.0, Pace::Flowing);
        assert_eq!(timeline.phase, held_at, "no jump on resuming");
        timeline.advance(70.0, Pace::Flowing);
        assert!(timeline.phase - held_at <= LONGEST_STEP + 1e-5);
        assert_eq!(timeline.advance(70.1, Pace::Saving), Some(SAVING_FRAME));
    }

    #[test]
    fn a_new_cover_melts_in_over_a_second_and_at_once_when_held() {
        let mut timeline = Timeline::default();
        let mut now = 0.0;
        timeline.advance(now, Pace::Flowing);
        for _ in 0..5 {
            now += 0.1;
            timeline.advance(now, Pace::Flowing);
        }
        assert!((timeline.melt - 0.5).abs() < 0.01);
        timeline.melt = 0.0;
        assert_eq!(timeline.advance(now + 0.1, Pace::Instant), None);
        assert_eq!(timeline.melt, 1.0);
    }
}
