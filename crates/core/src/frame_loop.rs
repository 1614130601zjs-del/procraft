//! The render thread's loop, apart from the window it draws into: it sleeps until a frame is asked
//! for (or one is due), draws it, and presents it. Nothing changing on screen, it draws nothing and
//! doesn't wake; the app away, it draws nothing at all; a window that gives no image is asked again
//! less and less often, never in a tight loop.
// (the desktop draws from its own loop: only the tablet apps' render thread and the tests use it)
#![cfg_attr(not(any(target_os = "android", target_os = "ios", test)), allow(dead_code))]

use std::time::{Duration, Instant};

use procraft_engine::profile::Profile;
use procraft_gpu::{Gpu, wgpu};

use crate::Shared;
use crate::activity::Counts;
use crate::pacing::{Pacer, Plan, Timeline};

/// What the render loop draws into: the window's surface, or a test's stand-in for one.
pub(crate) trait Screen {
    /// An image of the window, drawn into and then presented.
    type Image;

    /// Configures for `size` pixels (asking for wide colour if `wide`): the format drawn in and the
    /// colours the screen shows, or none if it can't be (yet).
    fn configure(&mut self, gpu: &Gpu, size: (u32, u32), wide: bool) -> Option<(wgpu::TextureFormat, Profile)>;

    /// The next image to draw into (waiting for one, if the window has none free).
    fn acquire(&mut self) -> Acquired<Self::Image>;

    /// Where `image` is drawn.
    fn view(&self, image: &Self::Image) -> wgpu::TextureView;

    /// Shows `image`.
    fn present(&mut self, image: Self::Image);

    /// The screen's refreshes as last told, where the system tells them (see [`crate::pacing`]), fresh
    /// or not; `drawing`: frames are being drawn, so they are to be kept told.
    fn refreshes(&mut self, _drawing: bool) -> Option<Timeline> {
        None
    }

    /// Whether the GPU has finished the work sent so far (looked at, not waited for).
    fn gpu_idle(&mut self) -> bool {
        true
    }

    /// Whether the GPU is still at the work sent up to the last frame shown (looked at, never
    /// waited on): the next frame waits for it, the canvas let go meanwhile (see [`COALESCE_MOST`]).
    fn behind(&mut self) -> bool {
        false
    }
}

/// The longest a frame waits for the GPU to get through the frame before it (and all sent with it):
/// while it waits, the canvas is free (touches, the interface, a save go on), and whatever comes is
/// taken by the frame once the GPU is done, one frame however much came. Drawn at once instead, on
/// a GPU seconds behind, each frame's work queued behind the last, and the canvas was held while a
/// frame's own work waited its turn (2 to 5 s on a tablet's Mali on OpenGL ES). Past this the frame
/// is drawn all the same (a GPU that never finishes is lost, and said so elsewhere).
const COALESCE_MOST: Duration = Duration::from_secs(3);

/// How often a frame waiting for the GPU looks at it again (a frame asked for wakes it sooner).
const BEHIND_LOOK_EVERY: Duration = Duration::from_millis(1);

/// How often the loop, resting while a stroke is open, looks for its pen input waiting for the
/// frames (see `Shared::pen_waits_for_frames`), should an event's wake have come just as it looked.
const PEN_LOOK_EVERY: Duration = Duration::from_millis(4);

/// Frames resting this long (none wanted) are timed to the refreshes again after missing too many
/// latches (see [`Pacer::strained`]).
const REST: Duration = Duration::from_millis(300);

/// How often the GPU is looked at while a frame handed over may still be being drawn (see
/// [`Pacer::drawn`]).
const GPU_LOOK_EVERY: Duration = Duration::from_micros(500);

