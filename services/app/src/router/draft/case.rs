//! The Case tab of the editor page: the picker, the case of the document, and its fields.
//!
//! A document has its own copy of the values of its case. Only a person changes that copy: with a
//! choice in the picker, with **Save case**, or with **Use the new values** after the case changed.
//! The Draft service calls a case a *proceeding*.

use super::super::ui::{Button, field};
use super::editor::OpenDocument;
use super::form::{self, Entered, View};
use super::{Draft, Fail, Proceeding, call, hidden, titled, when};
use crate::draft::DraftState;
use crate::firm_settings::{FirmSettings, FirmSettingsStore};
use crate::router::html_escape;
use linchpin_draft_contract::{Document, Problem, Values};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// Where the panels get what the document itself does not have.
#[derive(Clone, Copy)]
pub(super) struct Reach<'a> {
    pub draft: &'a Arc<DraftState>,
    pub token: &'a str,
    pub settings: Option<&'a Arc<FirmSettingsStore>>,
}

#[derive(Deserialize)]
pub(super) struct OpenCase {
    pub proceeding: Proceeding,
    pub values: Values,
}

/// The fields of a new or a saved case, as a person left them.
pub(super) struct CaseForm<'a> {
    pub values: Values,
    /// The ID and the revision. `None` for a new case.
    pub saved: Option<(String, u64)>,
    /// A new case is created once, also when the browser sends the form again.
    pub once: String,
    pub problems: &'a [Problem],
    pub focus: Option<&'a str>,
}

/// The Case tab, and the message that the case is newer than the document.
#[derive(Default)]
pub(super) struct CaseTab {
    pub html: String,
    pub changed: String,
}

const KEPT: &str = "<p class=\"muted\">Saving also puts the values in this document. Other documents of the case keep their values.</p>";
const LATER: &str = "<p class=\"muted\">You can write now and add the case later.</p>";

