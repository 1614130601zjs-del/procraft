//! A ceiling on what the layers' textures may take, learnt from how the app's runs end (Android).
//!
//! The device's budget for the layers' textures (a quarter of its memory, see
//! `layers::set_resident_budget`) is a guess: what else the app holds (strokes, caches, the
//! history, the brushes' pictures) and what the system leaves it differ from device to device. A
//! tablet that runs short anyway has the system end the app in front of the person (a Galaxy Tab
//! S9 FE held 3.5 GB as it was ended), or its GPU refuse a texture, or lose its device (a Mali short
//! of memory loses it rather than refusing what is asked, #500). Each lowers the ceiling for the
//! starts after by a quarter of what it was, to an eighth of the budget at the least; past it,
//! the layers not worked on are kept compressed off the GPU, cut to what they hold (the canvas's
//! parking). Runs that end well raise it again, an eighth of the budget each
//! [`CLEAN_TO_RAISE`] of them, back to the whole budget.
//!
//! The ceiling is kept in [`RECORD`] beside the GPU's start record, as a share of the budget in
//! 1024ths, with how many runs have ended well since it last moved, how often it was lowered and
//! the newest run's end counted (none before it counts again).

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::device::EndedRun;

/// The file in the GPU record's folder that keeps the ceiling (see the module's note).
pub(crate) const RECORD: &str = "memory-ceiling.txt";

/// The whole budget, as a share in 1024ths.
const WHOLE: u32 = 1024;

/// The least share the ceiling comes down to: an eighth of the budget.
const LEAST: u32 = 128;

/// What the ceiling comes up by after runs that end well: an eighth of the budget.
const RAISED_BY: u32 = 128;

/// How many runs ending well in a row raise the ceiling (see [`RAISED_BY`]).
pub(crate) const CLEAN_TO_RAISE: u32 = 5;

/// Android's reasons for a run's end that are its memory's (`ApplicationExitInfo`): the system
/// short of memory (`REASON_LOW_MEMORY`), and using too much (`REASON_EXCESSIVE_RESOURCE_USAGE`).
const SHORT_OF_MEMORY: i32 = 3;
const TOO_MUCH: i32 = 9;

/// The share of the budget the layers' textures may take in this run, in 1024ths.
static SHARE: AtomicU32 = AtomicU32::new(WHOLE);

/// Whether this run's GPU has refused memory already (lowered once a run, see [`gpu_refused`]).
static REFUSED: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
std::thread_local! {
    /// A test's own share for the canvases made on its thread, tests on other threads keeping theirs.
    pub(crate) static TEST_SHARE: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// This run's share (see [`SHARE`]); a test's own, the whole budget unless it sets one (tests on
/// other threads not seeing what one learns).
fn share() -> u32 {
    #[cfg(test)]
    return TEST_SHARE.with(std::cell::Cell::get).unwrap_or(WHOLE);
    #[cfg(not(test))]
    SHARE.load(Ordering::Relaxed)
}

/// `budget` (the device's for the layers' textures, bytes; 0: none) under the ceiling.
pub(crate) fn capped(budget: u64) -> u64 {
    budget / u64::from(WHOLE) * u64::from(share().clamp(LEAST, WHOLE))
}

/// What the record keeps (see the module's note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ceiling {
    /// The share of the budget, in 1024ths.
    share: u32,
    /// Runs that ended well since it last moved.
    clean: u32,
    /// How often it was lowered.
    lowered: u32,
    /// When the newest run counted ended (milliseconds since 1970).
    seen: i64,
}

impl Default for Ceiling {
    fn default() -> Ceiling {
        Ceiling { share: WHOLE, clean: 0, lowered: 0, seen: 0 }
    }
}

impl Ceiling {
    fn line(&self) -> String {
        format!("share {} of {WHOLE}, clean {}, lowered {}, seen {}", self.share, self.clean, self.lowered, self.seen)
    }

    /// A line written by [`Ceiling::line`]; none if it isn't one.
    fn parse(text: &str) -> Option<Ceiling> {
        let mut ceiling = Ceiling::default();
        for field in text.lines().next()?.split(',') {
            let field = field.trim();
            if let Some(share) = field.strip_prefix("share ") {
                ceiling.share = share.split_whitespace().next()?.parse::<u32>().ok()?.clamp(LEAST, WHOLE);
            } else if let Some(clean) = field.strip_prefix("clean ") {
                ceiling.clean = clean.parse().ok()?;
            } else if let Some(lowered) = field.strip_prefix("lowered ") {
                ceiling.lowered = lowered.parse().ok()?;
            } else if let Some(seen) = field.strip_prefix("seen ") {
                ceiling.seen = seen.parse().ok()?;
            }
        }
        Some(ceiling)
    }

