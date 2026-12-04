//! The dispatcher: plugins stepping in on the app's own commands, however they are run (a button,
//! a key, a gesture, a menu), the same in every app.
//!
//! - `commands.wrap { name }`: the plugin is told `before` as the command starts and `after` once
//!   the app did it (`{ "type": "before" | "after", "command", "args" }`). The app doesn't wait.
//! - `commands.replace { name }`: the app's own isn't done; the plugin is told `instead`
//!   (`{ "type": "instead", "command", "args", "call" }`) and does what it likes. It lets the app's
//!   own go ahead with `commands.pass { call }` on that message. One that doesn't finish it within
//!   [`INSTEAD_BUDGET`], fails on it, or stops before it, lets the app's own go ahead too, so a
//!   slow or broken plugin never takes a command away. One plugin replaces a command at a time: the
//!   first to ask.
//! - `commands.unwrap { name }`: either taken back. A plugin stopping takes all of its back.
//! - `commands.wrapped`: what it steps in on, `[{ "name", "replace" }]`.
//!
//! The app asks [`Dispatcher::dispatch`] before it does a command a person ran, and tells
//! [`Dispatcher::done`] after; a command a plugin ran (`commands.run`), or one let go ahead, is
//! done without asking again.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::{Answer, ApiError};

/// How long a plugin replacing a command has to finish its `instead` message before the app's own
/// goes ahead.
pub const INSTEAD_BUDGET: Duration = Duration::from_secs(2);

/// The most commands one plugin wraps or replaces.
pub const MOST_WRAPPED: usize = 256;

/// How a plugin steps in on a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Told before and after.
    Wrap,
    /// Done in the app's place.
    Replace,
}

/// A command a plugin replaced, waiting on it: its call, who, which command with what, since when,
/// and whether the plugin let the app's own go ahead.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub call: u64,
    pub plugin: String,
    pub command: String,
    pub args: Value,
    pub since: Instant,
    pub passed: bool,
}

/// What the app does about a command a person ran: whether its own goes ahead now, and the
/// messages to post, each to its plugin; with a call waiting on a plugin replacing it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dispatch {
    pub run_own: bool,
    pub messages: Vec<(String, Value)>,
    pub call: Option<u64>,
}

#[derive(Debug, Default)]
struct Table {
    /// Each command's plugins, in the order they asked.
    by_command: BTreeMap<String, Vec<(String, Mode)>>,
    waiting: BTreeMap<u64, Waiting>,
    next: u64,
}

/// The plugins stepping in on an app's commands, and the calls waiting on those replacing them.
#[derive(Debug, Default)]
pub struct Dispatcher {
    table: Mutex<Table>,
}

impl Dispatcher {
    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether any plugin steps in on any command: while none does, the app need not ask.
    pub fn any(&self) -> bool {
        !self.table().by_command.is_empty()
    }

    /// `commands.wrap`, `commands.replace`, `commands.unwrap`, `commands.pass` and
    /// `commands.wrapped` of plugin `plugin`, with `args`; `has` says whether a name is one of the
    /// app's commands. A pass (made while the plugin is on that call's `instead` message) is the
    /// app's to go ahead with as the message ends ([`Dispatcher::settled`]).
    pub fn call(&self, plugin: &str, method: &str, args: &Value, has: &dyn Fn(&str) -> bool) -> Answer {
        if method == "commands.wrapped" {
            return Ok(self.of(plugin));
        }
        if method == "commands.pass" {
            let call = args.get("call").and_then(Value::as_u64).ok_or_else(|| ApiError::bad("`call` is missing"))?;
            let mut table = self.table();
            let waiting = table.waiting.get_mut(&call).filter(|w| w.plugin == plugin);
            let waiting = waiting.ok_or_else(|| ApiError::not_found("no such call is waiting on this plugin"))?;
            // marked to go ahead: the app takes it
            waiting.passed = true;
            return Ok(json!({ "passed": true }));
        }
        let name = args.get("name").and_then(Value::as_str).ok_or_else(|| ApiError::bad("`name` is missing"))?;
        if !has(name) {
            return Err(ApiError::not_found(format!("this app has no command `{name}`")));
        }
        let mut table = self.table();
        // (this command's own entry not counted: asking again is no more)
        let others = table.by_command.iter().filter(|(command, _)| command.as_str() != name);
        let mine = others.flat_map(|(_, listed)| listed).filter(|(p, _)| p == plugin).count();
        let listed = table.by_command.entry(name.to_owned()).or_default();
        listed.retain(|(p, _)| p != plugin);
        let answer = match method {
            "commands.wrap" if mine < MOST_WRAPPED => {
                listed.push((plugin.to_owned(), Mode::Wrap));
                Ok(json!({}))
            }
            "commands.replace" if listed.iter().any(|(_, m)| *m == Mode::Replace) => {
                Err(ApiError::refused(format!("another plugin replaces `{name}`")))
            }
            "commands.replace" if mine < MOST_WRAPPED => {
                listed.push((plugin.to_owned(), Mode::Replace));
                Ok(json!({}))
            }
            "commands.wrap" | "commands.replace" => Err(ApiError::refused("it steps in on too many commands")),
            "commands.unwrap" => Ok(json!({})),
            _ => Err(ApiError::unknown_method(method)),
        };
        if listed.is_empty() {
            table.by_command.remove(name);
        }
        answer
    }

