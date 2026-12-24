//! The flowing backdrop of the full-screen lyrics and the Now Playing view:
//! broad fields of the playing cover's colours, drifting slowly on the GPU.
//!
//! The colours are held dark enough for white words, and every field is wider
//! than half the view, so no shape has an edge to read. One triangle and one
//! fragment shader draw it, with no textures. It moves only while a song plays
//! in a focused window and motion is not reduced; otherwise the last frame
//! holds and nothing asks for another. Without OpenGL, or when the shader
//! does not build, the caller paints its still backdrop instead.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use egui::Rect;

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

/// The backdrop's colours: the ground, then three fields on it.
pub(crate) type Colors = [[f32; 3]; 4];

/// The greys a cover without a hue gives.
const NEUTRAL: Colors = [
    [0.110, 0.110, 0.118],
    [0.169, 0.169, 0.180],
    [0.135, 0.135, 0.145],
    [0.155, 0.155, 0.165],
];
/// How light the ground and each field are, so the whole stays between about
/// 0.10 and 0.16 and white words stand out everywhere.
const LUMINANCE: [f32; 4] = [0.09, 0.21, 0.165, 0.135];
/// The most a hue is saturated.
const SATURATION: f32 = 0.82;

/// The backdrop's colours for a cover's `palette` (its main colours, the
/// accent first): its own hues, livened and held dark, or neutral greys.
pub(crate) fn colors(palette: &[[u8; 3]]) -> Colors {
    let hues: Vec<(f32, f32)> = palette
        .iter()
        .filter(|rgb| crate::images::has_hue(**rgb))
        .map(|rgb| hue_and_saturation(*rgb))
        .take(3)
        .collect();
    let Some(&first) = hues.first() else {
        return NEUTRAL;
    };
    // A cover with fewer hues gets neighbours of the ones it has.
    let field = |index: usize, turn: f32| {
        let (hue, saturation) = hues
            .get(index)
            .copied()
            .unwrap_or((first.0 + turn, first.1));
        (hue, (saturation * 1.35).clamp(0.45, SATURATION))
    };
    [
        shade(field(0, 0.0), LUMINANCE[0]),
        shade(field(0, 0.0), LUMINANCE[1]),
        shade(field(1, 28.0), LUMINANCE[2]),
        shade(field(2, -28.0), LUMINANCE[3]),
    ]
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The hue in degrees and the saturation of `rgb`.
fn hue_and_saturation(rgb: [u8; 3]) -> (f32, f32) {
    let [r, g, b] = rgb.map(|channel| f32::from(channel) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let delta = max - min;
    let hue = if delta <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (hue, if max <= 0.0 { 0.0 } else { delta / max })
}

/// The colour of `hue` and `saturation` with the luminance `target`.
fn shade((hue, saturation): (f32, f32), target: f32) -> [f32; 3] {
    let pure = [5.0, 3.0, 1.0].map(|offset: f32| {
        let k = (offset + hue.rem_euclid(360.0) / 60.0) % 6.0;
        1.0 - saturation * k.min(4.0 - k).clamp(0.0, 1.0)
    });
    let light = luminance(pure);
    if target <= light {
        pure.map(|channel| channel * target / light)
    } else {
        // A dark hue such as blue reaches the luminance only by paling.
        let pale = (target - light) / (1.0 - light);
        pure.map(|channel| channel + (1.0 - channel) * pale)
    }
}

#[derive(Default)]
pub struct Flow {
    /// Set once the window has an OpenGL context.
    gpu: Option<Arc<Gpu>>,
    /// The colours melting out, and those melting in.
    before: Option<Colors>,
    target: Option<Colors>,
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
    }

    /// Paints `colors`, flowing, over `rect` with corners of `radius` points,
    /// and asks for the next frame. `false` when the GPU cannot, and the
    /// caller paints something still.
    pub(crate) fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        radius: f32,
        colors: Colors,
        opacity: f32,
        pace: Pace,
    ) -> bool {
        let Some(gpu) = &self.gpu else {
            return false;
        };
        if gpu.failed.load(Ordering::Relaxed) {
            return false;
        }
        let shown = self.shown().unwrap_or(colors);
        if self.target != Some(colors) {
            self.timeline.melt = if self.target.is_some() { 0.0 } else { 1.0 };
            // A change amid a melt carries on from what is on screen.
            self.before = Some(shown);
            self.target = Some(colors);
        }
        let frame = self.timeline.advance(ui.input(|input| input.time), pace);
        if let Some(frame) = frame
            && ui.is_rect_visible(rect)
        {
            ui.ctx().request_repaint_after(frame);
        }
        let draw = Draw {
            colors: self.shown().unwrap_or(colors),
            phase: self.timeline.phase,
            opacity,
            radius,
        };
        let gpu = Arc::clone(gpu);
        let ctx = ui.ctx().clone();
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                let viewport = info.viewport_in_pixels();
                let size = [viewport.width_px as f32, viewport.height_px as f32];
                let radius = draw.radius * info.pixels_per_point;
                if !gpu.draw(painter, Draw { radius, ..draw }, size) {
                    // Painted still from the next frame on.
                    ctx.request_repaint();
                }
            })),
        });
        true
    }

    /// The colours as the melt has them now.
    fn shown(&self) -> Option<Colors> {
        let target = self.target?;
        let before = self.before.unwrap_or(target);
        let t = self.timeline.melt;
        Some(std::array::from_fn(|field| {
            std::array::from_fn(|c| egui::lerp(before[field][c]..=target[field][c], t))
        }))
    }
}

