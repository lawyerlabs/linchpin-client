//! The shared parts of the staff app. `DESIGN.md` has the rules. A page asks for a part here; it does not
//! write the markup itself, so each part looks and works the same everywhere.
use super::html_escape;
use super::icons::{Icon, icon};

/// What a list column holds. The kind decides where the cell goes when the list is narrow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    /// The name of the item. Each list has one, and it comes first.
    Name(&'static str),
    /// A short fact.
    Fact(&'static str),
    /// The state of the item. In a narrow list it stands at the end of the name's line.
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
pub(super) fn action_label(which: Icon, words: &str) -> String {
    format!("{}<span class=\"action-label\">{words}</span>", icon(which))
}

/// A list of items. `rows` has finished HTML: one cell for each column. `label` is the ID of the heading.
/// The roles repeat what the elements mean, because a browser drops that when the style sheet lays a table
/// out as rows on a phone. The region takes the focus, so that a person can scroll it with the keyboard.
pub(super) fn table(label: &str, columns: &[Column], rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let label = html_escape(label);
    let head: String = columns
        .iter()
        .map(|column| {
            let (name, class) = column.parts();
            format!("<th scope=\"col\" role=\"columnheader\" class=\"{class}\">{name}</th>")
        })
        .collect();
    let body: String = rows
        .into_iter()
        .map(|cells| {
            debug_assert_eq!(cells.len(), columns.len(), "a row must have one cell for each column");
            let below: String = columns
                .iter()
                .zip(&cells)
                .filter(|(column, _)| matches!(column, Column::Detail(_)))
                .map(|(_, cell)| format!("<div class=\"narrow\">{cell}</div>"))
                .collect();
            let cells: String = columns
                .iter()
                .zip(&cells)
                .map(|(column, cell)| match column {
                    Column::Name(_) => format!("<th scope=\"row\" role=\"rowheader\" class=\"cell-name\">{cell}{below}</th>"),
                    _ => format!("<td role=\"cell\" class=\"{}\">{cell}</td>", column.parts().1),
                })
                .collect();
            format!("<tr role=\"row\">{cells}</tr>")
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