/// Looks at the GPU at `now` for the last frame handed over, if its end isn't known yet: drawn, or
/// not by its latch, or not by `next_begins` (the next frame's beginning, which doesn't wait for
/// it). When to look again, if it is still unknown.
fn look_at_gpu<S: Screen>(
    screen: &mut S,
    pacer: &mut Pacer,
    now: Instant,
    next_begins: Option<Instant>,
) -> Option<Instant> {
    let until = pacer.drawn_unknown_until()?;
    if screen.gpu_idle() {
        pacer.drawn(now);
        return None;
    }
    let until = next_begins.map_or(until, |n| n.min(until));
    if now >= until {
        pacer.not_drawn_by(now);
        return None;
    }
    Some((now + GPU_LOOK_EVERY).min(until))
}

/// What asking the window for an image gave.
pub(crate) enum Acquired<T> {
    Ready(T),
    /// One that shows, though the surface would do better configured again.
    Suboptimal(T),
    /// None: the surface must be configured again first.
    Outdated,
    /// None for now (a timeout, the window out of sight).
    Unavailable,
}

/// How long the loop waits before asking again after `failures` asks in a row gave nothing: a few
/// milliseconds at first, doubling to a quarter of a second, so a window that gives no image for
/// a while (or a surface that can't be configured) is asked four times a second, not 250.
pub(crate) fn retry_wait(failures: u32) -> Duration {
    (RETRY_FIRST * 2u32.saturating_pow(failures.min(8))).min(RETRY_MOST)
}

const RETRY_FIRST: Duration = Duration::from_millis(4);
const RETRY_MOST: Duration = Duration::from_millis(250);

/// A frame that holds the canvas longer than this is logged: touches wait on it.
const SLOW_FRAME: Duration = Duration::from_millis(200);

/// How often an image kept while frames are held looks whether they still are (their end wakes
/// it sooner).
const HOLD_LOOK_EVERY: Duration = Duration::from_millis(50);

/// Why the render loop ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The session said stop (the window is going).
    Stopped,
    /// The GPU device was lost while the canvas showed: nothing it holds draws again, so the
    /// render thread makes a new one (see `render.rs`).
    Lost,
}

