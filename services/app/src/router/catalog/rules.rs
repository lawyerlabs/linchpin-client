//! The design rules that a program can check. They read the source files of the staff app, so a pull request that adds
//! a button, a colour or a component by hand fails here. `DESIGN.md` says what to do instead.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// The looks that a button can have in a page file or a module.
const BUTTONS: [&str; 10] =
    ["main-button", "soft-button", "quiet-button", "danger-button", "icon-button", "link-button", "row", "page-number", "page-tile", "sign-field"];
/// Paper stays light in dark mode, so these rules have fixed colours.
const PAPER: [&str; 3] = [".sign-field", "#share-file-preview", ":root"];
const APPROVED: &str = "approved-look.txt";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The files of the staff app with this ending, with their path below the package.
fn files(ending: &str) -> Vec<(String, String)> {
    fn walk(folder: &Path, ending: &str, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, ending, found);
            } else if path.to_str().unwrap().ends_with(ending) {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    for folder in ["src", "assets", "sign-module/src", "share-module/src", "convert-module/src"] {
        walk(&root().join(folder), ending, &mut found);
    }
    found.sort();
    assert!(!found.is_empty(), "no {ending} files");
    found
        .into_iter()
        // This file names what it forbids.
        .filter(|path| !path.ends_with("catalog/rules.rs"))
        .map(|path| (path.strip_prefix(root()).unwrap().display().to_string(), fs::read_to_string(&path).unwrap().replace("\\\"", "\"")))
        .collect()
}

/// What stands between each `start` and the next `end`.
fn between<'a>(text: &'a str, start: &'a str, end: &'a str) -> impl Iterator<Item = &'a str> {
    text.split(start).skip(1).filter_map(move |rest| rest.split_once(end).map(|(inside, _)| inside))
}

/// A style rule: the conditions around it, its selector and its declarations.
struct Rule {
    around: String,
    selector: String,
    body: String,
}

fn rules(css: &str) -> Vec<Rule> {
    let mut plain = String::new();
    let mut rest = css;
    while let Some((before, comment)) = rest.split_once("/*") {
        plain.push_str(before);
        rest = comment.split_once("*/").expect("a comment ends").1;
    }
    plain.push_str(rest);
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found = Vec::new();
    read_rules(&plain, "", &mut found);
    found
}

fn read_rules(css: &str, around: &str, found: &mut Vec<Rule>) {
    let mut rest = css;
    while let Some((selector, after)) = rest.split_once('{') {
        let mut depth = 1;
        let end = after
            .find(|c| {
                depth += match c {
                    '{' => 1,
                    '}' => -1,
                    _ => 0,
                };
                depth == 0
            })
            .expect("a style rule ends");
        let (selector, body) = (selector.trim(), after[..end].trim());
        if selector.starts_with("@media") || selector.starts_with("@container") {
            read_rules(body, &format!("{around}{selector} "), found);
        } else {
            found.push(Rule { around: around.to_owned(), selector: selector.to_owned(), body: body.to_owned() });
        }
        rest = &after[end + 1..];
    }
}

fn classes(selector: &str) -> BTreeSet<&str> {
    selector
        .split('.')
        .skip(1)
        .map(|rest| rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).next().unwrap())
        .filter(|class| class.starts_with(|c: char| c.is_ascii_alphabetic()))
        .collect()
}

fn is_colour(word: &str) -> bool {
    let hex = word.strip_prefix('#').is_some_and(|digits| matches!(digits.len(), 3 | 4 | 6 | 8) && digits.chars().all(|c| c.is_ascii_hexdigit()));
    let named = ["white", "black", "red", "green", "blue", "gray", "grey", "orange", "yellow", "silver", "navy"].contains(&word);
    let function = ["rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch"].contains(&word);
    hex || named || function
}

fn colours(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '#' || c == '-')).filter(|word| is_colour(word)).collect()
}

#[test]
fn only_the_shared_function_writes_a_button() {
    for (file, text) in files(".rs").into_iter().chain(files(".html")).chain(files(".js")) {
        if file == "src/router/ui.rs" {
            continue;
        }
        assert!(!file.starts_with("src/") || !text.contains("<button"), "{file}: use `Button` from router/ui.rs, do not write <button>");
        for tag in between(&text, "<button", ">") {
            let look = between(tag, "class=\"", "\"").next().unwrap_or_default();
            assert!(look.split(' ').any(|class| BUTTONS.contains(&class)), "{file}: <button{tag}> needs a class of a shared button");
        }
        let made = text.matches("createElement('button')").count() + text.matches("createElement(\"button\")").count();
        assert!(made <= 1, "{file}: make each button with the one function in this file");
    }
}

