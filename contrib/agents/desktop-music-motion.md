---
name: desktop-music-motion
description: "Strict motion, transition, animation and layout rules for a desktop music client built with egui 0.38 and fastframe (a Spotifast fork) on Linux, Windows and macOS. Use when adding, changing or reviewing anything that moves, fades, resizes, reflows or repaints: hover and press states, page changes, side panels, player bar, queue, lyrics, album colours, ambient light, popups, dialogs, toasts, drag and drop, window breakpoints, reduced motion, idle CPU."
---

# Desktop music client: motion and layout

Target: a fast, quiet, Spotify-like desktop app that feels fluid, with a few expressive moments. Stack: Rust, egui/eframe 0.38 (crmne fork), fastframe 0.19.

MUST and NEVER are binding. A rule here gives way only to an explicit instruction from the owner. If the code and this file disagree, say so before changing either.

## 0. Before writing anything

1. Read `src/motion.rs`, `src/ui/ambient.rs`, `src/theme.rs` (sizes and radii), `src/ui/mod.rs` (window composition), and `AGENTS.md` / `CONTRIBUTING.md`.
2. Extend what exists. Do not add a second motion module or an animation crate.
3. Keep the product's settled shape: one look tinted by the album, light and dark; no round shapes (radius 8 for large, 6 for controls, at most a quarter of the short side); full screen is the lyrics view with no extra buttons; the player bar keeps its buttons and hides those that do not fit.
4. Check every egui call against the version in `Cargo.lock`. Do not invent methods or parameters.
5. Check section 12 (known gaps) against the current code and fix the ones your change touches.

## 1. Principles

1. **Motion explains a change.** It says where something came from, where it went, or that input landed. If it says none of these, remove it.
2. **Answer on the same frame.** State, icon and label change on the frame of the input. Animation decorates the result and never delays it.
3. **Nothing moves at rest.** No playing song and no input means zero requested frames.
4. **Restraint by default.** Overshoot and scale effects exist only in the four hero moments: play/pause, like, track change, synced lyrics.
5. **Everything is interruptible.** A reversed or retargeted animation continues from the value on screen. It never jumps, queues or blocks input.
6. **Layout does not jump.** Late content fills space that was already reserved.
7. **Frequent actions get the least motion.** Keyboard navigation, list selection, typing, scrolling and seeking are instant.

## 2. Tokens

Use these names. No duration, curve, distance or spring number appears as a literal in a view.

### 2.1 Durations

| Token | Seconds | Use |
| --- | --- | --- |
| `INSTANT` | 0 | press fill, focus ring, keyboard selection, live drag, live resize |
| `QUICK` | 0.12 | hover in and out, icon swap, chip selection, small fade, any exit of a `STANDARD` entrance |
| `STANDARD` | 0.20 | element appearing, cover arriving, popup, panel closing, tab indicator |
| `EMPHASIS` | 0.30 | page arriving, panel opening, lyrics line lighting up |
| `FOLLOW` | 0.45 | programmatic scroll that follows the song |
| `COLOR` | 0.60 | every colour derived from the album cover |
| `AMBIENT` | 1.20 | ambient light rising or fading with play and pause |

- An exit is never longer than its entrance, and is shorter for anything that entered at `STANDARD` or more. Dialogs are the one exception (section 8).
- No tween started by the user exceeds 0.30, except `FOLLOW`, `COLOR` and `AMBIENT`, which block nothing. Springs are set by response, not duration.
- `QUICK`, `STANDARD`, `EMPHASIS` and `RISE` already exist in `motion.rs`; add the others beside them. When a fastframe component exposes a speed, map it to these values through the app's look, so both systems move alike.

### 2.2 Curves

| Token | egui function | Use |
| --- | --- | --- |
| `ENTER` | `cubic_out` | anything appearing or arriving |
| `EXIT` | `quadratic_in` | anything leaving |
| `MOVE` | `cubic_in_out` | an element that stays on screen and changes place or size |
| `STEADY` | `linear` | colour cross-fades, progress, endless loops |

NEVER use `back_out`: in egui 0.38 it overshoots by about 38 percent. NEVER use bounce or elastic curves.

### 2.3 Springs

Mass 1. A spring keeps position and velocity and can be retargeted at any time.

