//! Synthetic walkthrough. Relative links keep the selected catalogue theme.
use super::super::ui::chat_message as message;
use super::{Button, Message};
use linchpin_html::conversation::composer;

const NOTICE: &str = "How much notice is required?";
const CLAUSE: &str = "Which clause says that?";

pub(super) fn example(name: &str) -> String {
    let draft = name == "chat-draft";
    let first = message("You", NOTICE) + &message("Assistant", "Give 30 days’ written notice.");
    let citation = if draft || name == "chat-preview" { "chat-cited#passage" } else { "#passage" };
    let reply = format!(
        r#"{first}{}{}<a class="assistant-citation" href="{citation}">[1] Agreement · page 2</a>"#,
        message("You", CLAUSE),
        message("Assistant", "Clause 12 requires written notice. [1]")
    );
    let passage = "<section id=\"passage\" tabindex=\"-1\"><h2>Agreement v1 · page 2</h2><blockquote>Clause 12 requires 30 days’ written notice.</blockquote></section>";
    let (body, next, action) = match name {
        "chat" => (
            r#"<h2>Ask about the agreement</h2><p>Try the two sample questions. No text is sent to a model.</p>
            <p><a href="chat-blocked">Preview unavailable access</a></p>"#
                .to_owned(),
            "chat-wait",
            "Ask about notice",
        ),
        "chat-wait" => (
            format!(r#"{}{}<p><a href="chat-stop">Stop</a></p>"#, message("You", NOTICE), Message::info("Checking the sample passage…")),
            "chat-first",
            "Show answer",
        ),
        "chat-stop" => (Message::info("Stopped. Your question is still here.").to_string(), "chat-wait", "Try again"),
        "chat-blocked" => (Message::warn("Chat access could not be verified. Nothing was sent.").to_string(), "chat", "Start over"),
        "chat-first" => (first, "chat-cited", "Ask which clause"),
        "chat-preview" => (reply, "chat-cited", "Return to chat"),
        _ => {
            let (next, action) = if draft { ("chat-cited", "Go to Chat") } else { ("chat-draft", "Continue in Draft") };
            (format!(r#"{reply}<p><a href="chat-preview">Preview a letter</a></p>"#), next, action)
        }
    };
    let question = match name {
        "chat-first" => CLAUSE,
        "chat" | "chat-stop" => NOTICE,
        "chat-cited" | "chat-draft" => "Draft the notice",
        _ => "",
    };
    // Keep the read-only sample outside the navigation form. No question goes into the URL.
    let input = if question.is_empty() {
        String::new()
    } else {
        composer("question", "Sample question", question, 2048, 2).replacen("<textarea ", "<textarea readonly ", 1)
    };
    let right = format!(
        r#"<div class="assistant-transcript">{body}</div><div class="assistant-compose">{input}<form action="{next}">{}</form></div>"#,
        Button::main(action).submit()
    );
    let left = if draft {
        "<p>Example case</p><p>Notice letter</p>"
    } else {
        "<p><a href=\"chat\">New chat</a></p><h3>Temporary chats</h3><a href=\"chat-cited\">Notice period</a>"
    };
    let title = if draft { "Draft" } else { "Chat" };
    let middle = match name {
        "chat-draft" => "<h2>Notice of termination</h2><p>Dear recipient,</p><p>We write regarding the agreement.</p>",
        "chat-preview" => {
            "<h2>Suggested wording</h2><blockquote>Please accept this letter as 30 days’ written notice.</blockquote><p>Review before use. No document has changed.</p>"
        }
        _ => passage,
    };
    format!(
        r#"<div class="product-grid">
    <section class="product-panel product-workspace" data-product-tabs="demo-setup"><h2>{title}</h2><details open data-product-tab><summary>Setup</summary>{left}</details></section>
    <section class="product-preview"><header class="product-taskbar"><div><h1>{title}</h1><p>Interactive sample · No model connected</p></div></header>
    <div class="product-preview-content">{middle}</div></section>
    <section class="product-panel product-tools" data-starts-open data-product-tabs="demo-tools"><h2>Assistant</h2><details open data-product-tab><summary>Assistant</summary>{right}</details></section></div>"#
    )
}

#[cfg(test)]
mod tests {
    use super::{CLAUSE, NOTICE, example, message};

    #[test]
    fn sample_turns_use_the_assistant_renderer_and_open_the_passage_in_the_workspace() {
        for (page, target) in [("chat-cited", "#passage"), ("chat-draft", "chat-cited#passage"), ("chat-preview", "chat-cited#passage")] {
            let html = example(page);
            assert!(html.contains(&message("You", NOTICE)));
            assert!(html.contains(&message("You", CLAUSE)));
            assert!(html.contains(&message("Assistant", "Clause 12 requires written notice. [1]")));
            assert_eq!(html.matches("assistant-self").count(), 2);
            assert!(html.contains(&format!(r#"<a class="assistant-citation" href="{target}">[1] Agreement · page 2</a>"#)));
        }
    }

    #[test]
    fn sample_question_stays_out_of_navigation_and_can_be_retried_after_stop() {
        for name in ["chat", "chat-stop"] {
            let html = example(name);
            let (before, form) = html.split_once(r#"<form action="chat-wait">"#).unwrap();
            assert!(before.contains(r#"data-chat="composer""#) && before.contains("<textarea readonly") && before.contains(NOTICE));
            assert!(!form.contains("textarea"));
        }
        let waiting = example("chat-wait");
        assert!(waiting.contains(&message("You", NOTICE)) && waiting.contains(r#"href="chat-stop""#));
    }

    #[test]
    fn the_walkthrough_keeps_the_assistant_beside_the_workspace() {
        for name in ["chat", "chat-first", "chat-cited", "chat-draft", "chat-wait", "chat-stop", "chat-blocked", "chat-preview"] {
            let page = example(name);
            let (main, tools) = page.split_once("class=\"product-panel product-tools\"").unwrap();
            assert!(!main.contains("<textarea") && !main.contains("<strong>Assistant</strong>"), "{name}");
            assert!(tools.contains("<summary>Assistant</summary>") && tools.contains("<form action="), "{name}");
            assert_eq!(tools.contains("<textarea"), matches!(name, "chat" | "chat-first" | "chat-cited" | "chat-draft" | "chat-stop"), "{name}");
            let centre_item = match name {
                "chat-draft" => "Notice of termination",
                "chat-preview" => "Suggested wording",
                _ => "id=\"passage\"",
            };
            assert!(main.contains(centre_item) && !tools.contains(centre_item), "{name}");
        }
    }
}
