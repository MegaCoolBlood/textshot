//! Mouse and toolbar interaction of the overlay.

use textshot_core::annotation::{Annotation, AreaForm, Restyle, Shape, Style, Tool};
use textshot_core::color::Rgba;
use textshot_core::config::CaptureAction;
use textshot_core::geometry::{CursorKind, PointF, PointI, RectI};
use textshot_core::layers::PanelHit;
use textshot_core::pick::{duplicate_offset, pick, MoveDrag};
use textshot_core::reshape::{self, Anchor, ReshapeDrag, RotationDrag, RotationHandle};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_CONTROL, VK_SHIFT,
};

use super::flyout::{Flyout, Slider};
use super::paint::Tooltip;
use super::toolbar::{Button, Hit, Layout};
use super::tools::Gesture;
use super::{key_down, End, Modal, Overlay, Step};

/// How far beside a thin annotation (at a UI scale of 1.0) a press still grabs it.
const GRAB_TOLERANCE: f32 = 5.0;
/// How far from the center of a handle (at a UI scale of 1.0) a press still grabs it.
const HANDLE_REACH: f32 = 6.0;
/// How far (at a UI scale of 1.0) a duplicate is placed from the original.
const DUPLICATE_OFFSET: f32 = 10.0;

/// What the pressed mouse button is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    None,
    /// Dragging the selection.
    Selection,
    /// Drawing an annotation.
    Draw,
    /// Dragging an annotation to another place.
    Move,
    /// Dragging a handle of an annotation to change its shape.
    Reshape,
    /// Dragging the round rotation grip.
    Rotate(RotationDrag),
    /// Pressed on a toolbar button; it fires on release over the same button.
    Button(Button),
    Slider(Slider),
    /// Pressed on a part of the list of drawings.
    Layer(PanelHit),
    /// Pressed on something inert; nothing happens until release.
    Dead,
}

impl Overlay {
    /// The tool in effect: without a selection there is nothing to draw on.
    pub(super) fn effective_tool(&self) -> Tool {
        if self.selection.rect().is_some() {
            self.tool
        } else {
            Tool::Select
        }
    }

    /// The toolbar, unless it is hidden (no selection, or the selection is being dragged).
    pub(super) fn toolbar_layout(&self) -> Option<Layout> {
        let selection = self.selection.rect()?;
        if self.selection.is_dragging() {
            return None;
        }
        let (bounds, scale) = self.monitor_of(&selection);
        Some(Layout::new(&selection, &bounds, scale))
    }

    pub(super) fn flyout_layout(&self, layout: &Layout) -> Option<Flyout> {
        if !self.flyout_open {
            return None;
        }
        let button = layout.button_rect(Button::Settings)?;
        let (bounds, _) = self.monitor_of(&layout.rect);
        Some(Flyout::new(
            &layout.rect,
            &button,
            &bounds,
            layout.scale,
            self.selected_annotation().is_some(),
        ))
    }

    /// Bounds and UI scale of the monitor under the middle of `r`.
    pub(super) fn monitor_of(&self, r: &RectI) -> (RectI, f32) {
        let middle = r.center();
        self.monitors
            .iter()
            .find(|(m, _)| m.contains(middle))
            .or(self.monitors.first())
            .copied()
            .unwrap_or((RectI::new(0, 0, self.size.0, self.size.1), 1.0))
    }

    pub(super) fn tooltip(&self, layout: &Layout) -> Option<Tooltip> {
        if self.flyout_open || self.press != Press::None {
            return None;
        }
        let button = self.hover?;
        let anchor = layout.button_rect(button)?;
        let text = if button == Button::Form {
            format!(
                "Shape: {} (click for {})",
                self.area_form.name(),
                self.area_form.next().name()
            )
        } else {
            match button.action().map(|a| self.hotkeys.get(a)) {
                Some(hk) if hk.vk != 0 => format!("{} ({hk})", button.title()),
                _ => button.title().to_string(),
            }
        };
        Some(Tooltip {
            text,
            anchor,
            toolbar: layout.rect,
            scale: layout.scale,
        })
    }

