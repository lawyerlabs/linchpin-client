# ADR 0030: Finance, an app plugin with its own pages

**Status:** Proposed. The operator has not accepted it. This record authorizes no
merge, licence issuance, payment, deployment or use of real client data.

**Date:** 2026-12-24

**Issue:** lawyerlabs/linchpin-ops#136

Builds on [ADR 0013](0013-auth-service-admission.md),
[ADR 0019](0019-per-module-entitlements.md) and
[ADR 0026](0026-draft-app-plugin.md).

## Context

ADR 0026 adds app plugins: apps that Linchpin makes and signs. Draft is the only
one. Finance is the second. It keeps the books of a firm.

The code of Finance is not in this repository. This repository has only the
connection: sign-in, access, licence and the way to the pages.

## Decision

1. `finance` is the second entry in the closed list of app plugins. Its package
   ID is `linchpin.finance`. It has its own unmetered licence module, `finance`.
2. The rules of ADR 0026 for the signed manifest, the approval, the staff access
   and the licence receipt apply to Finance without a change. The plugin service
   has one implementation for all apps.
3. The Finance service draws its own pages. The staff application sends each
   request below `/app/finance` to the loopback address of the service. It
   replaces the session cookie with a delegated token for
   `linchpin:finance:staff`. It passes on only the headers that both sides need.
   It never passes on a cookie.
4. The Finance service asks Auth and the plugin service about each request. The
   menu check in the staff application is only for the menu.
5. Auth says whether a person is an administrator. The plugin service says who
   can open Finance. Finance keeps the level of each person for each company.
6. When the licence expires, staff can view and print the books. They cannot
   change them. Without a licence, or if the service cannot verify it, Finance
   does not open.
7. For `linchpin:finance:staff`, Auth ends the oldest delegated tokens of a
   session early, as it does for the staff application. Finance uses one token for
   each page, and a refusal would lock out a person who works quickly.

## Alternatives

- **Pages in the staff application, as for Draft.** Then the pages of a paid app
  would be in this repository, and each change would need two releases.
- **A second address in the browser for Finance.** Then staff would need a second
  sign-in, and each firm a second certificate.
- **Levels for each company in Auth.** Then Auth would need to know the companies
  in the books.

## Consequences

- The staff application trusts the Finance service to make safe pages at the same
  address as the other pages. Only a package that Linchpin signs can supply that
  service.
- Finance is a separate signed download. The signed firm release has no `finance`
  image. The [package format](../../../linchpin/contracts/firm-apps/app-package-v1.md)
  has its rules, and [ADR 0015](0015-firm-container-stack.md) has the rules of the
  installer. An administrator installs it with one approval in the staff app.
- A licence can be active before the package is there. The plugin service then
  accepts the receipt, and shows Finance as not installed.
