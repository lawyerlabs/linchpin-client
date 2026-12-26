# LinchpinSign local draft ownership

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Specification for #133 (internal). It applies after the standalone local-preparation implementation in #118 / PR #134 is merged.

## Objective

One local LinchpinSign draft has at most one active editor on one machine. A second process opening the same PDF must not edit, autosave, discard, recover, overwrite, or delete the active editor's draft. This closes the same-PDF concurrency gap without adding any network, provider, PDF-rendering, or Send behavior.

The user is the local sender preparing a PDF. Success means a second process truthfully reports that the draft is open elsewhere; when the owner exits or crashes, the operating system releases ownership and the next opener can explicitly choose Resume or Discard for the persisted draft.

## Decisions and invariants

1. Ownership is an operating-system exclusive advisory lock held on a stable sidecar file for the draft lifetime.
2. The sidecar path is `<draft-path>.lock`. The JSON draft itself cannot be locked because atomic rename replaces its inode.
3. The sidecar file is never deleted. Existence is not ownership; a live OS-held lock is ownership.
4. A lock acquisition failure, including unsupported locking, fails closed. The app must not continue editable without ownership.
5. A `WouldBlock` acquisition failure means another process owns the draft. The second opener is blocked and non-editable.
6. The second opener may press **Try again**. There is no polling, stale-lock deletion, force takeover, or automatic recovery.
7. Closing an owned document drops the lock after the normal unsaved-edit and confirmed-delete protections. Discard deletes only the JSON draft and retains the lock until document close.
8. Process exit or crash releases the OS lock. The next successful opener sees any saved draft and explicitly chooses Resume or Discard; it does not silently restore it.
9. Draft ownership is local-machine only. It makes no claim of reliable cross-machine/network-filesystem coordination.

## State machine

```text
Closed
  ├─ open + lock acquired ─> OwnedChoice (saved draft exists)
  │                         or OwnedEditing (no draft)
  └─ open + lock unavailable/error ─> Blocked

Blocked ─ Try again + lock acquired ─> OwnedChoice | OwnedEditing
Blocked ─ Close ─> Closed (deletes nothing)

OwnedChoice ─ Resume ─> OwnedEditing
OwnedChoice ─ Discard ─> OwnedEditing (JSON draft removed; lock retained)
OwnedEditing ─ Close ─> Closed (lock dropped after existing close rules)
```

## Technical design

### Lock boundary

`apps/sign/src/preparation.rs` owns a small `DraftLock` wrapper around `std::fs::File`:

```rust
pub struct DraftLock(File);

impl DraftLock {
    pub fn acquire(draft: &Path) -> Result<Self>;
}
```

It opens `<draft>.lock` with `create(true)` and calls stable `File::try_lock()`. `TryLockError::WouldBlock` maps to `Error::Locked`; every other locking/opening failure maps to `Error::Io`. Drop closes the file and releases the operating-system lock. The implementation must not call `unlock` or remove the sidecar as recovery behavior.

The UI owns `DraftLock`, not `Preparation`: `Preparation` remains the in-memory local draft model. Its autosave/reopen/delete operations receive a lock reference or are kept private to the lock-owning UI path so an unowned UI state cannot write or delete a draft. This prevents a future caller from bypassing the ownership guard accidentally.

### UI boundary

`SignApp` retains either an owned `DraftLock`, or a blocked draft path and message. It acquires ownership before testing whether the JSON draft exists. A blocked state has:

- a visible, translated-in-one-place message that the draft is open elsewhere or cannot be safely locked;
- a keyboard-focusable **Try again** control;
- a polite live announcement;
- no `Preparation`, autosave, Resume, Discard, review, delete, or editable controls for that draft.

After Try again succeeds, the app enters the existing draft-choice flow if a JSON draft exists; otherwise it begins an empty owned draft. It does not auto-resume persisted content.

## Commands

```bash
cargo fmt --all --check
cargo test -p linchpin-sign
cargo clippy -p linchpin-sign --all-targets -- -D warnings
cargo xtask layers
cargo xtask wasm
git diff --check
```

## Project structure

- `apps/sign/src/preparation.rs` — local draft model, stable lock sidecar, error mapping, persistence boundary.
- `apps/sign/src/ui.rs` — native blocked/owned state and keyboard/live-region behavior.
- `apps/sign/tests/it/main.rs` — synthetic filesystem lock lifecycle and persistence tests.
- `linchpin/plans/workspace/linchpin-sign-user-journey-design.md` — approved journey amendment after behavior is proven.
- `linchpin/docs/project-summary.md` — current Sign status after behavior is proven.

## Code style

Use existing explicit `Result<T, Error>` error mapping and small state helpers. Do not add an abstraction or dependency for one sidecar lock.

```rust
match DraftLock::acquire(&draft) {
    Ok(lock) => self.open_owned(pdf, draft, lock),
    Err(Error::Locked) => self.block_draft(draft, text::DRAFT_OPEN_ELSEWHERE),
    Err(error) => self.block_draft(draft, error.to_string()),
}
```

## Testing strategy

Use synthetic PDFs and temporary directories only. No service, network, invitation, provider, client document, or runtime credentials.

Model/integration tests must prove:

- a second lock on the same sidecar returns `Error::Locked` while the first lock lives;
- dropping the first lock allows a later acquisition;
- an existing but unlocked sidecar does not block acquisition (crash residue);
- lock acquisition neither deletes nor rewrites the sidecar;
- discard removes the JSON draft but not ownership until the owner closes.

UI unit tests must prove:

- second app opening the same synthetic PDF becomes blocked and cannot mutate/delete the first draft;
- after owner close, Try again reaches the normal Resume/Discard choice, not automatic resume;
- blocked-state message/control have keyboard focus and polite live announcement wiring.

Manual native evidence before merge: run two Sign processes against one synthetic PDF; observe blocked state, then close/crash first process and use Try again plus explicit Resume/Discard in second process. Capture screenshot and accessibility tree together.

## Boundaries

- **Always:** acquire ownership before checking/reopening/writing/deleting a draft; fail closed when locking fails; preserve existing atomic durable write/error behavior; test both contention and post-drop recovery.
- **Ask first:** new dependencies; changes to draft storage location or retention; CI changes; any lock takeover/stale-lock cleanup rule; cross-machine behavior claim.
- **Never:** delete a sidecar lock to recover; force unlock/take over a live draft; silently resume a recovered draft; disable existing autosave-loss safeguards; make a hosted call or add Send/provider behavior.

## Success criteria

1. Two active local processes opening the same PDF cannot simultaneously reach editable draft state.
2. A blocked process cannot autosave, discard, delete, Resume, or modify the owner’s local draft.
3. Normal close and process termination release the OS-held ownership; subsequent acquisition succeeds without deleting any sidecar.
4. After ownership becomes available, persisted content requires the existing explicit Resume/Discard choice.
5. Any unavailable/unsupported lock state is truthfully blocked, keyboard reachable, and live-announced.
6. All listed checks pass; native two-process evidence is recorded with synthetic input.

## Open questions

None for local-machine MVP. Network-filesystem support is intentionally not promised: inability to safely lock blocks editing.
