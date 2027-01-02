//! Conversation-local routes. The panel never writes a personal or firm selection.
use super::{Button, PANEL, StatusCode, Thread, html_escape, opaque_id};
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Options {
    revision: String,
    choices: Vec<Choice>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    task: String,
    model: String,
    provider: String,
    label: String,
    local: bool,
    default: bool,
    available: bool,
}

#[derive(Clone, Serialize)]
pub(super) struct Pin {
    task: String,
    model: String,
    revision: String,
}

impl Choice {
    fn matches(&self, pin: &Pin) -> bool {
        self.task == pin.task && self.model == pin.model
    }
    fn pin(&self, revision: &str) -> Pin {
        Pin { task: self.task.clone(), model: self.model.clone(), revision: revision.into() }
    }
    fn title(&self) -> String {
        let task = match self.task.as_str() {
            "general" => "General",
            "writer" => "Writer",
            _ => "Research",
        };
        let destination = if self.local { "Local".to_owned() } else { format!("External · {}", self.provider) };
        html_escape(&format!("{task} · {destination} · {}", self.label))
    }
}

impl Options {
    pub fn valid(&self) -> bool {
        let id = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        id(&self.revision)
            && self.choices.len() <= 51
            && self.choices.iter().all(|c| {
                id(&c.model)
                    && c.label.len() <= 128
                    && c.provider.len() <= 64
                    && (matches!(c.task.as_str(), "general" | "writer") || c.task == "research" && c.local)
            })
    }
    fn find(&self, pin: &Pin) -> Option<&Choice> {
        self.choices.iter().find(|choice| choice.available && choice.matches(pin))
    }
}

impl Thread {
    pub(super) fn update_tasks(&mut self, tasks: Option<Options>) -> Result<bool, StatusCode> {
        let changed = (self.profiles_known || self.profiles_unavailable_seen)
            && self.tasks.as_ref().map(|t| &t.revision) != tasks.as_ref().map(|t| &t.revision);
        if changed {
            self.request = opaque_id()?;
            self.proposal = None;
        }
        if let Some(options) = &tasks {
            let now = chrono::Utc::now().timestamp();
            self.parked.retain(|t| t.deadline.is_none_or(|d| d > now) && t.pin.as_ref().is_some_and(|p| options.find(p).is_some()));
            if let Some(pin) = &mut self.pin {
                if options.find(pin).is_some() {
                    pin.revision.clone_from(&options.revision);
                }
            } else if self.turns.is_empty() && self.pending.is_none() {
                self.pin = options.choices.iter().find(|c| c.task == "general" && c.default && c.available).map(|c| c.pin(&options.revision));
            }
        }
        self.tasks = tasks;
        Ok(changed)
    }

    pub(super) fn allowed_task(&self) -> bool {
        match (&self.tasks, &self.pin) {
            (None, None) => true,
            (Some(options), Some(pin)) => options.find(pin).is_some() && pin.revision == options.revision,
            _ => false,
        }
    }

    pub(super) fn switch_task(&mut self, index: usize) -> Result<(), StatusCode> {
        let options = self.tasks.as_ref().ok_or(StatusCode::FORBIDDEN)?;
        let choice = options.choices.get(index).filter(|c| c.available).ok_or(StatusCode::FORBIDDEN)?;
        if self.pin.as_ref().is_some_and(|pin| choice.matches(pin)) {
            return Ok(());
        }
        let pin = choice.pin(&options.revision);
        let at = self.parked.iter().position(|t| t.pin.as_ref().is_some_and(|p| choice.matches(p)));
        let fresh = at.is_none();
        let mut next = if let Some(at) = at {
            self.parked.remove(at)
        } else {
            let mut fresh = Self::new(None)?;
            fresh.matter = self.matter.clone();
            fresh.context = self.context.clone();
            if fresh.context.is_some() {
                fresh.source = Some(super::context::SOURCE.into())
            }
            fresh
        };
        // Rotate the form nonce while preserving any pending inference id for retries.
        next.request = opaque_id()?;
        next.proposal = None;
        self.carry_profiles(&mut next);
        next.pin = Some(pin);
        next.parked = std::mem::take(&mut self.parked);
        let previous = std::mem::replace(self, next);
        if previous.allowed_task() && previous.pin.is_some() && (!previous.turns.is_empty() || previous.pending.is_some() || previous.draft.is_some())
        {
            self.parked.push(previous);
        } else if fresh && previous.pending.is_none() {
            // The chat that the person leaves is gone. A question that was not sent goes to the new chat.
            // A question with an unknown result does not: a new request could ask it two times.
            self.draft = previous.draft;
            self.source = self.source.take().or(previous.source.filter(|_| previous.context.is_none()));
        }
        Ok(())
    }

