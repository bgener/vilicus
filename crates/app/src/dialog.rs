//! The look and layout the window's settings dialogs share: cards, switches, labelled fields,
//! tabs, and a dialog that never outgrows the window. Its title, tabs and buttons stay put
//! while the part between them scrolls, and long text scrolls inside its own box.

use std::hash::Hash;

use eframe::egui::{
    self, Align, Button, Color32, Context, CornerRadius, CursorIcon, FontId, Frame, Id, Label,
    Layout, Margin, Modal, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    TextStyle, Ui, Vec2, vec2,
};

use crate::{
    sidebar::ERROR,
    theme::{self, Rgb, color},
};

pub const LILAC: Color32 = Color32::from_rgb(180, 168, 255);
pub const BORDER: Color32 = Color32::from_rgb(51, 52, 63);
const HINT: Color32 = Color32::from_rgb(169, 171, 185);
const PRIMARY: Rgb = [99, 83, 211];
/// A dialog's content is this wide where the window has room.
const WIDTH: f32 = 620.0;
/// …and at most this high, however large the window.
const HEIGHT: f32 = 640.0;
/// What the frame's margin and the gap to the window's edges take, on both sides together.
const AROUND: f32 = 64.0;
/// Height of a text field, a choice and a button.
pub const CONTROL: f32 = 32.0;
const RADIUS: u8 = 7;

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(HINT));
}

pub fn button(text: &str, primary: bool) -> Button<'_> {
    let fill = if primary {
        PRIMARY
    } else {
        theme::ITEM_SELECTED
    };
    Button::new(RichText::new(text).size(13.5).color(Color32::WHITE))
        .min_size(vec2(0.0, 30.0))
        .corner_radius(RADIUS)
        .fill(color(fill))
}

pub fn card<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(color(theme::SIDEBAR_BG))
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(12)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.0;
            contents(ui)
        })
        .inner
}

/// A switch: a focusable button with checkbox semantics, drawn inside its hit area. True when
/// it was clicked; the caller changes the value.
pub fn switch(ui: &mut Ui, name: &str, on: bool) -> bool {
    let r = ui
        .add(Button::new("").frame(false).min_size(vec2(44.0, 32.0)))
        .accessible_name(name);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, name));
    let rect = egui::Rect::from_center_size(r.rect.center(), vec2(38.0, 22.0));
    let fill = if on {
        color(theme::ACCENT)
    } else {
        color([74, 77, 91])
    };
    let t = ui.ctx().animate_bool(r.id, on);
    ui.painter().rect_filled(rect, 11, fill);
    ui.painter().circle_filled(
        rect.center() + vec2(16.0 * t - 8.0, 0.0),
        8.0,
        Color32::WHITE,
    );
    if r.hovered() || r.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            13,
            Stroke::new(1.0, LILAC),
            StrokeKind::Outside,
        );
    }
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A title and what it means, with a switch at the right. The title clicks too.
pub fn toggle(ui: &mut Ui, title: &str, detail: &str, on: bool) -> bool {
    ui.horizontal(|ui| {
        let clicked = ui
            .vertical(|ui| {
                ui.set_width((ui.available_width() - 54.0).max(64.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                let title = Label::new(RichText::new(title).size(14.5))
                    .selectable(false)
                    .sense(Sense::click());
                let clicked = ui.add(title).clicked();
                if !detail.is_empty() {
                    hint(ui, detail);
                }
                clicked
            })
            .inner;
        switch(ui, title, on) || clicked
    })
    .inner
}

/// The frame of a dialog over the window.
pub fn modal(ctx: &Context, id: &'static str) -> Modal {
    Modal::new(Id::unique(id))
        .backdrop_color(Color32::from_black_alpha(155))
        .frame(
            Frame::window(&ctx.global_style())
                .fill(color(theme::WINDOW_BG))
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(16)
                .inner_margin(20),
        )
}

/// The most a dialog's content takes of the window.
fn room(ctx: &Context) -> Vec2 {
    let room = ctx.content_rect().size() - vec2(AROUND, AROUND);
    vec2(room.x.clamp(200.0, WIDTH), room.y.min(HEIGHT))
}

/// Sets the dialog's size and its controls' sizes. First in a `modal`.
pub fn begin(ui: &mut Ui) {
    let room = room(ui.ctx());
    ui.set_width(room.x);
    // Else a dialog has only the height it had last frame, and grows to its size bit by bit.
    ui.set_max_height(room.y);
    controls(ui);
}

/// Comfortable controls: taller, rounder, outlined, with fields darker than their card.
pub fn controls(ui: &mut Ui) {
    let style = ui.style_mut();
    style.spacing.interact_size.y = CONTROL;
    style.spacing.button_padding = vec2(12.0, 6.0);
    style.spacing.item_spacing = vec2(8.0, 8.0);
    for text in [TextStyle::Body, TextStyle::Button] {
        style.text_styles.insert(text, FontId::proportional(14.0));
    }
    let v = &mut style.visuals;
    v.extreme_bg_color = color([14, 14, 18]);
    v.hyperlink_color = LILAC;
    // The outline of a focused field.
    v.selection.stroke = Stroke::new(1.0, color(theme::ACCENT));
    let radius = CornerRadius::same(RADIUS);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = radius;
        w.expansion = 0.0;
    }
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.weak_bg_fill = color(theme::ITEM_SELECTED);
    v.widgets.hovered.weak_bg_fill = color([54, 57, 71]);
    v.widgets.open.weak_bg_fill = color(theme::ITEM_SELECTED);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, color([92, 94, 112]));
}

