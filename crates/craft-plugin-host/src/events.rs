//! Events: what a version 2 plugin can be told of as it happens, if it subscribed
//! (`events.subscribe { events }`). The same names in every app; an app tells those its features
//! have (ProCraft has no frames to change, say), and an event no app has can't be subscribed to.
//! None costs anything while no plugin listens: each is a bit, and the app asks whether any plugin
//! subscribed before it makes the event's fields.

/// An event, by its name. Only ever added to, at the end (its bit is its place).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    /// A stroke was kept.
    StrokeEnd,
    /// A layer was added.
    LayerAdd,
    /// The layers or their settings changed (also by undo): `revision`. At most one waits.
    LayerChange,
    /// A document was opened: `width`, `height`.
    DocumentOpen,
    /// The document open was saved: `document` (the app's id for it, as `gallery.list` gives it)
    /// and `name`, where the app gives them.
    DocumentSave,
    /// The paint colour changed: `rgb`. At most one waits.
    ColourChange,
    /// The tool changed: `tool`.
    ToolChange,
    /// The frame shown changed: `frame`. At most one waits.
    FrameChange,
    /// Something was exported: `kind` (`video`, `image`, `document`, …), `name` (the document's),
    /// `file_name` (what the app named the file, without its extension) and `extension`; and the
    /// file itself as `file`, a copy in the plugin's own folder (`exports/…`) for it to take and
    /// delete, where the app gives it.
    ExportDone,
    /// The gallery (the documents' list) was opened.
    GalleryOpen,
    /// The document open was left (closed), saved: `document`.
    DocumentClose,
    /// A stroke started: `tool`.
    StrokeStart,
    /// A layer was deleted (also by undo): `id`.
    LayerDelete,
    /// Another layer became the one painting goes to: `id`. At most one waits.
    LayerSelect,
    /// The selection changed: `empty`. At most one waits.
    SelectionChange,
    /// The brush changed: `name`, `tool`. At most one waits.
    BrushChange,
    /// The view of the document changed (zoomed, turned, moved): `zoom`, `rotation` (degrees),
    /// `x`, `y`. At most one waits, so a plugin is told it at most once a frame.
    ViewChange,
}

impl Event {
    /// Every event, in the order of their bits.
    pub const ALL: [Event; 17] = [
        Event::StrokeEnd,
        Event::LayerAdd,
        Event::LayerChange,
        Event::DocumentOpen,
        Event::DocumentSave,
        Event::ColourChange,
        Event::ToolChange,
        Event::FrameChange,
        Event::ExportDone,
        Event::GalleryOpen,
        Event::DocumentClose,
        Event::StrokeStart,
        Event::LayerDelete,
        Event::LayerSelect,
        Event::SelectionChange,
        Event::BrushChange,
        Event::ViewChange,
    ];

    /// Its name, as a plugin subscribes to it and is told it. Never changed.
    pub fn name(self) -> &'static str {
        match self {
            Event::StrokeEnd => "stroke.end",
            Event::LayerAdd => "layer.add",
            Event::LayerChange => "layer.change",
            Event::DocumentOpen => "document.open",
            Event::DocumentSave => "document.save",
            Event::ColourChange => "colour.change",
            Event::ToolChange => "tool.change",
            Event::FrameChange => "frame.change",
            Event::ExportDone => "export.done",
            Event::GalleryOpen => "gallery.open",
            Event::DocumentClose => "document.close",
            Event::StrokeStart => "stroke.start",
            Event::LayerDelete => "layer.delete",
            Event::LayerSelect => "layer.select",
            Event::SelectionChange => "selection.change",
            Event::BrushChange => "brush.change",
            Event::ViewChange => "view.change",
        }
    }

    /// The event called `name`.
    pub fn named(name: &str) -> Option<Event> {
        Event::ALL.into_iter().find(|e| e.name() == name)
    }

    /// Its bit, among the events a plugin subscribed to.
    pub fn bit(self) -> u64 {
        1 << (self as u32)
    }

    /// Whether only the latest of it matters: one waiting is replaced, not added to.
    pub fn coalesces(self) -> bool {
        matches!(
            self,
            Event::LayerChange
                | Event::ColourChange
                | Event::FrameChange
                | Event::LayerSelect
                | Event::SelectionChange
                | Event::BrushChange
                | Event::ViewChange
        )
    }

    /// The message a plugin is told it as: `{"type": "event", "event": <name>, …fields}`.
    pub fn message(self, fields: &serde_json::Value) -> serde_json::Value {
        let mut message = serde_json::json!({ "type": "event", "event": self.name() });
        if let (Some(message), Some(fields)) = (message.as_object_mut(), fields.as_object()) {
            for (k, v) in fields {
                message.insert(k.clone(), v.clone());
            }
        }
        message
    }
}

/// The bits of the events named `names` that an app telling `told` has; the first name it hasn't,
/// as an error.
pub fn bits_of<'a>(names: impl IntoIterator<Item = &'a str>, told: &[Event]) -> Result<u64, String> {
    let mut bits = 0;
    for name in names {
        match Event::named(name).filter(|e| told.contains(e)) {
            Some(event) => bits |= event.bit(),
            None => return Err(name.to_owned()),
        }
    }
    Ok(bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_have_names_of_their_own_and_bits_of_their_own() {
        let mut bits = 0;
        for event in Event::ALL {
            assert_eq!(Event::named(event.name()), Some(event));
            assert_eq!(bits & event.bit(), 0);
            bits |= event.bit();
        }
        assert_eq!(Event::named("stroke.begin"), None);
        // the bits the apps kept before the events were shared
        assert_eq!(Event::DocumentSave.bit(), 1 << 4);
        assert_eq!(Event::FrameChange.bit(), 1 << 7);
        assert_eq!(Event::DocumentClose.bit(), 1 << 10);
        // and those added after, each after the last
        assert_eq!(Event::StrokeStart.bit(), 1 << 11);
        assert_eq!(Event::ViewChange.bit(), 1 << 16);
        assert!(Event::ViewChange.coalesces() && !Event::StrokeStart.coalesces() && !Event::LayerDelete.coalesces());
    }

    #[test]
    fn a_plugin_subscribes_only_to_events_its_app_tells() {
        let told = [Event::StrokeEnd, Event::DocumentSave, Event::ExportDone];
        assert_eq!(bits_of(["stroke.end", "export.done"], &told), Ok(Event::StrokeEnd.bit() | Event::ExportDone.bit()));
        assert_eq!(bits_of(["frame.change"], &told), Err("frame.change".to_owned()));
        assert_eq!(bits_of(["nothing"], &told), Err("nothing".to_owned()));
        let message = Event::DocumentSave.message(&serde_json::json!({ "name": "Cat" }));
        assert_eq!(message, serde_json::json!({ "type": "event", "event": "document.save", "name": "Cat" }));
    }
}
