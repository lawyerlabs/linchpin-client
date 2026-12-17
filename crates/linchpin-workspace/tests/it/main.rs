use egui::{Context, Pos2, RawInput, Rect, ScrollArea, vec2};
use linchpin_workspace::{Layout, Region, Shell, Side, pane_body};

#[test]
fn details_keep_scroll_offset_when_the_pane_moves_into_the_center() {
    let ctx = Context::default();
    let capture = |compact: bool| {
        let width = if compact { 520.0 } else { 1320.0 };
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 460.0))), ..RawInput::default() };
        let mut result = None;
        let mut output = ctx.run_ui(input, |ui| {
            let layout = Layout { rails: [false, false], panes: [false, !compact], supporting_center: compact };
            Shell::of(ui).show(ui, "test-workspace", layout, |ui, region| {
                if !matches!((compact, region), (true, Region::Center) | (false, Region::Pane(Side::End))) {
                    return;
                }
                ui.heading(if compact { "Details in center" } else { "Details at End" });
                pane_body(ui, "test-details-body", |ui| {
                    let scroll = ScrollArea::vertical().id_salt("details-scroll");
                    let scroll = if compact { scroll } else { scroll.vertical_scroll_offset(110.0) };
                    let out = scroll.show(ui, |ui| {
                        for index in 1..=50 {
                            ui.label(format!("Detail {index}"));
                        }
                    });
                    result = Some((out.id, out.state.clamped_offset().y));
                });
            });
        });
        output.textures_delta.clear();
        result.expect("details scroll area was rendered")
    };

    let (panel_id, panel_offset) = capture(false);
    let (center_id, center_offset) = capture(true);
    assert_eq!(panel_id, center_id);
    assert!(panel_offset > 0.0, "the test must start with details scrolled");
    assert!((panel_offset - center_offset).abs() < 1.0, "details jumped from {panel_offset} to {center_offset}");
}

#[test]
fn layout_preferences_restore_by_task_without_mixing_open_states_or_widths() {
    use linchpin_workspace::preferences::{LayoutStore, PanePreferences};
    let root = std::env::temp_dir().join(format!("linchpin-layout-roundtrip-{}", std::process::id()));
    let mut store = LayoutStore::load(root.clone()).expect("isolated layout store");
    let first = PanePreferences { open: [false, true], widths: [Some(17.5), Some(21.0)] };
    let second = PanePreferences { open: [true, false], widths: [None, Some(18.0)] };
    store.save("prepare", first).expect("save prepare layout");
    store.save("review", second).expect("save review layout");
    let restored = LayoutStore::load(root.clone()).expect("reopen");
    assert_eq!(restored.get("prepare"), first);
    assert_eq!(restored.get("review"), second);
    assert_ne!(restored.get("prepare"), restored.get("review"));
    assert!(store.save("prepare", PanePreferences { widths: [Some(f32::INFINITY), None], ..first }).is_err());
    assert_eq!(LayoutStore::load(root.clone()).expect("valid file remains").get("prepare"), first);
    std::fs::remove_dir_all(root).expect("clean synthetic preferences");
}

#[test]
fn unsupported_future_layout_preferences_are_preserved_without_overwriting() {
    use linchpin_workspace::preferences::LayoutStore;
    let root = std::env::temp_dir().join(format!("linchpin-layout-future-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("synthetic preference directory");
    let file = root.join("config.toml");
    let future = "schema_version = 999\n[extra]\nkeep = 'future data'\n";
    std::fs::write(&file, future).expect("future preferences");
    assert!(LayoutStore::load(root.clone()).is_err());
    assert_eq!(std::fs::read_to_string(file).expect("preserved file"), future);
    std::fs::remove_dir_all(root).expect("clean synthetic preferences");
}

#[test]
fn changing_preferred_width_rebalances_the_existing_panel_without_moving_its_body_identity() {
    use linchpin_workspace::set_preferred_widths;
    let ctx = Context::default();
    let capture = |width| {
        set_preferred_widths(&ctx, [Some(width), None]);
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 800.0))), ..RawInput::default() };
        let mut result = None;
        let mut output = ctx.run_ui(input, |ui| {
            Shell::of(ui).show(ui, "resize-test", Layout { rails: [false, false], panes: [true, false], supporting_center: false }, |ui, region| {
                if matches!(region, Region::Pane(Side::Start)) {
                    pane_body(ui, "retained-body", |ui| {
                        result = Some((ui.scope_id(), ui.available_width()));
                    });
                }
            });
        });
        output.textures_delta.clear();
        result.expect("Start pane is visible")
    };
    let (initial_id, initial_width) = capture(17.0);
    let (resized_id, resized_width) = capture(22.0);
    assert_eq!(initial_id, resized_id);
    assert!(resized_width > initial_width, "the native pane must reflect the preferred width");
}

