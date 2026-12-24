//! Whether the desktop asks for less motion: Windows' "Animation effects",
//! macOS's "Reduce motion" and GNOME's "Animations". When it does, the
//! interface shows where each animation ends at once: egui's own easing and
//! scrolling to a place, the reveal of a new theme, the fades that follow
//! the song, the lyrics, and rows making room for a drag.

use std::time::{Duration, Instant};

/// How long an answer is trusted before the system is asked again.
const RECHECK: Duration = Duration::from_secs(1);

/// egui's easing time for hover, expansion and similar state changes.
pub const ANIMATION_TIME: f32 = QUICK;

/// The lengths every animation picks from, so the whole interface moves at
/// one pace. A hover or a press answers in [`QUICK`]; something appearing,
/// such as a card's play button or a cover that has loaded, takes
/// [`STANDARD`]; a whole page arriving takes [`EMPHASIS`].
pub const QUICK: f32 = 0.12;
/// See [`QUICK`].
pub const STANDARD: f32 = 0.2;
/// See [`QUICK`].
pub const EMPHASIS: f32 = 0.3;

/// A change that must land on the frame of the input: press fill, focus
/// ring, keyboard selection, live drag and resize.
pub const INSTANT: f32 = 0.0;
/// A programmatic scroll that follows the playing song.
pub const FOLLOW: f32 = 0.45;
/// Every colour derived from the album cover.
pub const COLOR: f32 = 0.6;
/// The ambient light rising or fading with play and pause.
pub const AMBIENT: f32 = 1.2;

/// How far, in points, something that appears rises into place.
pub const RISE: f32 = 8.0;
/// How far a popup, a menu or a reorder gap moves.
pub const RISE_SMALL: f32 = 4.0;
/// The scale of a button or a cover while it is held.
pub const PRESS_SCALE: f32 = 0.96;
/// The scale of a play button under the pointer.
pub const HOVER_SCALE: f32 = 1.05;

/// An easing curve from 0 to 1.
pub type Curve = fn(f32) -> f32;

/// Anything appearing or arriving.
pub const ENTER: Curve = egui::emath::easing::cubic_out;
/// Anything leaving.
pub const EXIT: Curve = egui::emath::easing::quadratic_in;
/// Something that stays on screen and changes place or size.
pub const MOVE: Curve = egui::emath::easing::cubic_in_out;
/// Colour cross-fades, progress and endless loops.
pub const STEADY: Curve = egui::emath::easing::linear;

/// A spring of mass 1, which keeps its position and velocity and can be
/// retargeted at any time. Springs drive position, size, scale and rotation,
/// never colour or opacity.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
}

/// Play button, heart and the player bar's cover.
pub const SPRING_SNAP: Spring = Spring {
    stiffness: 632.0,
    damping: 37.7,
};
/// The large cover and the sung lyrics line.
pub const SPRING_HERO: Spring = Spring {
    stiffness: 322.0,
    damping: 23.3,
};
/// Positions: panels, reorder gaps, indicators and the toast stack.
pub const SPRING_GLIDE: Spring = Spring {
    stiffness: 439.0,
    damping: 41.9,
};

/// Where a [`tween`] stands: it left `from` for `to` at `started`.
#[derive(Clone, Copy)]
struct Tween {
    from: f32,
    to: f32,
    started: f64,
    length: f32,
    curve: Curve,
}

impl Tween {
    fn at(&self, now: f64) -> (f32, bool) {
        let progress = if self.length > 0.0 {
            (((now - self.started) as f32) / self.length).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if progress >= 1.0 {
            (self.to, false)
        } else {
            (
                self.from + (self.to - self.from) * (self.curve)(progress),
                true,
            )
        }
    }
}

/// Eases towards `target` over `seconds` along `curve`. A new target starts
/// from the value now on screen, so reversing midway never jumps. The first
/// answer for an id is the target itself, and so is every answer when less
/// motion is asked for. Asks for frames only while moving.
pub fn tween(
    ctx: &egui::Context,
    id: egui::Id,
    target: f32,
    seconds_long: f32,
    curve: Curve,
) -> f32 {
    let now = ctx.input(|input| input.time);
    let length = seconds(ctx, seconds_long);
    let (value, moving) = ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_insert_with(id, || Tween {
            from: target,
            to: target,
            started: now,
            length: 0.0,
            curve,
        });
        if state.to != target {
            let (on_screen, _) = state.at(now);
            *state = Tween {
                from: on_screen,
                to: target,
                started: now,
                length,
                curve,
            };
        }
        if length <= 0.0 {
            state.length = 0.0;
        }
        state.at(now)
    });
    if moving {
        ctx.request_repaint();
    }
    value
}