/// Draws frames into `screen` as they are asked for until the session says stop, or its device is
/// lost while the canvas shows; `presented` is called after each frame is shown.
pub(crate) fn draw_loop<S: Screen>(shared: &Shared, screen: &mut S, mut presented: impl FnMut()) -> Ended {
    // the format and colours the surface was last configured for, and whether it asked for wide
    // colour
    let mut configured: Option<(wgpu::TextureFormat, Profile)> = None;
    let mut wide = false;
    let mut last_present: Option<Instant> = None;
    // when the last frame was begun
    let mut last_frame: Option<Instant> = None;
    let started = Instant::now();
    // asks in a row that gave no image (or no configured surface)
    let mut failures = 0u32;
    // the size the surface was configured again at for an image that said it would do better: a
    // window whose images keep saying so (one turned from its natural way on some systems) isn't
    // configured again every frame
    let mut suboptimal_at: Option<(u32, u32)> = None;
    // frames timed to the screen's refreshes where they are told
    let mut pacer = Pacer::default();
    // since when the frame to draw has waited for the GPU to get through the one before
    let mut coalescing: Option<Instant> = None;
    loop {
        // whether this frame waited for the GPU to get through the one before
        let waited_for_gpu: bool;
        // the frame planned to the refreshes, if they are told
        let mut planned: Option<(Timeline, Plan)> = None;
        let (size, reconfigure, wants_wide) = {
            let mut st = shared.lock();
            loop {
                // nothing is drawn while the app is away, and a device lost draws nothing again:
                // shown, it is handed back to be made anew; away, there is only the app's return or
                // the window's stop to wait for
                // (pen input waiting for the canvas asks for one, as do frosted panels told while
                // it was held; none while frames are held, the canvas being redrawn a stroke at a
                // time: its end asks for one)
                let wanted = |st: &crate::State| {
                    !st.holding_frames && (st.needs_frame || shared.input_waiting() || shared.glass_waiting())
                };
                let lost = |st: &crate::State| st.gpu.as_ref().is_some_and(Gpu::is_lost);
                while !st.stop && (st.hidden || !wanted(&st) || lost(&st)) {
                    if !st.hidden && lost(&st) {
                        return Ended::Lost;
                    }
                    // the GPU's end of the last frame looked for first, a little while at most
                    if let Some(again) = look_at_gpu(screen, &mut pacer, Instant::now(), None) {
                        _ = shared.wake.wait_until(&mut st, again);
                        continue;
                    }
                    // a frame due later (the selection's bands drifting) comes then, unless asked
                    // sooner; and the history being packed off the GPU by a thread of its own is
                    // looked at now and then, each lot taken in without a frame (away too: it gives
                    // the GPU's memory back)
                    let due = st.frame_due.filter(|_| !st.hidden && !lost(&st));
                    let pack = st.pack_look.filter(|_| !lost(&st));
                    match due.into_iter().chain(pack).min() {
                        Some(at) => {
                            if shared.wake.wait_until(&mut st, at).timed_out() {
                                let now = Instant::now();
                                if pack.is_some_and(|p| p <= now) {
                                    st.look_at_packing();
                                }
                                if due.is_some_and(|d| d <= now) {
                                    st.frame_due = None;
                                    st.needs_frame = true;
                                }
                            }
                        }
                        // (an open stroke's input waiting for the frames is looked for now and then
                        // too: an event's wake, told without the canvas, can come just as this
                        // looks)
                        None if shared.pen_waits_for_frames() => _ = shared.wake.wait_for(&mut st, PEN_LOOK_EVERY),
                        None => shared.wake.wait(&mut st),
                    }
                    Counts::add(&shared.counts.wakeups);
                }
                // where the screen's refreshes are told, one frame for each time the compositor
                // takes one, begun just in time for it (see `pacing`): drawn sooner, frames queued
                // for it and showed refreshes late. The last frame's GPU work is looked at first:
                // drawn in a refresh, the next is planned once it is known whether it was in time
                // (planned once: woken a little after it was to begin, the frame goes, rather than be
                // planned again for the latch after)
                let now = Instant::now();
                if last_frame.is_some_and(|at| now.saturating_duration_since(at) >= REST) {
                    pacer.rested();
                }
                // (frames missing too many latches go untimed, queued for the compositor)
                let told = screen.refreshes(true).filter(|t| t.fresh(now) && !pacer.strained());
                let mut look = look_at_gpu(screen, &mut pacer, now, planned.map(|(_, p)| p.begin));
                if planned.is_none() && (look.is_none() || told.is_some_and(|t| !pacer.fits(&t))) {
                    planned = told.map(|t| (t, pacer.plan(&t, now)));
                    look = look_at_gpu(screen, &mut pacer, now, planned.map(|(_, p)| p.begin));
                }
                // else no sooner after the last than the screen shows a new one: a frame drawn
                // sooner would never be seen (while input comes faster than the screen refreshes),
                // and on a slow GPU it would hold up the one that is. What comes meanwhile goes in
                // it. (Work done a part a render, remaking the caches, goes on as fast as it can
                // then; timed to the refreshes, a part each. Not the history's packing, which its
                // own thread does: frames drawn back to back while it worked showed nothing new.)
                let working = st.canvas.as_deref().is_some_and(procraft_gpu::Canvas::wants_frame);
                let spacing = st.frame_spacing.filter(|_| !working);
                let next = match planned {
                    Some((_, plan)) => Some(plan.begin),
                    // waiting to know whether the last frame was drawn in time
                    None if look.is_some() && told.is_some() => look,
                    // (told before but not lately, the frame after one drawn untimed waits a little
                    // for them to be told again; not while they go untimed for missing latches)
                    None => screen
                        .refreshes(true)
                        .filter(|_| !pacer.strained())
                        .and_then(|_| pacer.awaiting(now))
                        .or_else(|| last_frame.zip(spacing).map(|(at, spacing)| at + spacing)),
                };
                // (looked at again meanwhile)
                let next = match (next, look) {
                    (Some(next), Some(look)) => Some(next.min(look)),
                    (next, _) => next,
                };
                match next {
                    Some(at) if !st.stop && Instant::now() < at => _ = shared.wake.wait_until(&mut st, at),
                    // the GPU still at the frame before: this one waits, the canvas let go, and
                    // takes all that came meanwhile (see `COALESCE_MOST`)
                    _ if !st.stop
                        && screen.behind()
                        && coalescing.get_or_insert_with(Instant::now).elapsed() < COALESCE_MOST =>
                    {
                        _ = shared.wake.wait_for(&mut st, BEHIND_LOOK_EVERY);
                    }
                    _ => {
                        let waited = coalescing.take().is_some();
                        if waited {
                            Counts::add(&shared.counts.coalesced);
                        }
                        waited_for_gpu = waited;
                        break;
                    }
                }
            }
            last_frame = Some(Instant::now());
            shared.took_back();
            if st.stop {
                return Ended::Stopped;
            }
            (st.window_size, std::mem::replace(&mut st.reconfigure, false), st.wide_colour())
        };
        // configured again too when the canvas comes to want wide colour or stops (its profile
        // changed, or the app's setting)
        if reconfigure || configured.is_none() || wants_wide != wide {
            let st = shared.lock();
            let Some(gpu) = st.gpu.as_ref() else { return Ended::Stopped };
            configured = screen.configure(gpu, size, wants_wide);
            wide = wants_wide;
        }
        let Some((format, profile)) = configured else {
            retry(shared, &mut failures);
            continue;
        };
        // wait for the next image before looking at the input, so the frame shows the latest
        let image = match screen.acquire() {
            Acquired::Ready(image) => image,
            Acquired::Suboptimal(image) => {
                if suboptimal_at != Some(size) {
                    suboptimal_at = Some(size);
                    shared.lock().reconfigure = true;
                }
                image
            }
            Acquired::Outdated => {
                shared.lock().reconfigure = true;
                retry(shared, &mut failures);
                continue;
            }
            Acquired::Unavailable => {
                retry(shared, &mut failures);
                continue;
            }
        };
        failures = 0;
        let view = screen.view(&image);
        // when the input the frame being drawn shows came (see `log_notes::ink_taken`)
        let inked;
        // how long the frame waited for the GPU, for the stroke's lag (see `stroke_lag.rs`)
        let gpu_waited;
        {
            let mut guard = shared.lock();
            // frames held since the image was asked for (the brush studio's pad being drawn again
            // as its brush changes): the image is kept until they are let go, then drawn and shown,
            // so the canvas never shows half redrawn. (It went unshown: a Vulkan swapchain never
            // gets such an image back, wgpu's discard doing nothing, and a pad out of images showed
            // nothing more, its strokes nor its clearing, until it was opened again: #404.)
            if guard.holding_frames {
                guard.frame_held = true;
                while guard.holding_frames && !guard.stop {
                    // (looked at again now and then, should its end come unannounced)
                    _ = shared.wake.wait_for(&mut guard, HOLD_LOOK_EVERY);
                }
                if guard.stop {
                    return Ended::Stopped;
                }
                // drawn when the hold ends, not to the plan made before it
                planned = None;
            }
            let st = &mut *guard;
            let held = Instant::now();
            // the window changed size while the image was awaited (the device turned): the view is
            // already for the new size, so this image is let go and the surface configured again
            // (which alone gives a Vulkan swapchain the image back)
            if st.window_size != size {
                st.reconfigure = true;
                continue;
            }
            // the pen input that came while the canvas was held goes in this frame, as do the
            // frosted panels told meanwhile, and the memory asked to be let go
            if shared.trim_wanted.swap(false, std::sync::atomic::Ordering::AcqRel) {
                st.trim_memory_now();
            }
            #[cfg(test)]
            let input_began = Instant::now();
            shared.take_queued_input(st);
            #[cfg(test)]
            let input_took = input_began.elapsed();
            shared.take_glass(st);
            if let Some(canvas) = st.canvas.as_mut() {
                canvas.frame_waited_for_gpu(waited_for_gpu);
            }
            // the input this frame shows, timed to its being shown (see `log_notes::Pace`)
            inked = crate::log_notes::ink_taken();
            shared.stroke_lag.lock().gathered(Instant::now());
            let waited = procraft_gpu::gpu_waited_here();
            #[cfg(test)]
            let draw_began = Instant::now();
            st.draw_frame(&view, format, size, profile, started);
            #[cfg(test)]
            let draw_took = draw_began.elapsed();
            #[cfg(test)]
            holds::shown(st.stroke.is_some().then_some(st.drawn_at));
            let waited = procraft_gpu::gpu_waited_here().saturating_sub(waited);
            gpu_waited = waited;
            shared.lands_on.note(st);
            shared.frame_notes.note(st);
            let now = Instant::now();
            if let Some(prev) = last_present {
                st.frame_interval_ms = now.duration_since(prev).as_secs_f32() * 1000.0;
            }
            last_present = Some(now);
            // everything else waits on the lock meanwhile (said with what the frame drew with)
            let took = held.elapsed();
            #[cfg(test)]
            holds::note(
                took,
                waited,
                (input_took, draw_took),
                st.canvas.as_deref().map(procraft_gpu::Canvas::last_render),
            );
            if took > SLOW_FRAME {
                let note = shared.frame_notes.said(Instant::now());
                log::warn!("{}{note}", slow_frame_line(took, waited));
            }
            // among the run's worst moments, if it is one (see `worst.rs`)
            crate::worst::offer(took, "a canvas frame", || {
                format!("; {}{}", slow_frame_line(took, waited), shared.frame_notes.about())
            });
            // a second display showing the canvas draws it again now
            shared.wake.notify_all();
            // whoever waited on the lock meanwhile (a touch) has it next, before this thread's
            // next frame
            parking_lot::MutexGuard::unlock_fair(guard);
        }
        screen.present(image);
        crate::log_notes::frame_shown(inked);
        shared.stroke_lag.lock().shown(Instant::now(), gpu_waited);
        // timed from when it was to begin (a wait for the canvas or a late wake counts in it); its
        // GPU work, which the compositor waits for before it takes the frame, is looked at while
        // the next frame is waited for
        match planned {
            Some((timeline, plan)) => pacer.handed_over(&timeline, plan, plan.begin, Instant::now()),
            None => pacer.sent_untimed(Instant::now()),
        }
        Counts::add(&shared.counts.frames);
        // what the frame laid (a stroke committed) may be new to save
        shared.nudge.nudge();
        presented();
    }
}

