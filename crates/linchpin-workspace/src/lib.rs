//! The native Unified workspace. Products supply pane contents, actions and task state.

pub mod preferences;
pub mod responsive;

use craft_theme::TypeRole;
use craft_ui_shell::{
    buttons::{Button, IconButton},
    choice::{Segmented, SegmentedLayout},
    contract::{Bind, Entry, Props, Show, Sizing},
    display::{Elide, Shade, Text},
    primitives::IconSpec,
    runtime::{
        access,
        env::{Env, Word},
    },
};
use egui::{Context, Id, Ui};
use linchpin_theme::color;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    End,
}

#[derive(Clone, Copy)]
enum Panel {
    Expanded,
    Rail,
}

/// Logical views supplied by a product. Rails and panes can coexist, as in Sign.
#[derive(Clone, Copy)]
pub enum Region {
    Rail(Side),
    Pane(Side),
    Center,
}

/// Placement of Start and End content for this frame.
pub struct Layout {
    pub rails: [bool; 2],
    pub panes: [bool; 2],
    pub supporting_center: bool,
}

/// Shared Unified proportions resolved against the host's current text and control scale.
#[derive(Clone, Copy)]
pub struct Shell {
    pub start_width: f32,
    pub end_width: f32,
    pub rail_width: f32,
    pub header_height: f32,
    pub body_padding: egui::Vec2,
    primary_min: f32,
}

impl Shell {
    pub fn of(ui: &Ui) -> Self {
        let tokens = &Env::of(ui).tokens;
        let body = tokens.typography.body.size;
        Self {
            start_width: preferred_widths(ui.ctx())[0].map_or(tokens.size.dock.column, |width| width * body),
            end_width: preferred_widths(ui.ctx())[1].map_or(tokens.size.dock.column, |width| width * body),
            rail_width: tokens.size.rail.width,
            header_height: tokens.size.panel_header,
            body_padding: egui::vec2(tokens.space.pad.regular, tokens.space.gap.section),
            primary_min: body * 24.0,
        }
    }

    /// Small windows use one surface, reserving no permanent side rails. The threshold
    /// follows text and control geometry, independently of preferred desktop pane widths.
    pub fn is_mobile(self, ui: &Ui) -> bool {
        ui.available_width() < self.primary_min + self.rail_width * 2.0
    }

    /// Draw one mobile surface above the already-reserved destination bar.
    pub fn show_mobile(self, ui: &mut Ui, surface: responsive::Surface, body: impl FnOnce(&mut Ui)) {
        Self::center(ui, surface != responsive::Surface::Workspace, body);
    }

    pub fn fits_start(self, ui: &Ui) -> bool {
        ui.available_width() >= self.start_width + self.primary_min
    }

    pub fn fits_both(self, ui: &Ui, extra_rails: usize) -> bool {
        ui.available_width() >= self.start_width + self.end_width + self.rail_width * extra_rails as f32 + self.primary_min
    }

    /// Lay out the same rails, panes and center in every native consumer.
    pub fn show(self, ui: &mut Ui, namespace: &'static str, layout: Layout, mut body: impl FnMut(&mut Ui, Region)) {
        for (index, side) in [Side::Start, Side::End].into_iter().enumerate() {
            if layout.rails[index] {
                self.side(ui, Id::unique((namespace, "rail", index)), side, Panel::Rail, |ui| body(ui, Region::Rail(side)));
            }
        }
        for (index, side) in [Side::Start, Side::End].into_iter().enumerate() {
            if layout.panes[index] {
                self.side(ui, Id::unique((namespace, "pane", index)), side, Panel::Expanded, |ui| body(ui, Region::Pane(side)));
            }
        }
        Self::center(ui, layout.supporting_center, |ui| body(ui, Region::Center));
    }

