//! Mouse and toolbar interaction of the overlay.

use textshot_core::annotation::{Style, Tool};
use textshot_core::color::Rgba;
use textshot_core::config::CaptureAction;
use textshot_core::geometry::{CursorKind, PointF, PointI, RectI};
use textshot_core::pick::{clamp_translation, pick, MoveDrag};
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

/// What the pressed mouse button is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    None,
    /// Dragging the selection.
    Selection,
    /// Drawing an annotation.
    Draw,
    /// Dragging an annotation to another place.
    Move,
    /// Pressed on a toolbar button; it fires on release over the same button.
    Button(Button),
    Slider(Slider),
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
        Some(Flyout::new(&layout.rect, &button, &bounds, layout.scale))
    }

    /// Bounds and UI scale of the monitor under the middle of `r`.
    fn monitor_of(&self, r: &RectI) -> (RectI, f32) {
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
        let text = match button.action().map(|a| self.hotkeys.get(a)) {
            Some(hk) if hk.vk != 0 => format!("{} ({hk})", button.title()),
            _ => button.title().to_string(),
        };
        Some(Tooltip {
            text,
            anchor,
            toolbar: layout.rect,
            scale: layout.scale,
        })
    }

    pub(super) fn cursor_kind(&self) -> CursorKind {
        if self.press == Press::Move {
            return CursorKind::Hand;
        }
        let p = self.cursor;
        let layout = self.toolbar_layout();
        let over_ui = layout.as_ref().is_some_and(|l| {
            l.rect.contains(p) || self.flyout_layout(l).is_some_and(|f| f.rect.contains(p))
        });
        if over_ui {
            return CursorKind::Arrow;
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

    /// The topmost annotation under `p` inside the selection.
    fn annotation_at(&self, p: PointI) -> Option<u64> {
        let area = self.selection.rect().filter(|a| a.contains(p))?;
        let tolerance = GRAB_TOLERANCE * self.monitor_of(&area).1;
        let at = PointF::new(p.x as f32 + 0.5, p.y as f32 + 0.5);
        pick(self.doc.items(), at, tolerance)
    }

    /// The annotation a press at `p` would pick up: with the select tool, or with any tool
    /// while Ctrl is held.
    fn grabbable_at(&self, p: PointI) -> Option<u64> {
        let can_grab = self.effective_tool() == Tool::Select || key_down(VK_CONTROL.0);
        if can_grab {
            self.annotation_at(p)
        } else {
            None
        }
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
        if self.doc.undo() {
            self.stale = true;
        }
        self.selected = self.selected_annotation();
        self.invalidate();
    }

    pub(super) fn redo(&mut self) {
        self.commit_text();
        if self.doc.redo() {
            self.stale = true;
        }
        self.selected = self.selected_annotation();
        self.invalidate();
    }

    /// Picks the annotation `id` up for dragging; `p` is where the pointer grabbed it.
    fn begin_grab(&mut self, id: u64, p: PointI) {
        let Some(bounds) = self.doc.get(id).map(|a| a.bounds()) else {
            return;
        };
        let Some(area) = self.selection.rect() else {
            return;
        };
        self.grab = Some(MoveDrag::begin(id, bounds, area.to_f(), p));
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

    /// Moves the picked annotation by `(dx, dy)` pixels, staying inside the selection.
    pub(super) fn nudge_annotation(&mut self, id: u64, dx: i32, dy: i32) {
        let (Some(annotation), Some(area)) = (self.doc.get(id), self.selection.rect()) else {
            return;
        };
        let (dx, dy) = clamp_translation(annotation.bounds(), dx as f32, dy as f32, area.to_f());
        if self.doc.nudge(id, dx, dy) {
            self.stale = true;
            self.invalidate();
            log::debug!("moved annotation {id} by ({dx}, {dy}) with the keyboard");
        }
    }

    /// Re-evaluates the gesture in progress, e.g. after Shift was pressed or released.
    pub(super) fn refresh_gesture(&mut self) {
        let shift = key_down(VK_SHIFT.0);
        if let Some(g) = &mut self.gesture {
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
            self.doc.push(shape, style);
        }
    }

    pub(super) fn slider_value(&self, slider: Slider) -> i32 {
        match slider {
            Slider::Transparency => i32::from(self.pen.color.transparency_percent()),
            Slider::Blur => self.pen.blur_radius.round() as i32,
            Slider::PenSize => self.pen.width.round() as i32,
            Slider::Pixelate => self.pen.pixelate_block.round() as i32,
        }
    }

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
        }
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

        let area = self.selection.rect();
        let inside = area.is_some_and(|s| s.contains(p));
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
            (Tool::Text, Some(_)) if inside => self.start_text(p),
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

    pub(super) fn on_mouse_move(&mut self, p: PointI) -> Step {
        self.cursor = p;
        match self.press {
            Press::Selection => {
                self.selection.drag_to(p);
                self.invalidate();
            }
            Press::Draw => {
                let shift = key_down(VK_SHIFT.0);
                if let Some(g) = &mut self.gesture {
                    g.update(p, shift);
                }
                self.invalidate();
            }
            Press::Move => self.drag_annotation(p),
            Press::Slider(slider) => {
                let value = self
                    .toolbar_layout()
                    .and_then(|l| self.flyout_layout(&l))
                    .map(|f| f.value_at(slider, p.x));
                if let Some(v) = value {
                    self.set_slider(slider, v);
                }
            }
            Press::None | Press::Button(_) | Press::Dead => {}
        }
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

    pub(super) fn on_button_up(&mut self, p: PointI) -> Step {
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
                if let Some(g) = &mut self.gesture {
                    g.update(p, shift);
                }
                self.finish_gesture();
            }
            Press::Move => self.drop_annotation(p),
            Press::Button(button) => {
                let still_over = self
                    .toolbar_layout()
                    .and_then(|l| l.hit(p))
                    .is_some_and(|h| h == Hit::Button(button));
                if still_over {
                    step = self.activate(button);
                }
            }
            Press::Slider(_) | Press::Dead | Press::None => {}
        }
        self.invalidate();
        step
    }

    fn activate(&mut self, button: Button) -> Step {
        match button {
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
            Button::Settings => self.flyout_open = !self.flyout_open,
            Button::Undo => self.undo(),
            Button::Redo => self.redo(),
            Button::Action(CaptureAction::Cancel) => return Step::end(End::Cancel),
            Button::Action(action) => return Step::end(End::Action(action)),
        }
        Step::handled(0)
    }

    fn capture_mouse(&self) {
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
        }
        Step::handled(0)
    }
}