| Token | Damping ratio | Response | Stiffness | Damping | Overshoot | Settles in | Use |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `SPRING_SNAP` | 0.75 | 0.25 s | 632 | 37.7 | 2.7 % | 0.33 s | play button, heart, player bar cover |
| `SPRING_HERO` | 0.65 | 0.35 s | 322 | 23.3 | 6.7 % | 0.43 s | large cover, sung lyrics line |
| `SPRING_GLIDE` | 1.0 | 0.30 s | 439 | 41.9 | none | 0.39 s | positions: panels, reorder gaps, indicators, toast stack |

- Springs drive position, size, scale and rotation only. NEVER colour or opacity.
- Integrate with a time step of `stable_dt` capped at 1/30 s, in substeps no longer than 1/240 s.
- Snap to the target and stop asking for frames when the distance is under 0.5 point (0.005 for a 0 to 1 value) and the velocity is negligible.
- `SPRING_SNAP` and `SPRING_HERO` are reserved for the hero moments (section 6).

### 2.4 Distances and scales

| Token | Value | Use |
| --- | --- | --- |
| `RISE` | 8 pt | page, card play button, toast, track text |
| `RISE_SMALL` | 4 pt | popup, menu, reorder gap (each neighbour moves this far) |
| `PRESS_SCALE` | 0.96 | icon buttons, play buttons, covers while held |
| `HOVER_SCALE` | 1.05 | play buttons only |

Text rows, list items, tables, chips with labels and panels NEVER scale.

## 3. What egui does and does not do

egui redraws from scratch each frame. It has no layout animation, no shared-element transition, no spring, no exit animation for removed widgets (only `Window` has a fade-out), and no backdrop blur. Build what you need from the facts below, and do not fake what is missing.

| API | What it really does |
| --- | --- |
| `animate_bool*` | Moves 0 to 1 linearly and applies the easing on output. With an eased curve, **reversing midway jumps** (measured with `cubic_out`: 0.96 to 0.20 in one frame). |
| `animate_value_with_time` | Retargets from the current value without a jump, but is **linear only**. |
| First call for an id | Returns the target. A new widget does not animate in unless its id was first set to the off value. |
| `ui.multiply_opacity` | Fades what a `Ui` paints. |
| `ui.with_visual_transform` | Scales or moves painted shapes only; hit areas stay put. Right for press and hero scale. |
| `Area`, `Popup`, `Modal` | Fade in over the style's `animation_time`; they vanish at once. |
| `Panel::show_collapsible`, `show_switched` | Slide with an eased bool at the global `animation_time`, so they inherit the reversal jump and ignore the panel tokens. |
| `ScrollAnimation` | Duration-based programmatic scroll. |
| `Shadow`, `Mesh` | Soft shadows and gradients. Enough for glows; there is no blur of what is behind. |

### 3.1 Required helpers (in `motion.rs`)

- **tween**(id, target, duration, curve): stores start value, start time and target. On a new target it starts from the value now on screen. Replaces eased `animate_bool*` for anything that can reverse: hover, play button rise, panels, lyrics.
- **spring**(id, target, spring): stores position and velocity; same retargeting guarantee.
- **appear**(id): 0 on the first frame a thing is shown, then eases to 1. Use only for things that arrive by themselves, NEVER for rows recycled by a virtual list while scrolling.
- **presence**: keeps the last content of a leaving element and draws it until its exit ends. A leaving element takes no input.

All helpers: return the target at once under reduced motion; request a frame only while moving; return the target without requesting frames for ids that are off screen.

### 3.2 Identity

- Key animation state by what the thing is (track URI and occurrence, playlist id, page key), NEVER by row index in a list that can scroll, sort or change song.
- Drop state when the thing is gone.

### 3.3 Drawing while moving

- Move with a paint offset or transform, not by changing allocated sizes, in lists and tables.
- During a panel slide, column counts and table columns are computed from the **final** width, so grids reflow once.
- Do not animate font size. Lay out at one size and scale the glyphs, as full-screen lyrics already do. Do not switch font weight mid-animation; it changes line width and rewraps.

## 4. States of every control

| State | Change | Timing |
| --- | --- | --- |
| Hover | fill to the hover colour | `QUICK` in and out, `ENTER` |
| Press | `PRESS_SCALE` on buttons and covers; active fill on rows | down `INSTANT`, release `QUICK` |
| Keyboard focus | focus ring | `INSTANT`, both ways |
| Selected | accent or surface fill | `INSTANT` for rows, `QUICK` for chips and tabs |
| Disabled | reduced opacity (0.4 for unavailable songs) | `INSTANT` |
| Busy | spinner replaces the icon after 150 ms of waiting | no fade; fixed footprint |

