//! The Linchpin visual language, expressed through the pinned Craft theme/size model.
//!
//! Colours are the owner-selected blue look of the staff app (`DESIGN.md`). A test keeps text at
//! 4.5:1 and control edges and focus at 3:1 on every surface, in light and in dark.
//! Configurations are first-party assets; provenance is recorded in ATTRIBUTION.md and NOTICE.

use craft_theme::{AppSizes, Appearance, Contrast, Mode, Resolved, Rgba, ThemeDef};
use craft_ui_shell::{
    InstallSpec,
    runtime::{
        egui::style::EguiStyle,
        env::{Env, RootEnv, SystemReader},
    },
};
use std::{error::Error, sync::Arc};

/// Immutable, parsed native visual policy. App/model state does not live here.
#[derive(Clone)]
pub struct LinchpinTheme {
    definition: Arc<ThemeDef>,
    sizes: Arc<AppSizes>,
}

impl LinchpinTheme {
    /// Validates the embedded design assets. An invalid asset is a startup error, not a silent fallback.
    pub fn load() -> Result<Self, Box<dyn Error + Send + Sync>> {
        let definition = Arc::new(craft_theme::format::parse(include_bytes!("../assets/linchpin-theme.json"))?.theme);
        let sizes = Arc::new(AppSizes::parse(include_bytes!("../assets/linchpin-sizes.json"))?);
        Ok(Self { definition, sizes })
    }

    /// Prepares a native window's context: the Craft runtime, then the fonts. Call it once, from
    /// eframe's `CreationContext`. The `embed` hooks do not work without it: a debug build stops,
    /// and a release build never resolves this theme.
    pub fn install(ctx: &egui::Context) -> Result<(), Box<dyn Error + Send + Sync>> {
        let wake = ctx.clone();
        Self::install_with(ctx, SystemReader::start(move || wake.request_repaint()))
    }

    fn install_with(ctx: &egui::Context, system: SystemReader) -> Result<(), Box<dyn Error + Send + Sync>> {
        let shell = craft_host::target::ShellInfo::default()
            .backend(craft_host::target::Backend::from_env())
            .double_click(craft_window::desktop::double_click());
        let spec = InstallSpec::new(shell, Arc::new(craft_window::system::SystemWindows)).system(system);
        craft_ui_shell::install(ctx, spec)?;
        Self::install_fonts(ctx);
        Ok(())
    }

    /// Shows a window's whole content in the theme, on the theme's panel colour. eframe paints no
    /// background of its own: without the panel, its dark clear colour shows in every mode.
    pub fn page(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
        Self::apply_egui(ui);
        egui::CentralPanel::default().show(ui, content);
    }

