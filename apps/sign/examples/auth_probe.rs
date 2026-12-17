//! Native #186 sign-in evidence host: the actual Sign App and its production `Account`.
//! Synthetic fixtures only. Usage:
//!   auth_probe STATE_DIR CA_PEM BUS_ADDRESS EVIDENCE_JSON
//! Stdin, one command per line (bounded, allowlisted): `server <url>`, `connect`, `restore`,
//! `sign_in`, `cancel`, `sign_out`, `quit`. Each command drives the same public methods the panel
//! uses. Evidence holds only status/message text, flags and a non-cryptographic device change tag;
//! never tokens, codes, cookies or keys.
mod support;

use linchpin_auth_client::Trust;
use linchpin_sign::ui::SignApp;
use linchpin_sign::ui::account::Account;
use serde_json::json;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

const MAX_LINE: usize = 512;

struct Probe {
    app: SignApp,
    commands: Receiver<String>,
    applied: u64,
    rejected: u64,
}

impl Probe {
    fn apply(&mut self, line: &str, ctx: &egui::Context) {
        let account = &mut self.app.account;
        match line.split_once(' ').unwrap_or((line, "")) {
            ("server", url) if !url.is_empty() => account.set_server_text(url),
            ("connect", "") => account.connect(),
            ("restore", "") => account.restore(),
            ("sign_in", "") => account.sign_in(),
            ("cancel", "") => account.cancel(),
            ("sign_out", "") => account.sign_out(),
            ("quit", "") => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {
                self.rejected += 1;
                println!("{}", json!({"rejected":self.rejected}));
                return;
            }
        }
        self.applied += 1;
        // Command name only: a server URL argument is fixture data, not echoed.
        println!("{}", json!({"applied":self.applied,"command":line.split(' ').next()}));
    }
}

/// Change tag only, so evidence can show "same device" / "new device" without the identifier.
fn tag(value: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

impl eframe::App for Probe {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, input);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(line) = self.commands.try_recv() {
            self.apply(&line, &ctx);
        }
        self.app.ui(ui, frame);
        let account = &self.app.account;
        let state = json!({
            "status": account.status(),
            "message": account.message(),
            "busy": account.busy(),
            "signed_in": account.signed_in().is_some(),
            "device_tag": account.signed_in().map(|s| tag(&s.device_id)),
            "user_tag": account.signed_in().map(|s| tag(&s.user_id)),
            "open": self.app.prep().is_some(),
            "applied": self.applied,
            "rejected": self.rejected,
        });
        support::metadata(&ctx, state);
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}

fn read_command(reader: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut bytes = Vec::new();
    let mut oversized = false;
    loop {
        bytes.clear();
        let count = reader.by_ref().take((MAX_LINE + 1) as u64).read_until(b'\n', &mut bytes)?;
        if count == 0 {
            return Ok(oversized.then(|| "<oversize>".to_owned()));
        }
        oversized |= bytes.len() > MAX_LINE;
        if !bytes.ends_with(b"\n") && bytes.len() > MAX_LINE {
            continue;
        }
        if oversized {
            return Ok(Some("<oversize>".to_owned()));
        }
        let line = std::str::from_utf8(&bytes).ok().map(str::trim);
        return Ok(Some(match line {
            Some(line) if !line.chars().any(char::is_control) => line.to_owned(),
            _ => "<oversize>".to_owned(),
        }));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let state_dir = PathBuf::from(args.next().ok_or("STATE_DIR required")?);
    let ca = std::fs::read(args.next().ok_or("CA_PEM required")?)?;
    let bus = args.next().ok_or("BUS_ADDRESS required")?.into_string().map_err(|_| "BUS_ADDRESS must be UTF-8")?;
    let evidence = PathBuf::from(args.next().ok_or("EVIDENCE_JSON required")?);
    if args.next().is_some() || !state_dir.is_absolute() || bus.is_empty() {
        return Err("expected STATE_DIR(absolute) CA_PEM BUS_ADDRESS EVIDENCE_JSON".into());
    }
    let (tx, commands) = channel();
    std::thread::spawn(move || {
        let mut reader = std::io::stdin().lock();
        while let Ok(Some(line)) = read_command(&mut reader) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    eframe::run_native(
        "Linchpin Sign auth proof",
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 900.0]), ..Default::default() },
        Box::new(move |cc| {
            SignApp::install(&cc.egui_ctx)?;
            cc.egui_ctx.enable_accesskit();
            support::install(&cc.egui_ctx, evidence);
            let mut app = SignApp::new();
            app.show_request_status();
            app.account = Account::with_environment(state_dir, Trust::Roots(Arc::new(ca)), Some(bus));
            Ok(Box::new(Probe { app, commands, applied: 0, rejected: 0 }))
        }),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_command_is_bounded_and_does_not_desynchronize_the_next_command() {
        let mut input = vec![b'x'; MAX_LINE * 3];
        input.extend_from_slice(b"\nquit\n");
        let mut reader = std::io::Cursor::new(input);
        assert_eq!(read_command(&mut reader).unwrap().as_deref(), Some("<oversize>"));
        assert_eq!(read_command(&mut reader).unwrap().as_deref(), Some("quit"));
        assert!(read_command(&mut reader).unwrap().is_none());
    }
}
