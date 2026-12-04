//! Doors: the app asking a version 2 plugin on its own paths, where nothing may wait for the
//! plugin's thread (a pen's sample, a key pressed, a brush's dabs). A plugin opens a door
//! (`doors.open { door }`); from then on the app asks a copy of the plugin's code of its own
//! ([`DoorCopy`]), directly, typed, with no JSON, on the app's own thread.
//!
//! - [`DOORS`]: the doors there are, by name, only ever added to. Each app answers those its
//!   features have (`App::doors`, its own list); a plugin opening one its app hasn't is told
//!   `unsupported`, one no app has `not_found`.
//! - [`DoorCopy`]: the copy: started from the plugin's module with a memory of its own, told the
//!   plugin's settings by their place (`<prefix>_control(index, value)`), its exports found under
//!   its module's prefix (`craft_`, `procraft_`, `tooncraft_`), calling nothing of the app's
//!   ([`link`]), its memory, depth and each call's fuel capped.
//! - [`OpenDoors`]: which plugin has which doors open, and its copy: on each door the first by id
//!   answers. A copy that stops (traps, runs over) stops its whole plugin: the app takes it off
//!   ([`OpenDoors::close`]) and its card says why.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use crate::abi::{self, Names};
use crate::format::{FAMILIES, interface};
use crate::runtime::{
    Budget, Caller, Config, Engine, Error, Extern, Instance, Linker, Memory, Module, Store, StoreLimitsBuilder,
    TypedFunc, WasmParams, WasmResults,
};
use crate::stop::{Stop, guarded};

/// A door: its name, and when the app asks there (for the docs and the import screen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Door {
    pub name: &'static str,
    pub asked: &'static str,
}

/// Every door there is, by name. Only ever added to; what each calls is the version 1 hook of the
/// same name's exports (the app's docs), under the module's prefix.
pub const DOORS: &[Door] = &[
    Door { name: "position", asked: "each sample of a stroke: where it lands" },
    Door { name: "pressure", asked: "each sample of a stroke: how hard it presses, and the stroke's tapers" },
    Door { name: "quickshape_curve", asked: "each shape snapped: the curve it snaps to" },
    Door { name: "fill_mask", asked: "a fill let go: the parts left out of it" },
    Door { name: "paste_mask", asked: "each paste: what of it goes into the mask" },
    Door { name: "inbetween", asked: "an in-between asked for: the frame drawn between two" },
    Door { name: "stroke_sound", asked: "each sound buffer: the sound as the pen moves" },
    Door { name: "stroke_fill", asked: "each stroke's start: whether it fills what it goes round" },
    Door { name: "picker", asked: "a touch on the colour picker: the colour there, and its picture" },
    Door { name: "paper", asked: "its settings changing: the paper strokes take" },
    Door { name: "view_look", asked: "its settings changing: how the canvas shows, on the screen alone" },
    Door { name: "view_dim_others", asked: "its settings changing: how far the other layers are dimmed" },
    Door { name: "layer_label", asked: "each layer's row: the colour it shows" },
    Door { name: "key_shortcut", asked: "each key pressed: what the press is taken as" },
    Door { name: "randomise_brush", asked: "Randomise in the brush studio: each setting's new value" },
    Door { name: "interface_scale", asked: "the interface laid out: how big it shows" },
    Door { name: "interface_part_scale", asked: "the interface laid out: how big each part shows" },
    Door { name: "interface_colour", asked: "the interface drawn: its colours" },
    Door { name: "slider_look", asked: "the side bar drawn: how its slider tracks look" },
    Door { name: "brush_preview_colour", asked: "the brush library drawn: the colour of its sample strokes" },
    Door {
        name: "brush_engine",
        asked: "a brush file imported, a brush's look, and each stroke's dabs (`brushes`): brushes drawn its own way",
    },
];

/// The door named `name`, if there is one.
pub fn door(name: &str) -> Option<&'static Door> {
    DOORS.iter().find(|d| d.name == name)
}

/// Whether plugin code may open door `name` in an app answering `answered`: `Ok`, or the error code
/// and words to answer (`not_found` for no such door, `unsupported` for one this app hasn't).
pub fn may_open(name: &str, answered: &[&str]) -> Result<&'static Door, (&'static str, String)> {
    let door = door(name).ok_or_else(|| ("not_found", format!("no door `{name}`")))?;
    if answered.contains(&door.name) {
        Ok(door)
    } else {
        Err(("unsupported", format!("this app has no door `{name}`")))
    }
}

