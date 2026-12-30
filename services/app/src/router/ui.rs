//! The shared parts of the staff app. `DESIGN.md` has the rules. A page asks for a part here; it does not
//! write the markup itself, so each part looks and works the same everywhere.
use super::html_escape;
use super::icons::{Icon, icon};
use std::fmt;

/// Only the host supplies the speaker. The shared renderer escapes both values and preserves line breaks.
pub(super) fn chat_message(speaker: &str, text: &str) -> String {
    let class = if speaker == "You" { "assistant-message assistant-self" } else { "assistant-message" };
    format!(r#"<div class="{class}">{}</div>"#, linchpin_html::conversation::utterance(speaker, text))
}

/// A button. The kind sets the look: one `main` button for each screen, `soft` for other actions, `quiet` for the
/// least prominent ones, `danger` for one that removes something, and `icon` for a common action with no room for words.
/// It sends no form unless `submit` says so. Text and values are plain text; this type escapes them.
pub(crate) struct Button {
    class: &'static str,
    submit: bool,
    attributes: String,
    content: String,
}

impl Button {
    fn new(class: &'static str, label: &str) -> Self {
        Self { class, submit: false, attributes: String::new(), content: html_escape(label) }
    }
    pub(crate) fn main(label: &str) -> Self {
        Self::new("main-button", label)
    }
    pub(crate) fn soft(label: &str) -> Self {
        Self::new("soft-button", label)
    }
    pub(crate) fn quiet(label: &str) -> Self {
        Self::new("quiet-button", label)
    }
    pub(crate) fn danger(label: &str) -> Self {
        Self::new("danger-button", label)
    }
    /// A labelled add action: the Plus icon and the text, as plain text.
    pub(crate) fn add(label: &str) -> Self {
        Self::quiet(label).with_plus()
    }
    pub(crate) fn with_plus(mut self) -> Self {
        self.content.insert_str(0, &icon(Icon::Plus));
        self
    }
    /// Looks like a link. In a list it is the name of the item, and it opens the item.
    pub(crate) fn link(label: &str) -> Self {
        Self::new("link-button", label)
    }
    /// Only an icon. `name` is the accessible name and the tooltip.
    pub(crate) fn icon(which: Icon, name: &str) -> Self {
        let button = Self { class: "icon-button", submit: false, attributes: String::new(), content: icon(which) };
        button.named(name).attr("title", name)
    }
    /// A part of the frame, such as the rail or the tool strip. `content` is finished HTML.
    pub(crate) fn frame(class: &'static str, content: &str) -> Self {
        Self { class, submit: false, attributes: String::new(), content: content.to_owned() }
    }
    pub(crate) fn submit(mut self) -> Self {
        self.submit = true;
        self
    }
    pub(crate) fn attr(mut self, name: &str, value: &str) -> Self {
        self.attributes.push_str(&format!(" {name}=\"{}\"", html_escape(value)));
        self
    }
    /// The form field that tells the server which button a person used.
    pub(crate) fn sends(self, name: &str, value: &str) -> Self {
        self.submit().attr("name", name).attr("value", value)
    }
    pub(crate) fn id(self, id: &str) -> Self {
        self.attr("id", id)
    }
    /// An accessible name that says more than the label. It must start with the label.
    pub(crate) fn named(self, name: &str) -> Self {
        self.attr("aria-label", name)
    }
    fn flag(mut self, name: &str, on: bool) -> Self {
        if on {
            self.attributes.push_str(&format!(" {name}"));
        }
        self
    }
    /// A script shows it when it is needed.
    pub(crate) fn hidden(self) -> Self {
        self.flag("hidden", true)
    }
    pub(crate) fn disabled(self, on: bool) -> Self {
        self.flag("disabled", on)
    }
    /// The word for a phone, where the header has little room.
    pub(crate) fn short(mut self, label: &str) -> Self {
        self.content = format!("<span class=\"long-name\">{}</span><span class=\"short-name\">{}</span>", self.content, html_escape(label));
        self
    }
}

impl fmt::Display for Button {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.submit { "submit" } else { "button" };
        write!(f, "<button type=\"{kind}\" class=\"{}\"{}>{}</button>", self.class, self.attributes, self.content)
    }
}

/// Goes first in a long form: Enter then updates the page and does not start an action further down.
pub(crate) const ENTER: &str = "<button type=\"submit\" name=\"do\" value=\"refresh\" class=\"visually-hidden\" tabindex=\"-1\" aria-hidden=\"true\">Update</button><input type=\"hidden\" name=\"focus\" value=\"\">";

/// A message about the page or the last action. `html` is finished HTML. A screen reader says `good` and `info` when
/// it is ready, and `warn` and `bad` at once.
pub(crate) struct Message {
    tone: &'static str,
    role: &'static str,
    icon: Icon,
    id: String,
    html: String,
}