/// The start of a slow frame's line in the log: how long it held the canvas, `took`, and how much
/// of that went on waiting for the GPU to get through work sent before (`waited`, where any did: a
/// GPU fallen behind, rather than work the frame itself recorded).
pub(crate) fn slow_frame_line(took: Duration, waited: Duration) -> String {
    let waited = waited.min(took).as_millis();
    if waited > 0 {
        format!("a frame held the canvas {} ms ({waited} ms of it waiting for the GPU)", took.as_millis())
    } else {
        format!("a frame held the canvas {} ms", took.as_millis())
    }
}

/// Waits before the next ask after one that gave nothing (see [`retry_wait`]); a frame asked for
/// or the loop's stop ends the wait sooner.
fn retry(shared: &Shared, failures: &mut u32) {
    Counts::add(&shared.counts.retries);
    let wait = retry_wait(*failures);
    *failures = failures.saturating_add(1);
    if *failures == RETRIES_LOGGED {
        log::warn!(
            "the window has given no image {RETRIES_LOGGED} times in a row: asking every {} ms",
            RETRY_MOST.as_millis()
        );
    }
    let mut st = shared.lock();
    if !st.stop {
        let _ = shared.wake.wait_for(&mut st, wait);
    }
}

/// Asks in a row that gave nothing after which the log says so (once each run of them).
const RETRIES_LOGGED: u32 = 50;

