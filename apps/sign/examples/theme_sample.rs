//! Native sample of the approved Linchpin theme using existing Craft controls and the retained
//! egui host adapter. No document is opened and no network or provider action exists here.
//! Usage: theme_sample [--light|--dark] [--high-contrast] [--evidence JSON_PATH]
mod support;

use craft_theme::{Contrast, Mode, TypeRole, Variant};
use craft_ui_shell::buttons::Button;
use craft_ui_shell::contract::{Bind, Props as _, Show as _};
use craft_ui_shell::display::{Shade, Text};
use craft_ui_shell::notices::Notice;
use craft_ui_shell::runtime::{env::RootEnv, focus::FocusRequest, frame::FrameInput};
use craft_ui_shell::text::TextField;
use linchpin_sign::theme::{LinchpinTheme, WorkspaceMetrics, color};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};

struct Sample {
    theme: LinchpinTheme,
    mode: Option<Mode>,
    contrast: Option<Contrast>,
    name: String,
    focus: bool,
    status: String,
    viewport_size: egui::Vec2,
}
impl Sample {
    fn root(&self, ctx: &egui::Context) -> RootEnv {
        let mut root = self.theme.root_env(ctx);
        if let Some(mode) = self.mode {
            root.mode = mode.into();
        }
        if let Some(contrast) = self.contrast {
            root.contrast = match contrast {
                Contrast::Standard => craft_theme::ContrastChoice::Standard,
                Contrast::High => craft_theme::ContrastChoice::High,
            };
        }
        root
    }
}
impl eframe::App for Sample {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        craft_ui_shell::shell::embed::before_input(ctx, |_| FrameInput::new(self.root(ctx)));
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        craft_ui_shell::shell::embed::before_ui(ui.ctx(), frame);
        LinchpinTheme::apply_egui(ui);
        let ctx = ui.ctx().clone();
        let viewport_changed = self.viewport_size != ctx.content_rect().size();
        self.viewport_size = ctx.content_rect().size();
        let tokens = Arc::clone(&craft_ui_shell::runtime::env::Env::of(ui).tokens);
        let metrics = WorkspaceMetrics::of(ui);
        egui::CentralPanel::default_margins()
            .frame(egui::Frame::new().fill(color(tokens.color.surface.background)).inner_margin(metrics.body_padding.x))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("theme-sample-body").show(ui, |ui| {
                    Text::new("LinchpinSign").role(TypeRole::Display).show(ui);
                    Text::new("Native theme and control sample").role(TypeRole::Title).show(ui);
                    Text::new("Approved navy accents, quiet supporting surfaces and restrained corners.").shade(Shade::Muted).show(ui);
                    ui.add_space(tokens.space.gap.section);
                    Text::new("Action hierarchy").role(TypeRole::Heading).show(ui);
                    ui.horizontal_wrapped(|ui| {
                        let mut primary = Button::new("Primary action").variant(Variant::PRIMARY);
                        if self.focus {
                            primary = primary.request_focus(FocusRequest::Take);
                            self.focus = false;
                        }
                        let primary = primary.show(ui);
                        if primary.response.gained_focus() || (viewport_changed && primary.response.has_focus()) {
                            primary.response.scroll_to_me(None);
                        }
                        if primary.clicked() {
                            self.status = "Primary sample activated. No document action occurred.".to_owned();
                            craft_ui_shell::runtime::access::announce(&ctx, self.status.clone(), craft_ui_shell::runtime::access::Politeness::Polite);
                        }
                        Button::new("Secondary action").variant(Variant::SECONDARY).show(ui);
                        Button::new("Quiet action").variant(Variant::GHOST).show(ui);
                        Button::new("Destructive action").variant(Variant::DANGER).show(ui);
                        Button::new("Unavailable action").variant(Variant::PRIMARY).enabled(false).show(ui);
                    });
                    ui.add_space(tokens.space.gap.section);
                    Text::new("Request details").role(TypeRole::Heading).show(ui);
                    Text::new("Recipient name").role(TypeRole::Caption).show(ui);
                    let recipient = TextField::new("Recipient name", Bind::bound(&mut self.name)).show(ui);
                    if recipient.response.gained_focus() || (viewport_changed && recipient.response.has_focus()) {
                        recipient.response.scroll_to_me(None);
                    }
                    Text::new("Supporting information remains readable and never substitutes colour for a label.").shade(Shade::Muted).show(ui);
                    ui.add_space(tokens.space.gap.section);
                    Notice::new(craft_theme::variant::Tone::Info, "Theme sample only. No document or network action.").show(ui);
                    Notice::new(craft_theme::variant::Tone::Bad, "Example save error. Retry would be an explicit action in the app.").show(ui);
                    Text::new(self.status.clone()).show(ui);
                    ui.add_space(tokens.space.gap.section);
                    egui::Frame::new().fill(color(tokens.color.surface.panel)).inner_margin(metrics.body_padding.x).show(ui, |ui| {
                        Text::new("Supporting panel").role(TypeRole::Heading).show(ui);
                        ui.label("Retained egui labels and input use the same resolved theme.");
                        ui.label("Sample status");
                        let status = ui.text_edit_singleline(&mut self.status);
                        if status.gained_focus() || (viewport_changed && status.has_focus()) {
                            status.scroll_to_me(None);
                        }
                        ui.ctx().accesskit_node_builder(status.id, |node| node.set_label("Sample status"));
                    });
                });
            });
        support::metadata(
            &ctx,
            json!({"mode":format!("{:?}",self.mode),"contrast":format!("{:?}",self.contrast),
            "system":format!("{:?}",craft_ui_shell::runtime::env::system_appearance(&ctx)),
            "system_text_scale":craft_ui_shell::runtime::env::system_text_scale(&ctx),
            "background":tokens.color.surface.background.0,
            "control_edge":tokens.color.line.control_edge.0,
            "animation_seconds":ui.style().animation_time,
            "scroll_seconds":ui.style().scroll_animation.duration.max,
            "status":self.status,
            "recipient":self.name}),
        );
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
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
            _ => return Err("Usage: theme_sample [--light|--dark] [--high-contrast] [--evidence JSON_PATH]".into()),
        }
    }
    let theme = LinchpinTheme::load().map_err(|error| error.to_string())?;
    eframe::run_native(
        "Linchpin theme sample",
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 800.0]), ..Default::default() },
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
            Ok(Box::new(Sample { theme, mode, contrast, name: String::new(), focus: true, status: String::new(), viewport_size: egui::Vec2::ZERO }))
        }),
    )?;
    Ok(())
}