impl Message {
    fn new(tone: &'static str, role: &'static str, icon: Icon, html: &str) -> Self {
        Self { tone, role, icon, id: String::new(), html: html.to_owned() }
    }
    pub(crate) fn good(html: &str) -> Self {
        Self::new("good", "status", Icon::Check, html)
    }
    pub(crate) fn info(html: &str) -> Self {
        Self::new("info", "status", Icon::Info, html)
    }
    pub(crate) fn warn(html: &str) -> Self {
        Self::new("warn", "alert", Icon::Warn, html)
    }
    pub(crate) fn bad(html: &str) -> Self {
        Self::new("bad", "alert", Icon::Cross, html)
    }
    pub(crate) fn id(mut self, id: &str) -> Self {
        self.id = format!(" id=\"{id}\"");
        self
    }
    /// Takes the focus when the page opens, for a result far down a long page.
    pub(crate) fn focused(mut self) -> Self {
        self.id.push_str(" tabindex=\"-1\" autofocus");
        self
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { tone, role, id, html, .. } = self;
        write!(f, "<div{id} class=\"message\" data-tone=\"{tone}\" role=\"{role}\">{}<div>{html}</div></div>", icon(self.icon))
    }
}

/// A form field: the label, the control, and then help or an error. All but the ID are finished HTML.
pub(crate) fn field(id: &str, label: &str, control: &str, note: &str) -> String {
    format!("<div class=\"field\"><label for=\"{id}\">{label}</label>{control}{note}</div>")
}

/// What a list says when it has no items.
pub(crate) fn empty(html: &str) -> String {
    format!("<p class=\"empty\">{html}</p>")
}

/// Dense comparisons retain their column order at every width. Other apps can
/// emit the same HTML without depending on this crate.
pub(crate) mod data {
    use super::html_escape;
    use std::fmt::Write;

