//! The service supplies opaque deployment IDs. The host owns task names and controls.
use super::{Button, Column, Deserialize, Icon, Message, Serialize, StatusCode, Tone, revision, state_html, table};
use crate::router::html_escape;

#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub default: Option<String>,
    pub alternatives: Vec<String>,
}
#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rules {
    pub general: Rule,
    pub research: Rule,
    pub writer: Rule,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Model {
    pub id: String,
    pub provider: String,
    pub name: String,
    pub local: bool,
    pub eligible: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    pub revision: String,
    pub configured: bool,
    pub models: Vec<Model>,
    pub rules: Rules,
}

pub(super) fn parse(fields: url::form_urlencoded::Parse<'_>) -> Option<Rules> {
    let mut fields = fields.into_owned().peekable();
    let mut rule = |name: &str| {
        let (key, value) = fields.next()?;
        if key != name || (value != "off" && !revision(&value)) {
            return None;
        }
        let default = (value != "off").then_some(value);
        let mut alternatives = Vec::new();
        let allow = format!("{name}_allow");
        while let Some((_, id)) = fields.next_if(|(key, _)| key == &allow) {
            if !revision(&id) || alternatives.contains(&id) {
                return None;
            }
            alternatives.push(id);
        }
        alternatives.retain(|id| Some(id) != default.as_ref());
        Some(Rule { default, alternatives })
    };
    let rules = Rules { general: rule("general")?, research: rule("research")?, writer: rule("writer")? };
    (fields.next()? == ("confirm".into(), "yes".into()) && fields.next().is_none()).then_some(rules)
}

impl Rule {
    fn error(&self) -> Option<&'static str> {
        if self.default.is_none() && !self.alternatives.is_empty() {
            Some("Choose a default or clear the alternatives to turn this task off.")
        } else if self.alternatives.len() > 16 {
            Some("Select at most 16 alternatives.")
        } else {
            None
        }
    }
}

impl Rules {
    pub(super) fn invalid(&self) -> bool {
        [&self.general, &self.research, &self.writer].iter().any(|rule| rule.error().is_some())
    }
}

impl Model {
    pub fn label(&self) -> String {
        html_escape(&format!("{} · {}", self.provider, self.name))
    }
}

impl Policy {
    fn validate(&self) -> Result<(), StatusCode> {
        if !revision(&self.revision)
            || self.models.len() > 288
            || self.models.iter().any(|m| !revision(&m.id) || m.name.is_empty() || m.provider.is_empty())
        {
            return Err(StatusCode::BAD_GATEWAY);
        }
        Ok(())
    }