/// What a door copy's store keeps: whose copy it is, for the log, and what its last utility made.
pub trait DoorData: crate::utilities::UtilityData {
    /// The plugin's id.
    fn owner(&self) -> &str;
}

/// A door copy's whole data: the plugin's id, and what its last utility made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owner {
    pub id: String,
    pub answer: Vec<u8>,
}

impl Owner {
    pub fn new(id: impl Into<String>) -> Owner {
        Owner { id: id.into(), answer: Vec::new() }
    }
}

impl crate::utilities::UtilityData for Owner {
    fn answer(&mut self) -> &mut Vec<u8> {
        &mut self.answer
    }
}

impl DoorData for Owner {
    fn owner(&self) -> &str {
        &self.id
    }
}

/// How deep a door's calls may go: a door runs on the app's own threads, whose stacks are the
/// platform's.
pub const MOST_CALLS_DEEP: usize = 256;

/// The engine door copies run on.
pub fn engine() -> Engine {
    Engine::new(Config::default().consume_fuel(true).set_max_recursion_depth(MOST_CALLS_DEEP))
}

/// The export a door copy is told a setting through, under the module's prefix.
pub const CONTROL: &str = "control";

/// What a door copy may have: memory (bytes), table elements, and the steps its start may take,
/// and each setting told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub memory: usize,
    pub table: usize,
    pub start_fuel: u64,
    pub control_fuel: u64,
}

impl Default for Limits {
    /// A version 1 hook's: 16 MiB, 10,000 table elements, a million steps to start, 100,000 a
    /// setting.
    fn default() -> Limits {
        Limits { memory: 16 << 20, table: 10_000, start_fuel: 1_000_000, control_fuel: 100_000 }
    }
}

/// The interface's functions as a door copy has them, under each of its names: a door is called on
/// the app's own paths, so it reaches nothing of the app's. `call` answers an error (of no
/// bytes), `reply` and the pixel and mask functions nothing; `log` writes to the app's log; the
/// utilities work as anywhere (they reach nothing of the app's either).
pub fn link<T: DoorData>(linker: &mut Linker<T>) -> Result<(), Error> {
    for family in FAMILIES {
        let module = interface(family, abi::API);
        link_as(linker, &module)?;
        crate::utilities::link(linker, &module)?;
    }
    Ok(())
}

