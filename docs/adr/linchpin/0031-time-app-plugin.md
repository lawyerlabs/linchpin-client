# ADR 0031: Time, an app plugin with an app-wide tool

**Status:** Proposed. The operator has not accepted it. This record authorizes no
merge, licence issuance, payment, deployment or use of real client data.

**Date:** 2026-12-29

Builds on [ADR 0030](0030-finance-app-plugin.md) and
[ADR 0027](0027-retained-staff-work.md).

## Context

ADR 0030 connects Finance, an app plugin that draws its own pages. Time has the same need. Staff also start and stop a timer from
any page, as they start Record. The staff application has no way to show a tool
that another service draws.

The code of Time is not in this repository. This repository has only the
connection.

## Decision

1. `time` is an entry in the closed list of app plugins. Its package ID is
   `linchpin.time`. It has its own unmetered licence module, `time`. The rules of
   ADR 0030 apply to it: both apps use the same staff connection code with separate credentials. Each has its own signed download and storage. Both use the shared Register.
2. **Timesheet** is a place in the rail. **Time** is an app-wide tool in the right
   strip, beside Record. On a phone it is under More. Only a person who can open
   Time sees them.
3. The panel of the tool is empty in the page. After the page opens, `shell.js`
   gets `/app/time/tool` and puts the element with `data-tool-body` in the panel.
   The element with `data-tool-status` goes in the strip. A slow Time service
   therefore cannot delay another page.
   On a phone, a tool with a status has a bar above the menu. The bar shows the
   status and opens the tool. This rule applies to each app-wide tool of a plugin.
4. `shell.js` sends a form of the panel and shows the answer in the panel, so the
   person stays on the page. A refused change keeps the typed values. If no
   answer comes, the panel says that the change is not confirmed.
5. The staff application adds the header `x-linchpin-shell` to each page request
   to an app service. It has the firm name and the apps of this person, for the
   rail. The staff application never passes on this header from the browser. It
   gives no access.
6. The address and the text of the tool are compiled in. They never come from a
   manifest or from an answer.

## Alternatives

- **A frame (`iframe`) for the panel.** The security policy forbids frames, and a
  frame has its own focus and theme.
- **Time as a second page only.** Then staff would leave their document to start
  a timer.
- **The staff application draws the panel.** Then the pages of a paid app would be
  in this repository.

## Consequences

- The staff application trusts the Time service to make a safe panel, as ADR 0030
  trusts Finance to make safe pages. The security policy of the page still
  applies: no inline script runs.
- To open Timesheet loads a new page, which ends a recording. The browser warns
  the person first.
- A page without a signed-in session shows no app-wide tool.
- The licensing service must know the module `time` before a licence is possible.
