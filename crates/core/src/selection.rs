//! Selections: shapes drawn on the window become a selection on the canvas, which painting keeps
//! inside, and which can be inverted, feathered, saved, filled or copied to a layer of its own.

use procraft_engine::document::LayerId;
use procraft_engine::geom::Vec2;
use procraft_engine::selection::{ColourFlood, Combine, Mask, feather_radius};
use procraft_gpu::FillPreview;

use crate::{CanvasSession, State};

/// How a new shape joins the selection there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SelectionJoin {
    Add,
    Remove,
}

impl From<SelectionJoin> for Combine {
    fn from(j: SelectionJoin) -> Combine {
        match j {
            SelectionJoin::Add => Combine::Add,
            SelectionJoin::Remove => Combine::Remove,
        }
    }
}

/// How the selection shows: bands over what is not selected, or what is selected tinted (while
/// selecting by colour) or covered (while its threshold is being dragged), or filled with the paint
/// colour on the current layer, in its place among the layers (Color Fill, which fills it as the
/// selection tool closes; bands while that layer can't be filled).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SelectionDisplay {
    Stripes,
    Tint,
    Fill,
    ColourFill,
}

/// Points around an ellipse drawn as a polygon.
const ELLIPSE_POINTS: usize = 128;

/// A kept selection deleted: the undo step that deleted it, where it was in the list, and it.
pub(crate) struct SavedSelectionStep {
    step: u64,
    index: usize,
    mask: Mask,
}

/// How many deleted kept selections can come back by undo (the oldest go first).
const MOST_SAVED_SELECTION_STEPS: usize = 64;

/// While a colour selection's threshold is dragged: the layer it goes by (the current one, or
/// the reference layer when another is it), read once as the drag began at the artwork's
/// `revision` then, and measured from where it began.
pub(crate) struct ColourSource {
    layer: LayerId,
    revision: u64,
    pixels: Vec<u8>,
    flood: ColourFlood,
}

impl State {
    /// Undo or redo moved the canvas from `before` (the steps undo and redo would take then): a
    /// kept selection that step deleted comes back where it was, or goes again.
    pub(crate) fn follow_saved_selection_step(&mut self, before: (Option<u64>, Option<u64>)) {
        let Some((step, undone)) = self.canvas.as_ref().and_then(|c| crate::scene3d::stepped(before, c)) else {
            return;
        };
        let Some(found) = self.saved_selection_steps.iter().find(|s| s.step == step) else { return };
        if undone {
            let at = found.index.min(self.saved_selections.len());
            self.saved_selections.insert(at, found.mask.clone());
        } else if found.index < self.saved_selections.len() {
            self.saved_selections.remove(found.index);
        }
    }

    /// Shows the selection on the canvas (or none when nothing is selected).
    pub(crate) fn show_selection(&mut self) {
        let mask = self.selection.as_ref().filter(|m| !m.is_empty());
        if let (Some(canvas), Some(gpu)) = (self.canvas.as_mut(), self.gpu.as_ref()) {
            canvas.set_selection(gpu, mask.map(|m| m.data.as_slice()));
        }
        if mask.is_none() {
            self.selection = None;
        }
    }

    /// The selection as it is now becomes one undo step, called `name`, that puts `before` back.
    pub(crate) fn record_selection(&mut self, before: Option<Mask>, name: &str) {
        self.let_go_of_colour_drag();
        self.finish_stroke();
        self.settle();
        if self.selection.as_ref().is_some_and(Mask::is_empty) {
            self.selection = None;
        }
        if self.selection.is_none() {
            self.settle_shapes();
        }
        if self.selection == before {
            return;
        }
        if self.selection.is_some() {
            self.last_selection.clone_from(&self.selection);
        }
        if self.selection.is_none() {
            crate::trail::note(crate::trail::Act::SelectionCleared, [0; 3]);
        } else {
            crate::trail::note_named(crate::trail::Act::Selection, crate::trail::Name::step(name), [0; 3]);
        }
        let coverage = self.selection.as_ref().map(|m| m.data.as_slice());
        if let (Some(canvas), Some(gpu)) = (self.canvas.as_mut(), self.gpu.as_ref()) {
            canvas.name_next_step(name);
            canvas.change_selection(gpu, &mut self.doc, coverage, before.map(|m| m.data));
            self.revision += 1;
        }
    }