#[test]
fn failed_layout_save_can_retry_the_same_values_without_losing_session_choice() {
    use linchpin_workspace::preferences::{LayoutStore, PanePreferences};
    let root = std::env::temp_dir().join(format!("linchpin-layout-retry-{}", std::process::id()));
    let mut store = LayoutStore::load(root.clone()).expect("isolated preferences");
    std::fs::create_dir_all(root.join("config.toml")).expect("block real settings write");
    let choice = PanePreferences { open: [true, false], widths: [Some(19.0), None] };
    assert!(store.save("prepare", choice).is_err());
    assert_eq!(store.get("prepare"), choice, "session choice survives a disk failure");
    std::fs::remove_dir(root.join("config.toml")).expect("unblock write");
    store.save("prepare", choice).expect("retry the unchanged choice");
    assert_eq!(LayoutStore::load(root.clone()).expect("reopen saved values").get("prepare"), choice);
    std::fs::remove_dir_all(root).expect("clean synthetic preferences");
}

#[test]
fn headers_align_and_reserve_actions_when_long_identity_mirrors_or_scales() {
    use craft_ui_shell::runtime::env::{Direction, Scale};
    use linchpin_workspace::{centre_header, pane_header, primary_action, secondary_action, start_header};
    let title = "A very long synthetic letter filename that must yield room to the review and cancel actions.pdf";
    let state = "Draft retained: this deliberately long status must remain accessible when its visual label is elided.";
    for rtl in [false, true] {
        for scale in [1.0, 1.5] {
            let ctx = Context::default();
            ctx.enable_accesskit();
            let theme = linchpin_theme::LinchpinTheme::load().expect("Linchpin theme");
            craft_ui_shell::install(
                &ctx,
                craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), std::sync::Arc::new(craft_window::system::NoWindows))
                    .system(craft_ui_shell::runtime::env::SystemReader::unwatched()),
            )
            .expect("shell install");
            let mut root = theme.root_env(&ctx);
            root.direction = if rtl { Direction::Rtl } else { Direction::Ltr };
            root.scale = Scale::new(scale);
            craft_ui_shell::shell::embed::before_input(&ctx, |_| craft_ui_shell::runtime::frame::FrameInput::new(root.clone()));
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), ..RawInput::default() };
            let (mut start, mut end, mut centre) = (None, None, None);
            let (mut primary, mut secondary) = (None, None);
            let mut output = ctx.run_ui(input, |ui| {
                linchpin_theme::LinchpinTheme::apply_egui(ui);
                Shell::of(ui).show(
                    ui,
                    "aligned-chrome",
                    Layout { rails: [false, false], panes: [true, true], supporting_center: false },
                    |ui, region| match region {
                        Region::Pane(Side::Start) => start = Some(start_header(ui, "Test", |_| {})),
                        Region::Pane(Side::End) => end = Some(ui.scope(|ui| pane_header(ui, |_| {}, |_| {})).response.rect),
                        Region::Center => {
                            centre = Some(centre_header(ui, title, Some(state), |ui| {
                                primary = Some(ui.scope(|ui| primary_action(ui, "Review", true)).response.rect);
                                secondary = Some(ui.scope(|ui| secondary_action(ui, "Cancel", true)).response.rect);
                            }));
                        }
                        Region::Rail(_) => {}
                    },
                );
            });
            output.textures_delta.clear();
            let (start, end, centre) = (start.expect("start header"), end.expect("end header"), centre.expect("centre header"));
            let (primary, secondary) = (primary.expect("primary action"), secondary.expect("secondary action"));
            let pixel = 1.0 / ctx.pixels_per_point();
            assert!((start.bottom() - end.bottom()).abs() <= pixel, "Start and End dividers align at scale {scale}");
            assert!((centre.bottom() - end.bottom()).abs() <= pixel, "centre divider aligns at scale {scale}: {centre:?} vs {end:?}");
            assert!((primary.height() - secondary.height()).abs() <= pixel, "actions share one height");
            assert!(centre.contains_rect(primary) && centre.contains_rect(secondary), "actions stay inside the header");
            let actions = primary.union(secondary);
            assert_eq!(actions.center().x < centre.center().x, rtl, "actions occupy logical End");
            let tree = output.platform_output.accesskit_update.expect("accessible header tree");
            let title_node = tree.nodes.iter().find(|(_, node)| node.label() == Some(title)).expect("full title remains accessible");
            assert!(tree.nodes.iter().any(|(_, node)| node.label() == Some(state)), "full status remains accessible");
            let title_bounds = title_node.1.bounds().expect("title bounds");
            let pixels = f64::from(ctx.pixels_per_point());
            if rtl {
                assert!(title_bounds.x0 >= f64::from(actions.right()) * pixels, "RTL identity yields to actions");
            } else {
                assert!(title_bounds.x1 <= f64::from(actions.left()) * pixels, "LTR identity yields to actions");
            }
        }
    }
}