/// Cross-fades a colour towards `target` over `seconds`, a channel at a time
/// and linearly, so a song's colours all arrive together.
pub fn tween_color(
    ctx: &egui::Context,
    id: egui::Id,
    target: egui::Color32,
    seconds_long: f32,
) -> egui::Color32 {
    let channels = target.to_array();
    let [r, g, b, a] = std::array::from_fn(|index| {
        tween(
            ctx,
            id.with(index),
            f32::from(channels[index]),
            seconds_long,
            STEADY,
        )
        .round() as u8
    });
    egui::Color32::from_rgba_premultiplied(r, g, b, a)
}

/// Eases towards on (1) or off (0): in over `enter` seconds, out over `exit`
/// seconds, which should be no longer. Reversible at any moment.
pub fn transition(ctx: &egui::Context, id: egui::Id, on: bool, enter: f32, exit: f32) -> f32 {
    let (target, length, curve) = if on {
        (1.0, enter, ENTER)
    } else {
        (0.0, exit, EXIT)
    };
    tween(ctx, id, target, length, curve)
}

/// Eases toward `on` over `seconds`, decelerating as it lands: 0 is off,
/// 1 is on. The first answer for an id is where it stands, with nothing
/// to animate from, and none animates when less motion is asked for.
pub fn toggle(ctx: &egui::Context, id: egui::Id, on: bool, seconds_long: f32) -> f32 {
    tween(ctx, id, f32::from(u8::from(on)), seconds_long, ENTER)
}

/// Where a [`spring`] stands, and the frame it last moved on.
#[derive(Clone, Copy)]
struct SpringState {
    value: f32,
    velocity: f32,
    frame: u64,
}

/// Moves towards `target` on a spring. A new target keeps the velocity it
/// has, so it never jumps or stops dead. `rest` is the distance under which
/// it settles: 0.5 for points, 0.005 for a 0 to 1 value. The first answer for
/// an id, and every answer when less motion is asked for, is the target.
pub fn spring(ctx: &egui::Context, id: egui::Id, target: f32, spring: Spring, rest: f32) -> f32 {
    let frame = ctx.cumulative_frame_nr();
    let dt = ctx.input(|input| input.stable_dt).min(1.0 / 30.0);
    let instant = reduced(ctx);
    let (value, moving) = ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_insert_with(id, || SpringState {
            value: target,
            velocity: 0.0,
            frame,
        });
        if instant {
            *state = SpringState {
                value: target,
                velocity: 0.0,
                frame,
            };
            return (target, false);
        }
        // A second ask within one frame reads where the first one got to.
        if state.frame != frame {
            state.frame = frame;
            let steps = (dt * 240.0).ceil().max(1.0);
            let step = dt / steps;
            for _ in 0..steps as u32 {
                let pull =
                    spring.stiffness * (target - state.value) - spring.damping * state.velocity;
                state.velocity += pull * step;
                state.value += state.velocity * step;
            }
        }
        if (target - state.value).abs() < rest && state.velocity.abs() < rest * 20.0 {
            state.value = target;
            state.velocity = 0.0;
            (target, false)
        } else {
            (state.value, true)
        }
    });
    if moving {
        ctx.request_repaint();
    }
    value
}

/// How far something that has just arrived is: 0 on the first frame it is
/// shown, easing to 1 over `seconds`. It starts over once a frame passes
/// without it. For things that arrive by themselves, never for rows a list
/// recycles while scrolling.
pub fn appear(ctx: &egui::Context, id: egui::Id, seconds_long: f32) -> f32 {
    let now = ctx.input(|input| input.time);
    let frame = ctx.cumulative_frame_nr();
    let started = ctx.data_mut(|data| {
        let entry = data.get_temp_mut_or_insert_with(id, || (frame, now));
        if frame > entry.0 + 1 {
            entry.1 = now;
        }
        entry.0 = frame;
        entry.1
    });
    let length = seconds(ctx, seconds_long);
    if length <= 0.0 {
        return 1.0;
    }
    let progress = (((now - started) as f32) / length).clamp(0.0, 1.0);
    if progress < 1.0 {
        ctx.request_repaint();
    }
    ENTER(progress)
}

