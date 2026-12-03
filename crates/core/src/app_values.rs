//! Values of the app's own features that a version 2 plugin may hold while it runs (`app.hold`,
//! `docs/plugins/v2.md`): how many parts radial symmetry makes, how many Reference windows may be
//! open, whether a two-finger gesture leaves the view's turn alone, and so on. Each is a value the app
//! has without any plugin (its usual one), used by the app's own code the same way whoever holds it;
//! a held value lasts while the plugin holding it runs, and the app's usual comes back as it stops.
//!
//! The values version 1 plugins give on their hooks for the same features count the same way (the
//! hook's answer, then any held value), so a plugin of either version reaches the same feature.

use serde_json::Value;

/// What kind of value a feature takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// On or off.
    Switch,
    /// A whole number from the first to the second.
    Whole(i64, i64),
}

/// One value a plugin may hold: its name, kind, the app's usual value, and what it is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    pub key: &'static str,
    pub kind: Kind,
    pub usual: i64,
    pub words: &'static str,
}

/// Every value a plugin may hold, by name. Only ever added to (`procraft@1`'s promise).
pub(crate) const VALUES: &[Held] = &[
    Held {
        key: "guide.radial_segments",
        kind: Kind::Whole(2, 32),
        usual: 8,
        words: "How many parts radial symmetry makes.",
    },
    Held {
        key: "reference.windows",
        kind: Kind::Whole(1, 8),
        usual: 1,
        words: "How many Reference windows may be open at once.",
    },
    Held {
        key: "gesture.keep_turn",
        kind: Kind::Switch,
        usual: 0,
        words: "A two-finger gesture leaves the canvas's turn as it is.",
    },
    Held {
        key: "gesture.keep_fit",
        kind: Kind::Switch,
        usual: 0,
        words: "A quick pinch leaves the canvas's size as it is, rather than fitting it.",
    },
    Held {
        key: "view.smooth",
        kind: Kind::Switch,
        usual: 0,
        words: "The canvas shows smoothed between its pixels however far it is zoomed in, on the screen alone.",
    },
    Held {
        key: "panels.stay_open",
        kind: Kind::Switch,
        usual: 0,
        words: "A touch on the canvas with a panel open paints at once and leaves the panel up.",
    },
    Held {
        key: "layers.opacity_together",
        kind: Kind::Switch,
        usual: 0,
        words: "A picked layer's opacity changed sets every picked layer's.",
    },
    Held {
        key: "eyedropper.current_layer",
        kind: Kind::Switch,
        usual: 0,
        words: "The eyedropper reads the current layer alone, not the canvas as it shows.",
    },
    Held {
        key: "colordrop.all_layers",
        kind: Kind::Switch,
        usual: 0,
        words: "ColorDrop measures what it fills on every layer seen.",
    },
    Held {
        key: "notices.undo_hidden",
        kind: Kind::Switch,
        usual: 0,
        words: "Undo and redo go by without the notice naming what they did.",
    },
];

/// The value of that name, if there is one.
pub(crate) fn named(key: &str) -> Option<&'static Held> {
    VALUES.iter().find(|held| held.key == key)
}

impl Held {
    /// `value` as this feature takes it, if it is its kind: a switch true or false, a whole number
    /// in its range (a number given with a fraction is refused, not rounded).
    pub(crate) fn take(&self, value: &Value) -> Option<Value> {
        match self.kind {
            Kind::Switch => value.as_bool().map(Value::Bool),
            Kind::Whole(least, most) => {
                let n = value.as_i64().or_else(|| value.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))?;
                (least..=most).contains(&n).then(|| Value::from(n))
            }
        }
    }

    /// How a plugin is told of it (`app.values`).
    pub(crate) fn described(&self, now: Option<&Value>) -> Value {
        let mut out = serde_json::Map::new();
        out.insert("key".into(), self.key.into());
        out.insert("words".into(), self.words.into());
        out.insert("held".into(), now.is_some().into());
        match self.kind {
            Kind::Switch => {
                out.insert("kind".into(), "switch".into());
                out.insert("usual".into(), Value::Bool(self.usual != 0));
            }
            Kind::Whole(least, most) => {
                out.insert("kind".into(), "whole".into());
                out.insert("least".into(), least.into());
                out.insert("most".into(), most.into());
                out.insert("usual".into(), self.usual.into());
            }
        }
        if let Some(now) = now {
            out.insert("value".into(), now.clone());
        }
        Value::Object(out)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_value_has_a_plain_name_of_its_own_and_takes_only_its_kind() {
        let mut names: Vec<&str> = VALUES.iter().map(|h| h.key).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), VALUES.len());
        for held in VALUES {
            let (group, name) = held.key.split_once('.').unwrap();
            let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
            assert!(plain(group) && plain(name), "{}", held.key);
            assert!(held.words.ends_with('.'), "{}", held.key);
            match held.kind {
                Kind::Switch => assert!(held.usual == 0 || held.usual == 1),
                Kind::Whole(least, most) => assert!(least <= held.usual && held.usual <= most, "{}", held.key),
            }
        }
        let radial = named("guide.radial_segments").unwrap();
        assert_eq!(radial.take(&json!(12)), Some(json!(12)));
        assert_eq!(radial.take(&json!(12.0)), Some(json!(12)));
        assert_eq!(radial.take(&json!(12.5)), None);
        assert_eq!(radial.take(&json!(1)), None);
        assert_eq!(radial.take(&json!(33)), None);
        assert_eq!(radial.take(&json!(true)), None);
        let smooth = named("view.smooth").unwrap();
        assert_eq!(smooth.take(&json!(true)), Some(json!(true)));
        assert_eq!(smooth.take(&json!(1)), None);
        assert!(named("guide.anything").is_none());
    }
}
