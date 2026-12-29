# ADR 0027: Keep unfinished staff work from any start page

**Status:** Accepted by the operator on 2026-12-24. Built. Amends only
[ADR 0018](0018-staff-workspace-browser-enhancement.md) Decision 3.

## Context

ADR 0018 lets the Staff Web shell keep an unfinished Share when staff switch to
another workspace in the same tab. The shell therefore starts in-memory
switching only on a configured Share page.

The result depends on the first page that staff open. If they open Share first,
the shell keeps both Share and Sign work. If they open Sign first and then
Share, the browser loads a new document and the unsaved Sign request is lost.
The browser warns about the loss, but staff cannot predict it.

## Decision

1. The shell may start in-memory switching on any signed-in Staff Web page.
2. It may keep unfinished work for Share and Sign only. It does not keep forms
   on Settings, Profile or admin pages. The current block on leaving a changed
   form stays. *Amendment of 2026-12-28, proposed: also for Convert. See
   [Convert](#amendment-proposed-convert).*
3. It may start the Share module as well as the Sign module after a switch. It
   uses only their existing same-origin boot paths. It does not run scripts from
   a fetched page.
4. Each signed-in page supplies the session tag that the shell compares. The tag
   does not authorize anything.
5. Every switch, including a return to kept work, fetches the allowlisted route
   without caching and rechecks authorization and session equality. A rejected
   or changed session discards all kept work. A missing connection does not
   permit the shell to show it.
6. An active recording continues during a switch. The recorder is in the shell, not
   in a page, and the right strip shows that it is active. A recording ends when the
   shell loads a new document or finds another session. *Amended 2026-12-24 on the
   operator's request for Record on the right of every page. It was "An active
   recording still blocks a switch."*

All other limits in ADR 0018 stay. Do not store files, keys, notes, identity or
protected pages in browser storage or caches. Do not promise recovery after a
reload. Do not relax the content security policy. Sign's saved drafts and
recovery do not change. Another app needs its own decision before the shell
keeps its work.

## Amendment (proposed): Convert

**Status:** Proposed on 2026-12-28. The operator accepts it by the merge of the change that contains it.

The shell also keeps an unfinished Convert in the tab, with the same rules as Share and Sign. Unfinished means that the
host still reads the file, or that the person has not copied or downloaded all of the text.

- **Why:** the host does not keep the text (ADR 0020). Without this rule, a person who opens another app loses the text
  and must convert the file again.
- **What the tab holds:** the file, its text and the open page, in memory only. Sign-out, a session change, a reload or
  a closed tab clears them. A person who comes back must pass the same session check as in Decision 5.
- **The alternative:** the shell asks before it leaves Convert, and then the text is gone. This keeps a client document
  in memory for less time, but Convert then acts differently from Sign and Share.

## Alternatives and consequences

- **Keep the Share-first rule:** no change, but staff lose work for a reason
  that they cannot see.
- **Save Sign drafts automatically:** this changes when client data reaches the
  service, and does not help Share. It needs a separate product decision.
- **Selected approach:** no new dependency or stored data. The shell can hold a
  selected PDF or files in tab memory for longer, because more start pages allow
  it. Sign-out, a session change, a reload or a closed tab clears them.

## Required evidence

Browser regression tests must cover:

- A return to unfinished Share and Sign work from each start page.
- Session replacement, sign-out and revocation while work is kept.
- A lost connection during a switch.
- Independent Share and Sign reviews.
- For Convert: a return to kept text, and sign-out while text is kept.
- Keyboard focus after a switch, and a safe update or reload.