    /// Whether layer `id` takes a fill of what is selected: not a plugin's, nor locked.
    fn fills_selected(&self, id: LayerId) -> bool {
        self.doc.layer(id).is_some_and(|l| l.plugin.is_none()) && !self.doc.is_locked(id)
    }

    /// What Color Fill shows while the selection tool is open: the paint colour filling what is
    /// selected on the current layer, in that layer's place among the others (those above it
    /// cover it), if the layer takes the fill. None otherwise.
    pub(crate) fn colour_fill_preview(&self) -> Option<FillPreview> {
        if self.selection_display != SelectionDisplay::ColourFill
            || self.selection.is_none()
            || self.transform.is_some()
        {
            return None;
        }
        let current = self.doc.current();
        let layer = self.doc.layer(current).filter(|_| self.fills_selected(current))?;
        Some(FillPreview {
            layer: current,
            colour: self.color.map(|c| c.clamp(0.0, 1.0)),
            alpha_lock: layer.alpha_lock,
        })
    }

    /// Fills the selection on the current layer with the paint colour, as one undo step (run at
    /// once); false if there is nothing selected or the layer can't be filled.
    pub(crate) fn fill_selected(&mut self) -> bool {
        let current = self.doc.current();
        if !self.fills_selected(current) {
            return false;
        }
        let Some(mask) = self.selection.clone() else { return false };
        // only what is selected changes
        let Some(rect) = crate::layer_ops::mask_rect(&mask) else { return false };
        let Some(mut pixels) = self.layer_part(current, rect) else { return false };
        let [r, g, b] = self.color.map(|c| c.clamp(0.0, 1.0));
        let alpha_lock = self.doc.layer(current).is_some_and(|l| l.alpha_lock);
        for (px, &m) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(&crate::layer_ops::mask_part(&mask, rect)) {
            let [pr, pg, pb, pa] = px;
            if m == 0 {
                continue;
            }
            // the colour over what is there, as much as is selected (only where there is paint,
            // with the alpha locked)
            let k = f32::from(m) / 255.0;
            let a = f32::from(*pa) / 255.0;
            let (cover, out_a) = if alpha_lock { (k * a, a) } else { (k, k + a * (1.0 - k)) };
            for (dst, src) in [(&mut *pr, r), (&mut *pg, g), (&mut *pb, b)] {
                *dst = to_byte(src * cover + f32::from(*dst) / 255.0 * (1.0 - k));
            }
            *pa = to_byte(out_a);
        }
        let Some(canvas) = self.canvas.as_mut() else { return false };
        canvas.write_layer_part(current, rect, pixels);
        self.flush();
        self.revision += 1;
        true
    }

    /// Color Fill as the selection tool closes: what is selected is filled with the paint colour
    /// and the selection ends, as one undo step (undoing it brings the selection back). False if
    /// nothing is selected or the current layer can't be filled (the selection then stays).
    pub(crate) fn colour_fill_and_end(&mut self) -> bool {
        if self.selection.is_none() {
            return false;
        }
        self.finish_stroke();
        self.settle();
        self.flush();
        let steps = |st: &State| st.canvas.as_deref().map_or(0, procraft_gpu::Canvas::steps_made);
        let before = steps(self);
        if !self.fill_selected() {
            return false;
        }
        let made = self.canvas.as_deref().and_then(procraft_gpu::Canvas::undo_step).filter(|_| steps(self) > before);
        self.drop_selection_with_step(made);
        true
    }