/// Keeps what a leaving element last showed, so it can be drawn until its
/// exit ends. Answers the content to draw and how much of it shows; `None`
/// once it is gone. A leaving element (content of `None`) must take no input.
pub fn presence<T: Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    id: egui::Id,
    content: Option<T>,
    enter: f32,
    exit: f32,
) -> Option<(T, f32)> {
    let here = content.is_some();
    // A first sight of something that is here rises from nothing.
    if here && ctx.data(|data| data.get_temp::<T>(id)).is_none() {
        tween(ctx, id.with("shown"), 0.0, INSTANT, STEADY);
    }
    let shown = transition(ctx, id.with("shown"), here, enter, exit);
    let content = match content {
        Some(content) => {
            ctx.data_mut(|data| data.insert_temp(id, content.clone()));
            Some(content)
        }
        None => ctx.data(|data| data.get_temp::<T>(id)),
    };
    if !here && shown <= 0.0 {
        ctx.data_mut(|data| data.remove::<T>(id));
        return None;
    }
    content.map(|content| (content, shown))
}

/// Eases from 0 to 1 over `seconds` each time `key` changes for `id`, such
/// as the page shown in one place: how far the new one has arrived.
pub fn enter(ctx: &egui::Context, id: egui::Id, key: u64, seconds_long: f32) -> f32 {
    let now = ctx.input(|input| input.time);
    let started = ctx.data_mut(|data| {
        let entry = data.get_temp_mut_or_insert_with(id, || (key, f64::NEG_INFINITY));
        if entry.0 != key {
            *entry = (key, now);
        }
        entry.1
    });
    let length = seconds(ctx, seconds_long);
    if length <= 0.0 {
        return 1.0;
    }
    let progress = ((now - started) as f32 / length).clamp(0.0, 1.0);
    if progress < 1.0 {
        ctx.request_repaint();
    }
    egui::emath::easing::cubic_out(progress)
}

/// The system's preference, asked at most once a second.
#[derive(Default)]
pub struct Motion {
    reduced: bool,
    checked: Option<Instant>,
    /// What the Linux desktop portal said at the last check.
    desktop: Option<bool>,
}

impl Motion {
    /// Whether less motion is asked for, as of the last check.
    pub fn reduced(&self) -> bool {
        self.reduced
    }

    /// Asks the system again when the last answer is a second old, and
    /// answers whether the preference changed. `desktop_animations` is what
    /// the Linux desktop portal last said about animations, if anything.
    /// The portal wakes the app when that changes, and nothing asks again
    /// a second later, so a new answer from it applies at once.
    pub fn refresh(&mut self, now: Instant, desktop_animations: Option<bool>) -> bool {
        if desktop_animations == self.desktop
            && self
                .checked
                .is_some_and(|checked| now.duration_since(checked) < RECHECK)
        {
            return false;
        }
        self.checked = Some(now);
        self.desktop = desktop_animations;
        self.set(system_reduced(desktop_animations))
    }

    /// Takes `reduced` as the preference, and answers whether it changed.
    pub fn set(&mut self, reduced: bool) -> bool {
        let changed = self.reduced != reduced;
        self.reduced = reduced;
        changed
    }
}

/// Sets egui's easing and scrolling for `reduced`, none when less motion is
/// asked for, and keeps it for the views' own animations to read.
pub fn apply(ctx: &egui::Context, reduced: bool) {
    let time = if reduced { 0.0 } else { ANIMATION_TIME };
    let scroll = if reduced {
        egui::style::ScrollAnimation::none()
    } else {
        egui::style::ScrollAnimation::default()
    };
    ctx.all_styles_mut(|style| {
        style.animation_time = time;
        style.scroll_animation = scroll;
    });
    ctx.data_mut(|data| data.insert_temp(reduced_id(), reduced));
}

