# Email fields in the Email step

- The mail form is in the Email step of **Get started** and on the **Email** page. Before, a link opened a separate page.
- Auth makes the form. `/auth.js` puts it in the page. The form posts to Auth only, so the application service never gets the password.
- After the test message, the code field shows in the same place. If the person reloads the page, the code field shows again.
- After the change, the page shows the result and the step is **Done**.
- If the script cannot get the form, the link to the Auth page stays.
- The rules for the passkey, the code, the notices and the audit record are unchanged. See the last amendment in ADR 0023.