    /// Embeds committed Geist TTFs and inserts them at the front of the proportional and semibold
    /// families, keeping Craft fallback stacks after them.
    fn install_fonts(ctx: &egui::Context) {
        let mut definitions = craft_ui_shell::fonts::deflated_default_definitions();
        let regular = include_bytes!("../fonts/Geist-Regular.ttf");
        let semibold = include_bytes!("../fonts/Geist-SemiBold.ttf");
        for (name, bytes, family) in [
            ("Geist-Regular", regular.as_slice(), egui::FontFamily::Proportional),
            ("Geist-SemiBold", semibold.as_slice(), egui::FontFamily::Name(craft_ui_shell::fonts::SEMIBOLD.into())),
        ] {
            definitions.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_static(bytes)));
            definitions.families.entry(family).or_default().insert(0, name.to_owned());
        }
        craft_ui_shell::fonts::load(ctx, definitions);
    }

    pub fn interface_font() -> &'static str {
        "Geist"
    }

    /// The shared frame policy follows system mode, contrast, motion and native scale.
    pub fn root_env(&self, ctx: &egui::Context) -> RootEnv {
        let mut root = RootEnv::default()
            .library_theme(Arc::clone(&self.definition))
            .mode(craft_theme::ModeChoice::System)
            .contrast(craft_theme::ContrastChoice::System);
        // The pinned runtime exposes desktop text scaling but does not apply it for embedded
        // eframe hosts. Scale the whole interface so text never outgrows fixed-height controls.
        // Native display density remains separate and is multiplied by egui, not replaced here.
        root.scale = craft_ui_shell::runtime::env::Scale::new(craft_ui_shell::runtime::env::system_text_scale(ctx).unwrap_or(1.0));
        root.motion = craft_theme::MotionChoice::System;
        root.sizes = Arc::clone(&self.sizes);
        root.values.set(EguiStyle::Theme);
        root
    }

    /// Resolves the same assets used by the runtime for control samples and contrast verification.
    pub fn resolved(&self, mode: Mode, contrast: Contrast) -> Resolved {
        craft_theme::resolve_sized(
            &self.definition,
            Appearance { mode, contrast, size: craft_theme::Size::default(), text_size: craft_theme::TextSize::default(), reduced_motion: false },
            None,
            &self.sizes,
        )
    }

    /// Aligns retained egui host widgets with the resolved Craft appearance. `EguiStyle::Theme`
    /// alone maps only surfaces; it does not map text, typography, spacing, radius or focus.
    fn apply_egui(ui: &mut egui::Ui) {
        let env = Env::of(ui);
        let tokens = Arc::clone(&env.tokens);
        // MotionMode's default is Full. Read the actual resolved scope policy, so both explicit
        // preferences and the System reader's answer govern retained egui widgets too.
        let full_motion = env.motion.mode == Default::default();
        let font_height = ui.fonts_mut(|fonts| fonts.row_height(&egui::FontId::proportional(tokens.typography.body.size)));
        let style = ui.style_mut();
        style.animation_time = if full_motion { tokens.motion.hover.millis as f32 / 1000.0 } else { 0.0 };
        style.scroll_animation = if full_motion {
            egui::style::ScrollAnimation::duration(tokens.motion.r#move.millis as f32 / 1000.0)
        } else {
            egui::style::ScrollAnimation::none()
        };
        style.spacing.extra_text_line_spacing = (tokens.typography.body.line_height - font_height).max(0.0);
        let colour = &tokens.color;
        style.visuals.override_text_color = Some(color(colour.text.normal));
        style.visuals.weak_text_color = Some(color(colour.text.muted));
        style.visuals.panel_fill = color(colour.surface.panel);
        style.visuals.window_fill = color(colour.surface.raised);
        style.visuals.extreme_bg_color = color(colour.surface.sunken);
        style.visuals.text_edit_bg_color = Some(color(colour.surface.sunken));
        style.visuals.hyperlink_color = color(colour.accent.text);
        style.visuals.error_fg_color = color(colour.status.bad.fg);
        style.visuals.warn_fg_color = color(colour.status.warn.fg);
        style.visuals.faint_bg_color = color(colour.surface.control);
        style.visuals.selection.bg_fill = color(colour.state.selected);
        style.visuals.selection.stroke = egui::Stroke::new(tokens.stroke.focus, color(colour.line.focus));
        style.visuals.window_stroke = egui::Stroke::new(tokens.stroke.thin, color(colour.line.border));
        style.visuals.window_corner_radius = radius(tokens.shape.radius.window);
        style.visuals.menu_corner_radius = radius(tokens.shape.radius.surface);
        let normal = color(colour.text.normal);
        let edge = color(colour.line.control_edge);
        for (widget, fill, stroke) in [
            (&mut style.visuals.widgets.noninteractive, colour.surface.panel, colour.line.divider),
            (&mut style.visuals.widgets.inactive, colour.surface.sunken, colour.line.control_edge),
            (&mut style.visuals.widgets.hovered, colour.state.hover, colour.line.control_edge),
            (&mut style.visuals.widgets.active, colour.state.pressed, colour.line.focus),
            (&mut style.visuals.widgets.open, colour.state.selected, colour.line.focus),
        ] {
            widget.bg_fill = color(fill);
            widget.weak_bg_fill = color(fill);
            widget.bg_stroke = egui::Stroke::new(tokens.stroke.thin, color(stroke));
            widget.fg_stroke = egui::Stroke::new(tokens.stroke.thin, normal);
            widget.corner_radius = radius(tokens.shape.radius.control);
        }
        // Retained egui text edits use the inactive border and focused selection stroke.
        style.visuals.widgets.inactive.bg_stroke.color = edge;
        style.spacing.item_spacing = egui::vec2(tokens.space.gap.item, tokens.space.gap.row);
        style.spacing.button_padding = egui::vec2(tokens.space.pad.control, tokens.space.gap.tight);
        style.spacing.interact_size.y = tokens.size.control.md;
        style.spacing.text_edit_width = tokens.size.length.field.md;
        for (role, size) in [
            (egui::TextStyle::Body, tokens.typography.body.size),
            (egui::TextStyle::Button, tokens.typography.label.size),
            (egui::TextStyle::Small, tokens.typography.caption.size),
            (egui::TextStyle::Heading, tokens.typography.heading.size),
        ] {
            let family = if role == egui::TextStyle::Heading {
                egui::FontFamily::Name(craft_ui_shell::fonts::SEMIBOLD.into())
            } else {
                egui::FontFamily::Proportional
            };
            style.text_styles.insert(role, egui::FontId::new(size, family));
        }
        style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(tokens.typography.mono.size));
    }
}