    pub(super) fn cursor_kind(&self) -> CursorKind {
        if matches!(self.press, Press::Layer(_)) {
            return CursorKind::Arrow;
        }
        if self.press == Press::Move || matches!(self.press, Press::Rotate(_)) {
            return CursorKind::Hand;
        }
        if let (Press::Reshape, Some(drag)) = (self.press, &self.reshape) {
            return drag.cursor();
        }
        let p = self.cursor;
        let layout = self.toolbar_layout();
        let over_ui = layout.as_ref().is_some_and(|l| {
            l.rect.contains(p) || self.flyout_layout(l).is_some_and(|f| f.rect.contains(p))
        }) || self.layers_layout().is_some_and(|l| l.rect.contains(p));
        if over_ui {
            return CursorKind::Arrow;
        }
        if self.rotation_hit(p).is_some() {
            return CursorKind::Hand;
        }
        if let Some((_, anchor)) = self.anchor_hit(p) {
            return anchor.cursor;
        }
        if self.grabbable_at(p).is_some() {
            return CursorKind::Hand;
        }
        let inside = self.selection.rect().is_some_and(|s| s.contains(p));
        match self.effective_tool() {
            Tool::Select => self.selection.cursor(p),
            Tool::Text if inside => CursorKind::Text,
            t if t.is_drag_tool() && inside => CursorKind::Cross,
            _ => CursorKind::Arrow,
        }
    }

    /// The annotation that is picked for moving, unless it is gone (undone).
    pub(super) fn selected_annotation(&self) -> Option<u64> {
        self.selected.filter(|id| self.doc.get(*id).is_some())
    }

    /// The capture crops the final image, but drawings in the dimmed margin remain pickable.
    fn annotation_at(&self, p: PointI) -> Option<u64> {
        let area = self.selection.rect()?;
        let tolerance = GRAB_TOLERANCE * self.monitor_of(&area).1;
        let at = PointF::new(p.x as f32 + 0.5, p.y as f32 + 0.5);
        pick(self.doc.items(), at, tolerance)
    }

    /// Ctrl picks with a drawing tool unless it is used to draw a square or circle.
    fn can_grab(&self) -> bool {
        self.effective_tool() == Tool::Select || (key_down(VK_CONTROL.0) && !self.ctrl_constrains())
    }

    fn ctrl_constrains(&self) -> bool {
        self.effective_tool().is_area() && !matches!(self.area_form, AreaForm::Triangle(_))
    }

    /// The annotation a press at `p` would pick up.
    fn grabbable_at(&self, p: PointI) -> Option<u64> {
        if self.can_grab() {
            self.annotation_at(p)
        } else {
            None
        }
    }

    /// The handle of the picked annotation that a press at `p` would drag.
    fn anchor_hit(&self, p: PointI) -> Option<(u64, Anchor)> {
        if !self.can_grab() {
            return None;
        }

        let id = self.selected_annotation()?;
        let annotation = self.doc.get(id)?;
        let reach = HANDLE_REACH * self.monitor_of(&self.selection.rect()?).1;
        let at = PointF::new(p.x as f32 + 0.5, p.y as f32 + 0.5);
        reshape::anchor_at(annotation, at, reach).map(|anchor| (id, anchor))
    }

    pub(super) fn rotation_handle(&self) -> Option<RotationHandle> {
        let a = self.doc.get(self.selected_annotation()?)?;
        let scale = self.monitor_of(&self.selection.rect()?).1;
        Some(RotationHandle::new(a, scale))
    }

    fn rotation_hit(&self, p: PointI) -> Option<&Annotation> {
        if !self.rotation_handle()?.hits(p.to_f()) {
            return None;
        }
        self.doc.get(self.selected_annotation()?)
    }

    fn drag_rotation(&mut self, drag: RotationDrag, p: PointI) {
        if let Some(angle) = drag
            .angle_at(p.to_f())
            .filter(|v| Some(*v) != self.picked_value(Slider::Rotation))
        {
            self.restyle_picked(&Restyle::Rotation(angle));
        }
    }

    fn is_text(&self, id: u64) -> bool {
        matches!(self.doc.get(id).map(|a| &a.shape), Some(Shape::Text { .. }))
    }

    pub(super) fn set_tool(&mut self, tool: Tool) {
        self.commit_text();
        self.gesture = None;
        self.selected = None;
        self.tool = tool;
        self.invalidate();
    }

    pub(super) fn undo(&mut self) {
        self.commit_text();
        self.finish_restyle();
        if self.doc.undo() {
            self.stale = true;
        }
        self.selected = self.selected_annotation();
        self.invalidate();
    }

    pub(super) fn redo(&mut self) {
        self.commit_text();
        self.finish_restyle();
        if self.doc.redo() {
            self.stale = true;
        }
        self.selected = self.selected_annotation();
        self.invalidate();
    }

    /// Picks the annotation `id` up for dragging; `p` is where the pointer grabbed it.
    fn begin_grab(&mut self, id: u64, p: PointI) {
        self.grab = Some(MoveDrag::begin(id, p));
        self.selected = Some(id);
        self.press = Press::Move;
        self.capture_mouse();
        self.invalidate();
    }