    /// Lets go of the selection as part of step `made`, when that is the last step: undoing it
    /// brings the selection back with what it undoes. Otherwise as a step of its own.
    pub(crate) fn drop_selection_with_step(&mut self, made: Option<u64>) {
        self.finish_stroke();
        self.settle();
        let Some(before) = self.selection.take() else { return };
        self.feather_base = None;
        self.settle_shapes();
        let folded = match (made, self.canvas.as_mut(), self.gpu.as_ref()) {
            (Some(made), Some(canvas), Some(gpu)) => {
                canvas.change_selection_with_step(gpu, &mut self.doc, None, Some(before.data.clone()), made)
            }
            _ => false,
        };
        if folded {
            self.revision += 1;
        } else {
            self.record_selection(Some(before), "clear selection");
        }
    }

    /// The freehand shapes not yet settled are settled as they joined: their paths, shown dashed
    /// while the selection tool is open, go. True if there were any.
    pub(crate) fn settle_shapes(&mut self) -> bool {
        self.selection_pending = None;
        !std::mem::take(&mut self.selection_outlines).is_empty()
    }

    /// `shape` joined to `selection` as `how` says.
    fn joined(selection: Option<Mask>, shape: &Mask, how: SelectionJoin) -> Option<Mask> {
        match (selection, how) {
            (Some(mut m), _) => {
                m.combine(shape, how.into());
                Some(m)
            }
            (None, SelectionJoin::Add) => Some(shape.clone()),
            (None, SelectionJoin::Remove) => None,
        }
    }

    /// The name of the undo step that joins a shape `how` to a selection, there `before` or not;
    /// `fresh` when it makes a new one.
    fn join_name(how: SelectionJoin, before: bool, fresh: &str) -> &str {
        match (how, before) {
            (SelectionJoin::Remove, _) => "subtract from selection",
            (SelectionJoin::Add, true) => "add to selection",
            (SelectionJoin::Add, false) => fresh,
        }
    }

    /// Joins `shape` to the selection; `record` makes it an undo step (otherwise it is only shown,
    /// as while a colour threshold is dragged).
    pub(crate) fn join(&mut self, shape: Mask, how: SelectionJoin, record: bool) {
        self.join_as(shape, how, record.then_some("draw selection"));
    }

    /// Joins `shape` to the selection as an undo step called `fresh` when it makes a new
    /// selection (named for adding or subtracting otherwise); none: only shown.
    pub(crate) fn join_as(&mut self, shape: Mask, how: SelectionJoin, fresh: Option<&str>) {
        self.feather_base = None;
        let before = self.selection.clone();
        match (self.selection.as_mut(), how) {
            (Some(m), _) => m.combine(&shape, how.into()),
            (None, SelectionJoin::Add) => self.selection = Some(shape),
            (None, SelectionJoin::Remove) => {}
        }
        if let Some(fresh) = fresh {
            let name = Self::join_name(how, before.is_some(), fresh);
            self.record_selection(before, name);
        } else {
            self.show_selection();
        }
    }

    /// A colour selection's threshold drag left unfinished (its touch lost) is over: the selection
    /// as it is now is the one there is.
    fn let_go_of_colour_drag(&mut self) {
        self.colour_source = None;
        self.selection_before = None;
    }

    /// A colour selection's threshold drag that will not end (its touch taken back) is taken back:
    /// the selection is again as it was before it. False if none was under way.
    pub(crate) fn take_back_colour_drag(&mut self) -> bool {
        self.colour_source = None;
        let Some(before) = self.selection_before.take() else { return false };
        self.selection = before;
        self.feather_base = None;
        self.show_selection();
        true
    }

    /// Takes the selection back from the canvas (after an undo or redo).
    pub(crate) fn sync_selection(&mut self) {
        self.let_go_of_colour_drag();
        let (w, h) = (self.doc.width(), self.doc.height());
        self.selection =
            self.canvas.as_ref().and_then(|c| c.selection()).map(|c| Mask { width: w, height: h, data: c.to_vec() });
        self.feather_base = None;
        // the shapes' paths no longer go with what is selected
        self.settle_shapes();
    }

