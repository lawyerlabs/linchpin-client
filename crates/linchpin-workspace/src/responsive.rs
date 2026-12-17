//! Single-surface composition for small native windows. No document or persisted layout state.

use crate::{Shell, translated};
use craft_ui_shell::{
    buttons::{ActiveLook, Arrangement, ToggleButton},
    contract::{Bind, Props, Show},
    runtime::{
        access,
        env::{Env, Word},
        focus,
    },
};
use egui::{Id, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Workspace,
    Navigate,
    Tools,
}

impl Surface {
    const ALL: [Self; 3] = [Self::Workspace, Self::Navigate, Self::Tools];
}

/// Session navigation is deliberately independent of desktop pane preferences.
#[derive(Default)]
pub struct MobileView {
    pub surface: Surface,
    active: bool,
    focus_destination: bool,
}

impl MobileView {
    /// Returns whether the composition changed. Entering moves real focus out of hidden panes.
    pub fn fit(&mut self, ui: &Ui) -> bool {
        let active = Shell::of(ui).is_mobile(ui);
        let changed = active != self.active;
        self.focus_destination |= active && changed;
        self.active = active;
        changed
    }

    /// App-driven navigation keeps actual focus on a destination that remains mounted.
    pub fn select(&mut self, surface: Surface) {
        self.surface = surface;
        self.focus_destination = true;
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// Reserve labelled Craft destination buttons before drawing the active surface.
    /// Ordinary Tab/Shift+Tab and Enter/Space reach every destination; no custom key model.
    pub fn navigation(
        &mut self,
        ui: &mut Ui,
        namespace: &'static str,
        enabled: bool,
        tools_available: bool,
        destinations: [(&'static str, &'static str); 3],
    ) -> Surface {
        let before = self.surface;
        if !enabled || (self.surface == Surface::Tools && !tools_available) {
            self.surface = Surface::Workspace;
        }
        let tokens = Env::of(ui).tokens.clone();
        egui::Panel::bottom(Id::unique((namespace, "mobile-destinations")))
            .frame(egui::Frame::new().fill(linchpin_theme::color(tokens.color.surface.background)).inner_margin(
                // The tray is centred; a narrower side margin keeps three destinations on one row at 260pt.
                egui::Margin::symmetric(tokens.space.gap.item.round() as i8, tokens.space.pad.regular.round() as i8),
            ))
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    // One floating tray. Craft owns the controls, focus, icons and selected plates.
                    egui::Frame::new()
                        .fill(linchpin_theme::color(tokens.color.surface.raised))
                        .corner_radius(tokens.shape.radius.window * 2.0)
                        .shadow(ui.visuals().popup_shadow)
                        .inner_margin(tokens.space.gap.tight)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = tokens.space.gap.tight;
                            let mut destination = |ui: &mut Ui, surface: Surface| {
                                let mut selected = self.surface == surface;
                                let was_selected = selected;
                                let mut button = ToggleButton::new(Word::plain(destinations[surface as usize].0), Bind::bound(&mut selected))
                                    .variant(craft_theme::Variant::GHOST)
                                    .active_look(ActiveLook::Pressed)
                                    .icon(crate::icon(destinations[surface as usize].1))
                                    .arrangement(Arrangement::Stacked)
                                    .role(craft_theme::TypeRole::Caption)
                                    .id(Id::unique((namespace, "mobile-navigation", surface as usize)))
                                    .enabled(enabled && (surface != Surface::Tools || tools_available));
                                if self.focus_destination && was_selected && enabled {
                                    button = button.request_focus(focus::FocusRequest::Take);
                                }
                                let out = button.show(ui);
                                if selected != was_selected {
                                    self.surface = surface;
                                    ui.ctx().request_repaint();
                                    // The destination remains mounted when its content changes; keep real focus here.
                                    focus::request(ui.ctx(), focus::FocusTarget::Id(out.response.id));
                                }
                            };
                            ui.horizontal_wrapped(|ui| {
                                for surface in Surface::ALL {
                                    destination(ui, surface);
                                }
                            });
                        });
                });
            });
        self.focus_destination = false;
        if before != self.surface {
            access::announce(ui.ctx(), translated(ui, destinations[self.surface as usize].0), access::Politeness::Polite);
            ui.ctx().request_repaint();
        }
        self.surface
    }
}

/// Quiet identity row for a single mobile surface; the task supplies its own heading.
pub fn header(ui: &mut Ui, title: &'static str) {
    let tokens = &Env::of(ui).tokens;
    egui::Frame::new().inner_margin(egui::Margin::symmetric(tokens.space.pad.regular.round() as i8, tokens.space.gap.item.round() as i8)).show(
        ui,
        |ui| {
            ui.set_min_width(ui.available_width());
            craft_ui_shell::display::Text::new(Word::plain(title)).role(craft_theme::TypeRole::Caption).show(ui);
        },
    );
}