/// The title, with the project's colour before it, and × at the right. True when × was clicked.
pub fn title(ui: &mut Ui, text: &str, stripe: Option<Rgb>) -> bool {
    ui.horizontal(|ui| {
        if let Some(rgb) = stripe {
            let (rect, _) = ui.allocate_exact_size(vec2(5.0, 22.0), Sense::hover());
            ui.painter().rect_filled(rect, 2, color(rgb));
        }
        let width = (ui.available_width() - 44.0).max(40.0);
        ui.allocate_ui_with_layout(
            vec2(width, CONTROL),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_width(width);
                ui.add(Label::new(RichText::new(text).size(21.0).strong()).truncate());
            },
        );
        ui.add(
            Button::new(RichText::new("×").size(19.0))
                .frame_when_inactive(false)
                .min_size(vec2(32.0, CONTROL)),
        )
        .accessible_name("Close")
        .clicked()
    })
    .inner
}

/// The tab row: each tab's label, and whether something in it needs attention.
pub fn tabs<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, tabs: &[(T, String, bool)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (tab, label, marked) in tabs {
            let on = current == tab;
            let text =
                RichText::new(label)
                    .size(14.5)
                    .color(if on { color(theme::TEXT) } else { HINT });
            let r = ui.add(
                Button::new(text)
                    .frame_when_inactive(false)
                    .stroke(Stroke::NONE)
                    .min_size(vec2(0.0, CONTROL)),
            );
            r.widget_info(|| {
                let name = if *marked {
                    format!("{label}, needs attention")
                } else {
                    label.clone()
                };
                egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), on, name)
            });
            if on {
                let line = egui::Rect::from_min_max(
                    egui::pos2(r.rect.left() + 8.0, r.rect.bottom() + 1.0),
                    egui::pos2(r.rect.right() - 8.0, r.rect.bottom() + 3.0),
                );
                ui.painter().rect_filled(line, 1, color(theme::ACCENT));
            }
            if *marked {
                let at = r.rect.right_top() + vec2(-6.0, 9.0);
                ui.painter().circle_filled(at, 3.5, ERROR);
            }
            if r.clicked() {
                *current = *tab;
            }
        }
    });
}

fn footer_id(id: &'static str) -> Id {
    Id::unique(id).with("footer height")
}

/// The scrolling part between the title and the `footer`. It takes what room those leave in
/// the window; with `fill` always all of it, so that the dialog keeps its size from one tab to
/// the next. `shows`: what it shows now, which has its own scroll position.
pub fn body<R>(
    ui: &mut Ui,
    id: &'static str,
    shows: impl Hash + std::fmt::Debug,
    fill: bool,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let bottom = ui.min_rect().top() + room(ui.ctx()).y;
    // As the footer was drawn last; the first frame of an area is only for measuring.
    let footer: f32 = ui.data(|d| d.get_temp(footer_id(id))).unwrap_or(60.0);
    let room = (bottom - ui.cursor().top() - footer).max(48.0);
    ScrollArea::vertical()
        .id_salt((id, shows))
        .max_height(room)
        .min_scrolled_height(room.min(64.0))
        .auto_shrink([false, !fill])
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_width((ui.available_width() - 10.0).max(80.0));
            ui.spacing_mut().item_spacing.y = 10.0;
            contents(ui)
        })
        .inner
}