- Every clickable thing MUST show hover, press and focus.
- Hit targets are at least 28 by 28 pt. Visuals may be smaller.
- Revealing row controls (play, heart, more) on hover MUST NOT move any text; their space is always reserved.
- Cursor changes, tooltips and context menus follow the desktop's habits. Never require hover to reach an action that has no keyboard or context-menu path.

## 5. Transitions between places

| Change | Spec |
| --- | --- |
| Open a page (click) | new content: opacity 0 to 1 and rise `RISE`, `EMPHASIS`, `ENTER`. The old page is gone at once. |
| Back / forward | opacity only, `STANDARD`. Restore the scroll position before the first visible frame. |
| Chip, tab or filter inside a page | content below fades, `QUICK`; the chips and header do not move. |
| Sort or filter a table | `INSTANT`. |
| Header colour wash | fades with its page, never ahead of it. |
| Loading to loaded | static skeleton cross-fades to content, `STANDARD`. Same geometry. |
| Sign-in, onboarding, app | fade, `EMPHASIS`. |
| Light / dark | keep the existing theme reveal. |
| Enter full-screen lyrics | panels fade out `STANDARD`; cover and lines fade in `EMPHASIS` with `RISE`. Leaving: `STANDARD`. |

- No horizontal page slides. No cover flying from a card to a header: egui has no shared elements.
- Never stagger list rows or grid cards.

## 6. The four hero moments

Only these may overshoot or scale past rest. One hero moment at a time per surface.

### 6.1 Play and pause
- Icon and playing state change on the input frame.
- Old icon fades out while the new one goes from scale 0.8 to 1.0, `QUICK`.
- Button: `PRESS_SCALE` while held, then `SPRING_SNAP` back to 1.
- Applies to the player bar, page header and card buttons alike.
- Card play button appears: opacity and `RISE` from below, `STANDARD`; leaves `QUICK`. Must survive fast pointer sweeps across a shelf without jumps.

### 6.2 Like
- Liking: the heart fills with the accent on the input frame, scales to 1.18 over 0.09 s, then `SPRING_SNAP` back to 1.
- Unliking: outline returns with a `QUICK` fade. No scale.
- A like that fails restores the state and shows a toast.
- No particles.

### 6.3 Track change
- Keep the old cover, title and artist until the new cover is ready (hold at most 2 s, then show the placeholder). Never flash an empty square.
- Cover: cross-fade `STANDARD`; in the player bar scale 0.92 to 1 with `SPRING_SNAP`; in full screen 0.96 to 1 with `SPRING_HERO`.
- Title and artist: old fades out `QUICK`; new fades in `STANDARD` sliding `RISE` from the right for next and autoplay, from the left for previous.
- Album colours cross-fade over `COLOR` (section 7).
- Skipping repeatedly retargets; it never queues. Under 0.3 s between skips, show text at once.
- The queue removes the started row and closes the gap with `SPRING_GLIDE`.

### 6.4 Synced lyrics
- Sung line: colour to accent over `EMPHASIS`, `ENTER`; in full screen it grows to 1.15 with `SPRING_HERO`. The previous line returns over `EMPHASIS`.
- Follow scroll: `FOLLOW`; the sung line sits 20 % from the top.
- Line wrapping is computed for the grown size, so growth never rewraps.
- Any manual scroll stops following at once; only the Follow button or a click on a line resumes it.
- Unsynced lyrics: no highlight, no scale.
- Lines near the top and bottom edges fade by position, not by time.

## 7. Album colour

- One source: the colours of the playing cover. Accent, window and panel tint, player bar tint, header wash of the playing item and ambient light all cross-fade **together** over `COLOR`, `STEADY`.
- Until the new cover's colours arrive, keep the previous ones. Never pass through the default accent between two songs.
- Text and icons stay readable at every step: apply the existing luminance limits to the interpolated colour.
- Colour changes NEVER use a spring.
- Ambient light: rises and fades with `AMBIENT`; drifts slowly at 20 frames a second or less; panels keep at least 90 % opacity; it is decoration and follows section 9.

## 8. Surfaces