    /// The canvas pixel under window point (`x`, `y`), if there is one: through the view, or on a
    /// shown model the texel of the texture set painted on.
    pub(crate) fn window_texel(&self, x: f32, y: f32) -> Option<(u32, u32)> {
        if self.scene_shown() {
            return self.scene_texel(x, y);
        }
        let p = self.view?.screen_to_canvas(Vec2::new(x, y))?;
        let (w, h) = (self.doc.width() as f32, self.doc.height() as f32);
        (p.x >= 0.0 && p.y >= 0.0 && p.x < w && p.y < h).then_some((p.x as u32, p.y as u32))
    }

    /// Window points to canvas points.
    fn to_canvas_points(&self, window: &[Vec2]) -> Option<Vec<Vec2>> {
        let view = self.view?;
        window.iter().map(|&p| view.screen_to_canvas(p).filter(|c| c.is_finite())).collect()
    }
}

#[uniffi::export]
impl CanvasSession {
    /// A rectangle (or with `ellipse`, the ellipse in it) between window points (`x0`, `y0`) and
    /// (`x1`, `y1`) joins the selection. Drawn on the window, so it turns with the view.
    pub fn select_shape(&self, ellipse: bool, x0: f32, y0: f32, x1: f32, y1: f32, join: SelectionJoin) {
        let (a, b) = (Vec2::new(x0, y0), Vec2::new(x1, y1));
        let window: Vec<Vec2> = if ellipse {
            let (c, r) = (a.lerp(b, 0.5), (b - a) * 0.5);
            (0..ELLIPSE_POINTS)
                .map(|i| {
                    let t = i as f32 / ELLIPSE_POINTS as f32 * std::f32::consts::TAU;
                    Vec2::new(c.x + r.x * t.cos(), c.y + r.y * t.sin())
                })
                .collect()
        } else {
            vec![a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)]
        };
        self.select_window_polygon(&window, join, "draw selection", false);
    }

    /// The polygon through window points `points` (x, y pairs) joins the selection.
    pub fn select_polygon(&self, points: Vec<f32>, join: SelectionJoin) {
        let window: Vec<Vec2> = points.as_chunks::<2>().0.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
        self.select_window_polygon(&window, join, "draw selection", true);
    }

    /// The freehand path closed through window points `points` joins the selection: as
    /// [`Self::select_polygon`], its step called "close selection" when it makes a new one.
    pub(crate) fn close_polygon(&self, points: Vec<f32>, join: SelectionJoin) {
        let window: Vec<Vec2> = points.as_chunks::<2>().0.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
        self.select_window_polygon(&window, join, "close selection", true);
    }

    /// Selects by colour: the pixels of the current layer (or of the reference layer, when another
    /// layer is it, as ColorDrop reads) joined to window point (`x`, `y`) whose colour is within
    /// `threshold` (0..1) of its colour join the selection. While `live` (the
    /// threshold being dragged) each call replaces the last one's shape; the last call is not live.
    pub fn select_by_colour(&self, x: f32, y: f32, threshold: f32, join: SelectionJoin, live: bool) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some(seed) = st.window_texel(x, y) else { return };
        let (w, h) = (st.doc.width(), st.doc.height());
        let current = st.doc.current();
        let layer = st.doc.reference().filter(|&r| r != current).unwrap_or(current);
        // the layer is read and measured from the seed once for the whole drag: kept while it is
        // still the layer to go by and nothing has changed since
        let (pixels, flood) = match st.colour_source.take() {
            Some(kept) if kept.layer == layer && kept.revision == st.revision => {
                let flood = (kept.flood.seed() == seed).then_some(kept.flood);
                (kept.pixels, flood)
            }
            _ => {
                // what a drag left unfinished showed goes, as it was never kept
                if let Some(before) = st.selection_before.take() {
                    st.selection = before;
                }
                let Some(px) = st.layer_pixels(layer) else { return };
                st.selection_before = Some(st.selection.clone());
                (px, None)
            }
        };
        let Some(flood) = flood.or_else(|| {
            let flood = ColourFlood::new(w, h, &pixels, seed)?;
            if live {
                flood.work_out_reach();
            }
            Some(flood)
        }) else {
            return;
        };
        let shape = flood.mask(threshold);
        let before = st.selection_before.clone().flatten();
        st.selection = before.clone();
        if live {
            st.join(shape, join, false);
            let revision = st.revision;
            st.colour_source = Some(ColourSource { layer, revision, pixels, flood });
        } else {
            // the drag ends: one step from before it
            st.join(shape, join, false);
            st.selection_before = None;
            st.record_selection(before, crate::message!("Automatic Selection"));
        }
        self.shared.frame(st);
    }

    /// Selection mask visibility, 0..1 (a quarter by default).
    pub fn set_selection_visibility(&self, visibility: f32) {
        let mut st = self.shared.lock();
        st.selection_visibility = if visibility.is_finite() { visibility.clamp(0.0, 1.0) } else { 0.25 };
        self.shared.frame(&mut st);
    }

    /// Brush scaling: relative to the screen (true) or to the canvas.
    pub fn set_brush_scaling(&self, on_screen: bool) {
        self.shared.lock().brush_on_screen = on_screen;
    }

    pub fn set_selection_display(&self, display: SelectionDisplay) {
        let mut st = self.shared.lock();
        st.selection_display = display;
        self.shared.frame(&mut st);
    }

    /// Selects what was not selected, and the other way round.
    pub fn select_invert(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let (w, h) = (st.doc.width(), st.doc.height());
        let before = st.selection.clone();
        let mut m = st.selection.take().unwrap_or_else(|| Mask::empty(w, h));
        st.feather_base = None;
        // the shapes waiting are settled first, as they joined
        st.settle_shapes();
        m.invert();
        st.selection = Some(m);
        st.record_selection(before, "invert");
        self.shared.frame(st);
    }

    /// Softens the selection's edges by `amount` (0..1, the feather popover's): each call feathers
    /// the selection as it was before the first, until the selection is changed some other way.
    /// A big selection takes a while, so the canvas is let go of meanwhile (a host may call this
    /// off its main thread, one call at a time); a selection changed some other way meanwhile
    /// stays as it was changed.
    pub fn select_feather(&self, amount: f32) {
        let (base, mut room) = {
            let mut guard = self.shared.lock();
            let st = &mut *guard;
            // the selection as it was before the first, kept once (the shapes waiting settled)
            if st.feather_base.is_none() {
                if st.settle_shapes() {
                    self.shared.frame(st);
                }
                st.feather_base = st.selection.clone().map(|m| (m, Vec::new()));
            }
            let Some((base, room)) = st.feather_base.as_mut() else { return };
            (base.clone(), std::mem::take(room))
        };
        let mut m = base.clone();
        m.feather_in(feather_radius(amount), &mut room);
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some((_, kept)) = st.feather_base.as_mut().filter(|(now, _)| *now == base) else { return };
        *kept = room;
        st.selection = Some(m);
        // while the slider is held, the line where it now fades out to a tenth shows
        st.feather_edge = true;
        st.show_selection();
        self.shared.frame(st);
    }

    /// The feather's slider let go of: the line where the selection fades out goes.
    pub fn select_feather_let_go(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if std::mem::take(&mut st.feather_edge) {
            self.shared.frame(st);
        }
    }

    /// The feather popover closed: its feathering becomes one undo step.
    pub fn select_feather_done(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        st.feather_edge = false;
        if let Some((base, _)) = st.feather_base.take() {
            st.record_selection(Some(base), "feather");
            self.shared.frame(st);
        }
    }

    /// Selects nothing (painting goes anywhere again).
    pub fn select_none(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let before = st.selection.take();
        st.feather_base = None;
        st.record_selection(before, crate::message!("clear selection"));
        self.shared.frame(st);
    }

    pub fn has_selection(&self) -> bool {
        self.shared.lock().selection.is_some()
    }

    /// The paths of the freehand shapes joined to the selection and not yet settled, each closed
    /// (canvas pixels, x and y in turn), to show dashed over the canvas while the selection tool
    /// is open: gone once they are settled (see [`CanvasSession::settle_selection_shapes`]), as
    /// the tool closes, the selection goes or is loaded, or a step is undone or redone.
    pub fn selection_outlines(&self) -> Vec<Vec<f32>> {
        let st = self.shared.lock();
        st.selection_outlines.iter().map(|path| path.iter().flat_map(|p| [p.x, p.y]).collect()).collect()
    }

    /// Add or Remove tapped in the selection tool (`join`), or another way of selecting chosen
    /// (the join as it is): the freehand shapes not yet settled are joined to the selection that
    /// way, as one undo step if they had joined the other way, and their dashed paths go. True if
    /// the selection or the paths changed.
    pub fn settle_selection_shapes(&self, join: SelectionJoin) -> bool {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let pending = st.selection_pending.take();
        let paths = std::mem::take(&mut st.selection_outlines);
        if paths.is_empty() {
            return false;
        }
        if let Some((before, _)) = pending.filter(|(_, joined)| *joined != join) {
            let (w, h) = (st.doc.width(), st.doc.height());
            let had = before.is_some();
            let mut selection = before;
            for path in &paths {
                selection = State::joined(selection, &Mask::polygon(w, h, path), join);
            }
            let now = std::mem::replace(&mut st.selection, selection.filter(|m| !m.is_empty()));
            st.feather_base = None;
            st.record_selection(now, State::join_name(join, had, "draw selection"));
        }
        self.shared.frame(st);
        true
    }

    /// The selection last made selected again, as one undo step ("reload selection"), as a long
    /// press on the selection tool's button does: after it was let go of (deselected, filled with
    /// Color Fill as the tool closed) it comes back. True if there was one to reload (the app says
    /// so); one still selected stays as it is.
    pub fn reload_selection(&self) -> bool {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some(last) = st.last_selection.clone() else { return false };
        if st.selection.as_ref() == Some(&last) {
            return true;
        }
        let before = st.selection.replace(last);
        st.feather_base = None;
        st.settle_shapes();
        st.record_selection(before, "reload selection");
        self.shared.frame(st);
        true
    }

    /// Keeps the selection to load again later; returns how many are kept.
    pub fn save_selection(&self) -> u32 {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        // the shapes waiting are settled, as they joined
        if st.settle_shapes() {
            self.shared.frame(st);
        }
        if let Some(m) = st.selection.clone() {
            st.saved_selections.push(m);
        }
        u32::try_from(st.saved_selections.len()).unwrap_or(u32::MAX)
    }

    /// Makes a kept selection the selection again.
    pub fn load_selection(&self, index: u32) -> bool {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some(m) = st.saved_selections.get(index as usize).cloned() else { return false };
        let before = st.selection.replace(m);
        st.feather_base = None;
        st.settle_shapes();
        st.record_selection(before, "load selection");
        self.shared.frame(st);
        true
    }

    /// Deletes a kept selection, as an undo step ("delete selection") that brings it back.
    pub fn delete_saved_selection(&self, index: u32) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let index = index as usize;
        if index >= st.saved_selections.len() {
            return;
        }
        st.finish_stroke();
        st.settle();
        let mask = st.saved_selections.remove(index);
        let Some(canvas) = st.canvas.as_mut() else { return };
        canvas.record_outside_change("delete selection");
        st.flush();
        let step = st.canvas.as_deref().and_then(procraft_gpu::Canvas::undo_step);
        if let Some(step) = step {
            // (a step let go of can't come back, nor can what it deleted)
            let canvas = st.canvas.as_deref();
            st.saved_selection_steps.retain(|s| canvas.is_some_and(|c| c.keeps_step(s.step)));
            if st.saved_selection_steps.len() >= MOST_SAVED_SELECTION_STEPS {
                st.saved_selection_steps.remove(0);
            }
            st.saved_selection_steps.push(SavedSelectionStep { step, index, mask });
        }
        st.revision += 1;
        self.shared.frame(st);
    }

    /// A kept selection as a small picture fitting `max_width` × `max_height`: white where it
    /// selects, black where it does not.
    pub fn saved_selection_thumbnail(
        &self,
        index: u32,
        max_width: u32,
        max_height: u32,
    ) -> Option<crate::layers::ThumbnailImage> {
        let st = self.shared.lock();
        let m = st.saved_selections.get(index as usize)?;
        let (w, h) = (m.width.max(1) as f32, m.height.max(1) as f32);
        let scale = (max_width.max(1) as f32 / w).min(max_height.max(1) as f32 / h);
        let (tw, th) = (((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1));
        let mut rgba = Vec::with_capacity((tw * th * 4) as usize);
        for y in 0..th {
            for x in 0..tw {
                // the mean of the mask pixels this one covers, sampled on a small grid
                let mut sum = 0u32;
                for sy in 0..3 {
                    for sx in 0..3 {
                        let mx = ((x as f32 + (sx as f32 + 0.5) / 3.0) / scale) as u32;
                        let my = ((y as f32 + (sy as f32 + 0.5) / 3.0) / scale) as u32;
                        let i =
                            (my.min(m.height.saturating_sub(1)) * m.width + mx.min(m.width.saturating_sub(1))) as usize;
                        sum += u32::from(m.data.get(i).copied().unwrap_or(0));
                    }
                }
                let v = (sum / 9) as u8;
                rgba.extend([v, v, v, 255]);
            }
        }
        Some(crate::layers::ThumbnailImage { width: tw, height: th, rgba })
    }

    pub fn saved_selection_count(&self) -> u32 {
        u32::try_from(self.shared.lock().saved_selections.len()).unwrap_or(u32::MAX)
    }

    /// Fills the selection on the current layer with the paint colour, as one undo step.
    pub fn fill_selection(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if st.fill_selected() {
            self.shared.frame(st);
        }
    }

    /// Copies what is selected on the current layer to a new layer above it, made current;
    /// returns its id.
    pub fn copy_selection_to_layer(&self) -> Option<u64> {
        // only what the selection's box holds is read back and copied
        let part = {
            let mut guard = self.shared.lock();
            let st = &mut *guard;
            let mask = st.selection.clone()?;
            match crate::layer_ops::mask_rect(&mask) {
                Some(rect) => {
                    let mut pixels = st.layer_part(st.doc.current(), rect)?;
                    for (px, &m) in
                        pixels.as_chunks_mut::<4>().0.iter_mut().zip(&crate::layer_ops::mask_part(&mask, rect))
                    {
                        let k = u16::from(m);
                        for c in px.iter_mut() {
                            *c = ((u16::from(*c) * k + 127) / 255) as u8;
                        }
                    }
                    Some((rect, pixels))
                }
                None => None,
            }
        };
        let id = self.add_layer_quietly();
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if let (Some(canvas), Some(gpu), Some((rect, pixels))) = (st.canvas.as_mut(), st.gpu.as_ref(), part) {
            let _ = canvas.upload_layer_part(gpu, procraft_engine::document::LayerId(id), rect, &pixels);
        }
        st.revision += 1;
        self.shared.frame(st);
        Some(id)
    }
}