/// Converts a resolved Craft colour to the host's paint type; no application colour is chosen here.
pub fn color(value: Rgba) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(value.0[0], value.0[1], value.0[2], value.0[3])
}

fn radius(value: f32) -> egui::CornerRadius {
    egui::CornerRadius::same(value.round().clamp(0.0, f32::from(u8::MAX)) as u8)
}

#[cfg(test)]
mod tests {
    use super::{Contrast, LinchpinTheme, Mode, SystemReader, color};
    use craft_ui_shell::{runtime::frame::FrameInput, shell::embed};
    use sha2::{Digest, Sha256};

    #[test]
    fn a_window_paints_the_theme_of_the_system_mode() {
        for (system, mode) in [(egui::Theme::Light, Mode::Light), (egui::Theme::Dark, Mode::Dark)] {
            let theme = LinchpinTheme::load().unwrap();
            let ctx = egui::Context::default();
            LinchpinTheme::install_with(&ctx, SystemReader::unwatched()).unwrap();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
            let mut shapes = Vec::new();
            // The runtime checks its hooks from the second frame on.
            for _ in 0..3 {
                embed::before_input(&ctx, |_| FrameInput::new(theme.root_env(&ctx)));
                let input = egui::RawInput { screen_rect: Some(screen), events: vec![egui::Event::SystemTheme(system)], ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| LinchpinTheme::page(ui, |ui| drop(ui.label("Status"))));
                output.textures_delta.clear();
                shapes = output.shapes;
            }
            let expected = theme.resolved(mode, Contrast::Standard).tokens.color;
            let background = shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if rect.rect.contains_rect(screen) => Some(rect.fill),
                _ => None,
            });
            assert_eq!(background, Some(color(expected.surface.panel)), "{mode:?} background");
            let ink = shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => {
                    let section = text.galley.job.sections[0].format.color;
                    Some(if section == egui::Color32::PLACEHOLDER { text.fallback_color } else { section })
                }
                _ => None,
            });
            assert_eq!(ink, Some(color(expected.text.normal)), "{mode:?} text");
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn shared_browser_tokens_match_documented_native_roles() {
        let css = include_str!("../../../assets/browser-tokens.css");
        let theme: serde_json::Value = serde_json::from_str(include_str!("../assets/linchpin-theme.json")).unwrap();
        let sizes: serde_json::Value = serde_json::from_str(include_str!("../assets/linchpin-sizes.json")).unwrap();
        let mut light = std::collections::BTreeSet::new();
        let mut dark = std::collections::BTreeSet::new();
        let mut size_count = 0;
        for line in css.lines() {
            if let Some((declaration, source)) = line.split_once("; /* linchpin-theme.json ") {
                let (property, value) = declaration.trim().split_once(": ").unwrap();
                let (variant, role) = source.strip_suffix(" */").unwrap().split_once(' ').unwrap();
                assert_eq!(theme[variant][role].as_str(), Some(value), "{variant} {property} ({role})");
                match variant {
                    "light" => assert!(light.insert(property), "duplicate light token {property}"),
                    "dark" => assert!(dark.insert(property), "duplicate dark token {property}"),
                    _ => panic!("unknown theme variant {variant}"),
                }
            }
            if let Some((declaration, source)) = line.split_once("; /* linchpin-sizes.json ") {
                let (property, value) = declaration.trim().split_once(": ").unwrap();
                let role = source.split_once(' ').unwrap().0;
                let pixels = if value == "0" { 0.0 } else { value.strip_suffix("rem").unwrap().parse::<f64>().unwrap() * 16.0 };
                assert_eq!(sizes["all"][role].as_f64(), Some(pixels), "{property} ({role})");
                size_count += 1;
            }
        }
        assert!(!light.is_empty() && size_count > 0, "missing native token mappings");
        assert_eq!(light, dark, "the same color roles must be available in both schemes");
    }

    fn luminance(hex: &str) -> f64 {
        let channel = |at: usize| {
            let value = f64::from(u8::from_str_radix(&hex[at..at + 2], 16).unwrap()) / 255.0;
            if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    }

    #[test]
    fn every_scheme_keeps_text_and_control_contrast() {
        let theme: serde_json::Value = serde_json::from_str(include_str!("../assets/linchpin-theme.json")).unwrap();
        let surfaces = [
            "surface.background",
            "surface.page",
            "surface.panel",
            "surface.raised",
            "surface.canvas",
            "surface.control",
            "state.hover",
            "state.selected",
            "state.pressed",
        ];
        let text =
            ["text.normal", "text.muted", "accent.text", "accent.strong", "status.bad.fg", "status.good.fg", "status.warn.fg", "status.info.fg"]
                .map(|role| (role, 4.5));
        let edges = ["line.control_edge", "line.focus", "accent.border"].map(|role| (role, 3.0));
        let on_fills = [
            ("text.on_strong", "accent.strong"),
            ("text.on_strong", "accent.strong_hover"),
            ("text.on_strong", "accent.strong_pressed"),
            ("text.on_selected", "state.selected"),
            ("text.normal", "status.warn.bg"),
            ("status.bad.fg", "status.bad.bg"),
            ("status.good.fg", "status.good.bg"),
            ("status.warn.fg", "status.warn.bg"),
            ("status.info.fg", "status.info.bg"),
        ];
        let mut low = Vec::new();
        for variant in ["light", "dark"] {
            let mut check = |front: &str, back: &str, least: f64| {
                let (a, b) = (luminance(theme[variant][front].as_str().unwrap()), luminance(theme[variant][back].as_str().unwrap()));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                if ratio < least {
                    low.push(format!("{variant} {front} on {back}: {ratio:.2}, needs {least}"));
                }
            };
            for (role, least) in text.into_iter().chain(edges) {
                for surface in surfaces {
                    check(role, surface, least);
                }
            }
            for (front, back) in on_fills {
                check(front, back, 4.5);
            }
        }
        assert!(low.is_empty(), "contrast is too low:\n{}", low.join("\n"));
    }

    #[test]
    fn committed_ttf_hashes_match_pins() {
        let manifest: serde_json::Value = serde_json::from_str(include_str!("../geist-fonts.json")).expect("geist-fonts.json must be valid JSON");
        let assets = manifest["assets"].as_array().expect("assets array");
        for asset in assets {
            let file = asset["file"].as_str().unwrap();
            let expected = asset["sha256"].as_str().unwrap();
            let bytes: &[u8] = match file {
                "Geist-Regular.ttf" => include_bytes!("../fonts/Geist-Regular.ttf"),
                "Geist-SemiBold.ttf" => include_bytes!("../fonts/Geist-SemiBold.ttf"),
                // OFL/LICENSE are notices, not committed font binaries; skip hash check here.
                _ => continue,
            };
            let got = hex(&Sha256::digest(bytes));
            assert_eq!(got, expected, "SHA-256 mismatch for {file}");
        }
    }
}
