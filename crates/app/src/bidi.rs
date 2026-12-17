//! Layout helpers for right-to-left languages (Arabic).
//!
//! In a right-to-left language, the interface mirrors: the sidebar is on the
//! right, and each row starts at the right. `App::ui` sets
//! `Style::right_to_left` from the language (`i18n::is_rtl`). egui then
//! mirrors its own widgets (checkboxes, combo boxes, menus, scroll bars), and
//! a `ui.horizontal` row in a start-aligned column runs right to left.
//!
//! The rest of DriveCraft writes "start" and "end", never "left" and
//! "right": `column` in place of `ui.vertical`, `end_layout` in place of
//! `Layout::right_to_left`, and `Edges` for the x positions of custom
//! painting. Only this module checks the direction.

use eframe::egui::{Align, Align2, InnerResponse, Layout, Rect, Ui, UiBuilder};

/// True when the interface runs right to left.
pub fn rtl(ui: &Ui) -> bool {
    ui.style().right_to_left
}

/// A top-down layout whose items start at the start edge.
pub fn column_layout(ui: &Ui) -> Layout {
    Layout::top_down(if rtl(ui) { Align::Max } else { Align::Min })
}

/// A column whose items start at the start edge: `ui.vertical` aligns to the
/// left in every language.
pub fn column<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let layout = column_layout(ui);
    ui.scope_builder(UiBuilder::new().layout(layout), add)
}

/// The content of a panel. In a right-to-left language, it is a column that
/// starts at the right edge, so the rows in it run right to left.
pub fn page<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if rtl(ui) {
        let layout = column_layout(ui);
        ui.with_layout(layout, add).inner
    } else {
        add(ui)
    }
}

/// The side of the sidebar: the start edge.
pub fn sidebar(id: &str, ui: &Ui) -> eframe::egui::Panel {
    if rtl(ui) {
        eframe::egui::Panel::right(id)
    } else {
        eframe::egui::Panel::left(id)
    }
}

/// A row that places its items from the end edge (the right edge in a
/// left-to-right language), for actions at the end of a row.
pub fn end_layout(ui: &Ui, align: Align) -> Layout {
    if rtl(ui) {
        Layout::left_to_right(align)
    } else {
        Layout::right_to_left(align)
    }
}

/// A row that places its items from the start edge.
pub fn start_layout(ui: &Ui, align: Align) -> Layout {
    if rtl(ui) {
        Layout::right_to_left(align)
    } else {
        Layout::left_to_right(align)
    }
}

/// The x positions in a rect, measured from its start or end edge.
#[derive(Clone, Copy)]
pub struct Edges {
    rect: Rect,
    rtl: bool,
}

impl Edges {
    pub fn new(ui: &Ui, rect: Rect) -> Self {
        Self { rect, rtl: rtl(ui) }
    }

    /// The x at `d` points from the start edge.
    pub fn start(&self, d: f32) -> f32 {
        if self.rtl {
            self.rect.right() - d
        } else {
            self.rect.left() + d
        }
    }

    /// The x at `d` points from the end edge.
    pub fn end(&self, d: f32) -> f32 {
        if self.rtl {
            self.rect.left() + d
        } else {
            self.rect.right() - d
        }
    }

    /// The anchor of a text that starts at an x, centered on its line.
    pub fn start_anchor(&self) -> Align2 {
        if self.rtl {
            Align2::RIGHT_CENTER
        } else {
            Align2::LEFT_CENTER
        }
    }

    /// The left x of something `width` wide that starts at `x`.
    pub fn left_of(&self, x: f32, width: f32) -> f32 {
        if self.rtl { x - width } else { x }
    }

    /// The left x of something `width` wide that ends at `x`.
    pub fn left_of_end(&self, x: f32, width: f32) -> f32 {
        if self.rtl { x } else { x - width }
    }

    /// The part of the rect from the start edge, `width` wide.
    pub fn start_part(&self, width: f32) -> Rect {
        let mut r = self.rect;
        if self.rtl {
            r.min.x = r.max.x - width;
        } else {
            r.max.x = r.min.x + width;
        }
        r
    }

    /// The horizontal span between `a` and `b` (two x values in any order).
    pub fn span(&self, a: f32, b: f32) -> Rect {
        Rect::from_x_y_ranges(a.min(b)..=a.max(b), self.rect.y_range())
    }

    pub fn rtl(&self) -> bool {
        self.rtl
    }
}

/// A line that joins parts, for example a file name and its details. A line
/// takes its direction from its first letter, so a line that starts with a
/// Latin file name runs left to right. In a right-to-left interface, a
/// right-to-left mark first makes it run right to left.
pub fn line(ui: &Ui, text: String) -> String {
    if rtl(ui) {
        format!("\u{200f}{text}")
    } else {
        text
    }
}

/// The icon that points toward the end of a row: a chevron right in a
/// left-to-right language, a chevron left in a right-to-left one.
pub fn toward_end(ui: &Ui) -> &'static str {
    if rtl(ui) {
        crate::icons::CHEVRON_LEFT
    } else {
        crate::icons::CHEVRON_RIGHT
    }
}

/// Sets the direction of the interface from the language of the UI, at the
/// start of a frame. A `Ui` keeps the style of the start of the frame, so
/// this changes `ui` too: else a new language mirrors one frame late.
pub fn apply(ui: &mut Ui) {
    let rtl = drivecraft_core::i18n::is_rtl();
    if ui.ctx().global_style().right_to_left != rtl {
        ui.ctx().all_styles_mut(|s| s.right_to_left = rtl);
    }
    if ui.style().right_to_left != rtl {
        ui.style_mut().right_to_left = rtl;
    }
}
