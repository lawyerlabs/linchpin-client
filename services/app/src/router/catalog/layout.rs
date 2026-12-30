use super::field;

pub(super) fn example() -> String {
    let client_control = r#"<select id="client" name="client" data-combobox required><option value="">Choose a client</option>
  <option value="alderwick-co">Alderwick &amp; Co. (Manchester)</option>
  <option value="harbor-pine-north">Harbor &amp; Pine Ltd (North)</option>
  <option value="harbor-pine-south">Harbor &amp; Pine Ltd (South)</option>
  <option value="bramblewood-supplies">Bramblewood Supplies</option>
  <option value="kestrel-media">Kestrel Media Group</option>
  <option value="fenwick-logistics">Fenwick Logistics</option>
  <option value="orchard-vale">Orchard &amp; Vale Ltd</option>
  <option value="bluebird-components">Bluebird Components</option>
</select>"#;

    let matter_control = r#"<select id="matter" name="matter" data-combobox><option value="">No matter</option><option value="m42">2026-042 · Commercial lease review</option></select>"#;

    let reference_control = r#"<input id="reference" name="reference" type="text" autocomplete="off" placeholder="INV-1001">"#;

    let date_control = r#"<input id="invoice-date" name="invoice-date" type="date">"#;

    let due_date_control = r#"<input id="due-date" name="due-date" type="date">"#;

    let client = field("client", "Client", client_control, "");
    let matter = field("matter", "Matter (optional)", matter_control, "");
    let reference = field("reference", "Reference", reference_control, "");
    let date = field("invoice-date", "Invoice date", date_control, "");
    let due_date = field("due-date", "Due date", due_date_control, "");
    let dates = format!(r#"<div class="field-row" data-pair>{date}{due_date}</div>"#);
    let facts = super::table(
        "example-usage",
        &[super::Column::Name("Measure"), super::Column::Fact("Value")],
        [("Settled", "USD 12.00"), ("Reserved", "USD 2.00"), ("Limit", "USD 40.00")].map(|(name, value)| vec![name.into(), value.into()]),
    );
    format!(
        r##"<h1>Editable rows</h1><h2>Invoice</h2>
        <form method="post"><div class="field-row" data-mixed>{client}{matter}{reference}{dates}</div></form>
        <h2>Settings</h2>
        <form method="post"><div class="property-row"><strong>Access</strong>
        <details class="reveal" data-choices><summary><span>Permissions (<span data-count>1</span>)</span></summary>
        <fieldset><legend>Permissions</legend>
        <p><label><input type="checkbox" name="role" value="read" checked> Read</label></p>
        <p><label><input type="checkbox" name="role" value="edit"> Edit</label></p>
        <p><label><input type="checkbox" name="role" value="approve"> Approve</label></p>
        <p><label><input type="checkbox" name="role" value="archive"> Archive</label></p>
        <p><label><input type="checkbox" name="role" value="publish"> Publish</label></p>
        <p><label><input type="checkbox" name="role" value="export"> Export</label></p>
        <p><label><input type="checkbox" name="role" value="assign"> Assign</label></p>
        <p><label><input type="checkbox" name="role" value="review"> Review</label></p>
        </fieldset></details></div></form>
        <h2 id="example-usage">Usage</h2><div class="compact-facts">{facts}</div>"##
    )
}