fn link_as<T: DoorData>(linker: &mut Linker<T>, module: &str) -> Result<(), Error> {
    linker.func_wrap(module, "call", |_: Caller<'_, T>, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 })?;
    linker.func_wrap(module, "reply", |_: Caller<'_, T>, _: i32| -> i32 { 0 })?;
    linker.func_wrap(
        module,
        "read_pixels",
        |_: Caller<'_, T>, _: i64, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 },
    )?;
    linker.func_wrap(
        module,
        "write_pixels",
        |_: Caller<'_, T>, _: i64, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 },
    )?;
    linker.func_wrap(module, "read_mask", |_: Caller<'_, T>, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 })?;
    linker.func_wrap(module, "write_mask", |_: Caller<'_, T>, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 })?;
    linker.func_wrap(module, "log", |caller: Caller<'_, T>, level: i32, at: i32, len: i32| {
        let memory = caller.get_export(abi::MEMORY).and_then(Extern::into_memory);
        let (Some(memory), Ok(at), Ok(len)) = (memory, usize::try_from(at), usize::try_from(len)) else { return };
        let mut bytes = vec![0_u8; len.min(4096)];
        if memory.read(&caller, at, &mut bytes).is_err() {
            return;
        }
        let text = String::from_utf8_lossy(&bytes);
        let id = caller.data().owner();
        match level {
            2 => log::error!("plugin {id} (a door): {text}"),
            1 => log::warn!("plugin {id} (a door): {text}"),
            _ => log::info!("plugin {id} (a door): {text}"),
        }
    })?;
    Ok(())
}

/// The copy of a plugin's code its doors go through.
pub struct DoorCopy<T: 'static> {
    store: Store<T>,
    instance: Instance,
    names: Names,
    memory: Option<Memory>,
    control: Option<TypedFunc<(i32, f32), ()>>,
    limits: Limits,
}

impl<T: DoorData> DoorCopy<T> {
    /// A copy of the version 2 module `bytes` started with `data` in its store, within `limits`,
    /// and told `controls` by their place. Nothing of the plugin's own start runs: the copy only
    /// answers the doors.
    pub fn start(bytes: &[u8], data: T, limits: Limits, controls: &[f32]) -> Result<DoorCopy<T>, Stop> {
        DoorCopy::start_on(&engine(), bytes, data, limits, controls)
    }

    /// The same, on `engine` (one of [`MOST_CALLS_DEEP`] calls deep).
    pub fn start_on(
        engine: &Engine,
        bytes: &[u8],
        data: T,
        limits: Limits,
        controls: &[f32],
    ) -> Result<DoorCopy<T>, Stop> {
        let mut copy = guarded(|| {
            let names = abi::can_load(bytes).ok_or(Stop::Damaged)?;
            let module = Module::new(engine, bytes).map_err(|_| Stop::Damaged)?;
            let caps = StoreLimitsBuilder::new()
                .memory_size(limits.memory)
                .table_elements(limits.table)
                .instances(1)
                .memories(1)
                .tables(1)
                .trap_on_grow_failure(true)
                .build();
            let mut store = Store::new(module.engine(), data, caps);
            store.set_fuel(limits.start_fuel).map_err(|_| Stop::Damaged)?;
            let mut linker = Linker::new(module.engine());
            link(&mut linker).map_err(|_| Stop::Damaged)?;
            let instance = linker.instantiate_and_start(&mut store, &module).map_err(|e| Stop::of(&e))?;
            let memory = instance.get_memory(&mut store, abi::MEMORY);
            let control = instance.get_typed_func(&mut store, &names.export(CONTROL)).ok();
            Ok(DoorCopy { store, instance, names, memory, control, limits })
        })?;
        for (index, value) in controls.iter().enumerate() {
            copy.tell(index, *value)?;
        }
        Ok(copy)
    }
}

impl<T: 'static> DoorCopy<T> {
    /// The names its module uses.
    pub fn names(&self) -> Names {
        self.names
    }

    /// Its export for `what` (`view_look`, `brush_in`, …), under its module's prefix.
    pub fn export(&self, what: &str) -> String {
        self.names.export(what)
    }

    /// Its export for `what`, of that type, if it has it.
    pub fn func<P: WasmParams, R: WasmResults>(&mut self, what: &str) -> Option<TypedFunc<P, R>> {
        let name = self.names.export(what);
        self.instance.get_typed_func(&mut self.store, &name).ok()
    }

    /// Its setting at `index` is `value` now (a switch 1 or 0), if it takes settings.
    pub fn tell(&mut self, index: usize, value: f32) -> Result<(), Stop> {
        let Some(control) = self.control.clone() else { return Ok(()) };
        let index = i32::try_from(index).map_err(|_| Stop::Nonsense)?;
        self.call(&control, (index, value), self.limits.control_fuel)
    }

    /// `func` (one of its exports) called with `params`, on `fuel` steps.
    pub fn call<P: WasmParams, R: WasmResults>(
        &mut self,
        func: &TypedFunc<P, R>,
        params: P,
        fuel: u64,
    ) -> Result<R, Stop> {
        guarded(|| {
            self.store.set_fuel(fuel).map_err(|_| Stop::Damaged)?;
            func.call(&mut self.store, params).map_err(|e| Stop::of(&e))
        })
    }

    /// `func` called with `params` as a long call: on `left` steps (what it doesn't spend is left
    /// there), until `until`.
    pub fn call_long<P: WasmParams, R: WasmResults>(
        &mut self,
        func: &TypedFunc<P, R>,
        params: P,
        left: &mut u64,
        until: Instant,
    ) -> Result<R, Stop> {
        guarded(|| {
            let budget =
                Budget { left, slice: LONG_SLICE, until, later: crate::runtime::not_later, cancelled: |_: &T| false };
            func.call_sliced(&mut self.store, params, budget).map_err(|e| Stop::of(&e))
        })
    }

    /// `len` bytes of its memory from `at`; none if they aren't all there.
    pub fn read(&self, at: i32, len: usize) -> Option<Vec<u8>> {
        let at = usize::try_from(at).ok()?;
        let memory = self.memory.as_ref()?;
        let mut bytes = vec![0_u8; len];
        memory.read(&self.store, at, &mut bytes).ok()?;
        Some(bytes)
    }

    /// `bytes` written into its memory at `at`; whether they were.
    pub fn write(&mut self, at: i32, bytes: &[u8]) -> bool {
        let (Some(memory), Ok(at)) = (self.memory.as_ref(), usize::try_from(at)) else { return false };
        memory.write(&mut self.store, at, bytes).is_ok()
    }

    /// Its store, for the app's own calls on its exports.
    pub fn store(&mut self) -> &mut Store<T> {
        &mut self.store
    }

    /// What its store keeps.
    pub fn data(&self) -> &T {
        self.store.data()
    }

    /// What its store keeps, to change.
    pub fn data_mut(&mut self) -> &mut T {
        self.store.data_mut()
    }

    /// Its store, its instance and the names its module uses, for an app that finds its exports
    /// itself.
    pub fn into_parts(self) -> (Store<T>, Instance, Names) {
        (self.store, self.instance, self.names)
    }
}

/// The fuel a long door call is given at once on the interpreter, between looks at its time.
const LONG_SLICE: u64 = 200_000_000;

/// A plugin's doors open, and the copy they go through.
pub struct Opened<C> {
    pub id: String,
    pub doors: Vec<&'static str>,
    pub copy: Arc<Mutex<C>>,
}

/// Which plugin has which doors open: on each door, the first by id answers.
pub struct OpenDoors<C> {
    open: Mutex<Vec<Opened<C>>>,
}

impl<C> Default for OpenDoors<C> {
    fn default() -> OpenDoors<C> {
        OpenDoors { open: Mutex::new(Vec::new()) }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl<C> OpenDoors<C> {
    /// Plugin `id`'s doors are `doors` now, through `copy`, in place of any it had (none: closed).
    pub fn open(&self, id: &str, doors: Vec<&'static str>, copy: C) {
        let mut open = locked(&self.open);
        open.retain(|o| o.id != id);
        if doors.is_empty() {
            return;
        }
        open.push(Opened { id: id.to_owned(), doors, copy: Arc::new(Mutex::new(copy)) });
        open.sort_by(|a, b| a.id.cmp(&b.id));
    }

    /// Plugin `id`'s doors closed (it stopped, was turned off or removed); whether it had any.
    pub fn close(&self, id: &str) -> bool {
        let mut open = locked(&self.open);
        let before = open.len();
        open.retain(|o| o.id != id);
        open.len() != before
    }

    /// The doors plugin `id` has open.
    pub fn of(&self, id: &str) -> Vec<&'static str> {
        locked(&self.open).iter().find(|o| o.id == id).map(|o| o.doors.clone()).unwrap_or_default()
    }

    /// Whether any plugin has door `door` open.
    pub fn any(&self, door: &str) -> bool {
        locked(&self.open).iter().any(|o| o.doors.contains(&door))
    }

    /// The plugin answering door `door` (the first by id with it open), and its copy.
    pub fn first(&self, door: &str) -> Option<(String, Arc<Mutex<C>>)> {
        let open = locked(&self.open);
        open.iter().find(|o| o.doors.contains(&door)).map(|o| (o.id.clone(), Arc::clone(&o.copy)))
    }

    /// Every plugin with door `door` open, by id, and its copy.
    pub fn all(&self, door: &str) -> Vec<(String, Arc<Mutex<C>>)> {
        let open = locked(&self.open);
        open.iter().filter(|o| o.doors.contains(&door)).map(|o| (o.id.clone(), Arc::clone(&o.copy))).collect()
    }

    /// `what` done with the copy of the plugin answering `door`: its answer, with the plugin's id if
    /// it stopped (for the app to close its doors and say why on its card). None if no plugin has
    /// it open.
    pub fn ask<R>(
        &self,
        door: &str,
        what: impl FnOnce(&mut C) -> Result<R, Stop>,
    ) -> Option<Result<R, (String, Stop)>> {
        let (id, copy) = self.first(door)?;
        let mut copy = locked(&copy);
        Some(what(&mut copy).map_err(|stop| (id, stop)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{EngineKind, compiler_built_in};

    /// Each engine built in, as door copies take it.
    fn engines() -> Vec<Engine> {
        let kinds = if compiler_built_in() {
            vec![EngineKind::Interpreter, EngineKind::Compiler]
        } else {
            vec![EngineKind::Interpreter]
        };
        kinds
            .into_iter()
            .map(|kind| {
                Engine::new(Config::default().consume_fuel(true).set_max_recursion_depth(MOST_CALLS_DEEP).engine(kind))
            })
            .collect()
    }

    /// A version 2 module under `family`'s names with a door's exports: `view_look` answers its
    /// setting 0 doubled, `spin` never ends, `grow` asks for `n` pages, `calls` calls the app.
    fn module(family: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (import "{family}@1" "call" (func $call (param i32 i32 i32 i32) (result i32)))
                (import "{family}@1" "log" (func $log (param i32 i32 i32)))
                (memory (export "memory") 1)
                (global $first (mut f32) (f32.const 0))
                (data (i32.const 64) "a door")
                (func (export "{family}_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "{family}_start") (result i32) (call $call (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)))
                (func (export "{family}_message") (param i32 i32) (result i32) (i32.const 0))
                (func (export "{family}_control") (param i32 f32)
                    (if (i32.eqz (local.get 0)) (then (global.set $first (local.get 1)))))
                (func (export "{family}_view_look") (result f32) (f32.mul (global.get $first) (f32.const 2)))
                (func (export "{family}_spin") (loop $l (br $l)))
                (func (export "{family}_grow") (param i32) (result i32) (memory.grow (local.get 0)))
                (func (export "{family}_calls") (result i32)
                    (call $log (i32.const 0) (i32.const 64) (i32.const 6))
                    (call $call (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0))))"#
        ))
        .unwrap()
    }

    #[test]
    fn a_copy_answers_its_doors_under_its_module_s_names_told_its_settings() {
        for engine in engines() {
            let kind = engine.kind();
            for family in FAMILIES {
                let owner = Owner::new("jane.test");
                let mut copy = DoorCopy::start_on(&engine, &module(family), owner, Limits::default(), &[1.5])
                    .unwrap_or_else(|stop| panic!("{family} on {kind:?}: {stop:?}"));
                assert_eq!(copy.export("view_look"), format!("{family}_view_look"));
                let look = copy.func::<(), f32>("view_look").unwrap();
                assert_eq!(copy.call(&look, (), 1000), Ok(3.0));
                copy.tell(0, 4.0).unwrap();
                assert_eq!(copy.call(&look, (), 1000), Ok(8.0));
                // it reaches nothing of the app's: a call is an error of no bytes
                let calls = copy.func::<(), i32>("calls").unwrap();
                assert_eq!(copy.call(&calls, (), 1000), Ok(-1));
                assert!(copy.func::<(), f32>("position").is_none());
                assert_eq!(copy.data().owner(), "jane.test");
                assert!(copy.write(2000, b"held") && copy.read(2000, 4).as_deref() == Some(&b"held"[..]));
                assert!(copy.read(65_535, 4).is_none());
            }
        }
    }

    #[test]
    fn a_copy_that_runs_over_or_asks_too_much_stops_alike_on_each_engine() {
        for engine in engines() {
            let kind = engine.kind();
            let limits = Limits { memory: 4 << 16, ..Limits::default() };
            let mut copy = DoorCopy::start_on(&engine, &module("craft"), Owner::new("jane.test"), limits, &[]).unwrap();
            let spin = copy.func::<(), ()>("spin").unwrap();
            assert_eq!(copy.call(&spin, (), 100_000), Err(Stop::TooSlow), "{kind:?}");
            let mut left = 1_000_000;
            let until = Instant::now() + std::time::Duration::from_secs(5);
            assert_eq!(copy.call_long(&spin, (), &mut left, until), Err(Stop::TooSlow), "{kind:?}");
            let grow = copy.func::<i32, i32>("grow").unwrap();
            assert_eq!(copy.call(&grow, 2, 10_000_000), Ok(1), "{kind:?}");
            assert_eq!(copy.call(&grow, 8, 10_000_000), Err(Stop::Memory), "{kind:?}");
            // what isn't a version 2 module doesn't start
            assert_eq!(
                DoorCopy::start(b"nonsense", Owner::default(), Limits::default(), &[]).err(),
                Some(Stop::Damaged)
            );
        }
    }

    #[test]
    fn a_copy_has_the_utilities_which_reach_nothing_of_the_app_s() {
        crate::utilities::set_decoder(|bytes| (bytes == b"PIC").then(|| (1, 1, vec![1, 2, 3, 4])));
        let packed = miniz_oxide::deflate::compress_to_vec(b"hello door", 6);
        let escaped: String = packed.iter().map(|b| format!("\\{b:02x}")).collect();
        let text = format!(
            r#"(module
                (import "craft@1" "inflate" (func $inflate (param i32 i32 i32) (result i32)))
                (import "craft@1" "decode_image" (func $decode (param i32 i32) (result i64)))
                (import "craft@1" "read_answer" (func $read (param i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 100) "{escaped}")
                (data (i32.const 50) "PIC")
                (func (export "craft_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "craft_start") (result i32) (i32.const 0))
                (func (export "craft_message") (param i32 i32) (result i32) (i32.const 0))
                (func (export "craft_unpack") (result i32) (local i32)
                    (local.set 0 (call $inflate (i32.const 100) (i32.const {len}) (i32.const 0)))
                    (drop (call $read (i32.const 2000)))
                    (local.get 0))
                (func (export "craft_picture") (result i64) (call $decode (i32.const 50) (i32.const 3))))"#,
            len = packed.len()
        );
        let bytes = wat::parse_str(&text).unwrap();
        for engine in engines() {
            let mut copy =
                DoorCopy::start_on(&engine, &bytes, Owner::new("jane.test"), Limits::default(), &[]).unwrap();
            let unpack = copy.func::<(), i32>("unpack").unwrap();
            assert_eq!(copy.call(&unpack, (), 1_000_000), Ok(10));
            assert_eq!(copy.read(2000, 10).as_deref(), Some(&b"hello door"[..]));
            let picture = copy.func::<(), i64>("picture").unwrap();
            assert_eq!(copy.call(&picture, (), 1_000_000), Ok(1 | (1 << 32)));
        }
    }

    #[test]
    fn doors_are_known_by_name_and_offered_only_where_the_app_has_them() {
        let names: std::collections::BTreeSet<&str> = DOORS.iter().map(|d| d.name).collect();
        assert_eq!(names.len(), DOORS.len(), "each door a name of its own");
        assert!(door("brush_engine").is_some() && door("picker").is_some() && door("nothing").is_none());
        assert_eq!(may_open("view_look", &["view_look"]).map(|d| d.name), Ok("view_look"));
        assert_eq!(may_open("view_look", &["picker"]).map_err(|e| e.0), Err("unsupported"));
        assert_eq!(may_open("nothing", &["picker"]).map_err(|e| e.0), Err("not_found"));
    }

    #[test]
    fn the_first_plugin_by_id_answers_a_door_and_one_that_stops_is_named() {
        let open: OpenDoors<i32> = OpenDoors::default();
        open.open("zed.tools", vec!["view_look", "picker"], 2);
        open.open("ann.tools", vec!["view_look"], 1);
        assert_eq!(open.ask("view_look", |c| Ok(*c)), Some(Ok(1)));
        assert_eq!(open.ask("picker", |c| Ok(*c)), Some(Ok(2)));
        assert_eq!(open.ask("paper", |c| Ok(*c)), None);
        assert_eq!(
            open.ask("view_look", |_| Err::<i32, _>(Stop::Crashed)),
            Some(Err(("ann.tools".into(), Stop::Crashed)))
        );
        assert!(open.close("ann.tools") && !open.close("ann.tools"));
        assert_eq!(open.ask("view_look", |c| Ok(*c)), Some(Ok(2)));
        assert_eq!(open.all("view_look").len(), 1);
        // its doors changed: the copy taken in place of the one before; none open, none
        open.open("zed.tools", vec!["picker"], 3);
        assert!(!open.any("view_look") && open.of("zed.tools") == ["picker"]);
        open.open("zed.tools", Vec::new(), 4);
        assert!(!open.any("picker") && open.of("zed.tools").is_empty());
    }
}