    pub(super) fn compare(&self, proposed: &Rules) -> Result<String, StatusCode> {
        self.validate()?;
        let label = |id: &String| self.models.iter().find(|model| &model.id == id).map_or_else(|| "Unavailable model".to_owned(), Model::label);
        let describe = |rule: &Rule| {
            let mut text = rule.default.as_ref().map_or_else(|| "Off".to_owned(), label);
            if !rule.alternatives.is_empty() {
                text += &format!("<div>Alternatives: {}</div>", rule.alternatives.iter().map(label).collect::<Vec<_>>().join(", "));
            }
            text
        };
        let rows = [
            ("General", &self.rules.general, &proposed.general),
            ("Research", &self.rules.research, &proposed.research),
            ("Writer", &self.rules.writer, &proposed.writer),
        ];
        let comparison = table(
            "comparison",
            &[Column::Name("Task"), Column::Detail("Saved"), Column::Detail("Your changes")],
            rows.map(|(task, saved, draft)| {
                vec![
                    task.into(),
                    format!("<strong class=\"narrow\">Saved</strong> {}", describe(saved)),
                    format!("<strong class=\"narrow\">Your changes</strong> {}", describe(draft)),
                ]
            }),
        );
        let notice = Message::warn("The task policy changed. Your changes were not saved.").focused();
        Ok(format!(r#"{notice}<h2 id="comparison">Compare task settings</h2>{comparison}<a href="/app/admin/ai">Reload Firm AI</a>"#))
    }

    pub fn render(&self) -> Result<String, StatusCode> {
        self.validate()?;
        let models = table(
            "models",
            &[Column::Name("Model"), Column::Detail("Provider"), Column::Fact("Processing and cost"), Column::State("Availability")],
            self.models.iter().map(|model| {
                vec![
                    html_escape(&model.name),
                    html_escape(&model.provider),
                    if model.local && model.provider == "Local" {
                        "Firm"
                    } else if model.local {
                        "Local · Firm"
                    } else {
                        "External · Personal account"
                    }
                    .into(),
                    if model.eligible {
                        state_html("Eligible", Icon::Check, Tone::Good)
                    } else {
                        state_html("Pricing required", Icon::Warn, Tone::Warn)
                    },
                ]
            }),
        );
        let mut body = format!(
            r#"<h2 id="models">Models</h2><p>Only operator-approved models are listed. Eligibility does not confirm a connection.</p>{models}<h2 id="tasks">Tasks</h2>"#
        );
        if !self.configured {
            body.push_str(
                &Message::info("Existing connections stay in use until you save a task policy. Set a default for each task you want to enable.")
                    .to_string(),
            );
        }
        let rows = [("General", &self.rules.general), ("Research", &self.rules.research), ("Writer", &self.rules.writer)].map(|(label, rule)| {
            let name = label.to_ascii_lowercase();
            let mut options = String::new();
            let mut overrides = String::new();
            let mut available = false;
            for model in self.models.iter().filter(|m| m.eligible && (label != "Research" || m.local)) {
                let id = &model.id;
                let text = model.label();
                let selected = if rule.default.as_ref() == Some(id) {
                    available = true;
                    " selected"
                } else {
                    ""
                };
                options += &format!(r#"<option value="{id}"{selected}>{text}</option>"#);
                let checked = if rule.alternatives.contains(id) { " checked" } else { "" };
                overrides += &format!(r#"<p><label><input type="checkbox" name="{name}_allow" value="{id}"{checked}> {text}</label></p>"#);
            }
            let stale = rule.default.is_some() && !available;
            let missing = if stale { r#"<option value="" selected disabled>Choose a replacement</option>"# } else { "" };
            let help = if label == "Research" { "<div>Local only</div>" } else { "" };
            let picker =
                format!(r#"<select data-combobox aria-label="{label} default" name="{name}" required>{missing}<option value="off">Off</option>{options}</select>"#);
            let error = rule.error();
            let open = if error.is_some() { " open" } else { "" };
            let choices = if overrides.is_empty() {
                "No eligible model".into()
            } else {
                format!(
                    r#"<details class="reveal"{open} data-choices data-entities><summary aria-label="{label} alternatives"><span>Alternatives (<span data-count>{}</span>)</span></summary><fieldset><legend>{label} alternatives</legend>{overrides}</fieldset></details>"#,
                    rule.alternatives.len()
                )
            };
            let problem = error.map(|reason| Message::bad(&format!("{label}: {reason}")).to_string()).unwrap_or_default();
            vec![format!("{label}{help}"), picker, format!("{problem}{choices}")]
        });
        let tasks = table("tasks", &[Column::Name("Task"), Column::Fact("Default model"), Column::Fact("Staff overrides")], rows);
        let save = Button::main("Save task policy").submit();
        let current = &self.revision;
        body += &format!(
            r#"<form method="post" action="/app/admin/ai/configure" data-guard><input type="hidden" name="kind" value="set_task_policy"><input type="hidden" name="current" value="{current}">{tasks}
        <p>Select up to 16 alternatives per task. Clear alternatives before turning a task off. Research requires a local model. Changing a task never grants access to more tools or documents.</p>
        <p><label><input type="checkbox" required name="confirm" value="yes"> Apply to new conversations. Removing approval blocks further replies on that model.</label></p>
        <div class="product-actions">{save} <a href="/app/admin/ai">Cancel</a></div></form>"#
        );
        Ok(body)
    }
}

#[cfg(any(test, feature = "catalog"))]
pub(super) fn example() -> Policy {
    let model = |name: &str, id: &str| Model { id: id.repeat(64), name: name.into(), provider: "Local".into(), local: true, eligible: true };
    let first = model("sample", "1");
    let second = model("alternate", "2");
    let rules = Rules {
        general: Rule { default: Some(first.id.clone()), alternatives: vec![second.id.clone()] },
        research: Rule { default: Some(second.id.clone()), alternatives: vec![] },
        writer: Rule { default: Some(first.id.clone()), alternatives: vec![] },
    };
    Policy { revision: "a".repeat(64), configured: true, models: vec![first, second], rules }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excessive_alternatives_remain_visible_for_correction() {
        let mut policy = example();
        for n in 3..19 {
            let id = format!("{n:064x}");
            policy.rules.general.alternatives.push(id.clone());
            policy.models.push(Model { id, provider: "Local".into(), name: format!("model-{n}"), local: true, eligible: true });
        }
        assert!(policy.rules.invalid());
        let html = policy.render().unwrap();
        assert!(html.contains("General: Select at most 16 alternatives."));
        assert_eq!(html.matches(" checked").count(), 17);
    }
}
