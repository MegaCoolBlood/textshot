//! The list of drawings: showing it and picking, reordering, duplicating and deleting
//! drawings with it.

use textshot_core::annotation::Tool;
use textshot_core::config::CaptureAction;
use textshot_core::geometry::{PointI, RectF, RectI};
use textshot_core::layers::{self, LayerButton, PanelHit, PanelLayout};

use super::interact::Press;
use super::paint::Tooltip;
use super::ui_paint::{LayersView, RowView};
use super::Overlay;

/// How far (at a UI scale of 1.0) a row has to be dragged before it starts to move.
const DRAG_START: f32 = 4.0;
/// How many rows one notch of the mouse wheel scrolls.
const WHEEL_ROWS: i32 = 3;

/// A row that is being dragged to another place in the list.
#[derive(Clone, Copy, Debug)]
struct RowDrag {
    row: usize,
    start: PointI,
    /// The pointer has moved far enough for this to be a drag and not a click.
    active: bool,
    /// The gap between rows the row would be dropped into.
    gap: usize,
}

#[derive(Default)]
pub(super) struct State {
    pub open: bool,
    /// The row at the top of the visible part of the list.
    pub first: usize,
    pub hover: Option<PanelHit>,
    drag: Option<RowDrag>,
    /// The picked drawing and its z position when the list was last scrolled to show it.
    shown: Option<(u64, usize)>,
    /// What the log last said about the list, so that it only says it again when it changes.
    logged: Option<(RectI, usize, usize)>,
}

impl State {
    /// The state at the start of a capture; `open` is what the last capture left.
    pub(super) fn new(open: bool) -> Self {
        Self {
            open,
            ..Self::default()
        }
    }
}

impl Overlay {
    /// The list of drawings, unless it is hidden (closed, no selection, or the selection is
    /// being dragged).
    pub(super) fn layers_layout(&self) -> Option<PanelLayout> {
        if !self.layers.open {
            return None;
        }
        let selection = self.selection.rect()?;
        if self.selection.is_dragging() {
            return None;
        }
        let (bounds, scale) = self.monitor_of(&selection);
        let avoid = self
            .toolbar_layout()
            .map_or_else(RectI::default, |l| l.rect);
        Some(PanelLayout::new(
            &selection,
            &avoid,
            &bounds,
            scale,
            self.doc.items().len(),
            self.layers.first,
        ))
    }

    /// Shows or hides the list. It sits next to the selection, so it needs one.
    pub(super) fn toggle_layers(&mut self) {
        if self.selection.rect().is_none() {
            return;
        }
        self.layers.open = !self.layers.open;
        self.layers.hover = None;
        self.layers.drag = None;
        self.layers.shown = None;
        self.layers.logged = None;
        log::debug!(
            "list of drawings {}",
            if self.layers.open { "shown" } else { "hidden" }
        );
        self.invalidate();
    }

    /// Keeps the scroll position valid and scrolls to the picked drawing when it was picked or
    /// moved since the last call.
    pub(super) fn sync_layers(&mut self) {
        let Some(panel) = self.layers_layout() else {
            return;
        };
        self.layers.first = panel.first;
        let now = self
            .selected_annotation()
            .and_then(|id| Some((id, self.doc.z_index(id)?)));
        if now != self.layers.shown {
            self.layers.shown = now;
            if let Some((_, z)) = now {
                let row = layers::row_of_z(panel.total, z);
                self.layers.first =
                    layers::scroll_to_show(panel.first, row, panel.total, panel.slots);
            }
        }
        let state = (panel.rect, panel.total, self.layers.first);
        if self.layers.logged != Some(state) {
            self.layers.logged = Some(state);
            let r = panel.rect;
            log::debug!(
                "list of drawings at {},{},{},{} scale {} with {} drawings from row {}",
                r.left,
                r.top,
                r.right,
                r.bottom,
                panel.scale,
                state.1,
                state.2
            );
        }
    }

