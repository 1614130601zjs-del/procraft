//! Vulkan tried again in each new build after its driver crashed the app in a start's try.
//!
//! A Vulkan driver that crashes the app while Vulkan is tried (its device and the canvases'
//! pipelines made, or a canvas's first frame, see the parent module) sends the next start to
//! OpenGL ES, which then draws and is kept. A Pixel 8's Mali-G715 crashed compiling the Liquify
//! shader, since changed, and so never tried Vulkan again, update after update: only a Vulkan
//! device lost was tried again once the app was updated (see `lost.rs`).
//!
//! So a crash in Vulkan's try is noted beside the record ([`NOTE`]) with the build it happened in,
//! named by the app's commit and the system (see [`key_of`]), and the first start of each later
//! build tries Vulkan once more ([`start_from`]). Each Vulkan try marks the note with its build
//! ([`trying_vulkan`]), so a crash in it sends the rest of that build back to OpenGL ES; a canvas
//! drawn on it keeps Vulkan, the note gone and the crash forgiven ([`drew_on_vulkan`]).
//!
//! Not where Vulkan is never tried (a GPU known to lose its devices, see `lost::start_known`), nor
//! where both drivers have crashed and OpenGL ES was settled on as the one crashing less (see
//! `driver_crashes`): those hold until the system is updated.

use std::path::Path;

use procraft_gpu::wgpu;

use super::{RECORD, Stage, driver_crashes, read, write_record, writing};

/// The file beside the record that says Vulkan's driver crashed the app in a start's try ("vulkan
/// crashed starting"), then the build it was last tried in (see [`key_of`]).
pub(crate) const NOTE: &str = "gpu-start-crash.txt";

/// What [`NOTE`] says first.
const SAYS: &str = "vulkan crashed starting";

/// The name of a build for the note: the commit the app was built from (see
/// `app_log::build_commit`) and the system, from `build`, the record's build ("<installed>
/// <system>", see `set_gpu_record_folder`); the same commit installed again is the same build, and
/// a system update (perhaps a new driver) is another. The record's build whole where the commit
/// isn't known ("unknown"), or the files differed from it ("+" after it): each install is then
/// another build.
pub(crate) fn key_of(build: &str, commit: &str) -> String {
    let build = build.trim();
    let commit = commit.trim();
    if commit.is_empty() || commit == "unknown" || commit.ends_with('+') {
        return build.to_owned();
    }
    let system = build.split_once(' ').map_or(build, |(_installed, system)| system.trim());
    format!("{commit} {system}")
}

/// The build the note in `dir` names, if there is one.
fn noted_in(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(NOTE)).ok()?;
    let mut lines = text.lines();
    (lines.next()?.trim() == SAYS).then(|| lines.next().unwrap_or_default().trim().to_owned())
}

/// Writes the note in `dir` naming the build `key` (the record's lock held).
fn write_note(dir: &Path, key: &str) {
    write_record(&dir.join(NOTE), SAYS, key, "");
}

/// The record in `dir` as it was read (`saved`), of the backends `order`: if its try of Vulkan
/// never finished, the crash is noted, for the build `key` (the record's lock held).
pub(super) fn crashed_if_unfinished(dir: &Path, saved: &str, key: &str, order: &[wgpu::Backends]) {
    if let Some((backend, Stage::Trying)) = read(saved)
        && order.get(backend) == Some(&wgpu::Backends::VULKAN)
        && noted_in(dir).as_deref() != Some(key)
    {
        log::warn!("Vulkan's try never finished (the app crashed): Vulkan tried again in the next build");
        write_note(dir, key);
    }
}

/// [`crashed_if_unfinished`] by the record in `dir` as it is now.
pub(super) fn note_unfinished(dir: &Path, key: &str, order: &[wgpu::Backends]) {
    let _writing = writing();
    let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap_or_default();
    crashed_if_unfinished(dir, &saved, key, order);
}

/// The backend to start from, of those in `order` (`named`: only those `WGPU_BACKEND` names), in
/// the build `key`, where the record in `dir` starts from `start`: Vulkan where the record has the
/// app on OpenGL ES since Vulkan crashed it in another build's try, unless OpenGL ES was settled on
/// as the driver crashing less; else `start`.
pub(super) fn start_from(dir: &Path, key: &str, order: &[wgpu::Backends], start: usize, named: bool) -> usize {
    if named || order.get(start) != Some(&wgpu::Backends::GL) {
        return start;
    }
    let Some(vulkan) = order.iter().position(|b| *b == wgpu::Backends::VULKAN) else { return start };
    let Some(built) = noted_in(dir) else { return start };
    if built == key {
        return start;
    }
    let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap_or_default();
    if driver_crashes::settled_on_opengl(&saved) {
        return start;
    }
    log::warn!("Vulkan's driver crashed the app starting in an earlier build: Vulkan tried once in this one");
    vulkan
}

