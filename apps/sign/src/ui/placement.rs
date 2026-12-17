//! Field controls share the preparation model's validation and command path. No provider IO.
#[cfg(not(target_arch = "wasm32"))]
use super::Env;
use super::{Button, Error, FieldCommand, SignApp, Text, assignee, kind_label, reveal_focus};
use crate::geometry::DisplayRect;
#[cfg(not(target_arch = "wasm32"))]
use crate::geometry::{PageBox, fit_min};
use craft_ui_shell::contract::{Props as _, Show as _};

pub(super) mod text {
    pub const ASSUMED_SIZE: &str = "Some PDF pages may use an assumed US Letter size. Check the preview and placement carefully.";
    pub const EDIT_FIELD: &str = "Edit field";
    pub const POSITION: &str = "Field position";
    pub const NOT_PLACED: &str = "Not placed";
    pub const SELECT_FIELD: &str = "Select a field to edit its position.";
    pub const PLACE: &str = "Place field";
    pub const DELETE: &str = "Delete field";
    pub const CLEAR: &str = "Clear placement";
    pub const LEFT: &str = "Left (pt)";
    pub const TOP: &str = "Top (pt)";
    pub const WIDTH: &str = "Width (pt)";
    pub const HEIGHT: &str = "Height (pt)";
    pub const HELP: &str = "Enter position and size, or click the page to place an unplaced field. Drag a field to move it; drag its resize handle to resize. Focus a field and use arrow keys to move it, Shift+arrow keys to resize, or Delete to remove it.";
}

#[derive(Default)]
pub(super) struct FieldTools {
    selected: Option<u32>,
    buffer: Option<[f64; 4]>,
    focus_numeric: bool,
}
impl FieldTools {
    pub(super) fn select(&mut self, field: u32, focus_numeric: bool) {
        self.selected = Some(field);
        self.buffer = None;
        self.focus_numeric = focus_numeric;
    }
}

impl SignApp {
    /// The same command entry point is available to native controls and headless callers.
    pub fn field_command(&mut self, command: FieldCommand) -> Result<(), Error> {
        let result = self.edit(|prep| prep.execute_field(command)).unwrap_or_else(|| Err(Error::Format("No document is open.".into())));
        let message = match command {
            FieldCommand::Place { field, .. } => format!("Field #{field} placed. Review again before sending."),
            FieldCommand::Delete { field } => format!("Field #{field} deleted."),
            FieldCommand::Unplace { field } => format!("Field #{field} is not placed."),
        };
        if result.is_ok() {
            self.field_tools.buffer = None;
            if matches!(command, FieldCommand::Delete { .. }) {
                self.field_tools = FieldTools::default();
            }
        }
        self.report(result.clone(), &message);
        result
    }

    fn field_feedback(&self, context: &egui::Context) {
        craft_ui_shell::runtime::access::announce(context, &self.status, craft_ui_shell::runtime::access::Politeness::Polite);
        context.request_repaint();
    }

    fn field_control(&mut self, context: &egui::Context, command: FieldCommand) -> Result<(), Error> {
        let result = self.field_command(command);
        self.field_feedback(context);
        result
    }

    fn apply_display(&mut self, context: &egui::Context, field: u32, display: DisplayRect, clamp: bool) -> Result<(), Error> {
        let prep = self.prep.as_ref().ok_or_else(|| Error::Format("No document is open.".into()))?;
        let page_number = prep.fields().iter().find(|f| f.id == field).ok_or(Error::UnknownField(field))?.page;
        let page = prep.page_geometry(page_number)?;
        let rect = page.to_pdf(display);
        let rect = if clamp { page.clamp(rect).ok_or_else(|| Error::Format("Placement must be a finite positive rectangle.".into()))? } else { rect };
        self.field_control(context, FieldCommand::Place { field, rect })
    }