    /// Command `command` with `args`, run by a person: what the app does about it. A plugin
    /// replacing it is told `instead`, the call waiting on it (the app's own goes ahead later if
    /// it lets it, or fails to answer: [`Dispatcher::settled`], [`Dispatcher::overdue`]); those
    /// wrapping it are told `before` (and, by [`Dispatcher::done`], `after`).
    pub fn dispatch(&self, command: &str, args: &Value) -> Dispatch {
        let mut table = self.table();
        let Some(listed) = table.by_command.get(command).cloned() else {
            return Dispatch { run_own: true, ..Dispatch::default() };
        };
        let mut dispatch = Dispatch { run_own: true, ..Dispatch::default() };
        for (plugin, mode) in listed {
            match mode {
                Mode::Wrap => {
                    dispatch.messages.push((plugin, json!({ "type": "before", "command": command, "args": args })))
                }
                Mode::Replace => {
                    table.next += 1;
                    let call = table.next;
                    let waiting = Waiting {
                        call,
                        plugin: plugin.clone(),
                        command: command.to_owned(),
                        args: args.clone(),
                        since: Instant::now(),
                        passed: false,
                    };
                    table.waiting.insert(call, waiting);
                    let told = json!({ "type": "instead", "command": command, "args": args, "call": call });
                    dispatch.messages.push((plugin, told));
                    dispatch.run_own = false;
                    dispatch.call = Some(call);
                }
            }
        }
        dispatch
    }

    /// Command `command` with `args` done by the app (its own, run by a person or let go ahead):
    /// the `after` messages to post to those wrapping it.
    pub fn done(&self, command: &str, args: &Value) -> Vec<(String, Value)> {
        let table = self.table();
        let Some(listed) = table.by_command.get(command) else { return Vec::new() };
        let wrapping = listed.iter().filter(|(_, m)| *m == Mode::Wrap);
        wrapping.map(|(p, _)| (p.clone(), json!({ "type": "after", "command": command, "args": args }))).collect()
    }

    /// Whether plugin `plugin` has calls waiting on it.
    pub fn waits_on(&self, plugin: &str) -> bool {
        self.table().waiting.values().any(|w| w.plugin == plugin)
    }

    /// Plugin `plugin` finished message `message` (the text it was told), `ok` if it ran to its
    /// end: if it was an `instead` message still waited on, that call, and whether the app goes
    /// ahead with its own (the plugin let it, or failed on it) or not (the plugin took it).
    pub fn settled(&self, plugin: &str, message: &str, ok: bool) -> Option<(Waiting, bool)> {
        if !message.contains("\"instead\"") {
            return None;
        }
        let told: Value = serde_json::from_str(message).ok()?;
        let call = told.get("call").and_then(Value::as_u64).filter(|_| told.get("type") == Some(&json!("instead")))?;
        let mut table = self.table();
        if table.waiting.get(&call).is_none_or(|w| w.plugin != plugin) {
            return None;
        }
        let waiting = table.waiting.remove(&call)?;
        let ahead = !ok || waiting.passed;
        Some((waiting, ahead))
    }

    /// The calls waiting longer than `budget` ([`INSTEAD_BUDGET`]): no longer waited on, for the
    /// app to go ahead with.
    pub fn overdue(&self, budget: Duration) -> Vec<Waiting> {
        let mut table = self.table();
        let late: Vec<u64> =
            table.waiting.iter().filter(|(_, w)| w.since.elapsed() >= budget).map(|(call, _)| *call).collect();
        late.into_iter().filter_map(|call| table.waiting.remove(&call)).collect()
    }

    /// Plugin `plugin` stopped: every command it stepped in on taken back, and the calls waiting on
    /// it for the app to go ahead with.
    pub fn gone(&self, plugin: &str) -> Vec<Waiting> {
        let mut table = self.table();
        for listed in table.by_command.values_mut() {
            listed.retain(|(p, _)| p != plugin);
        }
        table.by_command.retain(|_, listed| !listed.is_empty());
        let calls: Vec<u64> = table.waiting.iter().filter(|(_, w)| w.plugin == plugin).map(|(c, _)| *c).collect();
        calls.into_iter().filter_map(|call| table.waiting.remove(&call)).collect()
    }

    /// What plugin `plugin` steps in on, by command (`commands.wrapped`).
    pub fn of(&self, plugin: &str) -> Value {
        let table = self.table();
        let mine = table.by_command.iter().filter_map(|(command, listed)| {
            let mode = listed.iter().find(|(p, _)| p == plugin)?.1;
            Some(json!({ "name": command, "replace": mode == Mode::Replace }))
        });
        Value::Array(mine.collect())
    }
}

#[cfg(test)]
mod tests;