    /// Lowered by a quarter, to [`LEAST`] at the least.
    fn lower(&mut self) {
        self.share = (self.share * 3 / 4).max(LEAST);
        self.clean = 0;
        self.lowered += 1;
    }

    /// A run that ended well: the ceiling raised after [`CLEAN_TO_RAISE`] of them in a row.
    fn ended_well(&mut self) {
        if self.share >= WHOLE {
            return;
        }
        self.clean += 1;
        if self.clean >= CLEAN_TO_RAISE {
            self.share = (self.share + RAISED_BY).min(WHOLE);
            self.clean = 0;
        }
    }
}

/// Whether `run` ended for its memory: the system short of memory, or taking it to use too much,
/// with the app in front of the person (shown, or the screen off over it). Ended in the background,
/// as the system ends any app it keeps there, it says nothing of what the app held drawing.
fn ended_for_memory(run: &EndedRun) -> bool {
    // (Android's importances: foreground 100, its service 125, visible 200, the screen off 325)
    let in_front = matches!(run.importance, 100 | 125 | 200 | 325);
    in_front && matches!(run.reason, SHORT_OF_MEMORY | TOO_MUCH)
}

/// The ceiling after `runs` (any order) from the one `kept` (none: no record yet), and what is to
/// be said of it; none if nothing changes. A record is begun only by a run ending for its memory.
fn after_runs(kept: Option<Ceiling>, runs: &[EndedRun]) -> Option<(Ceiling, Vec<String>)> {
    let mut ceiling = kept.unwrap_or_default();
    let mut new: Vec<&EndedRun> = runs.iter().filter(|run| run.ended > ceiling.seen).collect();
    new.sort_by_key(|run| run.ended);
    if new.is_empty() || (kept.is_none() && !new.iter().any(|run| ended_for_memory(run))) {
        return None;
    }
    let mut said = Vec::new();
    for run in new {
        let before = ceiling.share;
        if ended_for_memory(run) {
            ceiling.lower();
            said.push(format!(
                "a run ended for its memory in front ({} MB resident): the layers' textures may take {}% of the \
                 device's budget from now on (was {}%)",
                run.resident >> 20,
                percent(ceiling.share),
                percent(before)
            ));
        } else {
            ceiling.ended_well();
            if ceiling.share != before {
                said.push(format!(
                    "{CLEAN_TO_RAISE} runs ended well: the layers' textures may take {}% of the device's budget (was {}%)",
                    percent(ceiling.share),
                    percent(before)
                ));
            }
        }
        ceiling.seen = ceiling.seen.max(run.ended);
    }
    Some((ceiling, said))
}

fn percent(share: u32) -> u32 {
    (share * 100 + WHOLE / 2) / WHOLE
}

/// The ceiling in `dir` (the GPU record's folder) after `runs`, how the app's last runs ended:
/// written back if it changes, and kept for this run.
pub(crate) fn update_in(dir: &Path, runs: &[EndedRun]) {
    let path = dir.join(RECORD);
    let kept = std::fs::read_to_string(&path).ok().and_then(|text| Ceiling::parse(&text));
    let ceiling = match after_runs(kept, runs) {
        Some((ceiling, said)) => {
            for line in said {
                log::warn!("{line}");
            }
            write(&path, &ceiling);
            ceiling
        }
        None => kept.unwrap_or_default(),
    };
    if ceiling.share < WHOLE {
        log::info!(
            "the layers' textures may take {}% of the device's budget (lowered {} times; {} runs ended well since)",
            percent(ceiling.share),
            ceiling.lowered,
            ceiling.clean
        );
    }
    SHARE.store(ceiling.share, Ordering::Relaxed);
}