fn reduced_id() -> egui::Id {
    egui::Id::unique("spotifast-reduced-motion")
}

/// Whether less motion is asked for, as last applied to `ctx`.
pub fn reduced(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(reduced_id()))
        .unwrap_or(false)
}

/// How long an animation of `seconds` takes: none when less motion is asked
/// for, so it shows where it ends at once.
pub fn seconds(ctx: &egui::Context, seconds: f32) -> f32 {
    if reduced(ctx) { 0.0 } else { seconds }
}

/// A scroll to a place over `seconds`, or at once when less motion is asked
/// for.
pub fn scroll(ctx: &egui::Context, seconds: f32) -> egui::style::ScrollAnimation {
    if reduced(ctx) {
        egui::style::ScrollAnimation::none()
    } else {
        egui::style::ScrollAnimation::duration(seconds)
    }
}

#[cfg(windows)]
fn system_reduced(_desktop_animations: Option<bool>) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled: windows_sys::core::BOOL = 1;
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut windows_sys::core::BOOL).cast(),
            0,
        )
    };
    read != 0 && enabled == 0
}

#[cfg(target_os = "macos")]
fn system_reduced(_desktop_animations: Option<bool>) -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_reduced(desktop_animations: Option<bool>) -> bool {
    desktop_animations == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_is_asked_at_most_once_a_second() {
        let mut motion = Motion::default();
        let start = Instant::now();
        motion.refresh(start, None);
        motion.set(true);
        assert!(!motion.refresh(start + Duration::from_millis(500), None));
        assert!(motion.reduced(), "a fresh answer is kept");
    }

    #[test]
    fn a_change_is_reported_once() {
        let mut motion = Motion::default();
        assert!(motion.set(true));
        assert!(!motion.set(true));
        assert!(motion.set(false));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn linux_follows_the_desktops_animations_setting() {
        assert!(system_reduced(Some(false)));
        assert!(!system_reduced(Some(true)));
        assert!(!system_reduced(None));
    }

    /// The portal wakes the app once when its switch changes; that answer
    /// applies then, even within a second of the last check.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn a_portal_change_applies_within_the_second() {
        let mut motion = Motion::default();
        let start = Instant::now();
        assert!(!motion.refresh(start, Some(true)));
        assert!(motion.refresh(start + Duration::from_millis(100), Some(false)));
        assert!(motion.reduced());
        assert!(
            !motion.refresh(start + Duration::from_millis(200), Some(false)),
            "an unchanged answer waits out the second"
        );
        assert!(motion.refresh(start + Duration::from_millis(300), Some(true)));
        assert!(!motion.reduced());
    }

    /// A place shows its first page where it stands; a page that replaces
    /// it rises in from nothing, unless less motion is asked for.
    #[test]
    fn a_new_page_enters_and_the_first_one_stands() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("place");
        let at = |key: u64, time: f64| {
            let mut value = 0.0;
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| value = enter(ui.ctx(), id, key, EMPHASIS));
            output.textures_delta.clear();
            value
        };
        assert_eq!(at(1, 0.0), 1.0, "nothing to come from");
        assert_eq!(at(2, 1.0), 0.0, "a new page starts out of sight");
        let halfway = at(2, 1.0 + f64::from(EMPHASIS) / 2.0);
        assert!(halfway > 0.5 && halfway < 1.0, "eased out: {halfway}");
        assert_eq!(at(2, 2.0), 1.0);
        apply(&ctx, true);
        assert_eq!(at(3, 3.0), 1.0, "less motion shows it at once");
    }

    /// Runs one frame at `time` and answers what `read` saw.
    fn frame<T>(ctx: &egui::Context, time: f64, mut read: impl FnMut(&egui::Context) -> T) -> T {
        let mut value = None;
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| value = Some(read(ui.ctx())));
        output.textures_delta.clear();
        value.expect("the frame ran")
    }

    #[test]
    fn reversing_a_tween_midway_continues_from_the_value_on_screen() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("reverse");
        let at = |time, on| frame(&ctx, time, |ctx| transition(ctx, id, on, STANDARD, QUICK));
        assert_eq!(at(0.0, false), 0.0);
        assert_eq!(at(1.0, true), 0.0);
        let halfway = at(1.1, true);
        assert!(halfway > 0.5 && halfway < 1.0, "eased out: {halfway}");
        assert_eq!(at(1.1, false), halfway, "no jump when reversed");
        let leaving = at(1.14, false);
        assert!(leaving < halfway && leaving > 0.0, "{leaving}");
        assert_eq!(at(2.0, false), 0.0);
        apply(&ctx, true);
        assert_eq!(at(3.0, true), 1.0, "less motion answers at once");
    }

    #[test]
    fn a_tween_at_rest_asks_for_no_frames() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("rest");
        let delay = |time| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                tween(ui.ctx(), id, 1.0, STANDARD, ENTER);
            });
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        // egui asks for a frame or two of its own as a context starts.
        for step in 0..4 {
            delay(f64::from(step));
        }
        assert_eq!(delay(5.0), Duration::MAX);
    }

    #[test]
    fn a_spring_overshoots_settles_and_keeps_still_with_less_motion() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("spring");
        let at = |time, target| {
            frame(&ctx, time, |ctx| {
                spring(ctx, id, target, SPRING_HERO, 0.005)
            })
        };
        assert_eq!(at(0.0, 0.0), 0.0);
        let mut highest = 0.0_f32;
        let mut last = 0.0;
        for step in 1..90 {
            last = at(f64::from(step) / 60.0, 1.0);
            highest = highest.max(last);
        }
        assert!(highest > 1.02 && highest < 1.12, "{highest}");
        assert_eq!(last, 1.0, "it snaps to rest");
        apply(&ctx, true);
        assert_eq!(at(2.0, 0.0), 0.0);
    }

    #[test]
    fn something_new_appears_from_nothing_and_again_after_it_left() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("appear");
        let shown = |time| frame(&ctx, time, |ctx| appear(ctx, id, STANDARD));
        assert_eq!(shown(0.0), 0.0);
        assert_eq!(shown(1.0), 1.0);
        frame(&ctx, 2.0, |_| ());
        frame(&ctx, 3.0, |_| ());
        assert_eq!(shown(4.0), 0.0, "back after a gap");
    }

    #[test]
    fn a_leaving_element_keeps_its_content_until_its_exit_ends() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("presence");
        let at = |time, content: Option<&'static str>| {
            frame(&ctx, time, |ctx| {
                presence(ctx, id, content, STANDARD, QUICK)
            })
        };
        assert_eq!(at(0.0, None), None);
        assert_eq!(at(1.0, Some("toast")), Some(("toast", 0.0)));
        assert_eq!(at(2.0, Some("toast")), Some(("toast", 1.0)));
        assert_eq!(at(3.0, None), Some(("toast", 1.0)));
        let (content, leaving) = at(3.06, None).expect("still leaving");
        assert_eq!(content, "toast");
        assert!(leaving > 0.0 && leaving < 1.0, "{leaving}");
        assert_eq!(at(4.0, None), None);
    }

    #[test]
    fn reduced_motion_turns_egui_easing_off() {
        let ctx = egui::Context::default();
        apply(&ctx, true);
        assert_eq!(ctx.global_style().animation_time, 0.0);
        assert_eq!(
            ctx.global_style().scroll_animation,
            egui::style::ScrollAnimation::none()
        );
        apply(&ctx, false);
        assert_eq!(ctx.global_style().animation_time, ANIMATION_TIME);
        assert_eq!(
            ctx.global_style().scroll_animation,
            egui::style::ScrollAnimation::default()
        );
    }

    /// The views' own animations read the same preference: none with less
    /// motion, their own length otherwise.
    #[test]
    fn the_views_own_animations_follow_the_preference() {
        let ctx = egui::Context::default();
        assert_eq!(seconds(&ctx, 0.3), 0.3, "motion until told otherwise");
        apply(&ctx, true);
        assert_eq!(seconds(&ctx, 0.3), 0.0);
        assert_eq!(scroll(&ctx, 0.45), egui::style::ScrollAnimation::none());
        apply(&ctx, false);
        assert_eq!(seconds(&ctx, 0.3), 0.3);
        assert_eq!(
            scroll(&ctx, 0.45),
            egui::style::ScrollAnimation::duration(0.45)
        );
    }
}
