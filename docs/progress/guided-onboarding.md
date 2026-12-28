# Get started: fields in place, one save, invitations

- **Get started** shows each step as a section that opens in place, with one label: Done, Not set up or Needs attention. The first step that is not done is open, and the page counts the steps that are done.
- The firm name, address and lawyers are one form with one **Save firm details**. The same form is on **Firm details**. `POST /app/admin/firm/save` replaces the name, address, add and edit routes and their confirm pages. Only the removal of a lawyer has a confirm page.
- Lawyers are a table: name, LSO number, telephone and email. **Edit** opens the fields below the row, and **Remove** opens the confirmation. People also shows email and role.
- In each list, the state is at the right edge, before the actions (`ui::table`). The setup steps have the same place for it.
- A save checks every field, then writes everything in one record update. A bad field is marked, the typed values stay, and nothing is saved.
- The form carries each value as the page showed it. If another administrator changed the details, the save stops with 409. The page then shows the current details with the changes that the person typed, and a second save writes them.
- A new person gets an email invitation, unless the administrator clears the box. It says where and how to sign in, and has no link that signs a person in and no secret. The person must already be on the firm's Tailscale network.
- **People** shows Invited, Active, Invite failed or Disabled. The first visit to Home ends "Invited". The page of a person has **Send again** and the text to copy, also when email is off.
- "Active" means that no invitation waits. It is also the state of a person who was added without an invitation and has not signed in yet.
- The firm settings record has a new optional list, `member_invites`. A record from an earlier release opens without a change. An earlier release also opens the new record, and drops the list at its next save.
- Home and **Get started** count the same steps: the firm step is done when the firm has a name and an address.

The Email step still links to `/mail`. Auth owns that form: it needs the Auth CSRF token, a passkey and an emailed code (ADR 0023). To put its fields in the step needs a separate Auth change.

Checks: unit and integration tests; the full flow in Chromium at desk and phone width, light and dark, against the real router with synthetic Auth and mail stand-ins. Not tested with a real mail server.
