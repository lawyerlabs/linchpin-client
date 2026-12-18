//! Native firm task navigation and presentation.

use crate::add_signing::AddSigning;
use crate::ai_activity::{
    Activity, ActivityReadError, ActivityReader, AiReader, ConnectionAction, FIXTURE_RESPONSE, ModelConfiguration, ModelReader, SessionRead,
    SessionReadState,
};
use crate::ai_activity::{ProviderConnections, ProviderReader, SyntheticModelTestOutcome};
use crate::{Availability, Command, Fixture, FixtureRead, ServiceAvailability, SyntheticShareResult};
use craft_theme::{ControlSize, TypeRole, Variant};
use craft_ui_shell::{
    buttons::{Button, IconButton},
    contract::{Bind, Props, Show, Sizing},
    display::Text,
    notices::Notice,
    runtime::{
        env::{Env, Label, Word},
        frame::FrameInput,
    },
    text::TextField,
};
use linchpin_auth_client::Server;
use linchpin_theme::LinchpinTheme;
use linchpin_workspace::{self as workspace, Layout, Region, Shell, Side};
use std::{error::Error, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Task {
    Setup,
    People,
    Signing,
    Sharing,
    Email,
    Audit,
    AiActivity,
    System,
    Plan,
    AiModels,
    AiProviders,
}

impl Task {
    const SETUP_TASKS: [Self; 6] = [Self::People, Self::Signing, Self::Sharing, Self::Email, Self::Audit, Self::System];

    fn key(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::People => "people",
            Self::Signing => "signing",
            Self::Sharing => "sharing",
            Self::Email => "email",
            Self::Audit => "audit",
            Self::AiActivity => "ai-activity",
            Self::System => "system",
            Self::Plan => "plan-usage",
            Self::AiModels => "ai-models",
            Self::AiProviders => "ai-providers",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Setup => "Set up your firm",
            Self::People => "People & access",
            Self::Signing => "Signing setup",
            Self::Sharing => "Secure sharing",
            Self::Email => "Email delivery",
            Self::Audit => "Activity & audit",
            Self::AiActivity => "AI activity",
            Self::System => "System & backups",
            Self::Plan => "Plan & usage",
            Self::AiModels => "AI model configuration",
            Self::AiProviders => "AI provider connections",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Setup => "home",
            Self::People => "lock",
            Self::Signing => "pen_tool",
            Self::Sharing => "network",
            Self::Email => "mail",
            Self::Audit | Self::AiActivity | Self::Plan => "list",
            Self::System => "drive",
            Self::AiModels | Self::AiProviders => "settings",
        }
    }

    fn state(self) -> &'static str {
        match self {
            Self::Setup => "Firm setup has not been verified.",
            Self::People => "Unverified: firm membership has not been checked.",
            Self::Signing => "Unverified: signing readiness has not been confirmed.",
            Self::Sharing => "Unverified: firm sharing readiness has not been confirmed.",
            Self::Email => "Unverified: email delivery is unavailable.",
            Self::Audit => "Unverified: firm audit history is unavailable.",
            Self::System => "Unverified: no backup evidence is connected.",
            Self::Plan => "Usage is reported separately by Sign and Share.",
            Self::AiActivity => "Activity requires an authorized service.",
            Self::AiModels | Self::AiProviders => "Configuration requires an authorized service.",
        }
    }

    fn explanation(self) -> &'static str {
        match self {
            Self::Setup => "Open a task to see what can be verified for your firm.",
            Self::People => "Membership and device management require firm sign-in.",
            Self::Signing => "Signing provider setup requires an authorized Sign configuration service.",
            Self::Sharing => "Manage Share senders and devices, and check verification availability.",
            Self::Email => "Email settings and test delivery are unavailable.",
            Self::Audit => "Review firm activity and audit history.",
            Self::AiActivity => "Review provider connection changes and available workflow outcomes.",
            Self::System => "Service availability and backup readiness are checked separately.",
            Self::Plan => "Sign and Share each report their own monthly usage.",
            Self::AiProviders => "Review saved connections. This check does not contact providers.",
            Self::AiModels => "Review approved models, application access and the current rewrite assignment.",
        }
    }
}

type SyntheticModelTest = dyn Fn(&str) -> Result<SyntheticModelTestOutcome, ActivityReadError> + Send + Sync;

pub struct AdminApp {
    layout_store: Option<workspace::preferences::LayoutStore>,
    layout_error: bool,
    mobile: workspace::responsive::MobileView,
    theme: LinchpinTheme,
    task: Task,
    expanded: bool,
    previous_narrow: Option<bool>,
    focus_toggle: bool,
    focus_task: bool,
    details_expanded: bool,
    narrow_details: bool,
    details_view: usize,
    focus_details: bool,
    previous_details_room: Option<bool>,
    details_had_focus: bool,
    fixture: bool,
    focus_availability: bool,
    availability: ServiceAvailability,
    plan_usage: FixtureRead,
    live_plan: Result<Option<crate::plan_panel::PlanPanel>, &'static str>,
    focus_plan_usage: bool,
    ai_activity: FixtureRead,
    ai_fixture: Option<Activity>,
    session_activity: Option<SessionRead<Activity>>,
    session_models: Option<SessionRead<ModelConfiguration>>,
    session_providers: Option<SessionRead<ProviderConnections>>,
    synthetic_model_test: Option<std::sync::Arc<SyntheticModelTest>>,
    model_test_result: Option<(String, SessionRead<SyntheticModelTestOutcome>)>,
    focus_ai_read: bool,
    add_signing: Option<AddSigning>,
    focus_add_signing: bool,
    share_fixture: Option<SessionRead<SyntheticShareResult>>,
    share_management: Option<crate::share_panel::SharePanel>,
    focus_share_check: bool,
    workspace_auth: Option<crate::workspace_auth::Gate>,
    workspace_actor: Option<linchpin_auth_client::SessionInfo>,
    configured_plan: Result<Option<crate::plan_connection::Connection>, &'static str>,
    auth_state_dir: Option<PathBuf>,
    auth_server: Option<Server>,
    auth_server_text: String,
    auth_status: Option<(bool, String)>,
    announced_auth_status: Option<String>,
}

