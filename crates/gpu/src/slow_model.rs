//! A model of a slow GPU, for tests and benches on a fast one: each render's work is given the time
//! a slow GPU takes over it (a while for the render itself, and its strokes' stamps at that GPU's
//! rates), one after another as they are sent, and the device is taken to be at that work until its
//! time is up: work looked at isn't done before then ([`crate::Gpu::finished`], [`crate::Gpu::idle`]),
//! and a wait on it ([`crate::poll`]) lasts until then, for the submission waited for (or all that
//! was sent). What the GPU really draws is drawn as ever, at its own speed. Optionally a submission
//! blocks while the work sent before it reaches more than so far ahead, as an OpenGL ES driver's
//! queue fills.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How slow the modelled GPU is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlowModel {
    /// Paint laid in place, work a millisecond (as the canvas counts work).
    pub in_place_rate: f64,
    /// Stamps laid in a stroke's textures (and the rest), work a millisecond.
    pub dry_rate: f64,
    /// A render that shows the canvas (compositing, the screen), ms, beside its stamps.
    pub render_ms: f64,
    /// A submission blocks while what was sent before it would keep the GPU busy for more than
    /// this (ms), as an OpenGL ES driver's queue fills (its own work doesn't hold it); none: it
    /// never blocks.
    pub queue_ms: Option<f64>,
}

/// The submissions whose ends are kept, at most (older ones are long done).
const KEPT: usize = 4096;

/// A device's model: how slow, the time its work not yet sent comes to, until when it is busy, and
/// when each submission sent lately is done (by wgpu's number for it).
struct Modelled {
    model: SlowModel,
    pending_ms: f64,
    busy_until: Instant,
    ends: VecDeque<(u64, Instant)>,
}

/// The devices modelled, and whether any is (looked at first, so the rest cost nothing).
static MODELLED: Mutex<Vec<(wgpu::Device, Arc<Mutex<Modelled>>)>> = Mutex::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);

fn of(device: &wgpu::Device) -> Option<Arc<Mutex<Modelled>>> {
    if !ANY.load(Ordering::Relaxed) {
        return None;
    }
    let all = MODELLED.lock().unwrap_or_else(PoisonError::into_inner);
    all.iter().find(|(d, _)| d == device).map(|(_, m)| Arc::clone(m))
}

fn lock(m: &Mutex<Modelled>) -> std::sync::MutexGuard<'_, Modelled> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// wgpu's number for a submission, as its debug form says it (it has no other).
fn number(index: &wgpu::SubmissionIndex) -> Option<u64> {
    let said = format!("{index:?}");
    said.rsplit(|c: char| !c.is_ascii_digit()).find(|s| !s.is_empty())?.parse().ok()
}

/// Models `device` as a GPU as slow as `model` says from now on (none: as it is).
pub fn model_slow(device: &wgpu::Device, model: Option<SlowModel>) {
    let mut all = MODELLED.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|(d, _)| d != device);
    if let Some(model) = model {
        let m = Modelled { model, pending_ms: 0.0, busy_until: Instant::now(), ends: VecDeque::new() };
        all.push((device.clone(), Arc::new(Mutex::new(m))));
    }
    ANY.store(!all.is_empty(), Ordering::Relaxed);
}

/// A render about to be sent laid `in_place` and `dry` work of strokes' stamps (`shown`: it showed
/// the canvas): its time, given to the next submission.
pub(crate) fn laid(device: &wgpu::Device, in_place: u64, dry: u64, shown: bool) {
    let Some(m) = of(device) else { return };
    let mut m = lock(&m);
    let fixed = if shown { m.model.render_ms } else { 0.0 };
    let ms = fixed + in_place as f64 / m.model.in_place_rate.max(1e-9) + dry as f64 / m.model.dry_rate.max(1e-9);
    m.pending_ms += ms.max(0.0);
}

/// Work was just sent (as `index`): the device is at it once what was sent before is done; and (an
/// OpenGL ES driver's queue full) the sender waits while it would be more than so far behind.
pub(crate) fn submitted(device: &wgpu::Device, index: &wgpu::SubmissionIndex) {
    let Some(m) = of(device) else { return };
    let block = {
        let mut m = lock(&m);
        let now = Instant::now();
        let ms = std::mem::take(&mut m.pending_ms);
        // (held while the work sent before this is more than so far ahead: its own isn't begun)
        let before = m.busy_until;
        m.busy_until = m.busy_until.max(now) + Duration::from_secs_f64(ms / 1000.0);
        if let Some(n) = number(index) {
            let end = m.busy_until;
            m.ends.push_back((n, end));
            if m.ends.len() > KEPT {
                m.ends.pop_front();
            }
        }
        m.model.queue_ms.and_then(|q| before.checked_sub(Duration::from_secs_f64(q.max(0.0) / 1000.0)))
    };
    if let Some(until) = block {
        sleep_until(until);
    }
}

/// When the device is done with all that has been sent to it, if it is modelled.
pub(crate) fn due(device: &wgpu::Device) -> Option<Instant> {
    of(device).map(|m| lock(&m).busy_until)
}

/// Whether the modelled device is still at work sent so far.
pub(crate) fn busy(device: &wgpu::Device) -> bool {
    due(device).is_some_and(|at| at > Instant::now())
}

/// A wait on the device (`how`) lasts until the submission it waits for is done, or (none named)
/// all sent so far.
pub(crate) fn wait(device: &wgpu::Device, how: &wgpu::PollType) {
    let Some(m) = of(device) else { return };
    let until = {
        let m = lock(&m);
        let end = match how {
            wgpu::PollType::Wait { submission_index: Some(index), .. } => match number(index) {
                Some(n) => m.ends.iter().find(|(k, _)| *k == n).map(|(_, end)| *end),
                None => Some(m.busy_until),
            },
            _ => Some(m.busy_until),
        };
        // (no longer than the wait may last)
        match how {
            wgpu::PollType::Wait { timeout: Some(most), .. } => end.map(|at| at.min(Instant::now() + *most)),
            _ => end,
        }
    };
    if let Some(at) = until {
        sleep_until(at);
    }
}

fn sleep_until(at: Instant) {
    let now = Instant::now();
    if at > now {
        std::thread::sleep(at - now);
    }
}
