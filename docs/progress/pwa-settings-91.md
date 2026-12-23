# PWA Settings #91 — admin Settings directory

- `/app/admin` now opens with a grouped Settings directory (Get started, Firm and
  access, Tools and integrations, Plan and operations) above the existing
  editable firm/plan/licence sections and their POST actions. Profile links
  admins to it as "Settings"; `/app/settings` redirects admins there and keeps
  the ordinary placeholder for staff.
- Status wording comes only from local configuration already read for the page
  (firm name, Sign/Share/mail/plan/licence presence); configured is not
  presented as verified. External Plugins is listed without a functional link.
- Evidence: `scripts/cargo-local.sh test -p linchpin-app --locked --test it`
  passed (200 tests). Synthetic browser keyboard/accessibility evidence was
  not captured in this environment.