/// `makeButton` and `Button::frame` take the look by name.
#[test]
fn a_button_takes_its_look_from_the_catalog() {
    let parts = parts();
    let known: BTreeSet<&str> = parts.iter().flat_map(|part| part.classes).copied().collect();
    // A script finds these by class. They have the look of another class or of a plain button.
    let hooks = ["product-tab", "close-button", "cue-button"];
    for (file, text) in files(".js").into_iter().chain(files(".rs")) {
        let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ").replace("frame( ", "frame(");
        for class in between(&compact, "makeButton('", "'").chain(between(&compact, "Button::frame(\"", "\"")).flat_map(|look| look.split(' ')) {
            assert!(known.contains(class) || hooks.contains(&class), "{file}: the catalog has no `{class}`");
        }
    }
}

#[test]
fn a_colour_comes_from_a_token() {
    for rule in rules(include_str!("../../../assets/shell.css")) {
        let found = colours(&rule.body);
        let paper = PAPER.iter().any(|paper| rule.selector.starts_with(paper));
        assert!(found.is_empty() || paper, "shell.css, `{}`: use a token from assets/browser-tokens.css, not {found:?}", rule.selector);
    }
    for (file, text) in files(".js") {
        let found: Vec<&str> = colours(&text).into_iter().filter(|word| word.starts_with('#') || word.starts_with("rgb")).collect();
        assert!(found.is_empty(), "{file}: use a class or a token, not {found:?}");
    }
}

#[test]
fn each_component_is_in_the_catalog() {
    let all = rules(include_str!("../../../assets/shell.css"));
    let styled: BTreeSet<&str> = all.iter().flat_map(|rule| classes(&rule.selector)).collect();
    let mut owner = BTreeMap::new();
    let parts = parts();
    for part in &parts {
        for class in part.classes {
            assert_eq!(owner.insert(*class, part.name), None, "`{class}` is in two parts of the catalog");
        }
    }
    let known: BTreeSet<&str> = owner.keys().copied().collect();
    let missing: Vec<_> = styled.difference(&known).collect();
    assert!(missing.is_empty(), "add these classes to `parts` in router/catalog.rs, or use a part that is there: {missing:?}");
    let gone: Vec<_> = known.difference(&styled).collect();
    assert!(gone.is_empty(), "shell.css has no rule for these classes, so remove them from the catalog: {gone:?}");
}

/// The marks of each look: the style rules of the part, and its example.
fn looks() -> BTreeMap<String, String> {
    fn mark(text: &str) -> String {
        Sha256::digest(text.as_bytes()).iter().take(8).map(|byte| format!("{byte:02x}")).collect()
    }
    let all = rules(include_str!("../../../assets/shell.css"));
    let text = |wanted: &dyn Fn(&BTreeSet<&str>) -> bool| -> String {
        all.iter()
            .filter(|rule| wanted(&classes(&rule.selector)))
            .map(|rule| format!("{}{}{{{}}}\n", rule.around, rule.selector, rule.body))
            .collect()
    };
    let mut looks: BTreeMap<String, String> = parts()
        .iter()
        .map(|part| {
            let style = text(&|classes| part.classes.iter().any(|class| classes.contains(class)));
            (part.name.to_owned(), mark(&(style + &part.example)))
        })
        .collect();
    looks.insert("Plain elements".to_owned(), mark(&text(&|classes| classes.is_empty())));
    let tokens: String = rules(include_str!("../../../../../assets/browser-tokens.css"))
        .iter()
        .map(|rule| format!("{}{}{{{}}}\n", rule.around, rule.selector, rule.body))
        .collect();
    looks.insert("Colours and sizes".to_owned(), mark(&tokens));
    looks
}

/// Compare the changed parts in `scripts/catalog.sh` first. The owner approves a new look.
#[test]
fn each_look_is_approved() {
    let now: String = looks().iter().map(|(name, mark)| format!("{mark} {name}\n")).collect();
    let file = root().join(APPROVED);
    if std::env::var_os("APPROVE_LOOK").is_some() {
        fs::write(&file, &now).unwrap();
    }
    let approved = fs::read_to_string(&file).unwrap_or_default();
    let changed: Vec<&str> = now.lines().filter(|line| !approved.lines().any(|old| old == *line)).map(|line| &line[17..]).collect();
    assert!(
        changed.is_empty() && now.lines().count() == approved.lines().count(),
        "The look of these parts changed: {changed:?}. Look at them with scripts/catalog.sh in light, dark and phone width. When the owner \
         approves the look, run `APPROVE_LOOK=1 cargo test -p linchpin-app each_look_is_approved` and commit services/app/{APPROVED}."
    );
}

/// The checks above are only as good as what they read.
#[test]
fn the_checks_see_a_fault() {
    let css = "/* a { */ .a, .b-c:hover > .d { color: #fff; } @media (x) { @container (y) { .e { margin: .5rem; } } } f { top: 0 }";
    let read = rules(css);
    assert_eq!(read.len(), 3);
    assert_eq!(classes(&read[0].selector), BTreeSet::from(["a", "b-c", "d"]));
    assert_eq!((read[1].around.as_str(), read[1].selector.as_str()), ("@media (x) @container (y) ", ".e"));
    assert!(classes(&read[2].selector).is_empty());
    assert_eq!(colours(&read[0].body), ["#fff"]);
    assert_eq!(colours("color: rgb(1 2 3); background: white; border-color: var(--line-border)"), ["rgb", "white"]);
    assert!(colours("color: var(--text-on-strong); margin: 0 #id-name; white-space: normal").is_empty());
}

#[test]
fn host_conversations_use_shared_chat_message() {
    for (file, text) in files(".rs") {
        if file.starts_with("src/router/") && file != "src/router/ui.rs" && !file.ends_with("/catalog/rules.rs") {
            assert!(
                !text.contains("utterance(") && !text.contains("data-chat=\"speaker\""),
                "{file}: render conversation turns through ui::chat_message"
            );
        }
    }
}
