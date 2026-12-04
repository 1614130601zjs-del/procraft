//! The dispatcher: wrapping and replacing an app's commands, and a replacement that fails never
//! taking a command away.

use super::*;

fn has(name: &str) -> bool {
    ["layer.new", "edit.undo", "view.zoom"].contains(&name)
}

fn ask(d: &Dispatcher, plugin: &str, method: &str, name: &str) -> Answer {
    d.call(plugin, method, &json!({ "name": name }), &has)
}

/// The call an `instead` message waits on.
fn call_of(dispatch: &Dispatch) -> u64 {
    dispatch.call.expect("a call waits")
}

#[test]
fn nothing_steps_in_until_a_plugin_asks_and_only_on_the_app_s_commands() {
    let d = Dispatcher::default();
    assert!(!d.any());
    assert_eq!(d.dispatch("layer.new", &json!({})), Dispatch { run_own: true, ..Dispatch::default() });
    assert!(d.done("layer.new", &json!({})).is_empty());
    assert_eq!(ask(&d, "jane.a", "commands.wrap", "layer.explode").map_err(|e| e.code), Err("not_found"));
    assert_eq!(d.call("jane.a", "commands.wrap", &json!({}), &has).map_err(|e| e.code), Err("bad_arguments"));
    assert!(!d.any());
}

#[test]
fn a_wrapped_command_is_told_before_and_after_and_goes_ahead() {
    let d = Dispatcher::default();
    assert_eq!(ask(&d, "jane.a", "commands.wrap", "layer.new"), Ok(json!({})));
    assert_eq!(ask(&d, "jane.b", "commands.wrap", "layer.new"), Ok(json!({})));
    assert!(d.any());
    let args = json!({ "x": 1 });
    let dispatch = d.dispatch("layer.new", &args);
    assert!(dispatch.run_own && dispatch.call.is_none());
    let before = json!({ "type": "before", "command": "layer.new", "args": { "x": 1 } });
    assert_eq!(dispatch.messages, [("jane.a".to_owned(), before.clone()), ("jane.b".to_owned(), before)]);
    let after = json!({ "type": "after", "command": "layer.new", "args": { "x": 1 } });
    assert_eq!(d.done("layer.new", &args), [("jane.a".to_owned(), after.clone()), ("jane.b".to_owned(), after)]);
    // another command, untouched; one taken back, untold
    assert!(d.dispatch("edit.undo", &json!({})).messages.is_empty());
    assert_eq!(ask(&d, "jane.a", "commands.unwrap", "layer.new"), Ok(json!({})));
    assert_eq!(d.dispatch("layer.new", &args).messages.len(), 1);
    assert_eq!(
        d.call("jane.b", "commands.wrapped", &Value::Null, &has),
        Ok(json!([{ "name": "layer.new", "replace": false }]))
    );
    assert_eq!(ask(&d, "jane.b", "commands.unwrap", "layer.new"), Ok(json!({})));
    assert!(!d.any(), "nothing left steps in");
}