impl Reach<'_> {
    pub async fn cases(&self, owner: &str) -> Result<Vec<Proceeding>, Fail> {
        #[derive(Deserialize)]
        struct List {
            proceedings: Vec<Proceeding>,
        }
        let mut list: List = call(self.draft, self.token, "proceedings/list", &json!({"owner": owner})).await?;
        list.proceedings.retain(|p| p.deleted_at.is_none());
        list.proceedings.sort_by(|a, b| b.updated.cmp(&a.updated));
        Ok(list.proceedings)
    }

    async fn documents(&self, owner: &str) -> Result<Vec<Draft>, Fail> {
        #[derive(Deserialize)]
        struct List {
            documents: Vec<Draft>,
        }
        let list: List = call(self.draft, self.token, "documents/list", &json!({"owner": owner})).await?;
        Ok(list.documents)
    }

    fn firm(&self) -> Option<FirmSettings> {
        self.settings?.read().ok()
    }

    /// The Case tab of a document that a person can change.
    pub async fn tab(&self, open: &OpenDocument, document: &Document) -> CaseTab {
        let owner = &open.document.owner;
        let Some(link) = &open.document.linked_proceeding else {
            return CaseTab { html: self.start(open, document).await, changed: String::new() };
        };
        let id = json!({"id": link.id});
        let (case, documents) = tokio::join!(call::<OpenCase>(self.draft, self.token, "proceedings/read", &id), self.documents(owner));
        let case = match case {
            Ok(case) => case,
            Err(fail) => return CaseTab { html: problem(&fail, self.draft), changed: String::new() },
        };
        let changed = if case.proceeding.revision == link.revision { String::new() } else { self.changed(open, &case) };
        let form = CaseForm {
            values: case.values,
            saved: Some((case.proceeding.id.clone(), case.proceeding.revision)),
            once: String::new(),
            problems: &[],
            focus: None,
        };
        let html = format!(
            "{}<ul class=\"setup-steps\">{}</ul><div id=\"draft-case-fields\">{}</div>",
            heading(&case.proceeding.title, &case.proceeding.court_file_number, true),
            self.documents_step(&open.document, &case.proceeding, documents),
            self.fields(document, &form)
        );
        CaseTab { html, changed }
    }

    fn documents_step(&self, open: &Draft, case: &Proceeding, documents: Result<Vec<Draft>, Fail>) -> String {
        let new = Button::soft("New document").submit().attr("form", "draft-new");
        let Ok(mut documents) = documents else {
            return form::step("documents", "Documents", "", &format!("<p>The list cannot be read now.</p><p>{new}</p>"), false);
        };
        documents.retain(|d| d.deleted_at.is_none() && d.linked_proceeding.as_ref().is_some_and(|link| link.id == case.id));
        documents.sort_by(|a, b| b.updated.cmp(&a.updated));
        let rows: String = documents
            .iter()
            .map(|d| {
                let name = html_escape(&d.kind(self.draft));
                if d.id == open.id {
                    return format!(
                        "<li><div class=\"workspace-item\" aria-current=\"true\"><strong>{name}</strong><span>Open now</span></div></li>"
                    );
                }
                let row = Button::frame("workspace-item", &format!("<strong>{name}</strong><span>{}</span>", when(&d.updated)));
                format!("<li>{}</li>", row.sends("id", &d.id).attr("form", "draft-other"))
            })
            .collect();
        let body = format!("<ul class=\"workspace-items\">{rows}</ul><p>{new}</p>");
        form::step("documents", "Documents", &form::fact(&documents.len().to_string()), &body, true)
    }

    /// A document without a case: the picker, or a new case if there is none to pick.
    async fn start(&self, open: &OpenDocument, document: &Document) -> String {
        match self.cases(&open.document.owner).await {
            Ok(cases) if cases.iter().any(|case| fits(case, document)) => picker(&cases, document, false, &open.document.title),
            Ok(_) => self.new_case(document, open.proceeding.clone()),
            Err(fail) => problem(&fail, self.draft),
        }
    }

    pub async fn pick(&self, owner: &str, document: &Document, linked: bool) -> Result<String, Fail> {
        Ok(picker(&self.cases(owner).await?, document, linked, ""))
    }

    /// The fields of a new case. `values` are those that the document already has.
    pub fn new_case(&self, document: &Document, mut values: Values) -> String {
        if let Some(firm) = self.firm()
            && let [lawyer] = firm.lawyers.as_slice()
            && !values.contains_key("lawyer_name")
        {
            fill_lawyer(&firm, &lawyer.id, &mut values);
        }
        let Some(once) = self.draft.once.issue() else { return super::alert("Linchpin cannot start this step. Try again.") };
        let form = CaseForm { values, saved: None, once, problems: &[], focus: None };
        format!("<h3>New case</h3>{LATER}<div id=\"draft-case-fields\">{}</div>", self.fields(document, &form))
    }

    /// The groups of a case with **Save case**.
    pub fn fields(&self, document: &Document, form: &CaseForm) -> String {
        let contract = &self.draft.contract;
        let entered = Entered { proceeding: form.values.clone(), ..Default::default() };
        // The page counts a party that is gone as missing, as the document does.
        let checked = form::check(contract, &document.template, &entered);
        let view = View {
            contract,
            template: Some(&document.template),
            entered: &entered,
            problems: form.problems,
            resolved: Some(&checked.resolved),
            focus: form.focus,
            read_only: false,
        };
        let (id, revision) = form.saved.as_ref().map(|(id, revision)| (id.as_str(), revision.to_string())).unwrap_or_default();
        // The first group of a new case is open. A saved case starts with its documents.
        let mut groups = view.case_groups(("lawyer_name", &self.lawyers()));
        if form.saved.is_none() && !groups.contains(" open>") {
            groups = groups.replacen("id=\"step-p-0\">", "id=\"step-p-0\" open>", 1);
        }
        let buttons =
            format!("{} {}", Button::soft("Save case").attr("data-draft-case", "save"), Button::quiet("Cancel").attr("data-draft-case", "cancel"));
        format!(
            "{}{}{}<ul class=\"setup-steps\">{groups}</ul><div data-draft-case-save{}><p class=\"draft-buttons\">{buttons}</p>{KEPT}</div>",
            hidden("case_id", id),
            hidden("case_revision", &revision),
            hidden("once", &form.once),
            if form.saved.is_some() { " hidden" } else { "" }
        )
    }

    fn lawyers(&self) -> String {
        let saved = self.firm().map(|firm| firm.lawyers).unwrap_or_default();
        if saved.is_empty() {
            return "<p class=\"muted\">An administrator can add your firm's lawyers in Settings, Firm details. Then you can choose one here.</p>"
                .to_owned();
        }
        let options: String = saved.iter().map(|l| format!("<option value=\"{}\">{}</option>", html_escape(&l.id), html_escape(&l.name))).collect();
        field(
            "draft-lawyer",
            "Lawyer from Settings",
            &format!("<select data-combobox id=\"draft-lawyer\" name=\"lawyer\">{options}</select>"),
            &Button::soft("Fill in this lawyer").sends("do", "lawyer").to_string(),
        )
    }

    /// Copies the firm and one lawyer from Settings into the fields.
    pub fn use_lawyer(&self, id: &str, values: &mut Values) -> bool {
        self.firm().is_some_and(|firm| fill_lawyer(&firm, id, values))
    }

    /// The message that the case changed after this document got its values.
    fn changed(&self, open: &OpenDocument, case: &OpenCase) -> String {
        let contract = &self.draft.contract;
        let [old, new] = [&open.proceeding, &case.values].map(|v| Entered { proceeding: v.clone(), ..Default::default() });
        let view = |entered| View { contract, template: None, entered, problems: &[], resolved: None, focus: None, read_only: true };
        let rows = view(&old).changes(&view(&new));
        if rows.is_empty() {
            return rows;
        }
        let revision = case.proceeding.revision.to_string();
        let button = |button: Button, action: &str| {
            button.attr("data-draft-case", action).attr("data-id", &case.proceeding.id).attr("data-revision", &revision).to_string()
        };
        format!(
            "<div><strong>The case changed on {}.</strong> This document still has the earlier values.\
             <details><summary>Show changes</summary><ul class=\"draft-changes\">{rows}</ul></details></div>\
             <div class=\"draft-actions\">{} {}</div>",
            when(&case.proceeding.updated),
            button(Button::quiet("Keep the earlier values"), "keep"),
            button(Button::soft("Use the new values"), "use")
        )
    }
}