    /// Moves the grabbed annotation to where the pointer is.
    fn drag_annotation(&mut self, p: PointI) {
        let Some(grab) = &mut self.grab else {
            return;
        };
        let id = grab.id();
        let (dx, dy) = grab.update(p);
        if self.doc.translate_live(id, dx, dy) {
            self.stale = true;
            self.invalidate();
        }
    }

    /// Ends the drag: the whole way is one undo step.
    fn drop_annotation(&mut self, p: PointI) {
        self.drag_annotation(p);
        let Some(grab) = self.grab.take() else {
            return;
        };
        let (dx, dy) = grab.total();
        self.doc.record_translation(grab.id(), dx, dy);
        if dx != 0.0 || dy != 0.0 {
            log::debug!(
                "moved annotation {} by ({dx}, {dy}) with the mouse",
                grab.id()
            );
        }
    }

    /// Moves the picked annotation even when it is outside the capture.
    pub(super) fn nudge_annotation(&mut self, id: u64, dx: i32, dy: i32) {
        if self.doc.nudge(id, dx as f32, dy as f32) {
            self.stale = true;
            self.invalidate();
            log::debug!("moved annotation {id} by ({dx}, {dy}) with the keyboard");
        }
    }

    /// Starts dragging the handle `index` of the annotation `id`, grabbed at `p`.
    fn begin_reshape(&mut self, id: u64, index: usize, p: PointI) {
        let (Some(original), Some(area)) = (self.doc.get(id).cloned(), self.selection.rect())
        else {
            return;
        };
        self.reshape = ReshapeDrag::begin(original, index, area.to_f(), p);
        if self.reshape.is_some() {
            self.press = Press::Reshape;
            self.capture_mouse();
            self.invalidate();
        }
    }

    /// Gives the annotation the shape that belongs to where the pointer is.
    fn drag_reshape(&mut self, p: PointI) {
        let Some(drag) = &self.reshape else {
            return;
        };
        let (shape, form) = drag.geometry_at(p, key_down(VK_SHIFT.0));
        if self.doc.set_geometry_live(drag.id(), shape, form) {
            self.stale = true;
            self.invalidate();
        }
    }

    /// Ends the drag: the whole change is one undo step.
    fn drop_reshape(&mut self, p: PointI) {
        self.drag_reshape(p);
        let Some(drag) = self.reshape.take() else {
            return;
        };
        if self.doc.record_edit(drag.original().clone()) {
            log::debug!("reshaped annotation {} with the mouse", drag.id());
        }
    }

    /// Takes the picked annotation out of the picture; undo brings it back.
    pub(super) fn delete_selected(&mut self) {
        let Some(id) = self.selected_annotation() else {
            return;
        };
        if self.doc.remove(id) {
            self.selected = None;
            self.stale = true;
            self.invalidate();
            log::debug!("deleted annotation {id}");
        }
    }

    /// Adds a copy of the picked annotation next to it and picks the copy.
    pub(super) fn duplicate_selected(&mut self) {
        let (Some(id), Some(area)) = (self.selected_annotation(), self.selection.rect()) else {
            return;
        };
        let Some(bounds) = self.doc.get(id).map(|a| a.bounds()) else {
            return;
        };
        let offset = (DUPLICATE_OFFSET * self.monitor_of(&area).1).round();
        let (dx, dy) = duplicate_offset(bounds, offset, area.to_f());
        if let Some(copy) = self.doc.duplicate(id, dx, dy) {
            self.selected = Some(copy);
            self.invalidate();
            log::debug!("duplicated annotation {id} as {copy}");
        }
    }

    /// Starts editing the picked annotation if it is a text.
    pub(super) fn edit_selected_text(&mut self) {
        if let Some(id) = self.selected_annotation() {
            self.edit_text(id);
        }
    }

    /// Re-evaluates the gesture in progress, e.g. after Shift was pressed or released.
    pub(super) fn refresh_gesture(&mut self) {
        let shift = key_down(VK_SHIFT.0);
        if self.press == Press::Reshape {
            self.drag_reshape(self.cursor);
        }
        let square = key_down(VK_CONTROL.0) && self.ctrl_constrains();
        if let Some(g) = &mut self.gesture {
            g.square = square;
            g.update(self.cursor, shift);
            self.invalidate();
        }
    }