#[test]
fn a_replaced_command_waits_on_its_plugin_which_takes_it_or_lets_it_go_ahead() {
    let d = Dispatcher::default();
    assert_eq!(ask(&d, "jane.a", "commands.replace", "edit.undo"), Ok(json!({})));
    assert_eq!(ask(&d, "jane.b", "commands.replace", "edit.undo").map_err(|e| e.code), Err("refused"), "one at a time");
    assert_eq!(ask(&d, "jane.b", "commands.wrap", "edit.undo"), Ok(json!({})), "wrapped beside it");
    let dispatch = d.dispatch("edit.undo", &json!({}));
    assert!(!dispatch.run_own);
    let call = call_of(&dispatch);
    let instead = json!({ "type": "instead", "command": "edit.undo", "args": {}, "call": call });
    assert!(dispatch.messages.contains(&("jane.a".to_owned(), instead.clone())));
    assert!(d.waits_on("jane.a") && !d.waits_on("jane.b"));
    // taken: its message ends without letting it go ahead
    assert_eq!(d.settled("jane.a", &instead.to_string(), true).map(|(w, ahead)| (w.call, ahead)), Some((call, false)));
    assert!(!d.waits_on("jane.a"));
    // let go ahead on its message: the app does its own as it ends
    let call = call_of(&d.dispatch("edit.undo", &json!({ "n": 2 })));
    let pass = d.call("jane.b", "commands.pass", &json!({ "call": call }), &has);
    assert_eq!(pass.map_err(|e| e.code), Err("not_found"), "not its call");
    assert_eq!(d.call("jane.a", "commands.pass", &json!({ "call": call }), &has), Ok(json!({ "passed": true })));
    let instead = json!({ "type": "instead", "command": "edit.undo", "args": { "n": 2 }, "call": call });
    let (ahead, goes) = d.settled("jane.a", &instead.to_string(), true).expect("settled");
    assert!(goes, "goes ahead");
    assert_eq!((ahead.call, ahead.command.as_str(), ahead.args), (call, "edit.undo", json!({ "n": 2 })));
    // other messages settle nothing
    assert_eq!(d.settled("jane.a", r#"{"type":"timer","timer":1}"#, true), None);
    assert_eq!(
        d.call("jane.a", "commands.wrapped", &Value::Null, &has),
        Ok(json!([{ "name": "edit.undo", "replace": true }]))
    );
}

#[test]
fn a_replacement_that_fails_runs_over_or_stops_never_takes_the_command_away() {
    let d = Dispatcher::default();
    assert_eq!(ask(&d, "jane.a", "commands.replace", "view.zoom"), Ok(json!({})));
    // failed on its message
    let call = call_of(&d.dispatch("view.zoom", &json!({ "by": 2 })));
    let instead = json!({ "type": "instead", "command": "view.zoom", "args": { "by": 2 }, "call": call });
    assert_eq!(
        d.settled("jane.a", &instead.to_string(), false).map(|(w, ahead)| (w.command, ahead)),
        Some(("view.zoom".to_owned(), true))
    );
    // too slow: overdue, no longer waited on (its message ending later does nothing)
    let call = call_of(&d.dispatch("view.zoom", &json!({ "by": 3 })));
    assert!(d.overdue(INSTEAD_BUDGET).is_empty(), "not yet");
    let late = d.overdue(Duration::ZERO);
    assert_eq!(late.len(), 1);
    assert_eq!(late[0].args, json!({ "by": 3 }));
    let instead = json!({ "type": "instead", "command": "view.zoom", "args": { "by": 3 }, "call": call });
    assert_eq!(d.settled("jane.a", &instead.to_string(), false), None);
    // stopped with a call waiting: it goes ahead, and the command is the app's again
    d.dispatch("view.zoom", &json!({ "by": 4 }));
    let gone = d.gone("jane.a");
    assert_eq!(gone.iter().map(|w| w.args.clone()).collect::<Vec<_>>(), [json!({ "by": 4 })]);
    assert!(!d.any());
    assert!(d.dispatch("view.zoom", &json!({})).run_own);
}

#[test]
fn a_plugin_steps_in_on_so_many_commands_at_most() {
    let d = Dispatcher::default();
    let any = |_: &str| true;
    for n in 0..MOST_WRAPPED {
        assert_eq!(d.call("jane.a", "commands.wrap", &json!({ "name": format!("c.{n}") }), &any), Ok(json!({})));
    }
    let more = d.call("jane.a", "commands.wrap", &json!({ "name": "c.more" }), &any);
    assert_eq!(more.map_err(|e| e.code), Err("refused"));
    // wrapping one it wraps again is no more
    assert_eq!(d.call("jane.a", "commands.wrap", &json!({ "name": "c.0" }), &any), Ok(json!({})));
    assert!(
        d.call("jane.b", "commands.wrap", &json!({ "name": "c.more" }), &any).is_ok(),
        "another plugin's own count"
    );
}