    pub(crate) enum Column<'a> {
        Text(&'a str),
        #[cfg(any(test, feature = "catalog"))]
        Number(&'a str),
    }

    /// The heading ID and column titles are plain text. As in a list, cells
    /// contain finished HTML. The first cell identifies the row.
    pub(crate) fn table<const N: usize>(heading: &str, columns: [Column<'_>; N], rows: impl IntoIterator<Item = [String; N]>) -> String {
        let label = html_escape(heading);
        let mut html = format!(
            r#"<div class="data-frame"><div class="data-scroll" role="region" aria-labelledby="{label}" tabindex="0"><table class="data-table" aria-labelledby="{label}"><thead><tr>"#
        );
        let columns = columns.map(|column| match column {
            Column::Text(title) => (title, ""),
            #[cfg(any(test, feature = "catalog"))]
            Column::Number(title) => (title, r#" class="data-number""#),
        });
        for (title, class) in columns {
            write!(html, r#"<th scope="col"{class}>{}</th>"#, html_escape(title)).unwrap();
        }
        html.push_str("</tr></thead><tbody>");
        for row in rows {
            html.push_str("<tr>");
            for (at, ((_, class), cell)) in columns.iter().zip(row).enumerate() {
                if at == 0 {
                    write!(html, r#"<th scope="row">{cell}</th>"#).unwrap();
                } else {
                    write!(html, "<td{class}>{cell}</td>").unwrap();
                }
            }
            html.push_str("</tr>");
        }
        html.push_str("</tbody></table></div></div>");
        html
    }
}

/// What a list column holds. The kind decides where the cell goes when the list is narrow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Column {
    /// The name of the item. Each list has one, and it comes first.
    Name(&'static str),
    /// A short fact.
    Fact(&'static str),
    /// The state of the item. It stands at the right edge, before the actions. In a narrow list without actions it
    /// stands at the end of the name's line.
    State(&'static str),
    /// A detail that goes below the name when there is no room for its column.
    Detail(&'static str),
    /// The actions for the item.
    Actions(&'static str),
}

impl Column {
    fn parts(self) -> (&'static str, &'static str) {
        match self {
            Self::Name(name) => (name, "cell-name"),
            Self::Fact(name) => (name, "cell-fact"),
            Self::State(name) => (name, "cell-state"),
            Self::Detail(name) => (name, "cell-detail"),
            Self::Actions(name) => (name, "cell-actions"),
        }
    }
}

/// The label of an action in a list. A narrow list shows only the icon, so the action must also have an
/// accessible name with the item in it.
pub(crate) fn action_label(which: Icon, words: &str) -> String {
    format!("{}<span class=\"action-label\">{words}</span>", icon(which))
}

/// A list of items. `rows` has finished HTML: one cell for each column. The state and then the actions come last,
/// whatever the order of `columns`, so that each list has them in the same place. `label` is the ID of the heading.
/// The roles repeat what the elements mean, because a browser drops that when the style sheet lays a table
/// out as rows on a phone. The region takes the focus, so that a person can scroll it with the keyboard.
pub(crate) fn table(label: &str, columns: &[Column], rows: impl IntoIterator<Item = Vec<String>>) -> String {
    render(label, columns, rows.into_iter().map(|cells| (cells, None)))
}

/// A list where **Edit** in a row opens the fields of the item below that row. The fields are in the page also when
/// they are closed, so a form around the list sends all of them.
pub(crate) fn edit_table<E: Into<Option<Editor>>>(label: &str, columns: &[Column], rows: impl IntoIterator<Item = (Vec<String>, E)>) -> String {
    render(label, columns, rows.into_iter().map(|(cells, editor)| (cells, editor.into())))
}

pub(crate) struct Editor {
    /// The name of the item, escaped.
    pub name: String,
    pub fields: String,
    pub open: bool,
}

fn render(label: &str, columns: &[Column], rows: impl Iterator<Item = (Vec<String>, Option<Editor>)>) -> String {
    let label = html_escape(label);
    let mut order: Vec<usize> = (0..columns.len()).collect();
    order.sort_by_key(|at| match columns[*at] {
        Column::State(_) => 1,
        Column::Actions(_) => 2,
        _ => 0,
    });
    let head: String = order
        .iter()
        .map(|at| {
            let (name, class) = columns[*at].parts();
            format!("<th scope=\"col\" role=\"columnheader\" class=\"{class}\">{name}</th>")
        })
        .collect();
    let body: String = rows
        .map(|(mut cells, editor)| {
            debug_assert_eq!(cells.len(), columns.len(), "a row must have one cell for each column");
            let mut below_row = String::new();
            if let Some(Editor { name, fields, open }) = editor {
                let open = if open { " open" } else { "" };
                let edit = action_label(Icon::Draft, "Edit");
                if let Some(at) = columns.iter().position(|column| matches!(column, Column::Actions(_))) {
                    let toggle = format!(
                        "<details class=\"row-edit\"{open}><summary class=\"row-action\" aria-label=\"Edit {name}\">{edit}</summary></details>"
                    );
                    cells[at].insert_str(0, &toggle);
                }
                below_row = format!("<tr role=\"row\" class=\"row-editor\"><td role=\"cell\" colspan=\"{}\">{fields}</td></tr>", columns.len());
            }
            let below: String = columns
                .iter()
                .zip(&cells)
                .filter(|(column, _)| matches!(column, Column::Detail(_)))
                .map(|(_, cell)| format!("<div class=\"narrow\">{cell}</div>"))
                .collect();
            let cells: String = order
                .iter()
                .map(|at| match (columns[*at], &cells[*at]) {
                    (Column::Name(_), cell) => format!("<th scope=\"row\" role=\"rowheader\" class=\"cell-name\">{cell}{below}</th>"),
                    (column, cell) => format!("<td role=\"cell\" class=\"{}\">{cell}</td>", column.parts().1),
                })
                .collect();
            format!("<tr role=\"row\">{cells}</tr>{below_row}")
        })
        .collect();
    format!(
        "<div class=\"table-scroll\" role=\"region\" aria-labelledby=\"{label}\" tabindex=\"0\"><table class=\"list-table\" role=\"table\" aria-labelledby=\"{label}\">\
         <thead role=\"rowgroup\"><tr role=\"row\">{head}</tr></thead><tbody role=\"rowgroup\">{body}</tbody></table></div>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_table_preserves_the_order_and_precision_of_finished_cells() {
        use data::Column::{Number, Text};
        let html = data::table("work", [Text("File & owner"), Number("Hours"), Text("Note")], [["A".into(), "-1,234.5000".into(), "<input>".into()]]);
        assert!(html.contains(r#"<th scope="col">File &amp; owner</th><th scope="col" class="data-number">Hours</th>"#));
        assert!(html.contains(r#"<th scope="row">A</th><td class="data-number">-1,234.5000</td><td><input></td>"#));
    }

    #[test]
    fn a_button_sends_a_form_only_when_the_page_asks() {
        assert!(Button::soft("Save").to_string().starts_with("<button type=\"button\""));
        assert!(Button::soft("Save").submit().to_string().starts_with("<button type=\"submit\""));
        let sends = Button::soft("Save").sends("do", "save").to_string();
        assert!(sends.contains("type=\"submit\"") && sends.contains("name=\"do\" value=\"save\""), "{sends}");
    }

    /// Names of members, files and plugins go into buttons.
    #[test]
    fn a_button_escapes_its_text_and_its_values() {
        let hostile = "\"><script>";
        let html = Button::soft(hostile).short(hostile).named(hostile).sends("do", hostile).to_string();
        assert!(!html.contains("<script"), "{html}");
        assert!(!Button::icon(Icon::Bin, hostile).to_string().contains("<script"));
    }

    #[test]
    fn an_add_button_escapes_its_text_and_sends_only_when_asked() {
        let hostile = "\"><script>";
        let html = Button::add(hostile).to_string();
        assert!(!html.contains("<script"), "{html}");
        assert!(html.starts_with("<button type=\"button\" class=\"quiet-button\""), "{html}");
        assert!(Button::add("Add a row").submit().to_string().starts_with("<button type=\"submit\""));
        let sends = Button::add("Add a row to Items").sends("add", "items").to_string();
        assert!(sends.contains("type=\"submit\"") && sends.contains("name=\"add\" value=\"items\""), "{sends}");
    }

    #[test]
    fn an_icon_button_with_minus_has_its_name_as_tooltip() {
        let html = Button::icon(Icon::Minus, "Remove row").to_string();
        assert!(html.starts_with("<button type=\"button\" class=\"icon-button\""), "{html}");
        assert!(html.contains("aria-label=\"Remove row\"") && html.contains("title=\"Remove row\""), "{html}");
    }

    #[test]
    fn an_icon_button_has_a_name() {
        let html = Button::icon(Icon::Bin, "Delete Lease").to_string();
        assert!(html.contains("aria-label=\"Delete Lease\"") && html.contains("title=\"Delete Lease\""), "{html}");
    }

    /// A screen reader must interrupt for a problem, and must not for a success.
    #[test]
    fn only_a_problem_interrupts() {
        for message in [Message::good("x"), Message::info("x")] {
            assert!(message.to_string().contains("role=\"status\""));
        }
        for message in [Message::warn("x"), Message::bad("x")] {
            assert!(message.to_string().contains("role=\"alert\""));
        }
    }

    #[test]
    fn a_label_points_to_its_control() {
        let html = field("firm", "Firm name", "<input id=\"firm\">", "");
        assert!(html.contains("<label for=\"firm\">Firm name</label><input id=\"firm\">"), "{html}");
    }

    #[test]
    fn a_detail_is_in_its_column_and_below_the_name() {
        let html = table(
            "h",
            &[Column::Name("Title"), Column::State("State"), Column::Detail("Saved")],
            [vec!["Lease".to_owned(), "Draft".to_owned(), "Monday".to_owned()]],
        );
        assert!(html.contains("class=\"cell-name\">Lease<div class=\"narrow\">Monday</div></th>"), "{html}");
        assert!(html.contains("class=\"cell-detail\">Monday</td>"), "{html}");
        assert_eq!(html.matches("Draft").count(), 1, "only a detail has two places: {html}");
    }

    #[test]
    fn the_state_and_the_actions_come_last_with_the_fields_below_the_row() {
        let columns = [Column::Name("Name"), Column::Actions("Actions"), Column::State("State"), Column::Detail("Saved")];
        let editor = |open| Editor { name: "Ada".into(), fields: "<input>".into(), open };
        let row = || ["Ada", "Remove", "Done", "Monday"].map(str::to_owned).to_vec();
        let html = edit_table("h", &columns, [(row(), editor(false)), (row(), editor(true))]);
        let (head, body) = html.split_once("</thead>").unwrap();
        let places = |html: &str, words: [&str; 3]| words.map(|word| html.find(word).unwrap());
        assert!(places(head, [">Saved<", ">State<", ">Actions<"]).is_sorted(), "{head}");
        assert!(places(body, ["\">Monday</td>", ">Done<", "Remove"]).is_sorted(), "{body}");
        assert!(body.contains("class=\"row-editor\"><td role=\"cell\" colspan=\"4\"><input></td>"), "{body}");
        assert_eq!(body.matches("<details class=\"row-edit\" open>").count(), 1);
    }

    /// `display: grid` drops the meaning of table elements, so each one has its role.
    #[test]
    fn each_part_of_a_list_has_its_role() {
        let html = table("h", &[Column::Name("Name"), Column::Actions("Delete")], [vec!["A".to_owned(), "B".to_owned()]]);
        for (tag, role) in [("<tr", "row"), ("<thead", "rowgroup"), ("<tbody", "rowgroup"), ("<td", "cell"), ("<table", "table")] {
            for part in html.split(tag).skip(1) {
                assert!(part.split('>').next().unwrap().contains(&format!("role=\"{role}\"")), "{tag} in {html}");
            }
        }
        assert_eq!(html.matches("role=\"columnheader\"").count(), 2);
        assert_eq!(html.matches("role=\"rowheader\"").count(), 1);
    }
}
