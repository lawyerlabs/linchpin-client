# Desktop sign-in removed from Auth

- The `/native/*` paths, `/devices/revoke`, and the member operations `devices`
  and `revoke-device` are gone. So are the device lists on the account page and
  on the People page of the browser application.
- Database version 12 deletes all desktop codes, devices and tokens, and each
  delegated token that a device obtained. It writes one audit row for each
  device that it signs out. Browser sessions stay signed in.
- A delegated token now always belongs to a browser session. The database
  enforces this.
- The admission reply keeps its wire names: `device_id` is the browser session,
  and `device_revoked` means that the session was signed out. Share did not
  need a change.
- Share enrolment codes and Share sender devices stay, because `share-cli` uses
  them.
- An older Auth version cannot open a version 12 database. To go back, restore a
  backup from before the update.