    /// Handles a press at `p` if it is on the list; the return value says whether it was.
    pub(super) fn layers_press(&mut self, p: PointI) -> bool {
        let Some(panel) = self.layers_layout() else {
            return false;
        };
        let Some(hit) = panel.hit(p) else {
            return false;
        };
        self.press = match hit {
            PanelHit::Background => Press::Dead,
            PanelHit::Row(row) => {
                self.pick_row(panel.total, row);
                self.layers.drag = Some(RowDrag {
                    row,
                    start: p,
                    active: false,
                    gap: row,
                });
                Press::Layer(hit)
            }
            PanelHit::Scrollbar => {
                self.layers.first = panel.first_at(p.y);
                Press::Layer(hit)
            }
            PanelHit::Close | PanelHit::Button(_) => Press::Layer(hit),
        };
        if matches!(self.press, Press::Layer(_)) {
            self.capture_mouse();
        }
        self.invalidate();
        true
    }

    /// Picks the drawing shown in `row`; the select tool is needed to work with a picked drawing.
    fn pick_row(&mut self, total: usize, row: usize) {
        let Some(id) = self
            .doc
            .items()
            .get(layers::z_of_row(total, row))
            .map(|a| a.id)
        else {
            return;
        };
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        }
        self.selected = Some(id);
        log::debug!("picked annotation {id} in the list");
    }

    /// Forgets a row that was pressed (a double-click turns the press into something else).
    pub(super) fn end_row_press(&mut self) {
        self.layers.drag = None;
    }

    /// The pointer moved with the button held down on the list.
    pub(super) fn layers_drag(&mut self, hit: PanelHit, p: PointI) {
        let Some(panel) = self.layers_layout() else {
            return;
        };
        match hit {
            PanelHit::Scrollbar => self.layers.first = panel.first_at(p.y),
            PanelHit::Row(_) => {
                let Some(mut drag) = self.layers.drag else {
                    return;
                };
                let moved = (p.x - drag.start.x).abs().max((p.y - drag.start.y).abs());
                drag.active |= moved as f32 >= DRAG_START * panel.scale;
                let mut panel = panel;
                if drag.active {
                    // Holding a row above or below the list scrolls it.
                    let first = if p.y < panel.list.top {
                        panel.first.saturating_sub(1)
                    } else if p.y >= panel.list.bottom {
                        layers::clamp_first(panel.first + 1, panel.total, panel.slots)
                    } else {
                        panel.first
                    };
                    self.layers.first = first;
                    if first != panel.first {
                        panel = self.layers_layout().unwrap_or(panel);
                    }
                    drag.gap = panel.gap_at(p.y);
                }
                self.layers.drag = Some(drag);
            }
            _ => {}
        }
        self.invalidate();
    }

    /// The button was released after a press on the list.
    pub(super) fn layers_release(&mut self, hit: PanelHit, p: PointI) {
        let drag = self.layers.drag.take();
        let Some(panel) = self.layers_layout() else {
            return;
        };
        let still_over = panel.hit(p) == Some(hit);
        match hit {
            PanelHit::Close if still_over => {
                self.layers.open = false;
                self.layers.hover = None;
                log::debug!("list of drawings hidden");
            }
            PanelHit::Button(button) if still_over => self.layers_button(button),
            PanelHit::Row(_) => {
                if let Some(drag) = drag.filter(|d| d.active) {
                    self.drop_row(panel.total, drag.row, panel.gap_at(p.y));
                }
            }
            _ => {}
        }
    }

    /// Moves the drawing in `row` into the gap between rows.
    fn drop_row(&mut self, total: usize, row: usize, gap: usize) {
        let Some(id) = self
            .doc
            .items()
            .get(layers::z_of_row(total, row))
            .map(|a| a.id)
        else {
            return;
        };
        let Some(from) = self.doc.z_index(id) else {
            return;
        };
        if self.doc.move_to(id, layers::drop_z(total, row, gap)) {
            self.reordered(id, from);
        }
    }

    /// Does what a button below the list says to the picked drawing; the stacking hotkeys do the
    /// same.
    pub(super) fn layers_button(&mut self, button: LayerButton) {
        let Some(id) = self.selected_annotation() else {
            return;
        };
        let Some(from) = self.doc.z_index(id) else {
            return;
        };
        let changed = match button {
            LayerButton::ToFront => self.doc.to_front(id),
            LayerButton::Raise => self.doc.raise(id),
            LayerButton::Lower => self.doc.lower(id),
            LayerButton::ToBack => self.doc.to_back(id),
            LayerButton::Duplicate => {
                self.duplicate_selected();
                return;
            }
            LayerButton::Delete => {
                self.delete_selected();
                return;
            }
        };
        if changed {
            self.reordered(id, from);
        }
    }

    fn reordered(&mut self, id: u64, from: usize) {
        self.stale = true;
        self.invalidate();
        let to = self.doc.z_index(id).unwrap_or(from);
        log::debug!("reordered annotation {id} from {from} to {to}");
    }

    /// Tracks which part of the list the pointer is over.
    pub(super) fn layers_hover(&mut self, p: PointI) {
        let hover = self.layers_layout().and_then(|l| l.hit(p));
        if hover != self.layers.hover {
            self.layers.hover = hover;
            self.invalidate();
        }
    }

    /// Scrolls the list when the pointer is over it; the return value says whether it was.
    pub(super) fn layers_wheel(&mut self, notches: i32) -> bool {
        let Some(panel) = self.layers_layout() else {
            return false;
        };
        if !panel.rect.contains(self.cursor) {
            return false;
        }
        let first = panel.first as i32 - notches * WHEEL_ROWS;
        self.layers.first = layers::clamp_first(first.max(0) as usize, panel.total, panel.slots);
        self.invalidate();
        true
    }

    /// The tooltip for the button of the list under the pointer.
    pub(super) fn layers_tooltip(&self, panel: &PanelLayout) -> Option<Tooltip> {
        if self.flyout_open || self.press != Press::None {
            return None;
        }
        let (anchor, title, action) = match self.layers.hover? {
            PanelHit::Button(b) => {
                let (_, rect) = panel.buttons.iter().find(|(x, _)| *x == b)?;
                (*rect, b.title(), Some(b.action()))
            }
            PanelHit::Close => (
                panel.close,
                "Hide the list",
                Some(CaptureAction::ToggleLayers),
            ),
            _ => return None,
        };
        let text = match action.map(|a| self.hotkeys.get(a)) {
            Some(hk) if hk.vk != 0 => format!("{title} ({hk})"),
            _ => title.to_string(),
        };
        Some(Tooltip {
            text,
            anchor,
            toolbar: panel.rect,
            scale: panel.scale,
        })
    }

    /// The bounds of the drawing in the row under the pointer, if it is not the picked one.
    pub(super) fn hovered_row_bounds(&self, panel: &PanelLayout) -> Option<RectF> {
        let PanelHit::Row(row) = self.layers.hover? else {
            return None;
        };
        let a = self.doc.items().get(layers::z_of_row(panel.total, row))?;
        (Some(a.id) != self.selected_annotation()).then(|| a.bounds())
    }

    pub(super) fn layers_view<'a>(&self, panel: &'a PanelLayout) -> LayersView<'a> {
        let total = panel.total;
        let selected = self.selected_annotation();
        let rows = panel
            .visible_rows()
            .filter_map(|row| {
                let a = self.doc.items().get(layers::z_of_row(total, row))?;
                Some(RowView {
                    row,
                    name: layers::describe(a),
                    tool: a.shape.tool(),
                    color: layers::uses_color(&a.shape).then_some(a.style.color),
                    selected: Some(a.id) == selected,
                })
            })
            .collect();
        let z = selected.and_then(|id| self.doc.z_index(id));
        let drag = self.layers.drag.filter(|d| d.active);
        LayersView {
            layout: panel,
            rows,
            hover: self.layers.hover,
            pressed: match self.press {
                Press::Layer(hit) => Some(hit),
                _ => None,
            },
            enabled: LayerButton::ALL.map(|b| b.enabled(z, total)),
            drop_line: drag.map(|d| panel.gap_y(d.gap)),
            dragged: drag.map(|d| d.row),
        }
    }
}
