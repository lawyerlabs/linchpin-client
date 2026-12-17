//! Native Sign evidence: actual window, synthetic PDF, paired screenshot and finalized tree.
//! Use --workspace --zoom SCALE to capture shell adoption, including mobile Prepare without a preview.
//! Usage: preview_probe --out PREFIX [--pdf portrait3|rotated90|cropped|not_a_pdf]
//! [--dark|--light] [--ppp SCALE] [--size WIDTH HEIGHT] [--keys PageDown,Ctrl+=]
//! `--ppp` asserts the native scale; on X11 set WINIT_X11_SCALE_FACTOR to the same value.
//! Original synthetic fixtures, MIT OR Apache-2.0. No provider or upload path.
mod support;

use linchpin_sign::preparation::Placement;
use linchpin_sign::ui::SignApp;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const LETTER: [f32; 4] = [0.0, 0.0, 612.0, 792.0];

struct Page {
    media: [f32; 4],
    crop: Option<[f32; 4]>,
    rotate: Option<i32>,
    label: String,
}

impl Page {
    fn marked(media: [f32; 4], label: String) -> Self {
        Self { media, crop: None, rotate: None, label }
    }
}

fn markers(b: [f32; 4], label: &str) -> Vec<u8> {
    let (x0, y0, x1, y1) = (b[0], b[1], b[2], b[3]);
    let mut c = String::new();
    // Red marker: top-left of the visible box; blue marker: bottom-right.
    c.push_str(&format!("0.8 0.1 0.1 rg {} {} 60 40 re f\n", x0 + 10.0, y1 - 50.0));
    c.push_str(&format!("0.1 0.2 0.8 rg {} {} 60 40 re f\n", x1 - 70.0, y0 + 10.0));
    // Border around the visible area, and a centre label.
    c.push_str(&format!("0 G 2 w {} {} {} {} re S\n", x0 + 4.0, y0 + 4.0, (x1 - x0) - 8.0, (y1 - y0) - 8.0));
    c.push_str(&format!("0 g BT /F1 28 Tf {} {} Td ({label}) Tj ET\n", x0 + 24.0, (y0 + y1) / 2.0));
    c.into_bytes()
}

fn array(b: [f32; 4]) -> String {
    format!("[{} {} {} {}]", b[0], b[1], b[2], b[3])
}

fn build(pages: &[Page]) -> Vec<u8> {
    // Objects: 1=catalog, 2=pages, 3=font; then per page: content stream, page dict.
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(Vec::new());
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    let mut kids = Vec::new();
    for page in pages {
        let visible = page.crop.unwrap_or(page.media);
        let content = markers(visible, &page.label);
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend_from_slice(&content);
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
        let content_id = objects.len();
        let mut dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox {} /Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R",
            array(page.media),
        );
        if let Some(crop) = page.crop {
            dict.push_str(&format!(" /CropBox {}", array(crop)));
        }
        if let Some(rotate) = page.rotate {
            dict.push_str(&format!(" /Rotate {rotate}"));
        }
        dict.push_str(" >>");
        objects.push(dict.into_bytes());
        kids.push(format!("{} 0 R", objects.len()));
    }
    objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes();
    assemble(&objects)
}