    pub(super) fn field_properties(&mut self, ui: &mut egui::Ui) {
        let Some(field_id) = self.field_tools.selected else {
            Text::new(text::SELECT_FIELD).show(ui);
            return;
        };
        let Some(prep) = self.prep.as_ref() else { return };
        let Some(field) = prep.fields().iter().find(|field| field.id == field_id).cloned() else {
            self.field_tools = FieldTools::default();
            return;
        };
        let who = assignee(field.recipient, prep.recipients()).to_owned();
        ui.separator();
        Text::new(format!("{} #{}: {} · {who} · p{}", text::POSITION, field.id, kind_label(field.kind), field.page))
            .role(craft_theme::TypeRole::Heading)
            .show(ui);
        if field.placement.is_none() {
            Text::new(text::NOT_PLACED).show(ui);
        }
        let mut delete = false;
        let mut clear = false;
        ui.horizontal_wrapped(|ui| {
            delete = Button::new(format!("{} #{}", text::DELETE, field.id)).show(ui).clicked();
            clear = Button::new(text::CLEAR).enabled(field.placement.is_some()).show(ui).clicked();
        });
        if delete {
            let _ = self.field_control(ui.ctx(), FieldCommand::Delete { field: field.id });
            return;
        }
        if clear {
            let _ = self.field_control(ui.ctx(), FieldCommand::Unplace { field: field.id });
            return;
        }
        let Some(prep) = self.prep.as_ref() else { return };
        let page = match prep.page_geometry(field.page) {
            Ok(page) => page,
            Err(error) => {
                Text::new(error.to_string()).show(ui);
                return;
            }
        };
        let (width, height) = page.display_size();
        let default = prep.field_rect(field.id).map(|rect| page.to_display(rect)).unwrap_or(DisplayRect {
            x: 0.0,
            y: 0.0,
            w: width.min(120.0),
            h: height.min(36.0),
        });
        let mut values = self.field_tools.buffer.unwrap_or([default.x, default.y, default.w, default.h]);
        let mut changed = false;
        for (index, (name, maximum)) in
            [(text::LEFT, width), (text::TOP, height), (text::WIDTH, width), (text::HEIGHT, height)].into_iter().enumerate()
        {
            ui.horizontal(|ui| {
                Text::new(name).show(ui);
                let response = ui.add(egui::DragValue::new(&mut values[index]).range(0.0..=maximum).speed(1.0));
                ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(name));
                if index == 0 && self.field_tools.focus_numeric {
                    response.request_focus();
                    self.field_tools.focus_numeric = false;
                }
                reveal_focus(ui, &response);
                changed |= response.changed();
            });
        }
        let place = Button::new(text::PLACE).show(ui).clicked();
        if changed || place {
            self.field_tools.buffer = Some(values);
            let display = DisplayRect { x: values[0], y: values[1], w: values[2], h: values[3] };
            if let Err(error) = self.apply_display(ui.ctx(), field.id, display, false) {
                self.status = error.to_string();
            }
        }
        Text::new(text::HELP).role(craft_theme::TypeRole::Caption).show(ui);
        Text::new(text::ASSUMED_SIZE).role(craft_theme::TypeRole::Caption).show(ui);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn bind_page_metadata(&mut self) {
        let Some(pane) = self.preview_pane.as_ref() else { return };
        let Some(metadata) = pane.page_metadata() else { return };
        let Some(prep) = self.prep.as_mut() else { return };
        for geometry in metadata.iter().flatten() {
            if let (Ok(page_number), Some(page)) =
                (u32::try_from(geometry.index + 1), PageBox::new(geometry.crop_box, geometry.rotation_degrees, f64::from(geometry.user_unit)))
            {
                let _ = prep.set_page_geometry(page_number, page);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn field_keyboard(&mut self, ui: &mut egui::Ui) {
        let Some(field) = self.field_tools.selected else { return };
        let id = egui::Id::unique(("sign-placed-field", field));
        let resize_focused = ui.ctx().memory(|memory| memory.has_focus(id.with("resize")));
        if !resize_focused && !ui.ctx().memory(|memory| memory.has_focus(id)) {
            return;
        }
        let Some(prep) = self.prep.as_ref() else { return };
        let Some(record) = prep.fields().iter().find(|record| record.id == field) else { return };
        let Ok(page) = prep.page_geometry(record.page) else { return };
        let Ok(rect) = prep.field_rect(field) else { return };
        let mut display = page.to_display(rect);
        let (delete, resize, dx, dy) = ui.input_mut(|input| {
            let arrows = |input: &mut egui::InputState, modifiers| {
                let dx =
                    i32::from(input.consume_key(modifiers, egui::Key::ArrowRight)) - i32::from(input.consume_key(modifiers, egui::Key::ArrowLeft));
                let dy = i32::from(input.consume_key(modifiers, egui::Key::ArrowDown)) - i32::from(input.consume_key(modifiers, egui::Key::ArrowUp));
                (dx, dy)
            };
            let (sx, sy) = arrows(input, egui::Modifiers::SHIFT);
            let (mx, my) = arrows(input, egui::Modifiers::NONE);
            let shifted = sx != 0 || sy != 0;
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::Delete),
                resize_focused || shifted,
                if shifted { sx } else { mx },
                if shifted { sy } else { my },
            )
        });
        if delete {
            let _ = self.field_control(ui.ctx(), FieldCommand::Delete { field });
            if let Some(surface) = self.preview_pane.as_ref().and_then(|pane| pane.surface()) {
                ui.ctx().memory_mut(|memory| memory.request_focus(surface.id));
            }
        } else if dx != 0 || dy != 0 {
            if resize {
                display.w += f64::from(dx);
                display.h += f64::from(dy);
                display = fit_min(display);
            } else {
                display.x += f64::from(dx);
                display.y += f64::from(dy);
            }
            if let Err(error) = self.apply_display(ui.ctx(), field, display, true) {
                self.status = error.to_string();
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn field_overlays(&mut self, ui: &mut egui::Ui, surface: crate::preview::pane::PageSurface) {
        if self.draft_choice || self.blocked.is_some() {
            return;
        }
        let Some(prep) = self.prep.as_ref() else { return };
        let Some(page) = PageBox::new(surface.geometry.crop_box, surface.geometry.rotation_degrees, f64::from(surface.geometry.user_unit)) else {
            return;
        };
        let (page_width, page_height) = page.display_size();
        let scale = egui::vec2(surface.rect.width() / page_width as f32, surface.rect.height() / page_height as f32);
        let rows: Vec<_> = prep
            .fields()
            .iter()
            .filter(|field| field.page as usize == surface.geometry.index + 1)
            .filter_map(|field| {
                prep.field_rect(field.id)
                    .ok()
                    .map(|rect| (field.id, field.kind, assignee(field.recipient, prep.recipients()).to_owned(), page.to_display(rect)))
            })
            .collect();
        let painter = ui.painter().with_clip_rect(surface.clip);
        let tokens = Env::of(ui).tokens.clone();
        let mut changed = None;
        let mut intercepted = false;
        let field_keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        for (id, kind, who, mut display) in rows {
            let rect = egui::Rect::from_min_size(
                surface.rect.min + egui::vec2(display.x as f32 * scale.x, display.y as f32 * scale.y),
                egui::vec2(display.w as f32 * scale.x, display.h as f32 * scale.y),
            );
            let visible = rect.intersect(surface.clip);
            if !visible.is_positive() {
                continue;
            }
            let selected = self.field_tools.selected == Some(id);
            let name = format!("{} #{id} · {who}", kind_label(kind));
            let response = ui.interact(visible, egui::Id::unique(("sign-placed-field", id)), egui::Sense::click_and_drag());
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &name));
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.clear_read_only();
                node.set_selected(selected);
                node.set_description(format!("Page {}, left {:.2} pt, top {:.2} pt, width {:.2} pt, height {:.2} pt. Editable field position; arrow keys move, Shift+arrow keys resize.",surface.geometry.index+1,display.x,display.y,display.w,display.h));
            });
            if response.clicked() || response.drag_started() {
                self.field_tools.select(id, false);
                ui.ctx().memory_mut(|memory| memory.request_focus_with_filter(response.id, field_keys));
                intercepted = true;
            }
            if response.has_focus() {
                ui.ctx().memory_mut(|memory| memory.request_focus_with_filter(response.id, field_keys));
            }
            let border = if selected || response.has_focus() {
                egui::Stroke::new(tokens.stroke.thin * 2.0, crate::theme::color(tokens.color.line.focus))
            } else {
                egui::Stroke::new(tokens.stroke.thin, crate::theme::color(tokens.color.line.control_edge))
            };
            painter.rect_filled(rect, 0.0, crate::theme::color(tokens.color.surface.panel));
            painter.rect_stroke(rect, 0.0, border, egui::StrokeKind::Inside);
            let galley = painter.layout(
                name,
                egui::FontId::proportional(tokens.typography.body.size),
                crate::theme::color(tokens.color.text.normal),
                rect.width(),
            );
            painter.with_clip_rect(visible).galley(rect.min, galley, crate::theme::color(tokens.color.text.normal));
            if response.dragged() {
                let delta = response.drag_delta();
                display.x += f64::from(delta.x / scale.x);
                display.y += f64::from(delta.y / scale.y);
                changed = Some((id, display));
                intercepted = true;
            }
            if selected {
                let size = (tokens.size.button * 0.5).max(24.0);
                let handle = egui::Rect::from_center_size(rect.max, egui::vec2(size, size)).intersect(surface.clip);
                let resize = ui.interact(handle, response.id.with("resize"), egui::Sense::drag());
                resize.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Resize {} #{id} · {who}", kind_label(kind))));
                painter.rect_stroke(handle, 0.0, border, egui::StrokeKind::Inside);
                if resize.has_focus() || resize.drag_started() {
                    ui.ctx().memory_mut(|memory| memory.request_focus_with_filter(resize.id, field_keys));
                }
                if resize.dragged() {
                    let delta = resize.drag_delta();
                    display.w += f64::from(delta.x / scale.x);
                    display.h += f64::from(delta.y / scale.y);
                    changed = Some((id, fit_min(display)));
                    intercepted = true;
                }
            }
        }
        if let Some((field, display)) = changed {
            if let Err(error) = self.apply_display(ui.ctx(), field, display, true) {
                self.status = error.to_string();
            }
        } else if !intercepted && let Some(field) = self.field_tools.selected {
            let unplaced = self
                .prep
                .as_ref()
                .and_then(|prep| prep.fields().iter().find(|record| record.id == field))
                .is_some_and(|record| record.placement.is_none() && record.page as usize == surface.geometry.index + 1);
            if unplaced
                && let Some(position) = ui.input(|input| input.pointer.primary_clicked().then(|| input.pointer.interact_pos()).flatten())
                && surface.rect.contains(position)
                && surface.clip.contains(position)
            {
                let display = DisplayRect {
                    x: f64::from((position.x - surface.rect.min.x) / scale.x),
                    y: f64::from((position.y - surface.rect.min.y) / scale.y),
                    w: page_width.min(120.0),
                    h: page_height.min(36.0),
                };
                let _ = self.apply_display(ui.ctx(), field, display, true);
            }
        }
    }
}