/// The GPU refused memory in this run (a texture or buffer it had no room for): the ceiling is
/// lowered now, for the canvases made after, and in the record in `dir` for the starts after.
/// Once a run.
pub(crate) fn gpu_refused_in(dir: Option<&Path>) {
    if REFUSED.swap(true, Ordering::Relaxed) {
        return;
    }
    let path = dir.map(|dir| dir.join(RECORD));
    let kept = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Ceiling::parse(&t));
    let mut ceiling = kept.unwrap_or(Ceiling { share: SHARE.load(Ordering::Relaxed), ..Ceiling::default() });
    let before = ceiling.share;
    ceiling.lower();
    log::warn!(
        "the GPU had no memory for what was asked: the layers' textures may take {}% of the device's budget from \
         now on (was {}%)",
        percent(ceiling.share),
        percent(before)
    );
    if let Some(path) = path {
        write(&path, &ceiling);
    }
    SHARE.store(ceiling.share, Ordering::Relaxed);
}

/// The GPU refused memory (see [`gpu_refused_in`]): told by the GPU's checks.
pub(crate) fn gpu_refused() {
    gpu_refused_in(crate::device::record_folder().as_deref());
}

/// The app's GPU device was lost (its driver reset it, as a Mali's does when it can't find memory
/// for what it was given, #500): the ceiling is lowered by a quarter now, for the canvas the
/// artwork is reopened on and those after, and in the record in `dir` for the starts after. Each
/// loss lowers it again: reopened as it was, an artwork that had run the GPU short only met the
/// same shortage, device after device. The new share.
pub(crate) fn device_lost_in(dir: Option<&Path>) -> u32 {
    let path = dir.map(|dir| dir.join(RECORD));
    let kept = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Ceiling::parse(&t));
    let mut ceiling = kept.unwrap_or_default();
    ceiling.share = ceiling.share.min(share());
    let before = ceiling.share;
    ceiling.lower();
    log::warn!(
        "the GPU device was lost: the layers' textures may take {}% of the device's budget from now on (was {}%)",
        percent(ceiling.share),
        percent(before)
    );
    if let Some(path) = path {
        write(&path, &ceiling);
    }
    // (a test's own share, as its thread reads it)
    #[cfg(test)]
    TEST_SHARE.with(|s| s.set(Some(ceiling.share)));
    #[cfg(not(test))]
    SHARE.store(ceiling.share, Ordering::Relaxed);
    ceiling.share
}