/// The frames' holds of the canvas, for the tests: the longest, how much of it went on waiting for
/// the GPU, and all of them together.
#[cfg(test)]
pub(crate) mod holds {
    use std::sync::Mutex;
    use std::time::Duration;

    /// The longest hold, its wait for the GPU, all the holds together, how many, and the strokes'
    /// work their renders laid (see `procraft_gpu::RenderNote`).
    pub(crate) type Holds = (Duration, Duration, Duration, u64, (u64, u64));

    static HOLDS: Mutex<Holds> = Mutex::new((Duration::ZERO, Duration::ZERO, Duration::ZERO, 0, (0, 0)));

    /// What the longest hold spent its while on and laid (see [`note`]).
    static LONGEST: Mutex<String> = Mutex::new(String::new());

    /// A frame's hold: how long it `took`, of which it `waited` for the GPU, and (`parts`) took the
    /// input that came and drew; what its render laid.
    pub(crate) fn note(
        took: Duration,
        waited: Duration,
        parts: (Duration, Duration),
        laid: Option<procraft_gpu::RenderNote>,
    ) {
        let mut h = HOLDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if took > h.0 {
            (h.0, h.1) = (took, waited);
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            let laid = laid.as_ref().map_or_else(String::new, |n| format!("; {n}"));
            *LONGEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                format!("{:.0} ms taking the input, {:.0} ms drawing{laid}", ms(parts.0), ms(parts.1));
        }
        h.2 += took;
        h.3 += 1;
        let (in_place, dry) = laid.map_or((0, 0), |n| (n.in_place, n.dry));
        h.4 = (h.4.0.saturating_add(in_place), h.4.1.saturating_add(dry));
    }

