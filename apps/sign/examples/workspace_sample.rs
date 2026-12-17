//! Native phase 2 layout/theme specimen. Synthetic UI state only; no document or service.
//! The Unified reference supplies pane anatomy; destinations here are working sample views.
mod support;

use craft_theme::{Contrast, ControlSize, Mode, TypeRole, Variant};
use craft_ui_shell::{
    buttons::{Button, IconButton},
    choice::Segmented,
    contract::{Bind, Entry, Props as _, Show as _, Sizing},
    display::{Shade, Text},
    primitives::IconSpec,
    runtime::{
        access::{Politeness, announce},
        env::Env,
        frame::FrameInput,
    },
    text::TextField,
};
use linchpin_sign::theme::{LinchpinTheme, WorkspaceMetrics, color};
use serde_json::json;
use std::{borrow::Cow, path::PathBuf, sync::Arc};

fn icon(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(Cow::Borrowed(name).into())
}

struct Sample {
    theme: LinchpinTheme,
    mode: Option<Mode>,
    contrast: Option<Contrast>,
    open: [bool; 2],
    selected: [u8; 2],
    name: String,
    note: String,
    narrow: bool,
    restore: Option<usize>,
    focused_side: Option<usize>,
    status: String,
}

impl Sample {
    fn panel(&mut self, ui: &mut egui::Ui, side: usize) {
        let metrics = WorkspaceMetrics::of(ui);
        let title = if side == 0 { "Workspace" } else { "Sample properties" };
        let action = match (side, self.open[side]) {
            (0, true) => "Collapse workspace",
            (0, false) => "Expand workspace",
            (_, true) => "Collapse properties",
            (_, false) => "Expand properties",
        };
        let head = egui::Frame::new().inner_margin(egui::Margin::symmetric(if self.open[side] { 12 } else { 2 }, 6)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(metrics.panel_header_height - 12.0);
            ui.horizontal(|ui| {
                if self.open[side] {
                    Text::new(title).role(TypeRole::Heading).show(ui);
                }
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), metrics.panel_header_height - 12.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let glyph = if self.open[side] == (side == 0) { "chevron_left" } else { "chevron_right" };
                        let out = IconButton::new(icon(glyph))
                            .label(action)
                            .tooltip(action)
                            .id(egui::Id::unique(("sample-toggle", side)))
                            .expanded(self.open[side])
                            .show(ui);
                        if self.restore == Some(side) {
                            out.request_focus();
                            self.restore = None;
                        }
                        if out.clicked() {
                            self.open[side] = !self.open[side];
                            if self.narrow && self.open[side] {
                                self.open[1 - side] = false;
                            }
                            out.request_focus();
                            self.status = format!("{title} {}", if self.open[side] { "expanded" } else { "collapsed" });
                            announce(ui.ctx(), self.status.clone(), Politeness::Polite);
                        }
                    },
                );
            });
        });
        ui.painter().hline(
            head.response.rect.x_range(),
            head.response.rect.bottom(),
            egui::Stroke::new(Env::of(ui).tokens.stroke.thin, color(Env::of(ui).tokens.color.line.divider)),
        );
        if !self.open[side] {
            return;
        }
        egui::Frame::new().inner_margin(metrics.body_padding.x).show(ui, |ui| {
            let entries = if side == 0 {
                vec![Entry::new(0, "Workspace layout").icon(icon("layout_grid")), Entry::new(1, "Button gallery").icon(icon("adjustments")), Entry::new(2, "Focus guide").icon(icon("keyboard"))]
            } else {
                vec![Entry::new(0, "Fields").icon(icon("pencil")), Entry::new(1, "Status").icon(icon("info"))]
            };
            let before = self.selected[side];
            let strip = Segmented::new(if side == 0 { "Workspace views" } else { "Property views" }, Bind::bound(&mut self.selected[side]), &entries)
                .size(ControlSize::Md).sizing(Sizing::FillWidth).show(ui);
            // Existing Craft segmented navigation supplies named exclusive choices, one Tab stop
            // and arrow/Home/End navigation. The underline reinforces selection independently of focus.
            let rect = strip.response.rect;
            let width = rect.width() / entries.len() as f32;
            let start = rect.left() + width * f32::from(self.selected[side]);
            ui.painter().hline(start..=start+width, rect.bottom(), egui::Stroke::new(2.0, color(Env::of(ui).tokens.color.accent.solid)));
            if before != self.selected[side] {
                self.status = format!("{} selected", entries[usize::from(self.selected[side])].label().as_str());
                announce(ui.ctx(), self.status.clone(), Politeness::Polite);
            }
            ui.add_space(metrics.body_padding.y);
            egui::ScrollArea::vertical().id_salt(("sample-panel-body", side)).show(ui, |ui| {
                match (side, self.selected[side]) {
                    (0, 0) => {
                        Text::new("Workspace layout").role(TypeRole::Heading).show(ui);
                        Text::new("Two supporting panes retain their inputs when collapsed. The primary task surface belongs to the consuming app.").show(ui);
                    }
                    (0, 1) => {
                        Text::new("Button gallery").role(TypeRole::Heading).show(ui);
                        for (label, variant, enabled) in [
                            ("Primary action", Variant::PRIMARY, true),
                            ("Secondary action", Variant::SECONDARY, true),
                            ("Quiet action", Variant::GHOST, true),
                            ("Destructive action", Variant::DANGER, true),
                            ("Unavailable action", Variant::PRIMARY, false),
                        ] {
                            let response = Button::new(label).variant(variant).enabled(enabled).show(ui);
                            if response.response.gained_focus() { response.response.scroll_to_me(None); }
                            if response.clicked() {
                                self.status = format!("{label} sample activated");
                                announce(ui.ctx(), self.status.clone(), Politeness::Polite);
                            }
                        }
                    }
                    (0, _) => {
                        Text::new("Keyboard navigation").role(TypeRole::Heading).show(ui);
                        Text::new("Tab reaches each strip. Arrow keys, Home and End move focus; Enter or Space selects. Collapse and expand preserve field input.").show(ui);
                    }
                    (_, 0) => {
                        Text::new("Sample fields").role(TypeRole::Heading).show(ui);
                        Text::new("Sample name").role(TypeRole::Caption).show(ui);
                        TextField::new("Sample name", Bind::bound(&mut self.name)).sizing(Sizing::FillWidth).show(ui);
                        Text::new("Sample note").role(TypeRole::Caption).show(ui);
                        let note = ui.add(egui::TextEdit::multiline(&mut self.note).desired_width(f32::INFINITY).desired_rows(3));
                        ui.ctx().accesskit_node_builder(note.id, |node| node.set_label("Sample note"));
                        if note.gained_focus() { note.scroll_to_me(None); }
                    }
                    _ => {
                        Text::new("Sample status").role(TypeRole::Heading).show(ui);
                        Text::new(self.status.clone()).show(ui);
                    }
                }
            });
        });
    }
}