| Surface | Required behaviour |
| --- | --- |
| Top bar | never animates on navigation. Back and forward enable instantly. Search field focus: outline `INSTANT`. Badges (device, update) fade `STANDARD` in a slot already measured. |
| Library sidebar | rows: hover only. Filter chips: list fades `QUICK`. List and grid switch: fade `QUICK`. Reorder: neighbours shift `RISE_SMALL` with `SPRING_GLIDE`; 2 pt accent drop line. Resize: 1:1 with the pointer. Show or hide: slide `EMPHASIS` open, `STANDARD` closed. Expanded cover art: height `STANDARD`, `MOVE`. |
| Home | greeting, chips, quick tiles, shelves in that order. Quick tiles: hover fill and play button. Shelves scroll with the platform's own inertia; no auto-advance. |
| Playlist, album, artist, show, liked | hero and table appear with the page transition. Clicking the hero cover opens it in a dialog. Sticky header appears by scroll position, not by time. Scroll shadow depends on offset only. |
| Track table | row hover `QUICK`, and `INSTANT` while scrolling. Playing row: accent title and playing bars. Removed rows close with `SPRING_GLIDE`; added rows fade `STANDARD`. |
| Search | results replace in place with a `QUICK` fade, only after the debounce. Never animate per keystroke. |
| Library pages, settings | page transition only. Toggles: knob `QUICK`. Settings search filters instantly. |
| Queue panel and page | tabs: content fades `QUICK`. Drag reorder as in the sidebar. Resize edge line fades `QUICK`. |
| Lyrics and friends panels | share the right edge with the queue. Swapping between them: content cross-fades `QUICK`, width does not move. Friends activity updates in place with no motion. |
| Player bar | transport and extras never move. Seek bar: 1:1 while dragging, thumb appears `QUICK` on hover, position updates are not eased across a seek. Volume: 1:1. Active shuffle, repeat, queue: accent `QUICK`. |
| Visualizer | off by default; spectrum or waveform behind the controls; never lowers control contrast; follows section 9. |
| Devices popup | fade in with `RISE_SMALL` from its button, `QUICK`; closes at once. Device rows never reorder while open. |
| Context menus, popovers, tooltips | fade `QUICK`, no slide, no scale; close at once. |
| Dialogs | fastframe `DialogEntrance::Fade` (0.18 s each way). Esc and outside click work during the entrance. |
| Toasts | in: fade and `RISE`, `STANDARD`; out: `QUICK`; stack shifts with `SPRING_GLIDE`. Above the player bar, at the right. They never take focus. |
| Banners | push the page once, content fades `STANDARD`; no slide of the whole page. |
| Drag and drop | the chip follows the pointer 1:1 at 0.9 opacity. A valid target shows fill or line `INSTANT`. Cancel removes the chip at once. |
| Loading | static skeletons shaped like the content. NEVER shimmer or pulse. |
| Empty and error | fade `STANDARD`; the retry button is usable at once. |
| Window | live resize is never animated. |

## 9. Reduced motion, focus and idle

### 9.1 Reduced motion
- On when the system asks (already read on Linux, Windows and macOS) **or** when the app's own "Reduce motion" setting is on (add it under Appearance).
- Then: every duration is 0, springs return their target, scale stays 1, no programmatic scroll animation, ambient light and visualizer hold a still frame, playing bars become the static audio-lines icon, spinners are still.
- Colour, fill, icon and position still change, instantly. No information is lost.
- Test it: each new animation needs a case proving it is instant.

### 9.2 Focus and visibility

| Window | Interaction motion | Continuous motion (visualizer, ambient, playing bars) | Information (clock, seek bar, sung line) |
| --- | --- | --- | --- |
| Focused | on | on, at its rate | live |
| Visible, not focused | finishes what started | **holds its frame, asks for nothing** | clock and seek bar once a second; sung line at its timestamp, no animation |
| Minimized, covered, locked, tray | none | none | none |

- Continuous motion advances its own phase only while it runs, so it resumes where it stopped instead of jumping.
- Energy saver: continuous motion at half rate, at most 30 frames a second.

### 9.3 Frames
- `request_repaint()` only while a value is changing. Timers and slow loops use `request_repaint_after`.
- Rates: visualizer as the user set it; ambient 20 a second; playing bars 15 a second.
- Ask only when the thing is visible (`is_rect_visible`).
- No allocation or layout work added per frame just to animate.
- Never block the UI thread; decode and colour extraction stay off it.

## 10. Layout

The structure is fixed: top bar across the window, library, page, one right panel (queue, lyrics or friends), player bar. Do not add, move or merge regions.

### 10.1 Metrics
| Item | Value |
| --- | --- |
| Spacing steps | 4, 8, 12, 16, 24, 32 pt |
| Gap between panels and window edge | 8 |
| Page padding | 24 |
| Card width / gap | 172 / 14 |
| Row height: normal / compact / thin | 56 / 48 / 36 |
| Player bar | 88 |
| Top bar | 56 (48 with the custom Windows title bar) |
| Library width | 210 to 600 |
| Right panel width | 280 to 560 |
| Window minimum | 760 by 520 |