    /// When each frame drawn with a stroke open was drawn, and the time of the newest sample of the
    /// stroke it drew (see [`take_shown`]).
    static SHOWN: Mutex<Vec<(std::time::Instant, f64)>> = Mutex::new(Vec::new());

    /// A frame was drawn now, with the open stroke's newest sample at `newest` (its time, ms), if a
    /// stroke is open.
    pub(crate) fn shown(newest: Option<f64>) {
        if let Some(newest) = newest {
            SHOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((std::time::Instant::now(), newest));
        }
    }

    /// The frames drawn with a stroke open since last asked (see [`shown`]).
    pub(crate) fn take_shown() -> Vec<(std::time::Instant, f64)> {
        std::mem::take(&mut *SHOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// What the frames held and laid since last asked (see [`Holds`]), and what the longest spent
    /// its hold on.
    pub(crate) fn take() -> (Holds, String) {
        let longest = std::mem::take(&mut *LONGEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        (std::mem::take(&mut *HOLDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)), longest)
    }
}

#[cfg(test)]
mod tests {
    use super::slow_frame_line;
    use std::time::Duration;

    /// A slow frame's line says how much of its hold went on waiting for the GPU (a tablet's GPU
    /// fallen seconds behind held frames 2 to 5 s while their own work was small), and nothing of
    /// it where it waited for none.
    #[test]
    fn a_slow_frame_says_how_long_it_waited_for_the_gpu() {
        let ms = Duration::from_millis;
        assert_eq!(
            slow_frame_line(ms(5240), ms(4980)),
            "a frame held the canvas 5240 ms (4980 ms of it waiting for the GPU)"
        );
        assert_eq!(slow_frame_line(ms(249), Duration::ZERO), "a frame held the canvas 249 ms");
        assert_eq!(slow_frame_line(ms(249), Duration::from_micros(300)), "a frame held the canvas 249 ms");
        // (never more than the hold)
        assert_eq!(
            slow_frame_line(ms(300), ms(900)),
            "a frame held the canvas 300 ms (300 ms of it waiting for the GPU)"
        );
    }

    /// Each wait on the GPU counts for the thread that waits: two looks around a frame tell how
    /// long it waited.
    #[test]
    fn a_wait_on_the_gpu_counts_for_the_thread_that_waits() {
        let Ok(gpu) = procraft_gpu::Gpu::headless() else { return };
        let before = procraft_gpu::gpu_waited_here();
        let other = std::thread::spawn(procraft_gpu::gpu_waited_here).join().expect("a thread");
        let _ = gpu.wait();
        let after = procraft_gpu::gpu_waited_here();
        assert!(after >= before, "{after:?} {before:?}");
        assert_eq!(other, Duration::ZERO, "another thread's count is its own");
    }
}