#[test]
fn start_and_centre_chrome_share_one_layout() {
    use linchpin_workspace::{centre_header, primary_action, start_footer, start_header};
    let ctx = Context::default();
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1320.0, 460.0))), ..RawInput::default() };
    let mut header = None;
    let mut footer = None;
    let mut action = None;
    let mut pane = None;
    let mut centre = None;
    let mut output = ctx.run_ui(input, |ui| {
        Shell::of(ui).show(ui, "chrome-test", Layout { rails: [false, false], panes: [true, false], supporting_center: false }, |ui, region| {
            if !matches!(region, Region::Pane(Side::Start)) {
                return;
            }
            pane = Some(ui.max_rect());
            header = Some(start_header(ui, "Test", |_| {}));
            footer = Some(start_footer(ui, Some("Test Staff"), |_| {}));
        });
        Shell::of(ui).show(ui, "chrome-centre", Layout { rails: [false, false], panes: [false, false], supporting_center: false }, |ui, region| {
            if matches!(region, Region::Center) {
                let rect = centre_header(ui, "Synthetic letter.pdf", Some("Draft"), |ui| {
                    primary_action(ui, "Review", true);
                    action = Some(ui.min_rect());
                });
                centre = Some(rect);
            }
        });
    });
    output.textures_delta.clear();
    let (header, footer, pane) = (header.expect("header"), footer.expect("footer"), pane.expect("pane"));
    assert!(footer.top() >= header.bottom(), "footer must sit below the header");
    assert!(header.x_range().min >= pane.x_range().min && header.x_range().max <= pane.x_range().max, "header inside Start pane");
    assert!(footer.x_range().min >= pane.x_range().min && footer.x_range().max <= pane.x_range().max, "footer inside Start pane");
    let (centre, action) = (centre.expect("centre header"), action.expect("action region"));
    assert!(action.left() > centre.center().x, "actions sit in the trailing half of the centre header");
    assert!(action.right() <= centre.right(), "actions stay inside the centre header");
}

#[test]
fn settings_menu_opens_by_keyboard_and_escape_restores_its_focus() {
    use linchpin_workspace::{start_footer, start_header};
    let ctx = Context::default();
    ctx.enable_accesskit();
    let theme = linchpin_theme::LinchpinTheme::load().expect("Linchpin theme");
    craft_ui_shell::install(
        &ctx,
        craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), std::sync::Arc::new(craft_window::system::NoWindows))
            .system(craft_ui_shell::runtime::env::SystemReader::unwatched()),
    )
    .expect("shell install");
    let frame = |events| {
        craft_ui_shell::shell::embed::before_input(&ctx, |_| craft_ui_shell::runtime::frame::FrameInput::new(theme.root_env(&ctx)));
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..RawInput::default() };
        let mut output = ctx.run_ui(input, |ui| {
            linchpin_theme::LinchpinTheme::apply_egui(ui);
            Shell::of(ui).show(
                ui,
                "settings-keyboard",
                Layout { rails: [false, false], panes: [true, false], supporting_center: false },
                |ui, region| {
                    if matches!(region, Region::Pane(Side::Start)) {
                        start_header(ui, "Test", |_| {});
                        start_footer(ui, None, |_| {});
                    }
                },
            );
        });
        output.textures_delta.clear();
        output
    };
    let key = |key| {
        vec![
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE },
        ]
    };
    frame(vec![]);
    frame(key(egui::Key::Tab));
    let settings_focus = ctx.memory(|memory| memory.focused()).expect("Tab reaches Settings");
    frame(key(egui::Key::Enter));
    let open = frame(vec![]);
    assert!(
        open.platform_output.accesskit_update.expect("menu tree").nodes.iter().any(|(_, node)| node.label() == Some("Reset pane widths")),
        "keyboard activation reveals the real layout controls"
    );
    frame(key(egui::Key::Escape));
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(settings_focus), "Escape returns focus to Settings");
    assert!(!egui::Popup::is_any_open(&ctx), "Escape closes Settings");
}
