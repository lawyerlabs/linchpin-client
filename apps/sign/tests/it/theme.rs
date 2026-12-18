//! Guard the actual native theme pairs used by Sign and the control sample.
use craft_theme::{Contrast, Mode, Variant, contrast_ratio};
use linchpin_sign::theme::LinchpinTheme;

#[test]
fn linchpin_used_text_control_and_focus_pairs_are_readable_in_each_appearance() {
    let theme = LinchpinTheme::load().expect("first-party theme assets parse");
    for mode in [Mode::Light, Mode::Dark] {
        for contrast in [Contrast::Standard, Contrast::High] {
            let resolved = theme.resolved(mode, contrast);
            let t = &resolved.tokens;
            for bg in [t.color.surface.background, t.color.surface.panel, t.color.surface.canvas, t.color.surface.raised, t.color.surface.sunken] {
                for fg in [t.color.text.normal, t.color.text.muted, t.color.text.faint] {
                    assert!(contrast_ratio(fg, bg) >= 4.5, "text on {bg:?} in {mode:?}/{contrast:?}");
                }
            }
            for bg in [t.color.surface.background, t.color.surface.panel, t.color.surface.sunken] {
                assert!(contrast_ratio(t.color.line.control_edge, bg) >= 3.0, "control edge in {mode:?}/{contrast:?}");
                assert!(contrast_ratio(t.color.line.focus, bg) >= 3.0, "focus ring in {mode:?}/{contrast:?}");
            }
            for bg in [t.color.state.hover, t.color.state.pressed, t.color.state.selected] {
                assert!(contrast_ratio(t.color.text.normal, bg) >= 4.5, "retained widget text in {mode:?}/{contrast:?}");
            }
            // Inline Info/Bad notices render their tone ink on the surrounding surface; bar
            // notices use their status background. Both pairs occur in the app/sample language.
            for status in [t.color.status.info, t.color.status.bad] {
                for bg in [status.bg, t.color.surface.background, t.color.surface.panel, t.color.surface.canvas] {
                    assert!(contrast_ratio(status.fg, bg) >= 4.5, "notice ink in {mode:?}/{contrast:?}");
                }
            }
            for variant in [Variant::PRIMARY, Variant::SECONDARY, Variant::GHOST, Variant::DANGER] {
                let look = variant.resolve(t);
                for (ink, fill) in [(look.text.rest, look.fill.rest), (look.text.hover, look.fill.hover), (look.text.pressed, look.fill.pressed)] {
                    // A ghost/outline resting face is transparent and reads on the panel.
                    let bg = if fill.0[3] == 0 { t.color.surface.panel } else { fill };
                    assert!(contrast_ratio(ink, bg) >= 4.5, "button text in {mode:?}/{contrast:?}: {variant:?}");
                }
            }
        }
    }
}

#[test]
fn native_shape_and_type_hierarchy_match_the_approved_control_language() {
    let theme = LinchpinTheme::load().expect("first-party theme assets parse");
    let light = theme.resolved(Mode::Light, Contrast::Standard).tokens;
    let dark = theme.resolved(Mode::Dark, Contrast::Standard).tokens;
    assert!(light.shape.radius.button < light.size.button / 2.0, "buttons are rounded rectangles, not capsules");
    assert!(light.shape.radius.control <= light.shape.radius.button);
    assert!(light.typography.title.size > light.typography.body.size);
    assert!(light.typography.body.line_height > light.typography.body.size);
    assert!(light.size.control.md >= light.typography.body.line_height);
    assert_eq!(light.shape.radius, dark.shape.radius, "appearance does not change geometry");
    assert!(craft_theme::relative_luminance(light.color.surface.background) > craft_theme::relative_luminance(dark.color.surface.background));
}

#[test]
fn retained_egui_motion_stops_and_recovers_with_resolved_preference_changes() {
    use craft_theme::MotionChoice;
    use craft_ui_shell::runtime::frame::FrameInput;
    struct MotionHost {
        theme: LinchpinTheme,
        choice: MotionChoice,
        observed: (f32, f32),
    }
    impl eframe::App for MotionHost {
        fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
            let mut root = self.theme.root_env(ctx);
            root.motion = self.choice;
            craft_ui_shell::shell::embed::before_input(ctx, |_| FrameInput::new(root));
        }
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            LinchpinTheme::apply_egui(ui);
            self.observed = (ui.style().animation_time, ui.style().scroll_animation.duration.max);
        }
    }
    let mut harness = egui_kittest::Harness::builder().build_eframe(|cc| {
        craft_ui_shell::install(
            &cc.egui_ctx,
            craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), std::sync::Arc::new(craft_window::system::NoWindows)),
        )
        .expect("fresh runtime");
        MotionHost { theme: LinchpinTheme::load().expect("valid theme"), choice: MotionChoice::Full, observed: (0.0, 0.0) }
    });
    // kittest intentionally disables animation for snapshots. Restore the native host default
    // here so this regression exercises preference changes rather than the harness's override.
    harness.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    harness.run();
    let ordinary = harness.state().observed;
    assert!(ordinary.0 > 0.0 && ordinary.1 > 0.0);
    for choice in [MotionChoice::Reduced, MotionChoice::Off] {
        harness.state_mut().choice = choice;
        harness.run();
        assert_eq!(harness.state().observed, (0.0, 0.0), "retained host animations must snap");
        harness.state_mut().choice = MotionChoice::Full;
        harness.run();
        assert_eq!(harness.state().observed, ordinary, "restoring full motion restores the theme durations");
    }
}