#[derive(Clone, Copy)]
struct Draw {
    colors: Colors,
    phase: f32,
    opacity: f32,
    radius: f32,
}

/// What the paint callback shares with the app.
#[derive(Default)]
struct Gpu {
    program: Mutex<Option<Program>>,
    failed: AtomicBool,
}

impl Gpu {
    fn draw(&self, painter: &egui_glow::Painter, draw: Draw, size: [f32; 2]) -> bool {
        let gl = painter.gl();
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
            program.draw(gl, draw, size);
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
    colors: Option<glow::UniformLocation>,
    phase: Option<glow::UniformLocation>,
    opacity: Option<glow::UniformLocation>,
    size: Option<glow::UniformLocation>,
    radius: Option<glow::UniformLocation>,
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

/// Three wide Gaussian fields wander over the ground colour, under a slight
/// vignette, dithered so the dark gradients do not band, with rounded corners.
const FRAGMENT: &str = r"
#if defined(GL_ES)
#if defined(GL_FRAGMENT_PRECISION_HIGH)
precision highp float;
#else
precision mediump float;
#endif
#endif
uniform vec3 u_colors[4];
uniform float u_phase;
uniform float u_opacity;
uniform vec2 u_size;
uniform float u_radius;
#if NEW_SHADER_INTERFACE
in vec2 v_uv;
out vec4 f_color;
#define COLOR f_color
#else
varying vec2 v_uv;
#define COLOR gl_FragColor
#endif
float field(vec2 p, vec2 centre) {
    vec2 d = p - centre;
    return exp(-dot(d, d) * 1.7);
}
void main() {
    float t = u_phase;
    float wide = u_size.x / max(u_size.y, 1.0);
    vec2 p = (v_uv - 0.5) * vec2(wide, 1.0);
    p += 0.12 * vec2(sin(p.y * 1.9 + t * 0.29), cos(p.x * 1.7 - t * 0.23));
    vec2 reach = vec2(0.42 * wide, 0.34);
    vec2 a = reach * vec2(sin(t * 0.23) - 0.55, cos(t * 0.19) * 0.9 - 0.3);
    vec2 b = reach * vec2(cos(t * 0.17) * 0.8 + 0.6, sin(t * 0.21 + 2.0));
    vec2 c = reach * vec2(sin(t * 0.13 + 4.0), cos(t * 0.25 + 1.0) * 0.7 + 0.7);
    vec3 color = u_colors[0];
    color = mix(color, u_colors[1], field(p, a));
    color = mix(color, u_colors[2], field(p, b) * 0.95);
    color = mix(color, u_colors[3], field(p, c) * 0.9);
    color *= 1.0 - 0.18 * smoothstep(0.3, 0.9, length(v_uv - 0.5) * 1.25);
    float grain = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    color += (grain - 0.5) / 255.0;
    vec2 half_size = u_size * 0.5;
    vec2 corner = abs(v_uv * u_size - half_size) - (half_size - u_radius);
    float outside = length(max(corner, 0.0)) + min(max(corner.x, corner.y), 0.0) - u_radius;
    float alpha = u_opacity * clamp(0.5 - outside, 0.0, 1.0);
    COLOR = vec4(color * alpha, alpha);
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
                colors: gl.get_uniform_location(program, "u_colors"),
                phase: gl.get_uniform_location(program, "u_phase"),
                opacity: gl.get_uniform_location(program, "u_opacity"),
                size: gl.get_uniform_location(program, "u_size"),
                radius: gl.get_uniform_location(program, "u_radius"),
            })
        }
    }

    /// egui sets its own program and buffers again after every callback, so
    /// nothing here is restored for it.
    fn draw(&self, gl: &glow::Context, draw: Draw, size: [f32; 2]) {
        // SAFETY: the objects belong to this context, which is current.
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_3_f32_slice(self.colors.as_ref(), draw.colors.as_flattened());
            gl.uniform_1_f32(self.phase.as_ref(), draw.phase);
            gl.uniform_1_f32(self.opacity.as_ref(), draw.opacity);
            gl.uniform_2_f32(self.size.as_ref(), size[0], size[1]);
            gl.uniform_1_f32(self.radius.as_ref(), draw.radius);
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
    fn a_covers_hues_are_kept_dark_and_a_grey_cover_stays_neutral() {
        assert_eq!(colors(&[[128, 128, 128], [240, 240, 240]]), NEUTRAL);
        for palette in [
            vec![[255, 0, 0]],
            vec![[0, 0, 255], [255, 255, 0], [0, 255, 0]],
            vec![[255, 250, 180]],
        ] {
            let colors = colors(&palette);
            for (color, target) in colors.iter().zip(LUMINANCE) {
                assert!((luminance(*color) - target).abs() < 0.01, "{color:?}");
                // White words keep well over 7:1 on every field.
                let linear = luminance(color.map(|c| c.powf(2.2)));
                assert!(1.05 / (linear + 0.05) > 7.0);
            }
        }
        let blue = colors(&[[0, 0, 255]])[1];
        assert!(blue[2] > blue[0] * 2.0, "the hue survives: {blue:?}");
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