fn assemble(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in &offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn pdf_for(name: &str) -> Result<Vec<u8>, String> {
    match name {
        "portrait3" => Ok(build(&(1..=3).map(|n| Page::marked(LETTER, format!("PAGE {n}"))).collect::<Vec<_>>())),
        "two_page" => {
            let first = Page::marked(LETTER, "PAGE 1".into());
            let mut second = Page::marked(LETTER, "PAGE 2".into());
            second.crop = Some([36.0, 36.0, 576.0, 756.0]);
            second.rotate = Some(90);
            Ok(build(&[first, second]))
        }
        "rotated90" => {
            let mut page = Page::marked(LETTER, "ROTATE 90".to_owned());
            page.rotate = Some(90);
            Ok(build(&[page]))
        }
        "cropped" => {
            let mut page = Page::marked(LETTER, "CROP".to_owned());
            page.crop = Some([100.0, 200.0, 400.0, 500.0]);
            Ok(build(&[page]))
        }
        "not_a_pdf" => Ok(b"%PDF-1.7\nnot a readable PDF\n".to_vec()),
        other => Err(format!("unknown --pdf fixture '{other}': expected portrait3, rotated90, cropped or not_a_pdf")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SubmissionStage {
    Confirm,
    Accepted,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum SubmissionStep {
    Open,
    Dialog,
    Confirm,
    Outcome,
    Done,
}

struct Options {
    out: PathBuf,
    pdf: String,
    theme: egui::Theme,
    ppp: f32,
    size: [f32; 2],
    keys: Vec<String>,
    placement: bool,
    submission: Option<SubmissionStage>,
    workspace: bool,
    zoom: f32,
}
impl Options {
    fn path(&self, extension: &str) -> PathBuf {
        self.out.with_extension(extension)
    }
}
fn options() -> Result<Options, Box<dyn std::error::Error>> {
    let arguments = std::env::args_os()
        .skip(1)
        .map(|argument| argument.into_string().map_err(|_| "arguments must be valid UTF-8"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut args = arguments.into_iter();
    let mut o = Options {
        out: PathBuf::new(),
        pdf: "portrait3".into(),
        theme: egui::Theme::Light,
        ppp: 1.0,
        size: [1500.0, 1000.0],
        keys: Vec::new(),
        placement: false,
        submission: None,
        workspace: false,
        zoom: 1.0,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => o.out = args.next().ok_or("--out requires PREFIX")?.into(),
            "--pdf" => o.pdf = args.next().ok_or("--pdf requires fixture")?,
            "--placement" => o.placement = true,
            "--submission" => {
                o.submission = Some(match args.next().as_deref() {
                    Some("confirm") => SubmissionStage::Confirm,
                    Some("accepted") => SubmissionStage::Accepted,
                    Some("unknown") => SubmissionStage::Unknown,
                    _ => return Err("--submission requires confirm, accepted or unknown".into()),
                });
                o.placement = true;
            }
            "--workspace" => o.workspace = true,
            "--zoom" => o.zoom = args.next().ok_or("--zoom requires scale")?.parse()?,
            "--dark" => o.theme = egui::Theme::Dark,
            "--light" => o.theme = egui::Theme::Light,
            "--ppp" => o.ppp = args.next().ok_or("--ppp requires scale")?.parse()?,
            "--size" => {
                o.size[0] = args.next().ok_or("--size requires WIDTH HEIGHT")?.parse()?;
                o.size[1] = args.next().ok_or("--size requires WIDTH HEIGHT")?.parse()?;
            }
            "--keys" => o.keys = args.next().ok_or("--keys requires key list")?.split(',').map(str::to_owned).collect(),
            _ => return Err(format!("unknown option {arg}").into()),
        }
    }
    if !o.zoom.is_finite()
        || o.zoom <= 0.0
        || o.out.as_os_str().is_empty()
        || !o.ppp.is_finite()
        || o.ppp <= 0.0
        || o.size.iter().any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err("--out required; scale and dimensions must be positive and finite".into());
    }
    if o.placement && !o.keys.is_empty() {
        return Err("placement mode scripts its own keys".into());
    }
    for key in &o.keys {
        key_event(key)?;
    }
    Ok(o)
}
fn key_event(token: &str) -> Result<(egui::Key, egui::Modifiers), String> {
    use egui::{Key, Modifiers};
    Ok(match token {
        "PageDown" => (Key::PageDown, Modifiers::NONE),
        "PageUp" => (Key::PageUp, Modifiers::NONE),
        "Home" => (Key::Home, Modifiers::NONE),
        "End" => (Key::End, Modifiers::NONE),
        "Ctrl+=" => (Key::Equals, Modifiers::COMMAND),
        "Ctrl+-" => (Key::Minus, Modifiers::COMMAND),
        "Ctrl+0" => (Key::Num0, Modifiers::COMMAND),
        "Tab" => (Key::Tab, Modifiers::NONE),
        _ => return Err(format!("unsupported key {token}")),
    })
}
fn image_label(tree: &Value) -> Option<&str> {
    tree["nodes"].as_array()?.iter().find_map(|node| {
        (node["role"] == "Image").then(|| node["label"].as_str()).flatten().filter(|label| label.contains("rendered preview image of"))
    })
}
fn has_text(tree: &Value, wanted: &str) -> bool {
    tree["nodes"].as_array().is_some_and(|nodes| {
        nodes.iter().any(|node| ["label", "value"].iter().any(|key| node[key].as_str().is_some_and(|value| value.contains(wanted))))
    })
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum PlacementStep {
    RecipientFocus,
    RecipientText,
    RecipientAdd,
    EmailFocus,
    EmailText,
    Page,
    FieldAdd,
    Assign,
    Place,
    Focus,
    Move,
    Resize,
    DragStart,
    DragMove,
    DragEnd,
    Review,
    Reopen,
    Resume,
    ReviewAgain,
    FinalFocus,
    Done,
}

struct Probe {
    app: SignApp,
    theme: linchpin_sign::theme::LinchpinTheme,
    options: Options,
    started: Instant,
    pending: Vec<egui::Event>,
    key_index: usize,
    before: Option<Value>,
    stable_frames: usize,
    shot_requested: bool,
    success: Arc<AtomicBool>,
    placement_step: PlacementStep,
    submission_step: SubmissionStep,
    last_placement: Option<Placement>,
    drag_start: Option<egui::Pos2>,
}
impl Probe {
    fn click(&mut self, tree: &Value, role: &str, label: &str) -> bool {
        let Some(node) = tree["nodes"].as_array().and_then(|nodes| {
            nodes.iter().find(|node| node["role"] == role && node["label"] == label && node["enabled"] == true && node["hidden"] != true)
        }) else {
            return false;
        };
        let Some(rect) = node["rect"].as_array().filter(|rect| rect.len() == 4) else { return false };
        let values: Option<Vec<f64>> = rect.iter().map(Value::as_f64).collect();
        let Some(values) = values else { return false };
        let point = egui::pos2(((values[0] + values[2]) * 0.5) as f32, ((values[1] + values[3]) * 0.5) as f32);
        self.pending.push(egui::Event::PointerMoved(point));
        for pressed in [true, false] {
            self.pending.push(egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        true
    }
    fn scripted_key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.pending.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
    }
    fn placement(&self) -> Option<Placement> {
        self.app.prep()?.fields().first()?.placement.clone()
    }
    fn field_label(&self) -> Option<String> {
        Some(format!("Signature #{} · Synthetic signer", self.app.prep()?.fields().first()?.id))
    }
    fn start_placement_drag(&mut self, tree: &Value) -> Result<(), Box<dyn std::error::Error>> {
        if self.placement() != self.last_placement
            && let Some(label) = self.field_label()
        {
            let node = tree["nodes"].as_array().and_then(|nodes| nodes.iter().find(|node| node["role"] == "Button" && node["label"] == label));
            if let Some(node) = node
                && let Some(rect) = node["rect"].as_array().filter(|rect| rect.len() == 4)
            {
                let position = egui::pos2(
                    ((rect[0].as_f64().ok_or("bounds")? + rect[2].as_f64().ok_or("bounds")?) * 0.5) as f32,
                    ((rect[1].as_f64().ok_or("bounds")? + rect[3].as_f64().ok_or("bounds")?) * 0.5) as f32,
                );
                self.last_placement = self.placement();
                self.drag_start = Some(position);
                self.pending.push(egui::Event::PointerMoved(position));
                self.pending.push(egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
                self.placement_step = PlacementStep::DragMove;
            }
        }
        Ok(())
    }
    fn prepare_placement_recipient(&mut self, tree: &Value) {
        use PlacementStep as S;
        match self.placement_step {
            S::RecipientFocus => {
                if self.app.prep().is_none_or(|prep| prep.page_geometry(1).is_err()) {
                    return;
                }
                if self.click(tree, "TextInput", "Recipient name") {
                    self.placement_step = S::RecipientText;
                } else {
                    self.click(tree, "Button", "Request");
                }
            }
            S::RecipientText => {
                self.pending.push(egui::Event::Text("Synthetic signer".into()));
                self.placement_step = S::RecipientAdd;
            }
            S::RecipientAdd => {
                if has_text(tree, "Synthetic signer") && self.click(tree, "Button", "Add recipient") {
                    self.placement_step = if self.options.submission.is_some() { S::EmailFocus } else { S::Page };
                }
            }
            S::EmailFocus => {
                if self.click(tree, "TextInput", "Email for Synthetic signer (#1)") {
                    self.placement_step = S::EmailText;
                }
            }
            S::EmailText => {
                if self.app.prep().is_some_and(|p| p.recipients().first().is_some_and(|r| r.email == "signer@example.test")) {
                    self.placement_step = S::Page;
                } else if self.pending.is_empty() {
                    self.pending.push(egui::Event::Text("signer@example.test".into()));
                }
            }
            _ => {}
        }
    }
    fn drive_placement(&mut self, tree: &Value) -> Result<bool, Box<dyn std::error::Error>> {
        use PlacementStep as S;
        match self.placement_step {
            S::RecipientFocus | S::RecipientText | S::RecipientAdd | S::EmailFocus | S::EmailText => {
                self.prepare_placement_recipient(tree);
            }
            S::Page => {
                if image_label(tree).is_none() {
                    self.click(tree, "Button", "Return to document");
                } else if image_label(tree).is_some_and(|label| label.starts_with("Page 1 of 2:") || label.starts_with("Page 1 of 3:")) {
                    self.click(tree, "Button", "Next page");
                } else {
                    self.placement_step = S::FieldAdd;
                }
            }
            S::FieldAdd => {
                if self.click(tree, "Button", "Add field") {
                    self.placement_step = S::Assign;
                } else {
                    self.click(tree, "Button", "Field tools");
                }
            }
            S::Assign => {
                if self.click(tree, "Button", "Assign to Synthetic signer") {
                    self.placement_step = S::Place;
                }
            }
            S::Place => {
                if self.click(tree, "Button", "Place field") {
                    self.placement_step = S::Focus;
                }
            }
            S::Focus => {
                if self.placement().is_some() {
                    if image_label(tree).is_none() {
                        self.click(tree, "Button", "Return to document");
                    } else if let Some(label) = self.field_label()
                        && self.click(tree, "Button", &label)
                    {
                        self.placement_step = S::Move;
                    }
                }
            }
            S::Move => {
                self.last_placement = self.placement();
                self.scripted_key(egui::Key::ArrowRight, egui::Modifiers::NONE);
                self.placement_step = S::Resize;
            }
            S::Resize => {
                if self.placement() != self.last_placement {
                    self.last_placement = self.placement();
                    self.scripted_key(egui::Key::ArrowRight, egui::Modifiers::SHIFT);
                    self.placement_step = S::DragStart;
                }
            }
            S::DragStart => self.start_placement_drag(tree)?,
            S::DragMove => {
                if let Some(position) = self.drag_start {
                    self.pending.push(egui::Event::PointerMoved(position + egui::vec2(30.0, 20.0)));
                    self.placement_step = S::DragEnd;
                }
            }
            S::DragEnd => {
                if let Some(position) = self.drag_start {
                    self.pending.push(egui::Event::PointerButton {
                        pos: position + egui::vec2(30.0, 20.0),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                    self.placement_step = S::Review;
                }
            }
            S::Review => {
                if self.placement() != self.last_placement {
                    if self.click(tree, "Button", "Review draft") {
                        self.placement_step = S::Reopen;
                    } else {
                        self.click(tree, "Button", "Request");
                    }
                }
            }
            S::Reopen => {
                if self.app.prep().is_some_and(|prep| prep.review_snapshot().is_some()) {
                    self.last_placement = self.placement();
                    self.app.open_path(&self.options.path("input.pdf"));
                    self.placement_step = S::Resume;
                }
            }
            S::Resume => {
                if self.app.has_draft_choice() && self.click(tree, "Button", "Resume draft") {
                    self.placement_step = S::ReviewAgain;
                }
            }
            S::ReviewAgain => {
                if !self.app.has_draft_choice() {
                    if self.placement() != self.last_placement {
                        return Err("placement changed after save/reopen".into());
                    }
                    if self.click(tree, "Button", "Review draft") {
                        self.placement_step = S::FinalFocus;
                    } else {
                        self.click(tree, "Button", "Request");
                    }
                }
            }
            S::FinalFocus => {
                if self.app.prep().is_some_and(|prep| prep.review_snapshot().is_some()) {
                    if image_label(tree).is_none() {
                        if !self.click(tree, "Button", "Edit preparation") {
                            self.click(tree, "Button", "Return to document");
                        }
                    } else if image_label(tree).is_some_and(|label| label.starts_with("Page 1 of 2:") || label.starts_with("Page 1 of 3:")) {
                        self.click(tree, "Button", "Next page");
                    } else if let Some(label) = self.field_label()
                        && self.click(tree, "Button", &label)
                    {
                        self.placement_step = S::Done;
                    }
                }
            }
            S::Done => return Ok(true),
        }
        Ok(false)
    }
    fn drive_submission(&mut self, tree: &Value) -> bool {
        use linchpin_sign::submission::State;
        let Some(stage) = self.options.submission else { return true };
        match self.submission_step {
            SubmissionStep::Open => {
                if self.click(tree, "Button", "Send (development)") {
                    self.submission_step = SubmissionStep::Dialog;
                }
            }
            SubmissionStep::Dialog => {
                let safe_default = tree["nodes"]
                    .as_array()
                    .is_some_and(|nodes| nodes.iter().any(|n| n["role"] == "Button" && n["label"] == "Keep preparing" && n["focused"] == true));
                if safe_default {
                    if stage == SubmissionStage::Confirm {
                        return true;
                    }
                    self.scripted_key(egui::Key::Tab, egui::Modifiers::NONE);
                    self.submission_step = SubmissionStep::Confirm;
                }
            }
            SubmissionStep::Confirm => {
                let confirmed_focus = tree["nodes"]
                    .as_array()
                    .is_some_and(|nodes| nodes.iter().any(|n| n["role"] == "Button" && n["label"] == "Confirm Send" && n["focused"] == true));
                if confirmed_focus {
                    self.scripted_key(egui::Key::Enter, egui::Modifiers::NONE);
                    self.submission_step = SubmissionStep::Outcome;
                }
            }
            SubmissionStep::Outcome => {
                let expected = if stage == SubmissionStage::Accepted { State::Accepted } else { State::Unknown };
                if self.app.submission_state() == Some(expected) {
                    self.submission_step = SubmissionStep::Done;
                }
            }
            SubmissionStep::Done => return true,
        }
        false
    }
    fn tick(&mut self, ctx: &egui::Context) -> Result<(), Box<dyn std::error::Error>> {
        if self.started.elapsed() > Duration::from_secs(120) {
            return Err("native preview evidence timed out".into());
        }
        let Ok(bytes) = std::fs::read(self.options.path("live.json")) else { return Ok(()) };
        let tree: Value = serde_json::from_slice(&bytes)?;
        if tree["pixels_per_point"].as_f64().is_some_and(|actual| (actual - f64::from(self.options.ppp * self.options.zoom)).abs() > 0.01) {
            return Err("native scale differs from --ppp; configure WINIT_X11_SCALE_FACTOR on X11".into());
        }
        let ready = if self.options.workspace {
            (has_text(&tree, linchpin_sign::ui::text::REVIEW) || has_text(&tree, "Edit preparation"))
                && (!has_text(&tree, linchpin_sign::ui::text::DOCUMENT_DETAILS) || image_label(&tree).is_some())
        } else if self.options.pdf == "not_a_pdf" {
            has_text(&tree, "This PDF could not be read.")
                && has_text(&tree, linchpin_sign::ui::text::PREVIEW_FALLBACK)
                && tree["last_announcement"] == "This PDF could not be read."
        } else {
            image_label(&tree).is_some()
        };
        if !ready && !self.options.placement {
            self.stable_frames = 0;
            return Ok(());
        }
        if let Some(before) = &self.before {
            let key = &self.options.keys[self.key_index - 1];
            let changed = if key.starts_with("Ctrl") {
                tree["last_announcement"] != before["last_announcement"] && tree["last_announcement"].as_str().is_some_and(|s| s.starts_with("Zoom:"))
            } else if key == "Tab" {
                let focused = |value: &Value| {
                    value["nodes"].as_array().and_then(|nodes| nodes.iter().find(|node| node["focused"] == true)).map(|node| node["node_id"].clone())
                };
                focused(&tree).is_some() && focused(&tree) != focused(before)
            } else {
                image_label(&tree) != image_label(before)
            };
            if !changed {
                return Ok(());
            }
            self.before = None;
            self.stable_frames = 0;
        }
        self.stable_frames += 1;
        if self.stable_frames < 5 {
            return Ok(());
        }
        if self.options.placement && !self.drive_placement(&tree)? {
            self.stable_frames = 0;
            return Ok(());
        }
        if !self.drive_submission(&tree) {
            self.stable_frames = 0;
            return Ok(());
        }
        if let Some(token) = self.options.keys.get(self.key_index) {
            let (key, modifiers) = key_event(token)?;
            for pressed in [true, false] {
                self.pending.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
            self.before = Some(tree);
            self.key_index += 1;
            self.stable_frames = 0;
            return Ok(());
        }
        // A Tab may have started animated focus reveal. Capture only after the editable
        // control is fully inside its scroll viewport, rather than a transient clipped frame.
        if !self.options.keys.is_empty()
            && tree["nodes"].as_array().is_some_and(|nodes| {
                nodes.iter().any(|node| {
                    node["focused"] == true
                        && node["role"] == "TextInput"
                        && node["rect"].as_array().is_some_and(|r| {
                            r.len() == 4
                                && r[3].as_f64().unwrap_or_default() - r[1].as_f64().unwrap_or_default()
                                    < f64::from(craft_ui_shell::runtime::env::Env::of_root(ctx).tokens.size.control.md)
                        })
                })
            })
        {
            self.stable_frames = 0;
            return Ok(());
        }
        if !self.shot_requested {
            let png = self.options.path("png");
            ctx.request_screenshot(move |image| {
                let raw = png.with_extension("rgba");
                let rgba: Vec<u8> = image.pixels.iter().flat_map(|pixel| pixel.to_array()).collect();
                let result = std::fs::write(&raw, rgba).and_then(|()| {
                    std::process::Command::new("ffmpeg")
                        .args([
                            "-v",
                            "error",
                            "-f",
                            "rawvideo",
                            "-pixel_format",
                            "rgba",
                            "-video_size",
                            &format!("{}x{}", image.width(), image.height()),
                            "-i",
                        ])
                        .arg(&raw)
                        .args(["-frames:v", "1", "-y"])
                        .arg(&png)
                        .status()
                });
                if !matches!(result, Ok(status) if status.success()) {
                    eprintln!("native screenshot conversion failed");
                }
                let _ = std::fs::remove_file(raw);
            });
            let record = json!({"fixture":self.options.pdf,"requested_theme":format!("{:?}",self.options.theme),"requested_ppp":self.options.ppp,"requested_zoom":self.options.zoom,"keys":self.options.keys,"tree":tree,"native_window":true,"submission_stage":format!("{:?}",self.options.submission),"submission_state":self.app.submission_state(),"fields":self.app.prep().map(|prep|prep.fields()),"reviewed":self.app.prep().is_some_and(|prep|prep.review_snapshot().is_some())});
            std::fs::write(self.options.path("json"), serde_json::to_vec_pretty(&record)?)?;
            self.shot_requested = true;
        } else if self.options.path("png").is_file() {
            self.success.store(true, Ordering::Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Ok(())
    }
}
impl eframe::App for Probe {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        input.system_theme = Some(self.options.theme);
        input.events.push(egui::Event::SystemTheme(self.options.theme));
        input.events.append(&mut self.pending);
        // The shell follows Craft's OS reader, which can override egui's theme event.
        // Pin only this evidence host's root mode so --dark proves the actual dark tokens.
        let mode = match self.options.theme {
            egui::Theme::Dark => craft_theme::ModeChoice::Dark,
            egui::Theme::Light => craft_theme::ModeChoice::Light,
        };
        craft_ui_shell::shell::embed::before_input(ctx, |_| {
            craft_ui_shell::runtime::frame::FrameInput::new(
                self.theme
                    .root_env(ctx)
                    .mode(mode)
                    .contrast(craft_theme::ContrastChoice::Standard)
                    .scale(craft_ui_shell::runtime::env::Scale::new(self.options.zoom)),
            )
        });
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
        let ctx = ui.ctx();
        let mode = match self.options.theme {
            egui::Theme::Dark => craft_theme::Mode::Dark,
            egui::Theme::Light => craft_theme::Mode::Light,
        };
        let expected = self.theme.resolved(mode, craft_theme::Contrast::Standard).tokens.color.surface.panel;
        let actual = craft_ui_shell::runtime::env::Env::of(ui).tokens.color.surface.panel;
        if actual != expected {
            eprintln!("preview probe failed: resolved shell theme differs from requested theme");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        support::metadata(
            ctx,
            json!({"open":self.app.prep().is_some(),"fixture":self.options.pdf,"placement_step":format!("{:?}",self.placement_step),"observed_panel_rgba":actual.0,"theme_verified":true,"zoom_factor":ctx.zoom_factor(),"native_pixels_per_point":ctx.native_pixels_per_point(),"system_text_scale":craft_ui_shell::runtime::env::system_text_scale(ctx),"interface_font":linchpin_sign::theme::LinchpinTheme::interface_font()}),
        );
        if let Err(error) = self.tick(ctx) {
            eprintln!("preview probe failed: {error}");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(75));
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = options()?;
    if let Some(parent) = options.out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if options.path("png").exists() || options.path("json").exists() {
        return Err("evidence already exists; choose a fresh prefix".into());
    }
    let temporary = options.path("input.pdf");
    std::fs::write(&temporary, pdf_for(&options.pdf)?)?;
    let success = Arc::new(AtomicBool::new(false));
    let observed = success.clone();
    let outcome = eframe::run_native(
        "Linchpin Sign preview evidence",
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size(options.size), ..Default::default() },
        Box::new(move |cc| {
            SignApp::install(&cc.egui_ctx)?;
            cc.egui_ctx.set_zoom_factor(options.zoom);
            cc.egui_ctx.enable_accesskit();
            cc.egui_ctx.set_theme(options.theme);
            support::install(&cc.egui_ctx, options.path("live.json"));
            let mut app = SignApp::new();
            if options.submission.is_some() {
                app = app.with_development_service(linchpin_sign::submission::DevelopmentService::from_env()?);
            }
            app.open_path(&options.path("input.pdf"));
            Ok(Box::new(Probe {
                app,
                theme: linchpin_sign::theme::LinchpinTheme::load()?,
                options,
                started: Instant::now(),
                pending: Vec::new(),
                key_index: 0,
                before: None,
                stable_frames: 0,
                shot_requested: false,
                success,
                placement_step: PlacementStep::RecipientFocus,
                submission_step: SubmissionStep::Open,
                last_placement: None,
                drag_start: None,
            }))
        }),
    );
    let _ = std::fs::remove_file(temporary);
    outcome.map_err(|error| error.to_string())?;
    if !observed.load(Ordering::Relaxed) {
        return Err("native evidence did not complete".into());
    }
    Ok(())
}
