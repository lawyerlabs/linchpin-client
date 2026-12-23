//! The Linchpin visual language, expressed through the pinned Craft theme/size model.
//!
//! Light-mode reference values come from our owner-selected Unified drafting workspace. The native
//! dark palette preserves its navy family and surface hierarchy. The reference input border was
//! darkened from #8793a0 to #73808e so control boundaries remain at least 3:1 on supporting surfaces.
//! Configurations are first-party assets; provenance is recorded in ATTRIBUTION.md and NOTICE.

use craft_theme::{AppSizes, Appearance, Contrast, Mode, Resolved, Rgba, ThemeDef};
use craft_ui_shell::runtime::{
    egui::style::EguiStyle,
    env::{Env, RootEnv},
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

    /// Embeds committed Geist TTFs and inserts them at the front of the proportional and semibold
    /// families, keeping Craft fallback stacks after them.
    pub fn install_fonts(ctx: &egui::Context) {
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
    pub fn apply_egui(ui: &mut egui::Ui) {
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
    use sha2::{Digest, Sha256};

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
