//! Synthetic native-client evidence for the real development signing handler.
//! Usage: native_submit_probe MODE PDF INTENT SERVICE_URL TOKEN_FILE DESTINATION
//! MODE is prepare, send, check, or resend. Tokens never appear in arguments/output.
use linchpin_sign::{
    geometry::{DisplayRect, PageBox},
    preparation::{FieldKind, Pdf, Preparation},
    submission::{DevelopmentService, Error, Intent, MAX_PDF_BYTES, Snapshot},
};
use serde_json::{Value, json};
use std::{fs, io::Read as _, path::Path, process::ExitCode};

fn reviewed(path: &Path, intent: &Path, destination: &str) -> Result<Snapshot, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_PDF_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PDF_BYTES {
        return Err("synthetic PDF exceeds the development limit".into());
    }
    let mut prep = Preparation::new(Pdf::from_bytes("Synthetic native submission.pdf".into(), bytes)?);
    let signer = prep.add_recipient("Synthetic signer")?;
    prep.set_recipient_email(signer, "signer@example.test")?;
    let field = prep.add_field(1, FieldKind::Signature)?;
    prep.assign(field, signer)?;
    let page = PageBox::new([0.0, 0.0, 612.0, 792.0], 0, 1.0).ok_or("invalid synthetic page geometry")?;
    prep.set_placement(field, page, page.to_pdf(DisplayRect { x: 40.0, y: 50.0, w: 120.0, h: 36.0 }))?;
    prep.set_destination("Synthetic filing note".into());
    prep.review()?;
    prep.save(&intent.with_extension("draft.json"))?;
    Ok(Snapshot::reviewed(&prep, destination)?)
}

fn error_code(error: &Error) -> &'static str {
    match error {
        Error::AlreadySubmitted => "already_submitted",
        Error::Connection => "connection",
        Error::Protocol => "protocol",
        Error::Local => "local_state",
        Error::Unauthorized => "unauthorized",
        Error::Account => "account",
        Error::Invalid(_) => "invalid_request",
    }
}

fn report(intent: &Intent, error: Option<&str>) -> Value {
    json!({"state":intent.state(),"request_id":intent.request_id(),
        "snapshot_sha256":intent.snapshot_digest(),"sha256":intent.pdf_digest(),
        "draft_reference":intent.reference(),"error":error})
}

fn run() -> Result<Value, Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [mode, pdf, intent_path, base, token_file, destination] = args.as_slice() else {
        return Err("expected MODE PDF INTENT SERVICE_URL TOKEN_FILE DESTINATION".into());
    };
    let mode = mode.to_str().ok_or("mode must be text")?;
    if !matches!(mode, "prepare" | "send" | "check" | "resend") {
        return Err("unsupported probe mode".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if fs::metadata(token_file)?.permissions().mode() & 0o077 != 0 {
            return Err("the synthetic caller file must be owner-only".into());
        }
    }
    let mut token = String::new();
    fs::File::open(token_file)?.take(4097).read_to_string(&mut token)?;
    if token.len() > 4096 {
        return Err("synthetic credential file is too large".into());
    }
    let service =
        DevelopmentService::new(base.to_str().ok_or("service URL must be text")?, token, destination.to_str().ok_or("destination must be text")?)?;
    let path = Path::new(intent_path);
    if mode == "check" {
        let mut intent = Intent::load(path)?.ok_or("no durable intent")?;
        let answer = service.check(&intent);
        let outcome = intent.apply(path, answer);
        return Ok(report(&intent, outcome.as_ref().err().map(error_code)));
    }
    let snapshot = reviewed(Path::new(pdf), path, service.destination())?;
    if mode == "prepare" {
        return Ok(json!({"state":"prepared","request_id":null,
            "snapshot_sha256":snapshot.digest(),"sha256":snapshot.pdf_digest(),
            "draft_reference":null,"error":null}));
    }
    let mut intent = if mode == "send" { Intent::begin(path, &snapshot, &service)? } else { Intent::load(path)?.ok_or("no durable intent")? };
    let answer = service.submit(&mut intent, &snapshot);
    if mode == "resend" {
        return Ok(report(&intent, answer.as_ref().err().map(error_code)));
    }
    let outcome = intent.apply(path, answer);
    Ok(report(&intent, outcome.as_ref().err().map(error_code)))
}

fn main() -> ExitCode {
    match run() {
        Ok(result) => {
            let success = (result["state"] == "prepared" || result["state"] == "accepted") && result["error"].is_null();
            println!("{result}");
            if success { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Err(_) => {
            // Do not print credentials, addresses or local file paths on failure.
            println!("{}", json!({"state":"unknown","error":"probe_failed"}));
            ExitCode::FAILURE
        }
    }
}