Use the constants in `theme.rs` and `widgets.rs`; new spacing values come from the steps above. Sizes are egui points, so scaling factors apply by themselves.

### 10.2 Narrow windows: the queue goes first
Let page minimum be the larger of 480 and the top bar's least width. As the window narrows:

1. The page shrinks to its minimum.
2. The right panel shrinks to 280.
3. The library shrinks to 210.
4. The right panel **closes**, without changing the saved preference. With a 480 page this is below 1002 pt; it reopens at 1048 or wider, so it does not flicker at the edge.
5. The library stays down to the window minimum. Only a tiling window manager forcing less than 714 pt hides it.

- While closed this way: the queue button opens the Queue page; lyrics open full screen; friends open as a 280 pt overlay from the right, closed by Esc or an outside click.
- The app MUST NOT raise the window's minimum width to make room for the right panel.
- Automatic closing and reopening is `INSTANT`.

### 10.3 Inside the page
| Width available | Rule |
| --- | --- |
| Quick tiles | columns = width divided by 300, between 2 and 4 |
| Track table over 560 / 760 / 920 | more columns appear in that order of priority; title is never dropped |
| Hero cover | 212 above 720 wide, else 160 |
| Player bar sides | 30 % each, between 200 and 420; buttons that do not fit hide |
| Full screen | cover beside lyrics from 900 wide; lyrics no wider than 640 beside it |

- Long text ellipsizes on one line in rows and cards (card subtitle: two), with the full text in a tooltip.
- Nothing scrolls horizontally except shelves.
- Scroll position survives panel changes and resizes.

## 11. Never
- Animate keyboard navigation, typing, live drag, live resize or wheel scrolling.
- Use overshoot outside the four hero moments.
- Loop anything while the music is paused.
- Delay an action until an animation ends.
- Shimmer, parallax, stagger, confetti, breathing buttons, marquee titles that start by themselves.
- Flash more than three times a second.
- Use motion or colour as the only sign of a state.
- Write a duration or spring number in a view.

## 12. Known gaps in the fork (read on 2026-12-23, branch `claude/eloquent-fermi-wry24u`, commit 22c785c)

These come from reading the code; only the egui behaviour was run. Re-check each before fixing.

1. `motion::toggle` uses an eased `animate_bool`: card hover and the rising play button jump when the pointer leaves midway. Replace with **tween**.
2. The ambient light takes the cover colours directly, so it snaps on a new song, and can pass through the accent while they load.
3. Ambient drift follows the frame clock, so it jumps after a pause in frames; unfocused it still draws at 10 frames a second, and visualizers run at half rate instead of holding.
4. Playing bars keep drawing when the window is not focused.
5. The full-screen queue column's edge fade uses a literal 0.15 s and ignores reduced motion.
6. The side lyrics panel switches to bold halfway through lighting a line (possible rewrap), and keys its state by line number only.
7. The window minimum width grows while a right panel is open, which contradicts 10.2.
8. Player bar tint (0.45 s) and theme colours (1.0 s) move at different speeds.

## 13. Review checklist

Answer each with yes before calling work done.

- [ ] Can I say what the motion explains?
- [ ] Do state and icon change on the input frame?
- [ ] Tokens only, no literals?
- [ ] Reversing it halfway, fast, causes no jump? (test: toggle twice within the duration)
- [ ] Is the exit no longer than the entrance?
- [ ] Overshoot only in a hero moment?
- [ ] Instant under reduced motion, with no information lost?
- [ ] Idle and paused: no frame requested? (test with `fastframe_ui::motion::requested_frame` or the viewport's repaint delay)
- [ ] Unfocused: continuous motion holds; minimized: nothing draws?
- [ ] State keyed by identity, and sane in a virtual list?
- [ ] No layout jump, no text rewrap during motion?
- [ ] Checked in demo mode (`cargo run --features demo -- --demo`) at 760, 1000 and 1440 wide, light and dark, keyboard only?
- [ ] Recorded before and after when the change moves?
- [ ] Says which of Linux, Windows and macOS were really run?

## Basis

Chosen for this app, not copied from one system: restraint with frequent actions and cancellable motion (Apple HIG), fast entrances and faster exits (Microsoft Fluent, Nielsen Norman Group), pause and disable controls (WCAG 2.2.2 and 2.3.3), and the behaviour of egui 0.38 and fastframe 0.19. The token values and springs are design choices of this skill; tune them on the real app and change them here first.