/// The values that a document has, to read only.
pub(super) fn read_only(draft: &DraftState, document: &Document, open: &OpenDocument) -> String {
    let entered = Entered { proceeding: open.proceeding.clone(), ..Default::default() };
    let checked = form::check(&draft.contract, &document.template, &entered);
    let view = View {
        contract: &draft.contract,
        template: Some(&document.template),
        entered: &entered,
        problems: &[],
        resolved: Some(&checked.resolved),
        focus: None,
        read_only: true,
    };
    format!("{}<ul class=\"setup-steps\">{}</ul>", heading(&open.document.title, &open.document.court_file_number, false), view.case_groups(("", "")))
}

fn heading(title: &str, number: &str, change: bool) -> String {
    let change = if change {
        Button::quiet("Change").attr("data-draft-case", "pick").named("Change the case of this document").to_string()
    } else {
        String::new()
    };
    format!("<div class=\"draft-case\"><div><strong>{}</strong><span>{}</span></div>{change}</div>", html_escape(titled(title)), html_escape(number))
}

fn problem(fail: &Fail, draft: &DraftState) -> String {
    let (_, words) = fail.explain(draft, None);
    super::alert(&words)
}

/// Whether the document can use the case. A statement of claim, for example, is only for an action.
pub(super) fn fits(case: &Proceeding, document: &Document) -> bool {
    match (document.template.shared.fixed.get("proceeding_type"), &case.proceeding_type) {
        (Some(needed), Some(kind)) => needed == kind,
        _ => true,
    }
}

fn picker(cases: &[Proceeding], document: &Document, linked: bool, title: &str) -> String {
    /// More cases than this get a search field.
    const FEW: usize = 4;
    let shown: Vec<_> = cases.iter().filter(|case| fits(case, document)).collect();
    let rows: String = shown
        .iter()
        .map(|case| {
            let row = format!("<strong>{}</strong><span>{}</span>", html_escape(titled(&case.title)), html_escape(&case.court_file_number));
            let row = Button::frame("workspace-item", &row).attr("data-draft-case", "use").attr("data-id", &case.id);
            format!("<li>{}</li>", row.attr("data-revision", &case.revision.to_string()))
        })
        .collect();
    let find = if shown.len() > FEW {
        field("draft-case-find", "Find a case", "<input id=\"draft-case-find\" type=\"search\" autocomplete=\"off\">", "")
    } else {
        String::new()
    };
    let list = if rows.is_empty() {
        "<p class=\"muted\">There is no case that this document can use.</p>".to_owned()
    } else {
        format!("<ul id=\"draft-cases\" class=\"workspace-items\">{rows}</ul>")
    };
    let own = if linked || title.is_empty() {
        String::new()
    } else {
        format!("<p>This document has its own values, for <strong>{}</strong>. A new case starts with them.</p>", html_escape(title))
    };
    let some =
        if shown.len() < cases.len() { "<p class=\"muted\">This document is not for each type of case, so some cases are not here.</p>" } else { "" };
    let cancel = if linked { Button::quiet("Cancel").attr("data-draft-case", "cancel").to_string() } else { String::new() };
    let new = Button::soft("New case").attr("data-draft-case", "new");
    format!("<h3>Which case is this for?</h3>{own}{find}{list}<p class=\"draft-buttons\">{new} {cancel}</p>{some}{}", if linked { "" } else { LATER })
}

fn fill_lawyer(firm: &FirmSettings, id: &str, values: &mut Values) -> bool {
    let Some(lawyer) = firm.lawyers.iter().find(|l| l.id == id) else { return false };
    for (key, value) in [
        ("firm_name", firm.firm_name.as_deref().unwrap_or_default()),
        ("lawyer_address", firm.firm_address.as_deref().unwrap_or_default()),
        ("lawyer_name", &lawyer.name),
        ("lawyer_lso_number", &lawyer.lso_number),
        ("lawyer_phone", &lawyer.phone),
        ("lawyer_email", &lawyer.email),
    ] {
        if !value.is_empty() {
            values.insert(key.to_owned(), json!(value));
        }
    }
    true
}

/// Saves a new or a changed case. Gives its ID and its revision.
pub(super) async fn save(reach: Reach<'_>, owner: &str, form: &CaseForm<'_>) -> Result<(String, u64), Fail> {
    #[derive(Deserialize)]
    struct Saved {
        id: String,
        revision: u64,
    }
    let send = async |path: &str, body: Value| call::<Saved>(reach.draft, reach.token, path, &body).await;
    let saved = match &form.saved {
        Some((id, revision)) => send("proceedings/save", json!({"id": id, "revision": revision, "values": form.values})).await?,
        None => {
            let created = send("proceedings/create", json!({"owner": owner, "values": form.values})).await;
            if created.as_ref().is_err_and(|fail| !fail.unsure()) {
                reach.draft.once.give_back(&form.once);
            }
            created?
        }
    };
    Ok((saved.id, saved.revision))
}