    /// Place a supporting pane or rail against the workspace's logical Start or End.
    fn side(self, ui: &mut Ui, id: Id, side: Side, panel: Panel, body: impl FnOnce(&mut Ui)) {
        let tokens = &Env::of(ui).tokens;
        let panel_fill = color(tokens.color.surface.panel);
        let width = match (panel, side) {
            (Panel::Rail, _) => self.rail_width,
            (Panel::Expanded, Side::Start) => self.start_width,
            (Panel::Expanded, Side::End) => self.end_width,
        };
        let rtl = Env::of(ui).direction.is_rtl();
        let panel_builder = if (side == Side::Start) != rtl { egui::Panel::left(id) } else { egui::Panel::right(id) };
        let margin = match panel {
            Panel::Rail => rail_inset(tokens.size.rail.width, tokens.size.control.md).round() as i8,
            Panel::Expanded => 0,
        };
        let expanded = matches!(panel, Panel::Expanded);
        let minimum = tokens.typography.body.size * 12.0;
        let maximum = (ui.available_width() - self.primary_min).max(minimum).min(tokens.typography.body.size * 80.0);
        let width = width.clamp(minimum.min(width), maximum);
        let requested = id.with("preferred-width");
        let changed = ui.ctx().data_mut(|data| {
            let before = data.get_temp::<f32>(requested);
            data.insert_temp(requested, width);
            before != Some(width)
        });
        if changed && expanded {
            let rect = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(width, ui.available_height()));
            let panel_id = ui.scope_id().with(id);
            ui.ctx().data_mut(|data| data.insert_persisted(panel_id, egui::containers::panel::PanelState { outer_rect: rect }));
        }
        let builder = panel_builder.frame(egui::Frame::new().fill(panel_fill).inner_margin(margin));
        let builder = if expanded {
            builder.resizable(true).default_size(width).size_range(minimum..=maximum)
        } else {
            builder.resizable(false).exact_size(self.rail_width)
        };
        let response = builder.show(ui, body);
        if expanded && ui.ctx().input(|input| input.pointer.any_down()) && (response.response.rect.width() - width).abs() > 0.5 {
            let mut widths = preferred_widths(ui.ctx());
            widths[usize::from(side == Side::End)] = Some(response.response.rect.width() / tokens.typography.body.size);
            set_preferred_widths(ui.ctx(), widths);
        }
    }

    /// Use the center for the primary work, or for one pane when the available width is constrained.
    fn center(ui: &mut Ui, supporting: bool, body: impl FnOnce(&mut Ui)) {
        let tokens = &Env::of(ui).tokens;
        let surface = if supporting { tokens.color.surface.panel } else { tokens.color.surface.canvas };
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(color(surface))).show(ui, body);
    }
}

/// Standard controls and divider for a pane header. The product supplies its title or return action.
pub fn pane_header(ui: &mut Ui, leading: impl FnOnce(&mut Ui), trailing: impl FnOnce(&mut Ui)) {
    pane_header_rect(ui, leading, trailing);
}

/// Start pane header: the Linchpin app name, with the product's trailing controls.
pub fn start_header(ui: &mut Ui, app: &'static str, trailing: impl FnOnce(&mut Ui)) -> egui::Rect {
    pane_header_rect(
        ui,
        |ui| {
            let title = Text::new(Word::plain("Linchpin")).role(TypeRole::Title).show(ui);
            let label = format!("{} {}", translated(ui, "Linchpin"), translated(ui, app));
            ui.ctx().accesskit_node_builder(title.id, |node| {
                node.set_role(egui::accesskit::Role::Heading);
                node.set_label(label);
            });
            Text::new(Word::plain(app)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        },
        trailing,
    )
}

/// Start pane footer: the signed-in account (only when signed in) and a Settings menu holding the
/// product's settings followed by the pane layout controls.
pub fn start_footer(ui: &mut Ui, account: Option<&str>, settings: impl FnOnce(&mut Ui)) -> egui::Rect {
    start_footer_inner(ui, account, settings, None)
}

/// Start footer with an account menu supplied by the app.
pub fn start_footer_with_profile(ui: &mut Ui, account: &str, profile: impl FnOnce(&mut Ui)) -> egui::Rect {
    static PROFILE_ICONS: craft_ui_shell::primitives::AppIcons =
        craft_ui_shell::primitives::AppIcons::new("linchpin-workspace", None, &[("linchpin_profile", include_bytes!("../icons/profile.svg"))]);
    craft_ui_shell::primitives::register_app_icons(&PROFILE_ICONS);
    start_footer_inner(ui, Some(account), |_| {}, Some(Box::new(profile)))
}

fn start_footer_inner<'a>(
    ui: &mut Ui,
    account: Option<&str>,
    settings: impl FnOnce(&mut Ui),
    profile: Option<Box<dyn FnOnce(&mut Ui) + 'a>>,
) -> egui::Rect {
    let tokens = &Env::of(ui).tokens;
    let padding = egui::Margin::symmetric(tokens.space.pad.regular.round() as i8, tokens.space.gap.section.round() as i8);
    let footer = egui::Panel::bottom(Id::unique("linchpin-start-footer")).show(ui, |ui| {
        egui::Frame::new().inner_margin(padding).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(account) = account {
                let line = format!("{} {account}", translated(ui, "Signed in as"));
                if let Some(profile) = profile {
                    let button = Button::new(Word::plain("Profile"))
                        .icon(icon("linchpin_profile"))
                        .variant(craft_theme::Variant::GHOST)
                        .size(craft_theme::ControlSize::Sm)
                        .popup(craft_ui_shell::contract::PopupKind::Menu)
                        .show(ui);
                    let popup = egui::Popup::menu(&button.response);
                    let return_focus = popup.is_open() && ui.input(|input| input.key_pressed(egui::Key::Escape));
                    popup.show(|ui| {
                        Text::new(line).shade(Shade::Muted).elide(Elide::End).show(ui);
                        profile(ui);
                    });
                    if return_focus {
                        button.response.request_focus();
                    }
                } else {
                    Text::new(line).shade(Shade::Muted).elide(Elide::End).show(ui);
                }
            }
            let button = Button::new(Word::plain("Settings"))
                .icon(icon("settings"))
                .variant(craft_theme::Variant::GHOST)
                .size(craft_theme::ControlSize::Sm)
                .popup(craft_ui_shell::contract::PopupKind::Menu)
                .show(ui);
            let popup = egui::Popup::menu(&button.response);
            let return_focus = popup.is_open() && ui.input(|input| input.key_pressed(egui::Key::Escape));
            popup.show(|ui| {
                settings(ui);
                layout_menu(ui);
            });
            if return_focus {
                button.response.request_focus();
            }
        });
    });
    footer.response.rect
}