fn write(path: &Path, ceiling: &Ceiling) {
    let text = ceiling.line();
    let written = crate::project::write_atomically(path, |tmp| {
        crate::storage::write(tmp, &text).map_err(|e| crate::project::file_error("the memory ceiling", e))
    });
    if let Err(e) = written {
        log::warn!("{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run's end as Android tells it: `reason`, `importance`, `resident` MB.
    fn run(ended: i64, reason: i32, importance: i32, resident: u64) -> EndedRun {
        EndedRun { ended, reason, importance, resident: resident << 20, ..EndedRun::default() }
    }

    /// The system short of memory with the app in front (deja's Tab S9 FE: 3508 MB resident).
    fn killed(ended: i64) -> EndedRun {
        run(ended, SHORT_OF_MEMORY, 100, 3508)
    }

    /// Ended well: the person ended it, the app updated, or the system ended it in the background.
    fn well(ended: i64) -> EndedRun {
        run(ended, [10, 16, 3][usize::try_from(ended).unwrap_or(0) % 3], 400, 300)
    }

    /// Runs ended in front for their memory lower the ceiling a quarter each, to an eighth at the
    /// least; runs ended in the background short of memory (any app kept there is), crashes and
    /// the person's own ends don't; five ending well in a row raise it an eighth, back to the
    /// whole; each run counted once.
    #[test]
    fn the_ceiling_comes_down_for_runs_ended_short_of_memory_and_back_up_after_runs_ending_well() {
        // nothing learnt from runs that ended well, or short of memory in the background
        let quiet = [well(1), run(2, SHORT_OF_MEMORY, 400, 900), run(3, 4, 100, 800), run(4, 10, 100, 2000)];
        assert_eq!(after_runs(None, &quiet), None);
        assert_eq!(after_runs(None, &[]), None);
        // the tester's run: lowered a quarter
        let (c, said) = after_runs(None, &[well(1), killed(5)]).unwrap();
        assert_eq!((c.share, c.lowered, c.clean, c.seen), (768, 1, 0, 5));
        assert!(said[0].contains("3508 MB resident") && said[0].contains("75%"), "{said:?}");
        // the same runs again: nothing new
        assert_eq!(after_runs(Some(c), &[well(1), killed(5)]), None);
        // (the system using too much, or the screen off over it, count as well; visible too)
        for importance in [100, 125, 200, 325] {
            assert_eq!(after_runs(None, &[run(9, TOO_MUCH, importance, 4000)]).unwrap().0.share, 768);
        }
        // again and again: down to an eighth of the budget, no further
        let mut c = c;
        let mut at = 5;
        let mut shares = vec![c.share];
        for _ in 0..10 {
            at += 1;
            c = after_runs(Some(c), &[killed(at)]).unwrap().0;
            shares.push(c.share);
        }
        assert_eq!(&shares[..8], [768, 576, 432, 324, 243, 182, 136, 128]);
        assert!(shares.iter().all(|s| *s >= LEAST));
        // runs ending well: an eighth back each five in a row; a kill among them starts the count over
        let mut raised = Vec::new();
        for _ in 0..12 {
            at += 1;
            c = after_runs(Some(c), &[well(at)]).unwrap().0;
            raised.push(c.share);
        }
        assert_eq!(raised, [128, 128, 128, 128, 256, 256, 256, 256, 256, 384, 384, 384]);
        at += 1;
        c = after_runs(Some(c), &[well(at + 1), killed(at)]).unwrap().0;
        assert_eq!((c.share, c.clean), (288, 1), "killed, then one ended well");
        // back to the whole budget, and no further
        for _ in 0..60 {
            at += 2;
            c = after_runs(Some(c), &[well(at)]).unwrap().0;
        }
        assert_eq!(c.share, WHOLE);
        // the record's line read back as written; a line it can't read is none
        assert_eq!(Ceiling::parse(&c.line()), Some(c));
        assert_eq!(Ceiling::parse("share 9999 of 1024, clean 1, lowered 2, seen 3").unwrap().share, WHOLE);
        assert_eq!(Ceiling::parse("share x"), None);
        assert_eq!(Ceiling::parse(""), None);
    }

    /// The record follows the runs, and the share is this run's; the GPU refusing memory lowers it
    /// once a run, for this run and the starts after.
    #[test]
    fn the_record_keeps_the_ceiling_between_starts() {
        let dir = std::env::temp_dir().join(format!("procraft-memory-ceiling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        update_in(&dir, &[well(1), well(2)]);
        assert!(!dir.join(RECORD).exists(), "nothing learnt: no record");
        assert_eq!(SHARE.load(Ordering::Relaxed), WHOLE);
        update_in(&dir, &[well(1), killed(3)]);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), "share 768 of 1024, clean 0, lowered 1, seen 3");
        assert_eq!(SHARE.load(Ordering::Relaxed), 768);
        // the next start, the same runs: kept
        update_in(&dir, &[well(1), killed(3)]);
        assert_eq!(SHARE.load(Ordering::Relaxed), 768);
        // the GPU refusing memory: lowered again, once this run
        gpu_refused_in(Some(&dir));
        gpu_refused_in(Some(&dir));
        assert_eq!(SHARE.load(Ordering::Relaxed), 576);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), "share 576 of 1024, clean 0, lowered 2, seen 3");
        REFUSED.store(false, Ordering::Relaxed);
        SHARE.store(WHOLE, Ordering::Relaxed);
        // a budget under the ceiling: 3/4 of 1536 MB is 1152 MB
        TEST_SHARE.with(|s| s.set(Some(768)));
        assert_eq!(capped(1536 << 20), 1152 << 20);
        assert_eq!(capped(0), 0);
        TEST_SHARE.with(|s| s.set(None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Each device lost lowers the ceiling by a quarter, to an eighth of the budget at the least,
    /// for this run and in the record for the starts after.
    #[test]
    fn each_device_lost_lowers_the_ceiling_down_to_an_eighth() {
        let dir = std::env::temp_dir().join(format!("procraft-memory-ceiling-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shares: Vec<u32> = (0..9).map(|_| device_lost_in(Some(&dir))).collect();
        assert_eq!(shares, [768, 576, 432, 324, 243, 182, 136, 128, 128]);
        assert_eq!(TEST_SHARE.with(std::cell::Cell::get), Some(128));
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), "share 128 of 1024, clean 0, lowered 9, seen 0");
        // without a record, from this run's share
        TEST_SHARE.with(|s| s.set(Some(512)));
        assert_eq!(device_lost_in(None), 384);
        TEST_SHARE.with(|s| s.set(None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A 40-layer artwork on a tablet whose budget held all its layers, opened after a run the
    /// system ended for its memory: the layers past the lowered ceiling are kept compressed off
    /// the GPU, the textures taking that much less, and every layer reads back as it was. Printed:
    /// the textures and layers kept compressed before and after. Bounds: the textures take at least
    /// a fifth less, within the lowered budget, and the pixels are the same.
    #[test]
    fn an_artwork_opened_under_a_lowered_ceiling_keeps_more_layers_off_the_gpu_and_the_same_pixels() {
        use procraft_engine::document::LayerId;
        let Ok(gpu) = procraft_gpu::Gpu::headless() else { return eprintln!("skipped: no GPU") };
        let (w, h, count) = (256u32, 256u32, 40usize);
        let per = u64::from(w) * u64::from(h) * 4;
        let dir = std::env::temp_dir().join(format!("procraft-memory-ceiling-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.to_string_lossy().into_owned();
        // each layer a band of its own colour, so that each is told apart
        let picture = |k: usize| -> Vec<u8> {
            let mut px = vec![0u8; usize::try_from(per).unwrap()];
            let band = usize::try_from(h).unwrap() / count;
            for y in k * band..(k + 1) * band + 2 {
                for x in 0..usize::try_from(w).unwrap() {
                    let at = (y.min(255) * 256 + x) * 4;
                    px[at..at + 4].copy_from_slice(&[(k * 6) as u8, 255 - (k * 6) as u8, (x % 256) as u8, 255]);
                }
            }
            px
        };
        let s = crate::CanvasSession::new(w, h);
        s.use_gpu(gpu.clone());
        s.show_in(800, 800);
        let mut ids = vec![s.layers()[0].id];
        while ids.len() < count {
            ids.push(s.add_layer());
        }
        {
            let mut guard = s.shared.lock();
            let st = &mut *guard;
            let (canvas, gpu) = (st.canvas.as_mut().unwrap(), st.gpu.as_ref().unwrap());
            for (k, id) in ids.iter().enumerate() {
                canvas.upload_layer(gpu, LayerId(*id), &picture(k)).unwrap();
            }
            canvas.render(gpu, &mut st.doc, None);
        }
        s.save(path.clone()).unwrap();
        // the device's budget: every layer and what the canvas holds besides, with a little room
        let budget = (count as u64 + crate::layers::CANVAS_LAYERS + 2) * per;
        let open = |share: Option<u32>| {
            let o = crate::CanvasSession::open(path.clone()).unwrap();
            crate::layers::TEST_RESIDENT_BUDGET.with(|b| b.set(Some(budget)));
            TEST_SHARE.with(|s| s.set(share));
            o.use_gpu(gpu.clone());
            o.show_in(800, 800);
            crate::layers::TEST_RESIDENT_BUDGET.with(|b| b.set(None));
            TEST_SHARE.with(|s| s.set(None));
            let (textures, parked, layers) = {
                let mut guard = o.shared.lock();
                let st = &mut *guard;
                let (canvas, gpu) = (st.canvas.as_mut().unwrap(), st.gpu.as_ref().unwrap());
                canvas.render(gpu, &mut st.doc, None);
                let textures = canvas.texture_bytes();
                let parked = canvas.parked_layers();
                let layers: Vec<Vec<u8>> = ids.iter().map(|id| canvas.read_layer(gpu, LayerId(*id)).unwrap()).collect();
                (textures, parked, layers)
            };
            (textures, parked, layers)
        };
        let (before, parked_before, layers_before) = open(None);
        // the run before ended for its memory: a quarter lower
        let (lowered, said) = after_runs(None, &[killed(1)]).unwrap();
        assert_eq!(said.len(), 1);
        let (after, parked_after, layers_after) = open(Some(lowered.share));
        println!(
            "40 layers of 256×256: textures {} KB with {parked_before} kept compressed under the whole budget, {} KB \
             with {parked_after} under the lowered ceiling ({} KB)",
            before >> 10,
            after >> 10,
            capped_by(budget, lowered.share) >> 10
        );
        for (k, (a, b)) in layers_before.iter().zip(&layers_after).enumerate() {
            assert!(a == b, "layer {k} differs under the lowered ceiling");
            assert!(*a == picture(k), "layer {k} isn't as it was painted");
        }
        assert_eq!(parked_before, 0, "the whole budget holds every layer");
        assert!(parked_after > 0);
        assert!(after * 5 <= before * 4, "{after} against {before}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// [`capped`] with `share` in place of this run's.
    fn capped_by(budget: u64, share: u32) -> u64 {
        TEST_SHARE.with(|s| s.set(Some(share)));
        let capped = capped(budget);
        TEST_SHARE.with(|s| s.set(None));
        capped
    }
}
