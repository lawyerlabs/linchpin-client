//! Native Sign. The default mode is local preparation only.
//! `--development-signing` explicitly enables the configured loopback-only test adapter.
use linchpin_sign::{
    submission::{DevelopmentService, Error},
    ui::SignApp,
};

fn development_service() -> Result<Option<DevelopmentService>, eframe::Error> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => Ok(None),
        [flag] if flag == "--development-signing" => {
            DevelopmentService::from_env().map(Some).map_err(|error| eframe::Error::AppCreation(Box::new(error)))
        }
        _ => Err(eframe::Error::AppCreation(Box::new(Error::Invalid("Usage: linchpin-sign [--development-signing]")))),
    }
}
fn main() -> eframe::Result {
    let service = development_service()?;
    let mut options = eframe::NativeOptions::default();
    options.viewport =
        options.viewport.with_icon(egui::IconData { rgba: include_bytes!("../../../assets/linchpin-icon.rgba").to_vec(), width: 128, height: 128 });
    eframe::run_native(
        "Linchpin Sign",
        options,
        Box::new(move |cc| {
            SignApp::install(&cc.egui_ctx)?;
            let mut app = SignApp::new();
            app.enable_layout_preferences(&cc.egui_ctx);
            app.account.restore();
            Ok(Box::new(match service {
                Some(service) => app.with_development_service(service),
                None => app,
            }))
        }),
    )
}
