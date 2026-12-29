# Setup: one email status, and "Active" stays

- Home and **Get started** use the same rule for the Email step. Before, Home counted the step as done when firm mail was on, and **Get started** showed "Needs attention" when the last delivery failed or the mail worker stopped.
- In that state, Home shows Email as the next step. If Auth does not answer, both pages use the mail setting only.
- **Send invitation** to a person who opened Home before sends the email and keeps "Active" in **People**. Before, **People** showed "Invited" until that person opened Home again.
- The firm settings record has a new optional list, `members_opened`, with the user id of each member who opened Home. The first visit writes it once.
- A record from an earlier release opens without a change. The list is empty then, so a person is on it after their next visit to Home. An earlier release opens the new record and drops the list at its next save.