    fn finish_gesture(&mut self) {
        let Some(gesture) = self.gesture.take() else {
            return;
        };
        if let Some(shape) = gesture.shape(&self.pen) {
            let style = Style {
                color: self.pen.color,
                width: self.pen.width,
            };
            self.doc.push_with_form(shape, style, self.area_form);
        }
    }

    pub(super) fn slider_value(&self, slider: Slider) -> i32 {
        self.picked_value(slider).unwrap_or(match slider {
            Slider::Transparency => i32::from(self.pen.color.transparency_percent()),
            Slider::Blur => self.pen.blur_radius.round() as i32,
            Slider::PenSize => self.pen.width.round() as i32,
            Slider::Pixelate => self.pen.pixelate_block.round() as i32,
            Slider::Rotation => 0,
        })
    }

    /// Moves a slider: the pen follows, and so does the picked drawing where it applies.
    pub(super) fn set_slider(&mut self, slider: Slider, value: i32) {
        let (min, max) = slider.range();
        let v = value.clamp(min, max);
        match slider {
            Slider::Transparency => {
                self.pen.color = self
                    .pen
                    .color
                    .with_alpha(Rgba::alpha_from_transparency(v as u8));
            }
            Slider::Blur => self.pen.blur_radius = v as f32,
            Slider::PenSize => self.pen.width = v as f32,
            Slider::Pixelate => self.pen.pixelate_block = v as f32,
            Slider::Rotation => {}
        }
        self.restyle_picked(&Self::slider_change(slider, v));
        self.invalidate();
    }

    pub(super) fn on_button_down(&mut self, p: PointI) -> Step {
        self.cursor = p;
        self.commit_text();
        let layout = self.toolbar_layout();
        let flyout = layout.as_ref().and_then(|l| self.flyout_layout(l));
        let over_button = layout.as_ref().and_then(|l| l.hit(p));

        if let Some(f) = &flyout {
            if let Some(slider) = f.slider_at(p) {
                self.press = Press::Slider(slider);
                self.set_slider(slider, f.value_at(slider, p.x));
                self.capture_mouse();
                return Step::handled(0);
            }
            if f.rect.contains(p) {
                self.press = Press::Dead;
                return Step::handled(0);
            }
            if !matches!(over_button, Some(Hit::Button(_))) {
                // A click away from the flyout closes it and does nothing else.
                self.flyout_open = false;
                self.press = Press::Dead;
                self.invalidate();
                return Step::handled(0);
            }
        }

        if let Some(hit) = over_button {
            self.press = match hit {
                Hit::Button(b) => Press::Button(b),
                Hit::Background => Press::Dead,
            };
            self.capture_mouse();
            return Step::handled(0);
        }

        if self.layers_press(p) {
            return Step::handled(0);
        }

        let area = self.selection.rect();
        let inside = area.is_some_and(|s| s.contains(p));
        if let Some(a) = self.rotation_hit(p) {
            self.press = Press::Rotate(RotationDrag::begin(a, p.to_f()));
            self.capture_mouse();
            return Step::handled(0);
        }
        if let Some((id, anchor)) = self.anchor_hit(p) {
            self.begin_reshape(id, anchor.index, p);
            return Step::handled(0);
        }
        if let Some(id) = self.grabbable_at(p) {
            self.begin_grab(id, p);
            return Step::handled(0);
        }
        self.selected = None;
        match (self.effective_tool(), area) {
            (Tool::Select, _) => {
                self.selection.press(p);
                self.press = Press::Selection;
                self.capture_mouse();
            }
            (Tool::Text, Some(_)) if inside => {
                match self.annotation_at(p).filter(|id| self.is_text(*id)) {
                    Some(id) => self.edit_text(id),
                    None => self.start_text(p),
                }
            }
            (tool, Some(area)) if tool.is_drag_tool() && inside => {
                self.gesture = Some(Gesture::begin(tool, p, area));
                self.press = Press::Draw;
                self.capture_mouse();
                self.invalidate();
            }
            _ => self.press = Press::Dead,
        }
        Step::handled(0)
    }

    /// A double-click acts like two presses; on a text, or on the row of a text in the list of
    /// drawings, it also starts editing the text.
    pub(super) fn on_double_click(&mut self, p: PointI) -> Step {
        let step = self.on_button_down(p);
        let on_row = matches!(self.press, Press::Layer(PanelHit::Row(_)));
        if self.press == Press::Move || on_row {
            if let Some(id) = self.selected_annotation().filter(|id| self.is_text(*id)) {
                self.grab = None;
                self.end_row_press();
                self.press = Press::None;
                // SAFETY: releasing the capture taken on button down.
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.edit_text(id);
            }
        }
        step
    }

