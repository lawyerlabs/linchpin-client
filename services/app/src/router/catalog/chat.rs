//! Synthetic walkthrough. Relative links keep the selected catalogue theme.
use super::{Button, Message};

pub(super) fn example(name: &str) -> String {
    let draft = name == "chat-draft";
    let first = "<p><strong>You</strong></p><p>How much notice is required?</p><p><strong>Assistant</strong></p><p>Give 30 days’ written notice.</p>";
    let citation = if draft || name == "chat-preview" { "chat-cited#passage" } else { "#passage" };
    let reply = format!(
        "{first}<p><strong>You</strong></p><p>Which clause says that?</p><p><strong>Assistant</strong></p><p>Clause 12 requires written notice. <a href=\"{citation}\">Agreement · page 2</a></p>"
    );
    let passage = "<section id=\"passage\" tabindex=\"-1\"><h2>Agreement v1 · page 2</h2><blockquote>Clause 12 requires 30 days’ written notice.</blockquote></section>";
    let (body, next, action) = match name {
        "chat" => ("<h2>Ask about the agreement</h2><p>Try the two sample questions. No text is sent to a model.</p><p><a href=\"chat-blocked\">Preview unavailable access</a></p>".into(), "chat-wait", "Ask about notice"),
        "chat-wait" => (format!("{}<p><a href=\"chat-stop\">Stop</a></p>", Message::info("Checking the sample passage…")), "chat-first", "Show answer"),
        "chat-stop" => (Message::info("Stopped. Your question is still here.").to_string(),"chat-wait","Try again"),
        "chat-blocked" => (Message::warn("Chat access could not be verified. Nothing was sent.").to_string(),"chat","Start over"),
        "chat-first" => (first.into(),"chat-cited","Ask which clause"),
        "chat-preview" => (reply,"chat-cited","Return to chat"),
        _ => (format!("{reply}<p><a href=\"chat-preview\">Preview a letter</a></p>"),if draft {"chat-cited"} else {"chat-draft"},if draft {"Go to Chat"} else {"Continue in Draft"}),
    };
    let question = match name {
        "chat-first" => "Which clause says that?",
        "chat" | "chat-stop" => "How much notice is required?",
        "chat-cited" | "chat-draft" => "Draft the notice",
        _ => "",
    };
    let composer =
        if question.is_empty() { String::new() } else { format!("<p><label>Sample question<textarea readonly>{question}</textarea></label></p>") };
    let submit = format!("<form action=\"{next}\">{} </form>", Button::main(action).submit());
    let right = format!("{body}{composer}{submit}");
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
    use super::example;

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