/// Centre header: title and state at logical Start, actions at logical End.
pub fn centre_header(ui: &mut Ui, title: &str, state: Option<&str>, actions: impl FnOnce(&mut Ui)) -> egui::Rect {
    centre_header_impl(ui, title, state, None, actions)
}

/// Centre header with a keyboard focus target for task navigation.
pub fn task_header(ui: &mut Ui, title: &'static str, state: &'static str, focus: bool, actions: impl FnOnce(&mut Ui)) -> egui::Rect {
    let title = translated(ui, title);
    let state = translated(ui, state);
    centre_header_impl(ui, &title, Some(&state), Some(focus), actions)
}

fn centre_header_impl(ui: &mut Ui, title: &str, state: Option<&str>, focus: Option<bool>, actions: impl FnOnce(&mut Ui)) -> egui::Rect {
    let tokens = &Env::of(ui).tokens;
    let (header, vertical) = header_geometry(ui);
    let padding = egui::Margin::symmetric(tokens.space.pad.regular.round() as i8, vertical);
    let fill = color(tokens.color.surface.raised);
    let head = egui::Frame::new().fill(fill).inner_margin(padding).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.set_min_height(header - f32::from(vertical) * 2.0);
        let title = |ui: &mut Ui| {
            let align = if Env::of(ui).direction.is_rtl() { egui::Align::Max } else { egui::Align::Min };
            ui.with_layout(egui::Layout::top_down(align), |ui| {
                ui.spacing_mut().item_spacing.y = tokens.space.gap.tight;
                if let Some(focus) = focus {
                    let heading = ui.add(
                        egui::Label::new(egui::RichText::new(title).size(tokens.typography.title.size).strong())
                            .truncate()
                            .sense(egui::Sense::focusable_noninteractive()),
                    );
                    ui.ctx().accesskit_node_builder(heading.id, |node| {
                        node.set_role(egui::accesskit::Role::Heading);
                        node.set_label(title);
                        node.set_level(1);
                    });
                    if focus {
                        heading.request_focus();
                        heading.scroll_to_me(None);
                    }
                    if heading.has_focus() {
                        ui.painter().rect_stroke(
                            heading.rect,
                            tokens.shape.radius.window,
                            egui::Stroke::new(tokens.stroke.focus, color(tokens.color.line.focus)),
                            egui::StrokeKind::Inside,
                        );
                    }
                } else {
                    Text::new(title.to_owned()).role(TypeRole::Heading).elide(Elide::Middle).show(ui);
                }
                if let Some(state) = state {
                    let status = Text::new(state.to_owned()).role(TypeRole::Caption).shade(Shade::Muted).elide(Elide::End).show(ui);
                    ui.ctx().accesskit_node_builder(status.id, |node| {
                        node.set_live(egui::accesskit::Live::Polite);
                    });
                }
            });
        };
        let sides = egui::containers::Sides::new().height(header - f32::from(vertical) * 2.0).truncate();
        if Env::of(ui).direction.is_rtl() {
            sides.shrink_right().show(ui, actions, title);
        } else {
            sides.shrink_left().show(ui, title, actions);
        }
    });
    let tokens = &Env::of(ui).tokens;
    ui.painter().hline(
        head.response.rect.x_range(),
        head.response.rect.bottom(),
        egui::Stroke::new(tokens.stroke.thin, color(tokens.color.line.divider)),
    );
    head.response.rect
}

