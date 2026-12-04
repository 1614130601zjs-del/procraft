//! The interface a plugin's module is built against (version 2, `docs/plugins/v2.md`): the
//! functions it may import from `craft@1` (or `procraft@1`, `tooncraft@1`: the same functions under
//! each app's older name), and what it must export, under one prefix (`craft_`, `procraft_` or
//! `tooncraft_`).
//!
//! The module exports `memory`, `<prefix>_alloc(len: i32) -> i32` (where the app may write `len`
//! bytes), `<prefix>_start() -> i32` (once, as it's turned on: 0 for started) and
//! `<prefix>_message(at: i32, len: i32) -> i32` (a message, JSON text), and may export
//! `<prefix>_stop()`.

use crate::format::FAMILIES;
use crate::runtime::{Config, Engine, Module, ValType};

use ValType::{I32, I64};

/// Each function of the first interface: its name, parameters and results. Never change one: add.
pub const IMPORTS_1: &[(&str, &[ValType], &[ValType])] = &[
    ("call", &[I32, I32, I32, I32], &[I32]),
    ("reply", &[I32], &[I32]),
    ("read_pixels", &[I64, I32, I32, I32, I32, I32], &[I32]),
    ("write_pixels", &[I64, I32, I32, I32, I32, I32], &[I32]),
    ("read_mask", &[I32, I32, I32, I32, I32], &[I32]),
    ("write_mask", &[I32, I32, I32, I32, I32], &[I32]),
    ("log", &[I32, I32, I32], &[]),
    // the utilities (`crate::utilities`), added with the shared host's doors
    ("inflate", &[I32, I32, I32], &[I32]),
    ("decode_image", &[I32, I32], &[I64]),
    ("read_answer", &[I32], &[I32]),
];

/// The newest interface the host gives. Every older one stays.
pub const API: u32 = 1;

/// The memory a module exports.
pub const MEMORY: &str = "memory";

/// What a module must export, by what it is for.
pub const ALLOC: &str = "alloc";
pub const START: &str = "start";
pub const MESSAGE: &str = "message";
pub const STOP: &str = "stop";

/// The names a module uses: the family whose interface it imports and whose prefix its exports
/// carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Names {
    pub family: &'static str,
}

impl Names {
    /// The interface module it imports from: `craft@1`, `procraft@1`, …
    pub fn interface(self) -> String {
        crate::format::interface(self.family, API)
    }

    /// Its export for `what` ([`ALLOC`], [`START`], …): `craft_alloc`, `procraft_alloc`, …
    pub fn export(self, what: &str) -> String {
        format!("{}_{what}", self.family)
    }
}

/// The names `module` uses, if it is a module of the first interface: importing only its functions
/// with their types, from one name of it, and exporting what it must under one prefix (that
/// name's, when it imports anything).
pub fn names(module: &Module) -> Option<Names> {
    let exports = |name: &str, params: &[ValType], results: &[ValType]| {
        module
            .exports()
            .any(|e| e.name() == name && e.ty().func().is_some_and(|f| f.params() == params && f.results() == results))
    };
    let mut imported: Option<&'static str> = None;
    for import in module.imports() {
        let family = FAMILIES.iter().find(|f| import.module() == crate::format::interface(f, API))?;
        if imported.is_some_and(|was| was != *family) {
            return None;
        }
        imported = Some(family);
        let (_, params, results) = IMPORTS_1.iter().find(|(name, ..)| *name == import.name())?;
        let fits = import.ty().func().is_some_and(|f| f.params() == *params && f.results() == *results);
        if !fits {
            return None;
        }
    }
    let memory = module.exports().any(|e| e.name() == MEMORY && e.ty().memory().is_some());
    let family = FAMILIES.iter().copied().filter(|f| imported.is_none_or(|i| i == *f)).find(|family| {
        let names = Names { family };
        exports(&names.export(ALLOC), &[I32], &[I32])
            && exports(&names.export(START), &[], &[I32])
            && exports(&names.export(MESSAGE), &[I32, I32], &[I32])
            && module
                .exports()
                .filter(|e| e.name() == names.export(STOP))
                .all(|e| e.ty().func().is_some_and(|f| f.params().is_empty() && f.results().is_empty()))
    })?;
    memory.then_some(Names { family })
}

