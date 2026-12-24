# Staff pilot onboarding: faults found by a full walk

A full first-time setup was done in a browser on the one-stack pilot, with a
synthetic Tailscale device and a virtual passkey. These faults were corrected:

- **Lock-out after about 32 pages in 5 minutes.** Each page takes one delegated
  token, and Auth refused the 33rd live token. The app then showed "Cannot reach
  sign-in". Auth now ends the oldest page-check token instead. Product
  audiences keep the refusal. See the
  [staff operation contract](../../linchpin/contracts/firm-apps/staff-operations.md).
- **Firm details could not be saved.** Guided setup made no store for them. It
  now adds an `app-state` volume and a `sign` block with only `module_dir` and
  `state_dir`. A second `init` adds both to an earlier stack.
- **The setup checklist** omitted Firm details, had no navigation and always
  said "Not verified". It now uses the statuses of the Settings page.
- **Sign, Share and Home** sent staff to desktop apps or offered tasks that the
  server cannot do. They now say what is not set up.
- **People and Email** now warn when Auth sends no sign-in email.
- **New-device policy.** A refusal now says that another administrator must be
  signed in.
- **People** now fits a phone. Its tables scroll inside the page.
- Admin pages show UTC times, not Unix seconds.

Not covered: Windows, Mac, a real passkey device, and Sign, Share or plans.