    pub(super) fn task_picker(&self, fields: &str) -> String {
        let Some(tasks) = &self.tasks else { return String::new() };
        let active = self.pin.as_ref().and_then(|pin| tasks.find(pin));
        let current = active.map_or_else(|| "This task is unavailable. Check your connection or ask an administrator.".into(), Choice::title);
        let mut options = String::new();
        let mut has_enabled = false;

        for (index, c) in tasks.choices.iter().enumerate() {
            // The current destination is already shown above; do not offer it again.
            if self.pin.as_ref().is_some_and(|p| c.matches(p)) {
                continue;
            }
            let disabled = if c.available { "" } else { " disabled" };
            has_enabled |= c.available;
            let required = if c.available { " required" } else { "" };
            let hint = if !c.available {
                " · Connection required"
            } else if c.default {
                " · Default"
            } else {
                ""
            };
            options +=
                &format!(r#"<p><label><input type="radio" name="choice" value="{index}"{disabled}{required}> {}{hint}</label></p>"#, c.title());
        }
        if !has_enabled {
            return format!("<p>{current}</p>");
        }
        let change = Button::soft("Switch task").sends("action", "switch_task");
        format!(
            r#"<p>{current}</p><form method="post" action="{PANEL}">{fields}<input type="hidden" name="source" value=""><input type="hidden" name="question" value="">
        <details class="reveal"><summary>Change task and model</summary><fieldset><legend>Task and model</legend>{options}</fieldset>
        <p>Switch back to resume this chat. Text that you typed but did not send will be lost.</p>{change}</details></form>"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::Question;
    use super::*;

    fn options(tasks: &[&str], revision: &str) -> Options {
        let choice = |task: &&str| Choice {
            task: (*task).to_owned(),
            model: "a".repeat(64),
            provider: "Firm Shared".into(),
            label: "model".into(),
            local: false,
            default: true,
            available: true,
        };
        Options { revision: revision.repeat(64), choices: tasks.iter().map(choice).collect() }
    }

    /// A General chat with an unanswered question, beside a Writer chat when `writer` is true. General then ends.
    fn general_ended(writer: bool) -> Thread {
        let mut thread = Thread::new(Some("rent-v1".into())).unwrap();
        thread.update_tasks(Some(options(&["general", "writer"], "b"))).unwrap();
        if writer {
            thread.switch_task(1).unwrap();
            thread.turns.push(("Writer question".into(), "Writer answer".into()));
            thread.source = Some("writer-sample".into());
            thread.switch_task(0).unwrap();
        }
        thread.source = Some("general-sample".into());
        thread.draft = Some("Unanswered".into());
        thread.closed = true;
        thread
    }

    #[test]
    fn a_question_that_was_not_sent_goes_to_a_new_chat_with_its_sample() {
        let mut thread = general_ended(false);
        thread.update_tasks(Some(options(&["writer"], "c"))).unwrap();
        thread.switch_task(0).unwrap();
        assert_eq!((thread.draft.as_deref(), thread.source.as_deref()), (Some("Unanswered"), Some("general-sample")));
    }

    #[test]
    fn a_resumed_chat_gets_no_question_of_another_chat() {
        let mut thread = general_ended(true);
        thread.update_tasks(Some(options(&["writer"], "c"))).unwrap();
        thread.switch_task(0).unwrap();
        assert_eq!(thread.turns.len(), 1);
        assert_eq!((thread.draft.as_deref(), thread.source.as_deref()), (None, Some("writer-sample")));
    }

    #[test]
    fn a_question_with_an_unknown_result_does_not_become_a_new_request() {
        let mut thread = general_ended(false);
        thread.closed = false;
        let question = Question { source: "general-sample".into(), question: "Unanswered".into() };
        thread.pending = Some((question, thread.request.clone()));
        thread.update_tasks(Some(options(&["writer"], "c"))).unwrap();
        thread.switch_task(0).unwrap();
        assert!(thread.draft.is_none() && thread.pending.is_none());
    }

    #[test]
    fn a_closed_chat_keeps_a_question_with_an_unknown_result_out_of_the_next_chat() {
        for unknown in [false, true] {
            let mut thread = general_ended(false);
            let question = Question { source: "general-sample".into(), question: "Unanswered".into() };
            thread.pending = unknown.then(|| (question, thread.request.clone()));
            let mut next = Thread::new(None).unwrap();
            thread.carry_refused_question(&mut next);
            assert_eq!(next.draft.is_none(), unknown);
        }
    }
}
