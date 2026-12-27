# First sign-in: open the checklist, and one button to sign in again

- After the first administrator link, the browser opens **Get started**, not the list of settings.
- A person whose passkey is newer than the session sees **Sign in again to continue** on **Change email**. The button signs out, and the sign-in page returns to Email. Before, the page told this person to register a passkey, which does not help.
- A person with no passkey still sees **Register a passkey**.
- The rule is unchanged: a passkey that is newer than the session approves nothing.