/// The part under the `body`: what went wrong, and the buttons.
pub fn footer<R>(ui: &mut Ui, id: &'static str, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let top = ui.min_rect().bottom();
    let line = ui.cursor().top();
    ui.add_space(9.0);
    ui.painter()
        .hline(ui.max_rect().x_range(), line, Stroke::new(1.0, BORDER));
    let r = contents(ui);
    let height = ui.min_rect().bottom() - top;
    let known: Option<f32> = ui.data(|d| d.get_temp(footer_id(id)));
    if known.is_none_or(|h| (h - height).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(footer_id(id), height));
        ui.ctx().request_repaint();
    }
    r
}

/// The footer's buttons: `save` highlighted at the right, Cancel beside it, and `note` at the
/// left. Returns whether each was clicked; `save` is `None` while it can't be.
pub fn save_or_cancel(
    ui: &mut Ui,
    save: &str,
    enabled: bool,
    note: &str,
    cancel_hint: Option<&str>,
) -> (bool, bool) {
    let size = vec2(ui.available_width(), CONTROL);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        let primary = button(save, true).min_size(vec2(84.0, CONTROL));
        let saved = ui.add_enabled(enabled, primary).clicked();
        let mut cancel = ui.add(button("Cancel", false).min_size(vec2(84.0, CONTROL)));
        if let Some(text) = cancel_hint {
            cancel = cancel.on_hover_text(text);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let note = RichText::new(note).size(13.0).color(HINT);
            ui.add(Label::new(note).truncate());
        });
        (saved, cancel.clicked())
    })
    .inner
}

/// An error, wrapped, without the project names the window hides.
pub fn error(ui: &mut Ui, text: &str) {
    let text = crate::privacy::text(ui.ctx(), text);
    ui.add(Label::new(RichText::new(text).size(13.0).color(ERROR)).wrap());
}

/// A field: its label above it, and under it what is wrong with it.
pub fn field(
    ui: &mut Ui,
    label: &str,
    problem: Option<&str>,
    add: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        ui.label(RichText::new(label).size(13.0).color(HINT));
        let r = add(ui);
        if let Some(text) = problem {
            outline(ui, r.rect, ERROR);
            error(ui, text);
        }
        r
    })
    .inner
}

fn outline(ui: &Ui, rect: egui::Rect, color: Color32) {
    ui.painter()
        .rect_stroke(rect, RADIUS, Stroke::new(1.0, color), StrokeKind::Inside);
}

/// A one-line text field as high as the other controls.
pub fn line(text: TextEdit<'_>) -> TextEdit<'_> {
    text.margin(Margin::symmetric(10, 7))
        .min_size(vec2(0.0, CONTROL))
        .desired_width(f32::INFINITY)
}

/// A box for long text: it grows with the text up to `max_height` (less in a low window), then
/// scrolls inside. `scroll_id` tells its scroll position from those of other boxes in `ui`.
/// `add` adds the text field, made with `multiline`.
pub fn long_text(
    ui: &mut Ui,
    scroll_id: &'static str,
    max_height: f32,
    add: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    let window = ui.ctx().content_rect().height();
    let max_height = max_height.min((window * 0.4).max(80.0));
    let shown = Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(scroll_id)
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, add)
                .inner
        });
    let r = shown.inner;
    let border = if r.has_focus() {
        color(theme::ACCENT)
    } else {
        BORDER
    };
    outline(ui, shown.response.rect, border);
    // The box, not the whole text: errors are drawn around it and scrolled to.
    r.with_new_rect(shown.response.rect)
}

/// The text field inside a `long_text` box.
pub fn multiline(text: TextEdit<'_>) -> TextEdit<'_> {
    text.frame(Frame::NONE).desired_width(f32::INFINITY)
}

/// One of a few choices, side by side.
pub fn choice(ui: &mut Ui, on: bool, text: &str) -> bool {
    let mut b = Button::selectable(on, text).min_size(vec2(64.0, CONTROL));
    if on {
        b = b.fill(color(PRIMARY));
    }
    ui.add(b).clicked()
}
