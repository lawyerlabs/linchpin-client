# UX5C · Get started

Home and Get started read the same four firm setup checks for administrators.
The checklist links to Firm details, Email, People and the administrator’s Share access.
The links carry a fixed setup origin. Returning opens the relevant step. A validation
error stays in the editor. Auth still owns mail credentials and confirmation codes.

- Firm details requires both name and postal address.
- Email counts a configured transport and running worker with no outstanding failure.
  The checklist distinguishes configuration from a recorded successful send.
- People counts two active members or an explicit **I work alone** choice by
  the sole active administrator. **Set up a team** clears that choice.
  The encrypted firm record stores the administrator ID and roster size. An older
  record has no choice. Auth retains disabled members, so adding a new member
  and later disabling them cannot revive a choice made with a smaller roster.
- Sharing requires an enabled sender linked to an active member. A configured
  management service alone cannot complete this step.

The integration tests exercise role and origin checks, stale writes, an unreadable
store, changed membership, unavailable services, invitation failure and the return
from Share confirmation. A synthetic loopback Chrome run at 1440 and 390 CSS pixels
checked firm save, return without saving, opening and closing Add member, solo setup
and undo. These checks establish configuration only. They did not exercise a live
mail server, passkey or Share recipient.