impl CanvasSession {
    /// The polygon through `window` (window points) joins the selection `join`'s way, as an undo
    /// step called `fresh` when it makes a new one. A `freehand` shape waits to be settled while
    /// the selection tool is open, its path shown dashed (see
    /// [`CanvasSession::settle_selection_shapes`]); a rectangle or ellipse settles at once, and
    /// those waiting with it.
    fn select_window_polygon(&self, window: &[Vec2], join: SelectionJoin, fresh: &str, freehand: bool) {
        // (read before the canvas is held: the touches are held first where both are)
        let tool_open = self.selection_tool_open();
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let (shape, outline) = if st.scene_shown() {
            let Some(shape) = st.scene_mask(window) else { return };
            (shape, None)
        } else {
            let Some(points) = st.to_canvas_points(window) else { return };
            (Mask::polygon(st.doc.width(), st.doc.height(), &points), Some(points))
        };
        // shapes waiting that joined the other way are settled as they are first
        if st.selection_pending.as_ref().is_some_and(|(_, joined)| *joined != join) {
            st.settle_shapes();
        }
        // the selection before the first shape that waits
        let before = (freehand && tool_open && st.selection_pending.is_none()).then(|| st.selection.clone());
        st.join_as(shape, join, Some(fresh));
        let waits = freehand && tool_open && st.selection.is_some();
        match outline.filter(|_| waits) {
            // its path shows dashed while the tool is open, until it is settled
            Some(points) => {
                if let Some(before) = before {
                    st.selection_pending = Some((before, join));
                }
                st.selection_outlines.push(points);
            }
            None => {
                st.settle_shapes();
            }
        }
        self.shared.frame(st);
    }

