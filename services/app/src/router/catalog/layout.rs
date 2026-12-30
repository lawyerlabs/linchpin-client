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

    let reference_control = r#"<input id="reference" name="reference" type="text" autocomplete="off" placeholder="INV-1001">"#;

    let date_control = r#"<input id="invoice-date" name="invoice-date" type="date">"#;

    let client = field("client", "Client", client_control, "");
    let reference = field("reference", "Reference", reference_control, "");
    let date = field("invoice-date", "Invoice date", date_control, "");
    format!(
        r##"<h1>Editable rows</h1><h2>Invoice</h2>
        <form method="post"><div class="field-row" data-mixed>{client}{reference}{date}</div></form>
        <h2>Settings</h2>
        <div class="property-row"><strong>Access</strong><span>3 permissions available</span><a href="#permissions">Review</a></div>
        <fieldset id="permissions"><legend>Permissions</legend>
        <p><label><input type="checkbox" name="role" value="read" checked> Read</label></p>
        <p><label><input type="checkbox" name="role" value="edit"> Edit</label></p>
        <p><label><input type="checkbox" name="role" value="approve"> Approve</label></p></fieldset>
        <h2>Usage</h2><dl><dt>Settled</dt><dd>USD 12.00</dd><dt>Reserved</dt><dd>USD 2.00</dd><dt>Limit</dt><dd>USD 40.00</dd></dl>"##
    )
}