/// Primary call to action for the centre header. Returns true when clicked.
pub fn primary_action(ui: &mut Ui, label: &'static str, enabled: bool) -> bool {
    Button::new(Word::plain(label)).variant(craft_theme::Variant::PRIMARY).size(craft_theme::ControlSize::Sm).enabled(enabled).show(ui).clicked()
}

/// Secondary call to action beside the primary one. Returns true when clicked.
pub fn secondary_action(ui: &mut Ui, label: &'static str, enabled: bool) -> bool {
    Button::new(Word::plain(label)).variant(craft_theme::Variant::GHOST).size(craft_theme::ControlSize::Sm).enabled(enabled).show(ui).clicked()
}

fn pane_header_rect(ui: &mut Ui, leading: impl FnOnce(&mut Ui), trailing: impl FnOnce(&mut Ui)) -> egui::Rect {
    let tokens = &Env::of(ui).tokens;
    let control = tokens.size.control.md;
    let (header, vertical) = header_geometry(ui);
    let horizontal =
        if ui.available_width() <= tokens.size.rail.width { rail_inset(tokens.size.rail.width, control) } else { tokens.space.pad.regular }.round()
            as i8;
    let head = egui::Frame::new().inner_margin(egui::Margin::symmetric(horizontal, vertical)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.set_min_height(header - f32::from(vertical) * 2.0);
        ui.horizontal(|ui| {
            leading(ui);
            let height = control;
            let trailing_layout = if Env::of(ui).direction.is_rtl() {
                egui::Layout::left_to_right(egui::Align::Center)
            } else {
                egui::Layout::right_to_left(egui::Align::Center)
            };
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), height), trailing_layout, trailing);
        });
    });
    let tokens = &Env::of(ui).tokens;
    ui.painter().hline(
        head.response.rect.x_range(),
        head.response.rect.bottom(),
        egui::Stroke::new(tokens.stroke.thin, color(tokens.color.line.divider)),
    );
    head.response.rect
}

// Reserve the two-line identity before rounding padding, so every header keeps one divider.
fn header_geometry(ui: &Ui) -> (f32, i8) {
    let tokens = &Env::of(ui).tokens;
    let content = tokens.size.control.md.max(tokens.typography.heading.line_height + tokens.typography.caption.line_height + tokens.space.gap.tight);
    let header = tokens.size.panel_header.max(content);
    (header, rail_inset(header, content).floor() as i8)
}

fn rail_inset(width: f32, control: f32) -> f32 {
    ((width - control) / 2.0).max(0.0)
}

/// Inset pane content and keep its widget state when it moves into the center.
pub fn pane_body(ui: &mut Ui, id: &'static str, body: impl FnOnce(&mut Ui)) {
    let padding = Shell::of(ui).body_padding.x;
    ui.scope_builder(egui::UiBuilder::new().scope_id(Id::unique(id)), |ui| {
        egui::Frame::new().inner_margin(padding).show(ui, body);
    });
}

pub fn pane_title(ui: &mut Ui, title: &'static str) {
    Text::new(Word::plain(title)).role(TypeRole::Heading).show(ui);
}

/// The matching icon-only Start and End strip, with the active indicator and Craft keyboard handling.
pub fn strip(ui: &mut Ui, name: &'static str, selected: &mut usize, choices: [(&'static str, &'static str); 2]) {
    destination_strip(ui, name, selected, choices, false);
}

/// Compact icon destinations for mobile panes, using the same Craft radio/keyboard behavior.
pub fn compact_strip(ui: &mut Ui, name: &'static str, selected: &mut usize, choices: [(&'static str, &'static str); 2]) {
    destination_strip(ui, name, selected, choices, true);
}