impl eframe::App for Sample {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        let mut root = self.theme.root_env(ctx);
        if let Some(mode) = self.mode {
            root.mode = mode.into();
        }
        if let Some(contrast) = self.contrast {
            root.contrast = if contrast == Contrast::High { craft_theme::ContrastChoice::High } else { craft_theme::ContrastChoice::Standard };
        }
        craft_ui_shell::shell::embed::before_input(ctx, |_| FrameInput::new(root));
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        craft_ui_shell::shell::embed::before_ui(ui.ctx(), frame);
        LinchpinTheme::apply_egui(ui);
        let ctx = ui.ctx().clone();
        let metrics = WorkspaceMetrics::of(ui);
        let narrow = ui.available_width() < metrics.request_width + metrics.tools_width + 300.0;
        if narrow && !self.narrow {
            self.open = [false, false];
            self.restore = self.focused_side;
            announce(&ctx, "Supporting panes collapsed for the available space", Politeness::Polite);
        }
        self.narrow = narrow;
        self.focused_side = None;
        egui::Panel::bottom("sample-status").show(ui, |ui| {
            Text::new(self.status.clone()).role(TypeRole::Caption).show(ui);
        });
        let start_mark = ctx.pass_mark();
        egui::Panel::left("sample-start")
            .frame(egui::Frame::new().fill(color(Env::of(ui).tokens.color.surface.panel)))
            .exact_size(if self.open[0] { metrics.request_width } else { metrics.rail_width })
            .resizable(false)
            .show(ui, |ui| self.panel(ui, 0));
        if ctx.memory(|m| m.focused()).is_some_and(|id| ctx.pass_records_since(&start_mark).widgets().iter().any(|w| w.id == id)) {
            self.focused_side = Some(0);
        }
        let end_mark = ctx.pass_mark();
        egui::Panel::right("sample-end")
            .frame(egui::Frame::new().fill(color(Env::of(ui).tokens.color.surface.panel)))
            .exact_size(if self.open[1] { metrics.tools_width } else { metrics.rail_width })
            .resizable(false)
            .show(ui, |ui| self.panel(ui, 1));
        if ctx.memory(|m| m.focused()).is_some_and(|id| ctx.pass_records_since(&end_mark).widgets().iter().any(|w| w.id == id)) {
            self.focused_side = Some(1);
        }
        let tokens = Env::of(ui).tokens.clone();
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(color(tokens.color.surface.canvas))).show(ui, |ui| {
            egui::Frame::new().fill(color(tokens.color.surface.background)).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                Text::new("Linchpin workspace").role(TypeRole::Title).show(ui);
            });
            egui::Frame::new().inner_margin(24).show(ui, |ui| {
                Text::new("Theme preview only. No document or service action.").shade(Shade::Muted).show(ui);
            });
        });
        support::metadata(
            &ctx,
            json!({"open":self.open,"selected":self.selected,"sample_name":self.name,"sample_note":self.note,
            "status":self.status,"system":format!("{:?}",craft_ui_shell::runtime::env::system_appearance(&ctx)),
            "system_text_scale":craft_ui_shell::runtime::env::system_text_scale(&ctx)}),
        );
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let (mut mode, mut contrast, mut evidence) = (None, None, None);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--light") => mode = Some(Mode::Light),
            Some("--dark") => mode = Some(Mode::Dark),
            Some("--high-contrast") => contrast = Some(Contrast::High),
            Some("--evidence") => evidence = Some(PathBuf::from(args.next().ok_or("--evidence requires a path")?)),
            _ => return Err("Usage: workspace_sample [--light|--dark] [--high-contrast] [--evidence PATH]".into()),
        }
    }
    let theme = LinchpinTheme::load().map_err(|e| e.to_string())?;
    eframe::run_native(
        "Linchpin workspace sample",
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 1000.0]), ..Default::default() },
        Box::new(move |cc| {
            let repaint = cc.egui_ctx.clone();
            let system = craft_ui_shell::runtime::env::SystemReader::start(move || repaint.request_repaint());
            craft_ui_shell::install(
                &cc.egui_ctx,
                craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), Arc::new(craft_window::system::NoWindows)).system(system),
            )?;
            LinchpinTheme::install_fonts(&cc.egui_ctx);
            cc.egui_ctx.enable_accesskit();
            if let Some(path) = evidence {
                support::install(&cc.egui_ctx, path);
            }
            Ok(Box::new(Sample {
                theme,
                mode,
                contrast,
                open: [true, true],
                selected: [0, 0],
                name: String::new(),
                note: String::new(),
                narrow: false,
                restore: None,
                focused_side: None,
                status: "Theme specimen ready".to_owned(),
            }))
        }),
    )?;
    Ok(())
}