    pub(super) fn on_mouse_move(&mut self, p: PointI, ctrl: bool) -> Step {
        self.cursor = p;
        match self.press {
            Press::Selection => {
                self.selection.drag_to(p);
                self.invalidate();
            }
            Press::Draw => {
                let shift = key_down(VK_SHIFT.0);
                let square = ctrl && self.ctrl_constrains();
                if let Some(g) = &mut self.gesture {
                    g.square = square;
                    g.update(p, shift);
                }
                self.invalidate();
            }
            Press::Move => self.drag_annotation(p),
            Press::Rotate(drag) => self.drag_rotation(drag, p),
            Press::Reshape => self.drag_reshape(p),
            Press::Slider(slider) => {
                let value = self
                    .toolbar_layout()
                    .and_then(|l| self.flyout_layout(&l))
                    .map(|f| f.value_at(slider, p.x));
                if let Some(v) = value {
                    self.set_slider(slider, v);
                }
            }
            Press::Layer(hit) => self.layers_drag(hit, p),
            Press::None | Press::Button(_) | Press::Dead => {}
        }
        self.layers_hover(p);
        let hover = self
            .toolbar_layout()
            .and_then(|l| l.hit(p))
            .and_then(|h| match h {
                Hit::Button(b) => Some(b),
                Hit::Background => None,
            });
        if hover != self.hover {
            self.hover = hover;
            self.invalidate();
        }
        Step::handled(0)
    }

    pub(super) fn on_button_up(&mut self, p: PointI, ctrl: bool) -> Step {
        self.cursor = p;
        let press = std::mem::replace(&mut self.press, Press::None);
        // SAFETY: releasing the capture taken on button down (a no-op without one).
        unsafe {
            let _ = ReleaseCapture();
        }
        let mut step = Step::handled(0);
        match press {
            Press::Selection => {
                self.selection.drag_to(p);
                self.selection.release();
            }
            Press::Draw => {
                let shift = key_down(VK_SHIFT.0);
                let square = ctrl && self.ctrl_constrains();
                if let Some(g) = &mut self.gesture {
                    g.square = square;
                    g.update(p, shift);
                }
                self.finish_gesture();
            }
            Press::Move => self.drop_annotation(p),
            Press::Rotate(drag) => {
                self.drag_rotation(drag, p);
                self.finish_restyle();
            }
            Press::Reshape => self.drop_reshape(p),
            Press::Button(button) => {
                let still_over = self
                    .toolbar_layout()
                    .and_then(|l| l.hit(p))
                    .is_some_and(|h| h == Hit::Button(button));
                if still_over {
                    step = self.activate(button);
                }
            }
            Press::Layer(hit) => self.layers_release(hit, p),
            Press::Slider(_) => self.finish_restyle(),
            Press::Dead | Press::None => {}
        }
        self.invalidate();
        step
    }

    fn activate(&mut self, button: Button) -> Step {
        match button {
            Button::Form => {
                self.area_form = self.area_form.next();
                self.flyout_open = false;
                log::debug!("area shape: {}", self.area_form.name());
            }
            Button::Tool(t) => {
                let next = if self.tool == t { Tool::Select } else { t };
                self.set_tool(next);
            }
            Button::Color => {
                self.flyout_open = false;
                self.hover = None;
                return Step::modal(Modal::Color);
            }
            Button::Font => {
                self.flyout_open = false;
                self.hover = None;
                return Step::modal(Modal::Font);
            }
            Button::Settings => {
                self.flyout_open = !self.flyout_open;
                self.log_flyout();
            }
            Button::Layers => self.toggle_layers(),
            Button::Undo => self.undo(),
            Button::Redo => self.redo(),
            Button::Action(CaptureAction::Cancel) => return Step::end(End::Cancel),
            Button::Action(action) => return Step::end(End::Action(action)),
        }
        Step::handled(0)
    }

    pub(super) fn capture_mouse(&self) {
        // SAFETY: capturing the mouse for our own window.
        unsafe {
            SetCapture(self.hwnd);
        }
    }

    pub(super) fn on_wheel(&mut self, notches: i32) -> Step {
        let flyout = self.toolbar_layout().and_then(|l| self.flyout_layout(&l));
        if let Some(slider) = flyout.and_then(|f| f.slider_at(self.cursor)) {
            let step = if key_down(VK_SHIFT.0) { 5 } else { 1 };
            self.set_slider(slider, self.slider_value(slider) + notches * step);
            self.finish_restyle();
        } else {
            self.layers_wheel(notches);
        }
        Step::handled(0)
    }
}
