//! Native evidence host for the actual Sign App. Synthetic paths only; no provider or upload.
//! Usage: native_probe INPUT_PDF EVIDENCE_JSON [--light|--dark] [--size WIDTH HEIGHT]. Capture the matching window separately.
mod support;

use linchpin_sign::ui::SignApp;
use serde_json::json;
use std::path::PathBuf;

struct Probe {
    app: SignApp,
    mode: Option<egui::Theme>,
}
impl eframe::App for Probe {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(mode) = self.mode {
            input.system_theme = Some(mode);
            input.events.push(egui::Event::SystemTheme(mode));
        }
        self.app.raw_input_hook(ctx, input);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.app.ui(ui, frame);
        let prep = self.app.prep();
        let state = json!({"open":prep.is_some(),
            "system_text_scale":craft_ui_shell::runtime::env::system_text_scale(&ctx),
            "native_pixels_per_point":ctx.native_pixels_per_point(),
            "appearance":format!("{:?}",craft_ui_shell::runtime::env::system_appearance(&ctx)),
            "background":craft_ui_shell::runtime::env::Env::of_root(&ctx).tokens.color.surface.background.0,
            "recipients":prep.map(|p|p.recipients().len()),
            "review":prep.is_some_and(|p|p.review_snapshot().is_some()),
            "draft_choice":self.app.has_draft_choice(),
            "fields":prep.map(|p|p.fields().iter().map(|f|json!({"id":f.id,"recipient":f.recipient})).collect::<Vec<_>>()),
            "save_error":prep.and_then(|p|p.autosave_error()).map(|e|e.to_string())});
        support::metadata(&ctx, state);
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("INPUT_PDF required")?);
    let evidence = PathBuf::from(args.next().ok_or("EVIDENCE_JSON required")?);
    let mut mode = None;
    let mut preferences = false;
    let mut size = [1440.0_f32, 1000.0_f32];
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--preferences") => preferences = true,
            Some("--light") => mode = Some(egui::Theme::Light),
            Some("--dark") => mode = Some(egui::Theme::Dark),
            Some("--size") => {
                for dimension in &mut size {
                    *dimension = args.next().ok_or("--size requires WIDTH HEIGHT")?.to_string_lossy().parse()?;
                    if !dimension.is_finite() || *dimension <= 0.0 {
                        return Err("window dimensions must be positive and finite".into());
                    }
                }
            }
            _ => return Err("Unknown native proof option".into()),
        }
    }
    eframe::run_native(
        "Linchpin Sign native proof",
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size(size), ..Default::default() },
        Box::new(move |cc| {
            SignApp::install(&cc.egui_ctx)?;
            cc.egui_ctx.enable_accesskit();
            support::install(&cc.egui_ctx, evidence);
            if let Some(mode) = mode {
                cc.egui_ctx.set_theme(mode);
            }
            let mut app = SignApp::new();
            if preferences {
                app.enable_layout_preferences(&cc.egui_ctx);
            }
            app.open_path(&input);
            Ok(Box::new(Probe { app, mode }))
        }),
    )?;
    Ok(())
}