fn destination_strip(ui: &mut Ui, name: &'static str, selected: &mut usize, choices: [(&'static str, &'static str); 2], compact: bool) {
    let entries =
        [Entry::new(0, Word::plain(choices[0].0)).icon(icon(choices[0].1)), Entry::new(1, Word::plain(choices[1].0)).icon(icon(choices[1].1))];
    let before = *selected;
    let strip = Segmented::new(Word::plain(name), Bind::bound(selected), &entries).layout(SegmentedLayout::Row);
    let out = if compact { strip.size(craft_theme::ControlSize::Sm).show(ui) } else { strip.sizing(Sizing::FillWidth).show(ui) };
    let rect = out.response.rect;
    let width = rect.width() / 2.0;
    let rtl = Env::of(ui).direction.is_rtl();
    let Some(entry) = entries.get(*selected) else { return };
    let index = if rtl { entries.len() - 1 - *selected } else { *selected };
    let start = rect.left() + width * index as f32;
    let tokens = &Env::of(ui).tokens;
    ui.painter().hline(start..=start + width, rect.bottom(), egui::Stroke::new(tokens.stroke.focus, color(tokens.color.accent.solid)));
    if before != *selected {
        access::announce(ui.ctx(), entry.label().resolved(&Env::of(ui).words).as_str(), access::Politeness::Polite);
    }
}

/// Icon-only pane identity, retaining a translated accessible name and tooltip.
pub fn pane_icon(ui: &mut Ui, title: &'static str, glyph: &'static str) {
    craft_ui_shell::display::Icon::new(icon(glyph)).label(Word::plain(title)).show(ui);
}

pub fn icon(glyph: &'static str) -> IconSpec<'static> {
    IconSpec::svg(Cow::Borrowed(glyph).into())
}

/// Keep focus with the collapse or expand control even when the pane moves.
pub fn pane_toggle(
    ui: &mut Ui,
    id: Id,
    side: Side,
    label: &'static str,
    expanded: bool,
    restore_focus: bool,
    icon_override: Option<&'static str>,
) -> bool {
    let rtl = Env::of(ui).direction.is_rtl();
    let left = (expanded == (side == Side::Start)) != rtl;
    let glyph = icon_override.unwrap_or(if left { "chevron_left" } else { "chevron_right" });
    let button = IconButton::new(icon(glyph)).label(Word::plain(label)).tooltip(Word::plain(label)).id(id).expanded(expanded).show(ui);
    if restore_focus || button.clicked() {
        button.request_focus();
    }
    if button.clicked() {
        ui.ctx().request_repaint();
        return true;
    }
    false
}

/// Tell the product whether it needs to restore focus when this pane changes placement.
pub fn contains_focus(ctx: &Context, mark: &egui::PassMark) -> bool {
    let host = ctx.memory(|memory| memory.focused());
    let craft = craft_ui_shell::runtime::focus::focused_rec(ctx).map(|focus| focus.stop.root);
    ctx.pass_records_since(mark).widgets().iter().any(|widget| Some(widget.id) == host || Some(widget.id) == craft)
}

/// Text-relative widths belong to the current app/task presentation, not its document.
pub fn preferred_widths(ctx: &Context) -> [Option<f32>; 2] {
    ctx.data(|data| data.get_temp(Id::unique("linchpin-pane-widths"))).unwrap_or([None, None])
}

pub fn set_preferred_widths(ctx: &Context, widths: [Option<f32>; 2]) {
    let widths = widths.map(|width| width.filter(|value| value.is_finite() && (12.0..=80.0).contains(value)));
    ctx.data_mut(|data| data.insert_temp(Id::unique("linchpin-pane-widths"), widths));
}

fn translated(ui: &Ui, text: &'static str) -> String {
    craft_ui_shell::runtime::env::Label::from(Word::plain(text)).resolved(&Env::of(ui).words).as_str().to_owned()
}

/// Reachable without dragging. Native controls edit only presentation widths.
pub fn layout_controls(ui: &mut Ui) {
    ui.menu_button(translated(ui, "Layout"), layout_menu);
}

fn layout_menu(ui: &mut Ui) {
    {
        let tokens = &Env::of(ui).tokens;
        let mut widths = preferred_widths(ui.ctx());
        for (index, label) in ["Start pane width", "End pane width"].into_iter().enumerate() {
            let mut width = widths[index].unwrap_or(tokens.size.dock.column / tokens.typography.body.size);
            let body = f64::from(tokens.typography.body.size);
            if ui
                .add(
                    egui::Slider::new(&mut width, 12.0..=40.0)
                        .text(translated(ui, label))
                        .custom_formatter(move |value, _| format!("{:.0} px", value * body)),
                )
                .changed()
            {
                widths[index] = Some(width);
                set_preferred_widths(ui.ctx(), widths);
            }
        }
        if ui.button(translated(ui, "Reset pane widths")).clicked() {
            set_preferred_widths(ui.ctx(), [None, None]);
        }
        Text::new(Word::plain(linchpin_theme::LinchpinTheme::interface_font())).role(TypeRole::Caption).show(ui);
    }
}