impl AdminApp {
    pub fn install(ctx: &egui::Context, fixture: Option<Fixture>) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let repaint = ctx.clone();
        let system = craft_ui_shell::runtime::env::SystemReader::start(move || repaint.request_repaint());
        Self::install_with_system(ctx, fixture, system)
    }

    /// Install with a caller-chosen OS appearance reader. Tests pass an unwatched reader so no
    /// watcher thread requests repaints outside the harness step.
    pub fn install_with_system(
        ctx: &egui::Context,
        fixture: Option<Fixture>,
        system: craft_ui_shell::runtime::env::SystemReader,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let theme = LinchpinTheme::load()?;
        craft_ui_shell::install(
            ctx,
            craft_ui_shell::InstallSpec::new(craft_host::target::ShellInfo::current(), Arc::new(craft_window::system::NoWindows)).system(system),
        )?;
        LinchpinTheme::install_fonts(ctx);
        let auth_state_dir = crate::default_state_dir();
        let auth_server = auth_state_dir.as_deref().and_then(linchpin_auth_client::load_server);
        let auth_server_text = auth_server.as_ref().map_or(String::new(), |server| server.as_str().to_owned());
        Ok(Self {
            layout_store: None,
            layout_error: false,
            mobile: workspace::responsive::MobileView::default(),
            theme,
            task: Task::Setup,
            expanded: true,
            previous_narrow: None,
            focus_toggle: false,
            focus_task: false,
            details_expanded: true,
            narrow_details: false,
            details_view: 0,
            focus_details: false,
            previous_details_room: None,
            details_had_focus: false,
            fixture: fixture.is_some(),
            focus_availability: false,
            availability: ServiceAvailability::new(fixture),
            plan_usage: FixtureRead::new(fixture),
            live_plan: if fixture == Some(Fixture::PartialBundle) {
                Ok(Some(crate::plan_panel::PlanPanel::new_partial_bundle_fixture()))
            } else {
                Ok(None)
            },
            focus_plan_usage: false,
            ai_activity: FixtureRead::new(fixture),
            ai_fixture: (fixture == Some(Fixture::Recover)).then(|| Activity::decode(FIXTURE_RESPONSE)).transpose()?,
            session_activity: None,
            session_models: None,
            session_providers: None,
            synthetic_model_test: None,
            model_test_result: None,
            focus_ai_read: false,
            add_signing: None,
            focus_add_signing: false,
            share_fixture: None,
            share_management: None,
            focus_share_check: false,
            workspace_auth: None,
            workspace_actor: None,
            configured_plan: Ok(None),
            auth_state_dir,
            auth_server,
            auth_server_text,
            auth_status: None,
            announced_auth_status: None,
        })
    }

    /// Install an explicitly synthetic check. Replacing it discards any old result.
    pub fn set_synthetic_share_check(&mut self, check: impl Fn() -> Result<SyntheticShareResult, ActivityReadError> + Send + Sync + 'static) {
        self.share_fixture = Some(SessionRead::new(AiReader::synthetic(check)));
        self.focus_share_check = false;
    }

    /// Install the available reads for the same staff session. Pass no readers at
    /// sign-out. Replacing the session discards visible records and disconnects
    /// the old workers' result channels before another read can begin.
    pub fn set_ai_readers(&mut self, activity: Option<ActivityReader>, models: Option<ModelReader>, providers: Option<ProviderReader>) {
        self.session_activity = activity.map(SessionRead::new);
        self.session_models = models.map(SessionRead::new);
        self.session_providers = providers.map(SessionRead::new);
        self.synthetic_model_test = None;
        self.model_test_result = None;
        self.ai_activity = FixtureRead::new(None);
        self.ai_fixture = None;
        self.focus_ai_read = false;
    }

    /// Install the stub-backed operation after setting the synthetic model reader.
    /// The operation must resolve the current test credential on each invocation.
    /// Setting or clearing the readers removes the operation and its result.
    pub fn set_synthetic_model_test(&mut self, test: impl Fn(&str) -> Result<SyntheticModelTestOutcome, ActivityReadError> + Send + Sync + 'static) {
        self.synthetic_model_test = Some(std::sync::Arc::new(test));
        self.model_test_result = None;
    }

    pub fn connect_plan(&mut self, connection: Result<Option<crate::plan_connection::Connection>, &'static str>) {
        if !self.fixture {
            self.live_plan = connection.map(|connection| connection.map(crate::plan_panel::PlanPanel::new));
        }
    }

    /// The native entry point requires shared Auth. Explicit synthetic fixtures use no credentials.
    pub fn require_workspace_sign_in(&mut self, ctx: &egui::Context, plan: Result<Option<crate::plan_connection::Connection>, &'static str>) {
        if self.fixture {
            return;
        }
        let server = self.auth_server.clone().or_else(|| plan.as_ref().ok().and_then(Option::as_ref).map(|plan| plan.auth_server().clone()));
        self.configured_plan = plan;
        self.workspace_auth = Some(crate::workspace_auth::Gate::new(self.auth_state_dir.clone(), server, ctx));
    }

    fn workspace_ready(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(gate) = &mut self.workspace_auth else { return true };
        gate.poll(ui.ctx());
        let Some((server, actor)) = gate.current() else {
            if self.workspace_actor.take().is_some() {
                self.live_plan = Ok(None);
                self.share_management = None;
                self.set_ai_readers(None, None, None);
                self.task = Task::Setup;
                self.mobile.surface = workspace::responsive::Surface::Workspace;
                self.auth_status = None;
                self.announced_auth_status = None;
            }
            if let Some(gate) = &mut self.workspace_auth {
                gate.show(ui);
            }
            return false;
        };
        let server = server.clone();
        let actor = actor.clone();
        if self.workspace_actor.as_ref() != Some(&actor) {
            self.auth_server_text = server.as_str().to_owned();
            self.auth_server = Some(server.clone());
            self.workspace_actor = Some(actor.clone());
            self.share_management = None;
            let plan = self.configured_plan.clone().and_then(|plan| {
                plan.map(|mut connection| {
                    if connection.auth_server().as_str() != server.as_str() {
                        return Err("Plan services belong to a different firm Auth server.");
                    }
                    connection.bind_actor(&actor);
                    Ok(connection)
                })
                .transpose()
            });
            self.connect_plan(plan);
            self.focus_task = true;
        }
        let share = std::env::var_os("LINCHPIN_ADMIN_SHARE_CONFIG")
            .and_then(|path| crate::share_management::Connection::load(std::path::Path::new(&path)).ok())
            .filter(|connection| connection.auth_server().as_str() == server.as_str());
        let unchanged = match (&self.share_management, &share) {
            (Some(panel), Some(connection)) => panel.same_connection(connection),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.share_management = share.map(|mut connection| {
                connection.bind_actor(&actor);
                crate::share_panel::SharePanel::new(connection)
            });
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        true
    }

    fn start_footer(&mut self, ui: &mut egui::Ui) {
        let account = self.workspace_actor.as_ref().map(|actor| actor.display_name.clone());
        if let Some(account) = account {
            workspace::start_footer_with_profile(ui, &account, |ui| {
                if let Some(gate) = &mut self.workspace_auth
                    && ui.button(localized(ui, "Sign out").as_str()).clicked()
                {
                    gate.sign_out(ui.ctx());
                    ui.ctx().request_repaint();
                }
            });
        } else {
            workspace::start_footer(ui, None, |_| {});
        }
    }

    pub fn enable_layout_preferences(&mut self, ctx: &egui::Context) {
        match workspace::preferences::load_for_app("admin") {
            Ok(store) => {
                let saved = store.get(self.task.key());
                self.expanded = saved.open[0];
                self.details_expanded = saved.open[1];
                workspace::set_preferred_widths(ctx, saved.widths);
                self.layout_store = Some(store);
            }
            Err(_) => self.layout_error = true,
        }
    }

    fn persist_layout(&mut self, ctx: &egui::Context) {
        if self.mobile.active() || self.previous_narrow == Some(true) || ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        if let Some(store) = &mut self.layout_store {
            let value =
                workspace::preferences::PanePreferences { open: [self.expanded, self.details_expanded], widths: workspace::preferred_widths(ctx) };
            self.layout_error = store.save(self.task.key(), value).is_err();
        }
    }

    fn select(&mut self, ctx: &egui::Context, task: Task, replace: bool) {
        self.persist_layout(ctx);
        if self.task == Task::Sharing
            && task != Task::Sharing
            && let Some(panel) = &mut self.share_management
        {
            panel.leave();
        }
        self.task = task;
        if let Some(store) = &self.layout_store {
            let saved = store.get(task.key());
            self.expanded = saved.open[0];
            self.details_expanded = saved.open[1];
            workspace::set_preferred_widths(ctx, saved.widths);
        }
        self.narrow_details = false;
        self.focus_availability = false;
        self.focus_ai_read = false;
        if let Ok(Some(plan)) = &mut self.live_plan {
            plan.clear_receipt();
        }
        self.focus_plan_usage = false;
        self.focus_task = true;
        ctx.request_repaint();
        if self.mobile.active() {
            self.mobile.surface = workspace::responsive::Surface::Workspace;
        } else if replace {
            self.expanded = false;
        }
    }

    fn navigation(&mut self, ui: &mut egui::Ui, labels: bool, replace: bool) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            for task in [Task::Setup].into_iter().chain(Task::SETUP_TASKS).chain([Task::Plan]) {
                let selected = task == self.task
                    || matches!((task, self.task), (Task::Audit, Task::AiActivity) | (Task::System, Task::AiModels | Task::AiProviders));
                let (response, activated) = if labels {
                    let label = localized(ui, task.label());
                    let tokens = &Env::of(ui).tokens;
                    let gap = egui::Atom::grow();
                    let row = if Env::of(ui).direction.is_rtl() {
                        egui::Button::selectable(selected, (gap, label.as_str()))
                    } else {
                        egui::Button::selectable(selected, (label.as_str(), gap))
                    }
                    .wrap();
                    let row = if selected { row.fill(linchpin_theme::color(tokens.color.state.selected)) } else { row };
                    let height = if self.mobile.active() { tokens.size.control.sm } else { tokens.size.control.md };
                    let response = ui.add_sized([ui.available_width(), height], row);
                    let activated = response.clicked();
                    (response, activated)
                } else {
                    let button = IconButton::new(workspace::icon(task.icon()))
                        .label(Word::plain(task.label()))
                        .tooltip(Word::plain(task.label()))
                        .selected(selected)
                        .id(egui::Id::unique(("admin-navigation", task.label())))
                        .show(ui);
                    let activated = button.clicked();
                    (button.response, activated)
                };
                if response.has_focus() {
                    response.scroll_to_me(None);
                }
                if activated {
                    self.select(ui.ctx(), task, replace);
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    fn navigation_header(&mut self, ui: &mut egui::Ui, show_title: bool) {
        let label = if self.expanded { "Collapse navigation" } else { "Expand navigation" };
        let restore = std::mem::take(&mut self.focus_toggle);
        let toggle = |ui: &mut egui::Ui| {
            if workspace::pane_toggle(ui, egui::Id::unique("admin-toggle"), Side::Start, label, self.expanded, restore, None) {
                self.expanded = !self.expanded;
                self.focus_availability = false;
                self.focus_ai_read = false;
                self.focus_toggle = true;
            }
        };
        if show_title {
            workspace::start_header(ui, "Admin", toggle);
        } else {
            workspace::pane_header(ui, |_| {}, toggle);
        }
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        let label = if self.details_expanded { "Collapse task details" } else { "Expand task details" };
        let expanded = self.details_expanded;
        let restore = std::mem::take(&mut self.focus_details);
        workspace::pane_header(
            ui,
            |ui| {
                if expanded {
                    workspace::pane_title(ui, "Details");
                }
            },
            |ui| {
                if workspace::pane_toggle(ui, egui::Id::unique("admin-details"), Side::End, label, expanded, restore, None) {
                    self.details_expanded = !expanded;
                    self.focus_details = true;
                }
            },
        );
        if self.details_expanded {
            self.details_body(ui);
        }
    }

    fn details_body(&mut self, ui: &mut egui::Ui) {
        workspace::pane_body(ui, "admin-details-content", |ui| {
            if self.mobile.active() {
                Text::new(Word::plain(self.task.label())).role(TypeRole::Heading).show(ui);
            } else {
                pane_context(ui, self.task.label());
            }
            self.details_views(ui);
        });
    }

    fn details_views(&mut self, ui: &mut egui::Ui) {
        let strip = if self.mobile.active() { workspace::compact_strip } else { workspace::strip };
        strip(ui, "Task detail views", &mut self.details_view, [("Details", "info"), ("Backup evidence", "drive")]);
        egui::ScrollArea::vertical().id_salt("admin-details-scroll").show(ui, |ui| {
            let (title, description) = if self.details_view == 1 {
                (
                    "Backup evidence",
                    "Backup readiness requires evidence from the component that owns backups. A service response cannot verify recovery.",
                )
            } else if self.fixture {
                ("What the check verifies", "The fixture exercises the availability check and retry. It cannot verify a firm service or backup.")
            } else {
                ("What the check verifies", "Service availability requires staff sign-in and a status response from the service that owns the data.")
            };
            Text::new(Word::plain(title)).role(TypeRole::Heading).show(ui);
            Text::new(Word::plain(description)).show(ui);
        });
    }

    fn task(&mut self, ui: &mut egui::Ui) {
        let focus = std::mem::take(&mut self.focus_task);
        workspace::task_header(ui, self.task.label(), self.task.state(), focus, |ui| {
            if self.task == Task::System && self.fixture {
                self.availability_action(ui);
            }
        });
        workspace::pane_body(ui, "admin-task-content", |ui| {
            if self.layout_error {
                Text::new(Word::plain("Layout preferences unavailable. Session layout is retained.")).show(ui);
            }
            let fixture_notice = if self.task == Task::AiActivity {
                match &self.session_activity {
                    Some(session) if session.is_synthetic() => Some("Synthetic service. No firm services contacted."),
                    None if self.ai_activity.state() != Availability::Unavailable => Some("Synthetic fixture. No firm services contacted."),
                    _ => None,
                }
            } else if self.task == Task::AiProviders {
                self.session_providers.as_ref().is_some_and(SessionRead::is_synthetic).then_some("Synthetic service. No firm services contacted.")
            } else if self.task == Task::AiModels {
                self.session_models.as_ref().is_some_and(SessionRead::is_synthetic).then_some("Synthetic service. No firm services contacted.")
            } else {
                (self.fixture || matches!(self.task, Task::Sharing | Task::System) && self.share_fixture.is_some())
                    .then_some("Synthetic fixture. No firm services contacted.")
            };
            if let Some(notice) = fixture_notice {
                Text::new(Word::plain(notice)).show(ui);
            }
            ui.separator();
            egui::ScrollArea::vertical().id_salt(self.task.label()).show(ui, |ui| {
                Text::new(Word::plain(self.task.explanation())).show(ui);
                ui.add_space(Env::of(ui).tokens.space.gap.section);
                match self.task {
                    Task::Setup => {
                        for task in Task::SETUP_TASKS {
                            ui.horizontal_wrapped(|ui| {
                                if Button::new(Word::plain(task.label())).variant(Variant::GHOST).show(ui).clicked() {
                                    self.select(ui.ctx(), task, false);
                                }
                                Text::new(Word::plain(task.state())).show(ui);
                            });
                            ui.separator();
                        }
                    }
                    Task::Signing if self.fixture => self.add_signing(ui),
                    Task::Sharing => {
                        if let Some(panel) = &mut self.share_management {
                            panel.show(ui);
                        } else {
                            live_read_status(ui, "Share sender management is unavailable until the private service is configured.");
                        }
                        if self.share_fixture.is_some() {
                            self.share_verification(ui);
                        }
                    }
                    Task::People => self.people(ui),
                    Task::Plan => self.plan_usage(ui),
                    Task::System => {
                        self.availability(ui);
                        if self.share_fixture.is_some() {
                            section_heading(ui, "Share verification");
                            live_read_status(ui, self.share_status());
                            Text::new(Word::plain("Last successful Share backup: Unverified")).show(ui);
                            Text::new(Word::plain("Last verified Share restore: Unverified")).show(ui);
                            if Button::new(Word::plain(Task::Sharing.label())).show(ui).clicked() {
                                self.select(ui.ctx(), Task::Sharing, false);
                            }
                        }
                        for task in [Task::AiProviders, Task::AiModels] {
                            if Button::new(Word::plain(task.label())).show(ui).clicked() {
                                self.select(ui.ctx(), task, false);
                            }
                        }
                    }
                    Task::AiProviders => {
                        self.ai_providers(ui);
                        if Button::new(Word::plain("Back to System & backups")).show(ui).clicked() {
                            self.select(ui.ctx(), Task::System, false);
                        }
                    }
                    Task::AiModels => {
                        self.ai_models(ui);
                        if Button::new(Word::plain("Back to System & backups")).show(ui).clicked() {
                            self.select(ui.ctx(), Task::System, false);
                        }
                        if self.task == Task::AiModels
                            && let Some(session) = &self.session_models
                            && let SessionReadState::Loaded(models) = &session.state
                        {
                            let test = self.synthetic_model_test.as_ref().filter(|_| session.is_synthetic() && models.synthetic);
                            Self::model_records(ui, models, test, &mut self.model_test_result);
                        }
                    }
                    Task::Audit => {
                        Text::new(Word::plain("Firm audit history is unavailable in this build.")).show(ui);
                        if Button::new(Word::plain(Task::AiActivity.label())).show(ui).clicked() {
                            self.select(ui.ctx(), Task::AiActivity, false);
                        }
                    }
                    Task::AiActivity => {
                        self.ai_activity(ui);
                        if Button::new(Word::plain("Back to Activity & audit")).show(ui).clicked() {
                            self.select(ui.ctx(), Task::Audit, false);
                        }
                        if self.task == Task::AiActivity
                            && let Some(activity) = self.activity_records()
                        {
                            Self::ai_records(ui, activity);
                        }
                    }
                    _ => {
                        Text::new(Word::plain("Unavailable in this build")).show(ui);
                    }
                }
            });
        });
    }

    fn add_signing(&mut self, ui: &mut egui::Ui) {
        let Some(stage) = &mut self.add_signing else {
            if Button::new(Word::plain("Add signing")).show(ui).clicked() {
                self.add_signing = Some(AddSigning::default());
                self.focus_add_signing = true;
            }
            return;
        };
        section_heading(ui, "Add signing");
        live_read_status(ui, stage.status());
        if *stage == AddSigning::Review {
            for detail in AddSigning::REVIEW_DETAILS {
                Text::new(Word::plain(detail)).show(ui);
            }
        }
        if matches!(*stage, AddSigning::InvitationFailed | AddSigning::InvitationCaptured) {
            Text::new(Word::plain("Signing completion: Unverified")).show(ui);
            Text::new(Word::plain("Recovery: Unverified")).show(ui);
        }
        if matches!(*stage, AddSigning::Review | AddSigning::InvitationFailed | AddSigning::InvitationCaptured)
            && Button::new(Word::plain("Change prerequisites")).show(ui).clicked()
        {
            *stage = AddSigning::MissingPrerequisite;
            self.focus_add_signing = true;
            return;
        }
        let label = stage.next_action().unwrap_or("Return to Signing setup");
        let button = Button::new(Word::plain(label)).show(ui);
        if std::mem::take(&mut self.focus_add_signing) {
            button.request_focus();
            button.scroll_to_me(None);
        }
        if button.clicked() {
            if stage.next_action().is_some() {
                stage.advance();
                self.focus_add_signing = true;
            } else {
                self.add_signing = None;
                self.focus_task = true;
            }
        }
    }

    fn share_status(&self) -> &'static str {
        match self.share_fixture.as_ref().map(|check| &check.state) {
            None => "Share verification is unavailable until the authorized Share operation is connected.",
            Some(SessionReadState::Idle) => "Ready to check a synthetic Share installation.",
            Some(SessionReadState::Loading(_)) => "Checking the synthetic Share service and recipient link…",
            Some(SessionReadState::Loaded(result)) => result.label(),
            Some(SessionReadState::Failed(ActivityReadError::Denied | ActivityReadError::SignInRequired)) => "The synthetic service refused access.",
            Some(SessionReadState::Failed(ActivityReadError::InvalidOrigin)) => "The Share origin is invalid.",
            Some(SessionReadState::Failed(ActivityReadError::InvalidResponse)) => "The Share response could not be verified.",
            Some(SessionReadState::Failed(ActivityReadError::Unavailable | ActivityReadError::Transport)) => {
                "The synthetic service could not be reached."
            }
        }
    }

    fn share_verification(&mut self, ui: &mut egui::Ui) {
        let status = self.share_status();
        let Some(check) = &mut self.share_fixture else {
            live_read_status(ui, status);
            return;
        };
        live_read_status(ui, status);
        let busy = matches!(check.state, SessionReadState::Loading(_));
        let retry = matches!(check.state, SessionReadState::Failed(_) | SessionReadState::Loaded(SyntheticShareResult::RecipientFailed));
        let label = if retry { "Retry Share verification" } else { "Run synthetic Share check" };
        let action = Button::new(Word::plain(label)).enabled(!busy).show(ui);
        if self.focus_share_check && !busy {
            if ui.memory(|memory| memory.focused().is_none_or(|id| id == action.id)) {
                action.request_focus();
            }
            self.focus_share_check = false;
        }
        if action.clicked() {
            self.focus_share_check = true;
            check.start(ui.ctx().clone());
        }
    }

    /// Staff administration lives in the Auth service's browser page at `/admin`. Admin stores only
    /// the non-secret origin and never displays or infers any administrator authority: the Auth
    /// browser session decides who administers staff.
    fn people(&mut self, ui: &mut egui::Ui) {
        match &self.auth_server {
            Some(server) => ui.label(format!("Saved Auth server: {}", server.as_str())),
            None => ui.label("Auth server not configured."),
        };
        self.announce_auth_status(ui.ctx());
        if let Some((bad, message)) = &self.auth_status {
            let tone = if *bad { craft_theme::variant::Tone::Bad } else { craft_theme::variant::Tone::Info };
            Notice::new(tone, message.clone()).show(ui);
        }
        if self.workspace_auth.is_none() {
            Text::new(Word::plain("Auth server")).role(TypeRole::Caption).show(ui);
            TextField::new("Auth server", Bind::bound(&mut self.auth_server_text)).sizing(Sizing::FillWidth).show(ui);
        }
        ui.horizontal_wrapped(|ui| {
            if self.workspace_auth.is_none() && Button::new(Word::plain("Save")).show(ui).clicked() {
                self.save_auth_server();
            }
            let opened = Button::new(Word::plain("Open staff management")).enabled(self.auth_server.is_some()).show(ui).clicked();
            if opened {
                self.open_staff_management();
            }
        });
    }

    fn save_auth_server(&mut self) {
        let Ok(server) = linchpin_auth_client::Server::parse(&self.auth_server_text) else {
            self.set_auth_status(true, "Auth server address must be an https origin.");
            return;
        };
        let saved = self.auth_state_dir.as_deref().is_some_and(|dir| linchpin_auth_client::save_server(dir, &server).is_ok());
        if saved {
            self.auth_server = Some(server);
            self.set_auth_status(false, "Auth server saved.");
        } else {
            self.set_auth_status(true, "The Auth server address could not be saved.");
        }
    }

    fn open_staff_management(&mut self) {
        let Some(server) = &self.auth_server else { return };
        let url = crate::staff_management_url(server);
        // The launcher reports its exit status on a channel that is deliberately dropped here:
        // waiting on it would block the UI thread, and dropping it never closes the browser.
        match linchpin_auth_client::open_browser(&url) {
            // A started launcher is not proof a browser opened, so the address stays visible.
            Ok(_) => self.set_auth_status(
                false,
                &format!(
                    "Asked your browser to open staff management. If nothing opened, open this address: {url}. Auth decides administrator access."
                ),
            ),
            Err(_) => self.set_auth_status(true, &format!("Could not open the browser. Open this address: {url}")),
        }
    }

    fn set_auth_status(&mut self, bad: bool, message: &str) {
        self.auth_status = Some((bad, message.to_owned()));
        // Each action result is new, so repeat it even when the text matches the last one.
        self.announced_auth_status = None;
    }

    fn announce_auth_status(&mut self, ctx: &egui::Context) {
        if let Some((_, message)) = &self.auth_status
            && self.announced_auth_status.as_deref() != Some(message.as_str())
        {
            craft_ui_shell::runtime::access::announce(ctx, message, craft_ui_shell::runtime::access::Politeness::Polite);
            self.announced_auth_status = Some(message.clone());
        }
    }

    fn ai_activity(&mut self, ui: &mut egui::Ui) {
        let (label, can_load, retry) = if let Some(session) = &self.session_activity {
            match &session.state {
                SessionReadState::Idle => ("Ready to load AI activity.", true, false),
                SessionReadState::Loading(_) => ("Loading AI activity…", false, false),
                SessionReadState::Loaded(activity) if activity.events.is_empty() && activity.synthetic_runs.is_empty() => {
                    ("No AI activity is retained.", true, false)
                }
                SessionReadState::Loaded(_) => ("AI activity loaded.", true, false),
                SessionReadState::Failed(ActivityReadError::SignInRequired) => ("Firm sign-in is required to view AI activity.", false, false),
                SessionReadState::Failed(ActivityReadError::Denied) => ("Access to AI activity was denied.", true, false),
                SessionReadState::Failed(ActivityReadError::Unavailable) => ("AI activity is temporarily unavailable.", true, true),
                SessionReadState::Failed(ActivityReadError::InvalidResponse | ActivityReadError::InvalidOrigin) => {
                    ("The AI activity response could not be verified.", true, true)
                }
                SessionReadState::Failed(ActivityReadError::Transport) => ("The AI service could not be reached. Try again.", true, true),
            }
        } else {
            let state = self.ai_activity.state();
            let label = match state {
                Availability::Unavailable => "AI activity is unavailable until firm sign-in and the AI service are connected.",
                Availability::Idle => "Ready to load the synthetic activity.",
                Availability::Loading => "Loading synthetic AI activity…",
                Availability::Empty => "The synthetic ledger contains no AI activity.",
                Availability::Denied => "The synthetic activity request was denied.",
                Availability::Failed => "The synthetic activity could not be loaded. Try again.",
                Availability::FixtureReachable => "Synthetic AI activity loaded.",
            };
            let retry = state == Availability::Failed;
            (label, self.ai_activity.can_run(if retry { Command::Retry } else { Command::Refresh }), retry)
        };

        live_read_status(ui, label);
        if self.session_activity.is_some() || self.ai_activity.state() != Availability::Unavailable {
            let action = Button::new(Word::plain(if retry { "Retry AI activity" } else { "Load AI activity" })).enabled(can_load).show(ui);
            if self.focus_ai_read && can_load {
                let focus_elsewhere = ui.memory(|memory| memory.focused().is_some_and(|id| id != action.id));
                if self.session_activity.is_none() || !focus_elsewhere {
                    action.request_focus();
                }
                self.focus_ai_read = false;
            }
            if action.clicked() {
                self.focus_ai_read = true;
                if let Some(session) = &mut self.session_activity {
                    session.start(ui.ctx().clone());
                } else {
                    self.ai_activity.dispatch(if retry { Command::Retry } else { Command::Refresh });
                }
                ui.ctx().request_repaint();
            }
        }
    }

    fn plan_usage(&mut self, ui: &mut egui::Ui) {
        match &mut self.live_plan {
            Ok(Some(plan)) => {
                plan.show(ui, self.workspace_auth.is_none());
                return;
            }
            Err(message) => {
                live_read_status(ui, message);
                return;
            }
            Ok(None) => {}
        }
        let state = self.plan_usage.state();
        live_read_status(ui, crate::plan_usage::status_label(state));
        for (product, example) in crate::plan_usage::PRODUCTS {
            section_heading(ui, product);
            Text::new(Word::plain(crate::plan_usage::usage_label(state, example))).show(ui);
        }
        if state == Availability::FixtureReachable {
            Text::new(Word::plain(crate::plan_usage::SYNTHETIC_OBSERVATION)).show(ui);
        }
        if state != Availability::Unavailable {
            let (command, label) = if state == Availability::Failed {
                (Command::Retry, "Retry synthetic usage check")
            } else {
                (Command::Refresh, "Check synthetic usage")
            };
            let can_run = self.plan_usage.can_run(command);
            let action = Button::new(Word::plain(label)).enabled(can_run).show(ui);
            if self.focus_plan_usage && can_run {
                if ui.memory(|memory| memory.focused().is_none_or(|id| id == action.id)) {
                    action.request_focus();
                    action.scroll_to_me(None);
                }
                self.focus_plan_usage = false;
            }
            if action.clicked() {
                self.focus_plan_usage = true;
                self.plan_usage.dispatch(command);
                ui.ctx().request_repaint();
            }
        }
    }

    fn ai_providers(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &mut self.session_providers else {
            live_read_status(ui, "Provider connections are unavailable until firm sign-in and the AI service are connected.");
            return;
        };
        let (status, can_load) = match &session.state {
            SessionReadState::Idle => ("Ready to load provider connections.", true),
            SessionReadState::Loading(_) => ("Loading provider connections…", false),
            SessionReadState::Loaded(connections) if connections.providers.is_empty() => {
                ("No AI provider connections meet the current configuration requirements.", true)
            }
            SessionReadState::Loaded(_) => ("Saved provider connections loaded.", true),
            SessionReadState::Failed(ActivityReadError::SignInRequired) => ("Firm sign-in is required to view provider connections.", false),
            SessionReadState::Failed(ActivityReadError::Denied) => ("Access to provider connections was denied.", true),
            SessionReadState::Failed(ActivityReadError::Unavailable) => ("Provider connections are temporarily unavailable.", true),
            SessionReadState::Failed(ActivityReadError::InvalidResponse | ActivityReadError::InvalidOrigin) => {
                ("The provider connections response could not be verified.", true)
            }
            SessionReadState::Failed(ActivityReadError::Transport) => ("The AI service could not be reached. Try again.", true),
        };
        live_read_status(ui, status);
        let action = Button::new(Word::plain("Load provider connections")).enabled(can_load).show(ui);
        if self.focus_ai_read && can_load {
            if ui.memory(|memory| memory.focused().is_none_or(|id| id == action.id)) {
                action.request_focus();
            }
            self.focus_ai_read = false;
        }
        if action.clicked() {
            self.focus_ai_read = true;
            session.start(ui.ctx().clone());
            ui.ctx().request_repaint();
        }
        if let SessionReadState::Loaded(connections) = &session.state {
            for provider in &connections.providers {
                ui.label(provider.name());
            }
        }
    }

    fn ai_models(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &mut self.session_models else {
            live_read_status(ui, "Model configuration is unavailable until firm sign-in and the AI service are connected.");
            return;
        };
        let (status, can_load, retry) = match &session.state {
            SessionReadState::Idle => ("Ready to load model configuration.", true, false),
            SessionReadState::Loading(_) => ("Loading model configuration…", false, false),
            SessionReadState::Loaded(models) if models.synthetic => ("Synthetic model configuration loaded.", true, false),
            SessionReadState::Loaded(_) => ("Model configuration loaded.", true, false),
            SessionReadState::Failed(ActivityReadError::SignInRequired) => ("Firm sign-in is required to view model configuration.", false, false),
            SessionReadState::Failed(ActivityReadError::Denied) => ("Access to model configuration was denied.", true, false),
            SessionReadState::Failed(ActivityReadError::Unavailable) => ("Model configuration is temporarily unavailable.", true, true),
            SessionReadState::Failed(ActivityReadError::InvalidResponse | ActivityReadError::InvalidOrigin) => {
                ("The model configuration response could not be verified.", true, true)
            }
            SessionReadState::Failed(ActivityReadError::Transport) => ("The AI service could not be reached. Try again.", true, true),
        };
        live_read_status(ui, status);
        let label = if retry { "Retry model configuration" } else { "Load model configuration" };
        let action = Button::new(Word::plain(label)).enabled(can_load).show(ui);
        if self.focus_ai_read && can_load {
            if ui.memory(|memory| memory.focused().is_none_or(|id| id == action.id)) {
                action.request_focus();
            }
            self.focus_ai_read = false;
        }
        if action.clicked() {
            self.model_test_result = None;
            self.focus_ai_read = true;
            session.start(ui.ctx().clone());
            ui.ctx().request_repaint();
        }
    }

    fn model_records(
        ui: &mut egui::Ui,
        models: &ModelConfiguration,
        test: Option<&std::sync::Arc<SyntheticModelTest>>,
        result: &mut Option<(String, SessionRead<SyntheticModelTestOutcome>)>,
    ) {
        let gap = Env::of(ui).tokens.space.gap.section;
        ui.add_space(gap);
        section_heading(ui, "Approved models");
        if models.catalog.is_empty() {
            Text::new(Word::plain("No models are approved.")).show(ui);
        }
        for model in &models.catalog {
            ui.label(format!("{} ({})", model.label, model.model));
            Text::new(localized(ui, "Catalog ID {id}").as_str().replace("{id}", &model.id)).show(ui);
            if let Some(test) = test {
                let label = localized(ui, "Simulate model test for {model}").as_str().replace("{model}", &model.id);
                let running_model = result.as_ref().and_then(|(id, operation)| matches!(operation.state, SessionReadState::Loading(_)).then_some(id));
                let loading = running_model == Some(&model.id);
                if Button::new(label).enabled(running_model.is_none() || loading).loading(loading).show(ui).clicked() {
                    let test = test.clone();
                    let model_id = model.id.clone();
                    let mut operation = SessionRead::new(crate::ai_activity::AiReader::synthetic(move || test(&model_id)));
                    operation.start(ui.ctx().clone());
                    *result = Some((model.id.clone(), operation));
                }
                if let Some((id, operation)) = result.as_ref().filter(|(id, _)| id == &model.id) {
                    use SyntheticModelTestOutcome::{AccessOnly, Completion, Failed, StaleResult, TargetUnavailable};

                    let status = match operation.state {
                        SessionReadState::Idle => "Ready to simulate the model test.",
                        SessionReadState::Loading(_) => "Simulating the model test…",
                        SessionReadState::Loaded(Completion) => "The simulation produced a completion.",
                        SessionReadState::Loaded(AccessOnly) => "The simulation verified access only.",
                        SessionReadState::Loaded(Failed) => "The model test simulation failed.",
                        SessionReadState::Loaded(TargetUnavailable) => "The model test target is unavailable. Reload model configuration.",
                        SessionReadState::Loaded(StaleResult) => "Model configuration changed during the test. Reload it and try again.",
                        SessionReadState::Failed(ActivityReadError::SignInRequired) => "Sign-in is required to simulate the model test.",
                        SessionReadState::Failed(ActivityReadError::Denied) => "Permission to simulate the model test was denied.",
                        SessionReadState::Failed(ActivityReadError::Unavailable) => "The model test simulation is temporarily unavailable.",
                        SessionReadState::Failed(ActivityReadError::Transport) => "The AI service could not be reached. Try again.",
                        SessionReadState::Failed(ActivityReadError::InvalidResponse | ActivityReadError::InvalidOrigin) => {
                            "The model test simulation response could not be verified."
                        }
                    };
                    ui.push_id(id, |ui| live_read_status(ui, status));
                }
            }
        }

        ui.add_space(gap);
        section_heading(ui, "Application access and assignments");
        if models.surfaces.is_empty() {
            Text::new(Word::plain("No application surfaces are configured.")).show(ui);
        }
        for surface in &models.surfaces {
            let heading = Text::new(surface.id.clone()).role(TypeRole::Heading).show(ui);
            ui.ctx().accesskit_node_builder(heading.id, |node| {
                node.set_role(egui::accesskit::Role::Heading);
                node.set_label(surface.id.as_str());
                node.set_level(3);
            });
            if surface.granted.is_empty() {
                Text::new(Word::plain("No models granted.")).show(ui);
            } else {
                let label = localized(ui, "Granted models ({models})").as_str().replace("{models}", &surface.granted.join(", "));
                Text::new(label).show(ui);
            }
            if let Some(assignment) = &surface.assignment {
                let label = if assignment.connection_available {
                    "Rewrite uses {model} (connection available)"
                } else {
                    "Rewrite uses {model} (connection unavailable)"
                };
                Text::new(localized(ui, label).as_str().replace("{model}", &assignment.model_id)).show(ui);
            } else {
                Text::new(Word::plain("No rewrite assignment.")).show(ui);
            }
        }
    }

    fn activity_records(&self) -> Option<&Activity> {
        if let Some(session) = &self.session_activity {
            return match &session.state {
                SessionReadState::Loaded(records) => Some(records),
                _ => None,
            };
        }
        if self.ai_activity.state() == Availability::FixtureReachable { self.ai_fixture.as_ref() } else { None }
    }

    fn ai_records(ui: &mut egui::Ui, activity: &Activity) {
        let gap = Env::of(ui).tokens.space.gap.section;
        if !activity.events.is_empty() {
            ui.add_space(gap);
            section_heading(ui, "Provider connection activity");
            for event in &activity.events {
                let label = match event.action {
                    ConnectionAction::Connect => "{provider} connected",
                    ConnectionAction::Rotate => "{provider} credential rotated",
                    ConnectionAction::Disconnect => "{provider} disconnected",
                };
                Text::new(localized(ui, label).as_str().replace("{provider}", event.provider.name())).show(ui);
                ui.label(event.at.format("%Y-%m-%d %H:%M:%S UTC").to_string());
            }
        }
        if !activity.synthetic_runs.is_empty() {
            ui.add_space(gap);
            section_heading(ui, "Synthetic workflow outcomes");
            for run in &activity.synthetic_runs {
                let label = if run.succeeded { "{provider} rewrite succeeded" } else { "{provider} rewrite failed" };
                Text::new(localized(ui, label).as_str().replace("{provider}", run.provider.name())).show(ui);
                ui.label(run.at.format("%Y-%m-%d %H:%M:%S UTC").to_string());
            }
        }
    }

    fn availability(&mut self, ui: &mut egui::Ui) {
        Text::new(Word::plain("Service availability")).role(TypeRole::Heading).show(ui);
        let state = self.availability.state();
        let message = localized(ui, state.label());
        let status = ui.label(message.as_str());
        ui.ctx().accesskit_node_builder(status.id, |node| {
            node.set_label(message.as_str());
            node.set_live(egui::accesskit::Live::Polite);
        });
        Text::new(Word::plain("Backup readiness")).role(TypeRole::Heading).show(ui);
        Text::new(Word::plain("Unverified. No backup evidence is connected.")).show(ui);
    }

    fn availability_action(&mut self, ui: &mut egui::Ui) {
        let state = self.availability.state();
        let (command, label) =
            if state == Availability::Failed { (Command::Retry, "Retry") } else { (Command::Refresh, "Check service availability") };
        let action =
            Button::new(Word::plain(label)).variant(Variant::PRIMARY).size(ControlSize::Sm).enabled(self.availability.can_run(command)).show(ui);
        if self.focus_availability && state != Availability::Loading {
            action.request_focus();
            self.focus_availability = false;
        }
        if action.clicked() {
            self.focus_availability = true;
            self.availability.dispatch(command);
            ui.ctx().request_repaint();
        }
    }
}

pub(crate) fn live_read_status(ui: &mut egui::Ui, label: &'static str) {
    let message = localized(ui, label);
    let status = ui.label(message.as_str());
    ui.ctx().accesskit_node_builder(status.id, |node| {
        node.set_label(message.as_str());
        node.set_live(egui::accesskit::Live::Polite);
    });
}

pub(crate) fn section_heading(ui: &mut egui::Ui, english: &'static str) {
    let heading = Text::new(Word::plain(english)).role(TypeRole::Heading).show(ui);
    let label = localized(ui, english);
    ui.ctx().accesskit_node_builder(heading.id, |node| {
        node.set_role(egui::accesskit::Role::Heading);
        node.set_label(label.as_str());
        node.set_level(2);
    });
}

fn pane_context(ui: &mut egui::Ui, label: &'static str) {
    let height = Env::of(ui).tokens.size.panel_header;
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        Text::new(Word::plain(label)).role(TypeRole::Heading).show(ui);
    });
}