/// Vulkan is being tried in the build `key`: the note in `dir`, if there is one, names it, so that
/// a crash in this try keeps the rest of the build on OpenGL ES.
pub(super) fn trying_vulkan(dir: &Path, key: &str) {
    let _writing = writing();
    if noted_in(dir).is_some_and(|built| built != key) {
        write_note(dir, key);
    }
}

/// A canvas drew on Vulkan: a crash in an earlier build's try is forgiven, the note in `dir`
/// taken away and the record's crashes no longer keeping the app off Vulkan (see `driver_crashes`).
pub(super) fn drew_on_vulkan(dir: &Path) {
    if noted_in(dir).is_none() {
        return;
    }
    let _ = std::fs::remove_file(dir.join(NOTE));
    driver_crashes::vulkan_forgiven_in(dir);
    log::info!("Vulkan drew, after its driver crashed the app starting in an earlier build: kept");
}

#[cfg(test)]
mod tests {
    use super::super::lost::LOST_RECORD;
    use super::super::{making_in, note_in, noted_for, start_by_record};
    use super::*;
    use wgpu::Backends;

    /// Android's backends, Vulkan first.
    const TWO: [Backends; 2] = [Backends::VULKAN, Backends::GL];

    /// A Pixel 8's system, and the same updated.
    const SYSTEM: &str = "google/shiba/shiba:15/AP4A.250205.002/12821496:user/release-keys";
    const UPDATED: &str = "google/shiba/shiba:15/AP4A.250305.002/13000000:user/release-keys";

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("procraft-gpu-start-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// One start of the app with the record in `dir`, installed at `installed` from `commit` under
    /// `system`, as `first_backend` and the record's notes go: the backend it starts from. Vulkan's
    /// driver crashes the app making the Liquify pipeline if `crashes` (the record left trying it);
    /// else a canvas draws (OpenGL ES always draws).
    fn start(dir: &Path, installed: u64, commit: &str, system: &str, crashes: bool) -> usize {
        start_on(dir, installed, commit, system, crashes, None)
    }

    /// [`start`] on a GPU whose Vulkan driver is `known` to lose the app's device.
    fn start_on(dir: &Path, installed: u64, commit: &str, system: &str, crashes: bool, known: Option<&str>) -> usize {
        let build = format!("{installed} {system}");
        let backend = start_by_record(Some(&(dir.to_path_buf(), build.clone())), commit, &TWO, known, false);
        noted_for(dir, &build, commit, &TWO, backend, Stage::Trying);
        if crashes && backend == 0 {
            making_in(dir, "filter", "fs_liquified");
            return backend;
        }
        noted_for(dir, &build, commit, &TWO, backend, Stage::Made);
        // (the first canvas begins showing, then shows)
        noted_for(dir, &build, commit, &TWO, backend, Stage::Trying);
        noted_for(dir, &build, commit, &TWO, backend, Stage::Drew);
        backend
    }

    #[test]
    fn a_build_is_named_by_its_commit_and_the_system() {
        let build = format!("1795462404146 {SYSTEM}");
        assert_eq!(key_of(&build, "37847b53a"), format!("37847b53a {SYSTEM}"));
        // installed again: the same; another system: another
        assert_eq!(key_of(&format!("1795462409999 {SYSTEM}"), "37847b53a"), key_of(&build, "37847b53a"));
        assert_ne!(key_of(&format!("1795462404146 {UPDATED}"), "37847b53a"), key_of(&build, "37847b53a"));
        // no commit known, or files changed from it: each install its own build
        assert_eq!(key_of(&build, "unknown"), build);
        assert_eq!(key_of(&build, "37847b53a+"), build);
        assert_eq!(key_of(&build, ""), build);
        // a build of one word (no install time)
        assert_eq!(key_of(" b ", "37847b53a"), "37847b53a b");
    }

    /// The Pixel 8's case: Vulkan's compiler crashed the app making a pipeline, so the record moved
    /// it to OpenGL ES, which drew and was kept, update after update. Now each later build tries
    /// Vulkan once: a crash in that try keeps the rest of the build on OpenGL ES, and a canvas drawn
    /// keeps Vulkan from then on.
    #[test]
    fn a_crash_in_vulkans_try_tries_vulkan_once_in_each_later_build() {
        let dir = folder("builds");
        let (a, b, c, d) = ("aaaaaaaa1", "bbbbbbbb2", "cccccccc3", "dddddddd4");
        // (installed at, commit, Vulkan's driver crashes making the pipeline, the backend it starts from)
        let starts = [
            (100, a, true, 0),
            (100, a, true, 1),
            (100, a, true, 1),
            // the same commit installed again: the same build, Vulkan not tried
            (150, a, true, 1),
            // the next build tries it once; it crashes again: the rest of that build on OpenGL ES
            (200, b, true, 0),
            (200, b, true, 1),
            (200, b, false, 1),
            // the shader mended: tried, a canvas draws, Vulkan kept in that build and the next
            (300, c, false, 0),
            (300, c, false, 0),
            (400, d, false, 0),
        ];
        let mut seen = Vec::new();
        for (installed, commit, crashes, _) in starts {
            seen.push(start(&dir, installed, commit, SYSTEM, crashes));
            if seen.len() == 6 {
                assert_eq!(noted_in(&dir), Some(key_of(&format!("{installed} {SYSTEM}"), b)));
            }
        }
        // (before: 0 then 1 in every start after the crash, whatever the build)
        println!("starts: {seen:?}");
        assert_eq!(seen, starts.iter().map(|s| s.3).collect::<Vec<_>>());
        assert!(!dir.join(NOTE).exists(), "the crash forgiven once Vulkan drew");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A system update (perhaps a new driver) is another build too; without a commit known, each
    /// install is one.
    #[test]
    fn a_system_update_or_an_install_without_a_known_commit_tries_vulkan_again() {
        let dir = folder("system");
        let a = "aaaaaaaa1";
        assert_eq!(start(&dir, 100, a, SYSTEM, true), 0);
        assert_eq!(start(&dir, 100, a, SYSTEM, true), 1);
        assert_eq!(start(&dir, 100, a, UPDATED, true), 0);
        assert_eq!(start(&dir, 100, a, UPDATED, true), 1);
        let dir = folder("unknown");
        assert_eq!(start(&dir, 100, "unknown", SYSTEM, true), 0);
        assert_eq!(start(&dir, 100, "unknown", SYSTEM, true), 1);
        assert_eq!(start(&dir, 100, "unknown", SYSTEM, true), 1);
        assert_eq!(start(&dir, 200, "unknown", SYSTEM, false), 0);
        assert_eq!(start(&dir, 200, "unknown", SYSTEM, false), 0);
        for name in ["system", "unknown"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// A Mali whose Vulkan driver is known to lose the app's device never tries Vulkan, a crash
    /// noted or not; OpenGL ES settled on (both drivers crashed, it the less) holds as well.
    #[test]
    fn a_gpu_known_to_lose_vulkan_or_settled_on_opengl_es_is_not_tried_again() {
        let dir = folder("known");
        let known = Some("Mali-G68's Vulkan driver v1.r38p1-01eac0");
        assert_eq!(start(&dir, 100, "aaaaaaaa1", SYSTEM, true), 0);
        for (installed, commit) in [(100, "aaaaaaaa1"), (200, "bbbbbbbb2"), (300, "cccccccc3")] {
            assert_eq!(start_on(&dir, installed, commit, SYSTEM, false, known), 1);
        }
        let dir = folder("settled");
        assert_eq!(start(&dir, 100, "aaaaaaaa1", SYSTEM, true), 0);
        assert_eq!(start(&dir, 100, "aaaaaaaa1", SYSTEM, true), 1);
        let build = format!("100 {SYSTEM}");
        let settled = format!(
            "driver crashes: vulkan 2, gl 1, settled on gl, left vulkan yes, seen 9, by frames yes, system {SYSTEM}"
        );
        std::fs::write(dir.join(RECORD), format!("1 drew\n{build}\n{settled}")).unwrap();
        assert_eq!(start(&dir, 200, "bbbbbbbb2", SYSTEM, false), 1);
        for name in ["known", "settled"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// Vulkan tried in a build and lost there before a canvas drew on it: the build has had its
    /// try, and stays on OpenGL ES.
    #[test]
    fn vulkan_tried_and_lost_in_a_build_is_not_tried_again_in_it() {
        let dir = folder("lost");
        assert_eq!(start(&dir, 100, "aaaaaaaa1", SYSTEM, true), 0);
        assert_eq!(start(&dir, 100, "aaaaaaaa1", SYSTEM, true), 1);
        // the next build's try makes its device, which is lost as the canvas opens (as `lost.rs`
        // records it): OpenGL ES for the rest of the run and of the build
        let build = format!("200 {SYSTEM}");
        let backend = start_by_record(Some(&(dir.clone(), build.clone())), "bbbbbbbb2", &TWO, None, false);
        assert_eq!(backend, 0);
        noted_for(&dir, &build, "bbbbbbbb2", &TWO, 0, Stage::Trying);
        noted_for(&dir, &build, "bbbbbbbb2", &TWO, 0, Stage::Made);
        note_in(&dir, &build, 1, Stage::Made);
        std::fs::write(dir.join(LOST_RECORD), format!("vulkan lost\n{build}")).unwrap();
        assert_eq!(start(&dir, 200, "bbbbbbbb2", SYSTEM, false), 1);
        assert_eq!(start(&dir, 200, "bbbbbbbb2", SYSTEM, false), 1);
        // the build after: Vulkan again
        assert_eq!(start(&dir, 300, "cccccccc3", SYSTEM, false), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