/// How deep a version 2 module's calls may go.
pub const MOST_CALLS_DEEP: usize = 1024;

/// The engine version 2 modules run on.
pub fn engine() -> Engine {
    Engine::new(Config::default().consume_fuel(true).set_max_recursion_depth(MOST_CALLS_DEEP))
}

/// The names `bytes` uses, if it is a module a version 2 plugin can be. Nothing in it runs; a
/// panic in an engine counts as no.
pub fn can_load(bytes: &[u8]) -> Option<Names> {
    std::panic::catch_unwind(|| {
        let engine = Engine::new(
            Config::default()
                .consume_fuel(true)
                .set_max_recursion_depth(MOST_CALLS_DEEP)
                .engine(crate::runtime::EngineKind::Interpreter),
        );
        Module::new(&engine, bytes).ok().as_ref().and_then(names)
    })
    .unwrap_or(None)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A module of the first interface under `family`'s names, `body` inside it.
    pub(crate) fn module(family: &str, body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (import "{family}@1" "call" (func $call (param i32 i32 i32 i32) (result i32)))
                (import "{family}@1" "reply" (func $reply (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "{family}_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "{family}_start") (result i32) (i32.const 0))
                (func (export "{family}_message") (param i32 i32) (result i32) (i32.const 0))
                {body})"#
        ))
        .unwrap()
    }

    #[test]
    fn a_module_under_any_name_of_the_interface_loads_and_says_which() {
        for family in FAMILIES {
            assert_eq!(can_load(&module(family, "")), Some(Names { family }), "{family}");
            let stops = module(family, &format!(r#"(func (export "{family}_stop"))"#));
            assert_eq!(can_load(&stops).map(|n| n.export(STOP)), Some(format!("{family}_stop")));
        }
        assert_eq!(Names { family: "craft" }.interface(), "craft@1");
    }

    #[test]
    fn a_module_mixing_names_or_reaching_past_the_interface_doesn_t() {
        // imports of one name, exports of another
        let mixed = module("procraft", "").into_iter().collect::<Vec<_>>();
        let text = wat::parse_str(
            r#"(module
                (import "procraft@1" "call" (func (param i32 i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "tooncraft_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "tooncraft_start") (result i32) (i32.const 0))
                (func (export "tooncraft_message") (param i32 i32) (result i32) (i32.const 0)))"#,
        )
        .unwrap();
        assert!(can_load(&mixed).is_some() && can_load(&text).is_none());
        let two = wat::parse_str(
            r#"(module
                (import "procraft@1" "call" (func (param i32 i32 i32 i32) (result i32)))
                (import "tooncraft@1" "reply" (func (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "craft_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "craft_start") (result i32) (i32.const 0))
                (func (export "craft_message") (param i32 i32) (result i32) (i32.const 0)))"#,
        )
        .unwrap();
        assert!(can_load(&two).is_none());
        for body in [
            r#"(import "env" "open" (func))"#,
            r#"(import "craft@1" "call" (func (param i32) (result i32)))"#,
            r#"(func (export "craft_stop") (param i32))"#,
        ] {
            let text = format!(
                r#"(module {body}
                    (memory (export "memory") 1)
                    (func (export "craft_alloc") (param i32) (result i32) (i32.const 0))
                    (func (export "craft_start") (result i32) (i32.const 0))
                    (func (export "craft_message") (param i32 i32) (result i32) (i32.const 0)))"#
            );
            assert!(can_load(&wat::parse_str(&text).unwrap()).is_none(), "{body}");
        }
        assert!(can_load(b"nonsense").is_none());
        // no memory
        let bare = wat::parse_str(
            r#"(module
                (func (export "craft_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "craft_start") (result i32) (i32.const 0))
                (func (export "craft_message") (param i32 i32) (result i32) (i32.const 0)))"#,
        )
        .unwrap();
        assert!(can_load(&bare).is_none());
    }
}