pub(crate) fn localized(ui: &egui::Ui, english: &'static str) -> Label {
    Label::from(Word::plain(english)).resolved(&Env::of(ui).words)
}

impl eframe::App for AdminApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
        craft_ui_shell::shell::embed::before_input(ctx, |_| FrameInput::new(self.theme.root_env(ctx)));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        craft_ui_shell::shell::embed::before_ui(ui.ctx(), frame);
        LinchpinTheme::apply_egui(ui);
        if !self.workspace_ready(ui) {
            return;
        }
        let shell = Shell::of(ui);
        let mobile_changed = self.mobile.fit(ui);
        let narrow = !shell.fits_start(ui);
        let room_for_details = shell.fits_both(ui, 0);
        if self.previous_narrow.replace(narrow).is_some_and(|previous| previous != narrow) && self.expanded {
            self.focus_toggle = true;
            self.focus_availability = false;
            self.focus_ai_read = false;
            self.focus_plan_usage = false;
        }
        if self.previous_details_room.replace(room_for_details).is_some_and(|previous| previous != room_for_details) && self.details_had_focus {
            self.focus_details = true;
        }
        self.details_had_focus = false;
        let loading = self.availability.state() == Availability::Loading;
        let loading_plan = self.plan_usage.state() == Availability::Loading;
        if let Some(check) = &mut self.share_fixture {
            check.poll(ui.ctx());
        }
        if let Some(session) = &mut self.session_activity {
            session.poll(ui.ctx());
        }
        if let Some((_, test)) = &mut self.model_test_result {
            test.poll(ui.ctx());
        }
        if let Some(session) = &mut self.session_providers {
            session.poll(ui.ctx());
        }
        if let Some(session) = &mut self.session_models {
            session.poll(ui.ctx());
        }
        let loading_ai = self.ai_activity.state() == Availability::Loading;

        if self.mobile.active() {
            let surface =
                self.mobile.navigation(ui, "admin", true, self.task == Task::System, [("Task", "grid"), ("Navigate", "list"), ("Evidence", "info")]);
            shell.show_mobile(ui, surface, |ui| {
                workspace::start_header(ui, "Admin", |_| {});
                match surface {
                    workspace::responsive::Surface::Workspace => {
                        self.task(ui);
                    }
                    workspace::responsive::Surface::Navigate => {
                        self.start_footer(ui);
                        workspace::pane_body(ui, "admin-navigation-content", |ui| self.navigation(ui, true, true));
                    }
                    workspace::responsive::Surface::Tools => {
                        self.details_body(ui);
                    }
                }
            });
        } else {
            if mobile_changed {
                self.focus_toggle = true;
            }
            let replace = narrow && self.expanded;
            let system_task = self.task == Task::System;
            let expanded_details = room_for_details && self.details_expanded;
            let layout = Layout {
                rails: [!replace && !self.expanded, system_task && !replace && !expanded_details],
                panes: [!replace && self.expanded, system_task && !replace && expanded_details],
                supporting_center: replace || (system_task && !room_for_details && self.narrow_details),
            };
            shell.show(ui, "admin-workspace", layout, |ui, region| match region {
                Region::Rail(Side::Start) | Region::Pane(Side::Start) => {
                    if self.expanded {
                        self.start_footer(ui);
                    }
                    self.navigation_header(ui, self.expanded);
                    if self.expanded {
                        workspace::pane_body(ui, "admin-navigation-content", |ui| self.navigation(ui, true, false));
                    } else {
                        self.navigation(ui, false, false);
                    }
                }
                Region::Pane(Side::End) | Region::Rail(Side::End) => {
                    let mark = ui.ctx().pass_mark();
                    if room_for_details {
                        self.details(ui);
                    } else {
                        let label = if self.narrow_details { "Return to task" } else { "Open task details" };
                        let restore = std::mem::take(&mut self.focus_details);
                        if workspace::pane_toggle(
                            ui,
                            egui::Id::unique("admin-compact-details"),
                            Side::End,
                            label,
                            self.narrow_details,
                            restore,
                            Some("info"),
                        ) {
                            self.narrow_details = !self.narrow_details;
                            self.focus_availability = false;
                        }
                    }
                    self.details_had_focus = workspace::contains_focus(ui.ctx(), &mark);
                }
                Region::Center => {
                    if narrow && self.expanded {
                        self.start_footer(ui);
                        self.navigation_header(ui, true);
                        workspace::pane_body(ui, "admin-navigation-content", |ui| self.navigation(ui, true, true));
                    } else if self.task == Task::System && !room_for_details && self.narrow_details {
                        let mark = ui.ctx().pass_mark();
                        workspace::pane_title(ui, "Details");
                        self.details_body(ui);
                        self.details_had_focus |= workspace::contains_focus(ui.ctx(), &mark);
                    } else {
                        self.task(ui);
                    }
                }
            });
            self.persist_layout(ui.ctx());
        }
        if loading {
            self.availability.finish();
            ui.ctx().request_repaint();
        }
        if loading_plan {
            self.plan_usage.finish();
            ui.ctx().request_repaint();
        }
        if loading_ai {
            self.ai_activity.finish();
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod share_management_ui_tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn sender_controls_remain_accessible_at_narrow_and_wide_sizes() {
        let directory = tempfile::tempdir().expect("synthetic directory");
        let config = directory.path().join("share.json");
        std::fs::write(&config, r#"{"auth_origin":"https://auth.example.test","auth_installation_id":"lpa_00000000000000000000000000000001","share_management_origin":"https://share.example.test","share_installation_id":"lps_00000000000000000000000000000002"}"#).expect("synthetic config");
        for (size, theme, zoom) in [
            (egui::vec2(1320.0, 820.0), egui::Theme::Dark, 1.0),
            (egui::vec2(1320.0, 820.0), egui::Theme::Light, 1.5),
            (egui::vec2(390.0, 650.0), egui::Theme::Dark, 1.5),
            (egui::vec2(390.0, 650.0), egui::Theme::Light, 1.0),
        ] {
            let mut h = Harness::builder().with_theme(theme).with_size(size).build_eframe(|cc| {
                cc.egui_ctx.set_theme(theme);
                let mut app =
                    AdminApp::install_with_system(&cc.egui_ctx, Some(Fixture::Recover), craft_ui_shell::runtime::env::SystemReader::unwatched())
                        .expect("theme");
                app.task = Task::Sharing;
                app.share_management = Some(crate::share_panel::SharePanel::new(crate::share_management::Connection::load(&config).expect("config")));
                app
            });
            h.ctx.set_zoom_factor(zoom);
            h.run();
            assert!(h.query_by_label("Check Share senders").is_some());
            assert!(h.query_by_label("Check firm people").is_some());
            assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "Run synthetic Share check").is_some());
            let mut focused = false;
            let mut verification_focused = false;
            for _ in 0..30 {
                h.key_press(egui::Key::Tab);
                h.run();
                verification_focused |= h.query_all_by_label("Run synthetic Share check").any(|node| node.is_focused());
                if h.get_by_role_and_label(egui::accesskit::Role::Button, "Check Share senders").is_focused() {
                    focused = true;
                    if verification_focused {
                        break;
                    }
                }
            }
            assert!(focused, "keyboard focus did not reach Share management");
            assert!(verification_focused, "keyboard focus did not reach Share verification");
        }
    }
}
