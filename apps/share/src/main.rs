use linchpin_share::commands::{Command, Controller};
use linchpin_share::ui::ShareApp;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    let (credentials, action) = if first.as_deref() == Some("--credentials") {
        let Some(path) = args.next() else { return usage() };
        (Ok(PathBuf::from(path)), args.next())
    } else {
        (linchpin_share_client::credentials::default_path(), first)
    };
    if args.next().is_some() {
        return usage();
    }
    if action.as_deref() == Some("--help") {
        let _ = usage();
        return ExitCode::SUCCESS;
    }
    if action.as_deref() == Some("commands") {
        for id in linchpin_share::composition::COMMANDS {
            println!("{id}");
        }
        println!("share.retry\nshare.copy_password\nshare.compose.new");
        return ExitCode::SUCCESS;
    }
    let credentials = match credentials {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    match action.as_deref() {
        None => {
            let mut options = eframe::NativeOptions::default();
            options.viewport = options.viewport.with_icon(egui::IconData {
                rgba: include_bytes!("../../../assets/linchpin-icon.rgba").to_vec(),
                width: 128,
                height: 128,
            });
            match eframe::run_native(
                "Linchpin Share",
                options,
                Box::new(move |cc| {
                    let mut app = ShareApp::install(&cc.egui_ctx, credentials)?;
                    let _ = app.controller.dispatch(Command::Status);
                    Ok(Box::new(app))
                }),
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("The Share window could not start: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("device-status") => {
            let result = Controller::new(credentials).and_then(|mut controller| {
                controller.dispatch(Command::Status)?;
                controller.finish()?;
                println!("{:?}", controller.device);
                Ok(())
            });
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    println!(
        "Usage: linchpin-share [--credentials FILE] [commands|device-status|--help]\nNo built-in server or credentials. Enrol with a firm-issued code in Settings.\nUse share-cli for headless sharing. MCP is deferred."
    );
    ExitCode::from(2)
}