    /// A colour selection being slid is taken back with its touch, the selection again as it was
    /// and shown tinted; false if none was under way.
    pub(crate) fn take_back_colour_drag(&self) -> bool {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if !st.take_back_colour_drag() {
            return false;
        }
        st.selection_display = SelectionDisplay::Tint;
        self.shared.frame(st);
        true
    }
}

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The selection for version 2 plugins (`plugin_host.rs`): read and set a rectangle of it at a time,
/// in canvas pixels, a byte a pixel (0 out, 255 in).
impl CanvasSession {
    /// The selection's bytes inside `rect` (wholly on the canvas), row by row; all 0 with none.
    pub(crate) fn plugin_selection_part(&self, rect: procraft_engine::geom::IRect) -> Vec<u8> {
        let st = self.shared.lock();
        match &st.selection {
            Some(mask) => crate::layer_ops::mask_part(mask, rect),
            None => vec![0; rect.width() as usize * rect.height() as usize],
        }
    }

    /// Sets the selection inside `rect` to `part` (its bytes, row by row), the rest as it was: one
    /// step undo takes back. False if `part` isn't the rectangle's size.
    pub(crate) fn plugin_write_selection(&self, rect: procraft_engine::geom::IRect, part: &[u8]) -> bool {
        let (w, h) = (rect.width() as usize, rect.height() as usize);
        if part.len() != w * h || rect.x0 < 0 || rect.y0 < 0 {
            return false;
        }
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let (width, height) = (st.doc.width(), st.doc.height());
        let mut mask = st.selection.clone().unwrap_or_else(|| Mask::empty(width, height));
        let (x0, y0, across) = (rect.x0 as usize, rect.y0 as usize, width as usize);
        for (row, from) in part.chunks_exact(w.max(1)).enumerate() {
            let at = (y0 + row) * across + x0;
            let Some(to) = mask.data.get_mut(at..at + w) else { return false };
            to.copy_from_slice(from);
        }
        let before = st.selection.take();
        st.feather_base = None;
        st.selection = Some(mask);
        st.record_selection(before, "plugin selection");
        self.shared.frame(st);
        true
    }

    /// The selection is `mask` (canvas sized; none: nothing selected): one step undo takes back.
    pub(crate) fn plugin_set_selection(&self, mask: Option<Mask>) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let before = st.selection.take();
        st.feather_base = None;
        st.selection = mask;
        st.record_selection(before, "plugin selection");
        self.shared.frame(st);
    }

    /// The box round what is selected, canvas pixels (x, y, width, height); none with nothing.
    pub(crate) fn plugin_selection_bounds(&self) -> Option<[u32; 4]> {
        self.shared.lock().selection.as_ref().and_then(Mask::bounds)
    }
}
