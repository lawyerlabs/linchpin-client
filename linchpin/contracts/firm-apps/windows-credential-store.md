# Windows firm credential store — security contract (#341)

This document records the boundary for the native backend of `apps/firm-setup/src/enrolment/local_store.rs`. Real host enrolment requires Windows, the `protected-store` feature and a configured HTTPS authority. It states the approved contract, the checks the app performs on every run, and the qualification still required. It is not authorization to add unsafe code, publish a dependency, or use real credentials.

## Decision summary

- Scope: one designated enrolling Windows account per Firm Setup installation. Only that account gets a store; other Windows profiles on the machine need nothing, and browser users of the firm need nothing. A second account that installs and enrols its own copy needs its own provisioned store.
- Provisioning: an administrator provisions the store once, before enrolment, with the provisioning command shipped with Firm Setup (the console binary `linchpin-provision-credential-store`; `linchpin-bootstrap` is a GUI-subsystem launcher). Routine Firm Setup then runs as the designated account without elevation.
- Layout: a machine-wide root on the system volume, resolved through the machine ProgramData known folder (not per-user, not redirectable): `<ProgramData>\Linchpin\CredentialStore\<SID>`. The volume must be a fixed local NTFS volume.
- Identity: the provisioner records an anchor; the app verifies ancestry, owner, DACL and the anchor on every run.
- Native code: in this repository's crate `crates/linchpin-windows-store`, behind opaque owned-handle types. It is the only Linchpin crate allowed `unsafe`; the rest of Linchpin stays `unsafe`-free.
- Status: the existing protected-store qualification below passed on Windows 11 Pro build 26300 / NTFS (2026-12-18). The new Setup enrolment flow has not completed Windows runtime qualification; credential handoff and production initialization remain later slices.

## Store layout and provisioning

The store lives under a machine-wide root on the system volume, resolved through the machine ProgramData known folder (not per-user, not redirectable): `<ProgramData>\Linchpin\CredentialStore\<SID>`, where `<SID>` is the designated account's SID. The volume must be a fixed local NTFS volume. The app opens the volume through the global object namespace (`\GLOBAL??\<drive>:\`) so a per-user DOS device mapping cannot redirect it.

An administrator provisions the store once, before enrolment, with the command shipped with Firm Setup:

```
linchpin-provision-credential-store --account <DOMAIN\user or SID>
```

The provisioner sets these descriptors (protected DACL, no inheritance from ProgramData):

- `Linchpin` and `CredentialStore` are owned by BUILTIN\Administrators, with full control for SYSTEM and Administrators. The designated SID gets traverse/list only on `CredentialStore`.
- The `<SID>` leaf is owned by BUILTIN\Administrators, with full control for SYSTEM and Administrators. The designated SID gets read, write, create-file and delete of its own files (needed for staging and same-directory publication), but not WRITE_DAC, WRITE_OWNER or DELETE of the leaf itself.
- Files created in the leaf get a protected DACL at creation: designated SID, SYSTEM and Administrators only.

The provisioner records the leaf's NTFS volume serial and file ID in an administrator-owned, user-read-only anchor file `<SID>.anchor` in `CredentialStore`.

Ancestor policy: every ancestor from the volume root down must be owned by SYSTEM, Administrators or TrustedInstaller, and no non-inherit-only ACE for any other principal may grant DELETE, WRITE_DAC, WRITE_OWNER, FILE_DELETE_CHILD, GENERIC_ALL or GENERIC_WRITE. ProgramData's default right for Users to create new subdirectories is acceptable because it cannot rename or replace an administrator-owned entry. A pre-existing `Linchpin` directory created by a standard user (squatting) fails provisioning and fails the app's check.

## Runtime verification

On every run the app walks from the verified volume root one component at a time with reparse points rejected, checks the owner and DACL of every component against the ancestor policy, then requires the leaf's volume serial and file ID to match the anchor. A same-name replacement with copied permissions is therefore refused after restart.

- Validate the volume and every component traversed to the credential directory. Reject redirects, reparse points, unexpected owners or ACLs, and unsupported volumes.
- Use single-component opens relative to authenticated directory handles and check the resulting object, not a path that will later be opened again. Keep the handles needed to preserve object identity throughout the transaction.
- A different non-admin account must not be able to read, replace or redirect the store. The same account, privileged administrators, and kernel compromise are outside this isolation boundary.
- Create the private directory with a restricted security descriptor at creation; never create a permissive directory and restrict it later. Check owner and DACL on the returned handle including inherited grants, absent/null DACLs and unsupported ACEs. Do not trust a successful path-based ACL inspection as evidence about a later open.
- An already-open directory handle proves which object a later relative open uses, not how that object was reached. For example, a handle obtained by following a junction points at its target; `OBJ_DONT_REPARSE` on a later child lookup cannot recover the parent's ancestry. Do not expose a production `VerifiedDir` constructor that accepts any ambient handle or a caller's assertion.
- Bootstrap from a trusted local NTFS volume root and traverse one verified component at a time. Enforce the ancestor ACL policy against unauthorized rename/delete-child or ACL changes. Exclude mutable or unverifiable ancestry rather than trying to repair it during enrolment.
- The documented KnownFolder and volume APIs alone have not established that trust for arbitrary profiles, redirected folders, or per-user device mappings. The administrator-provisioned root carries a verified volume/object binding and an authenticated way to recover the owned handle after restart; it is not enough to provision a directory and save its path.
- The final consumer must use the already verified object or reopen it under a protected directory with identity and permission checks that have the same guarantees. A path string by itself is not that handoff. Any proposed Docker bind-mount handoff needs a separate, demonstrated identity and access boundary.
- Keep credential bytes out of logs, paths, command arguments, environment variables, and test evidence.

Native code lives in this repository's crate `crates/linchpin-windows-store`, the only Linchpin crate allowed `unsafe` (named in `AGENTS.md`), behind opaque owned-handle types. Before enabling the backend, reuse or extend a reviewed wrapper that exposes opaque owned handles for: trusted root and volume validation, no-reparse relative open, owner/DACL inspection, exclusive restrictive creation, write and flush, no-replace publication, and verified handoff. Check the target Win32 API semantics explicitly rather than extrapolating from a Linux check.

## Transaction and publication

- Serialize cooperating writers with an interprocess exclusive lock held for the whole transaction. Stage OS-generated random bytes in a private pending record before sending enrolment. Bind it to the deployment and retain it on refusal, interruption or an uncertain authority result.
- Only an unambiguous success permits publishing the complete base64url usable record. Flush file data, publish without replacement relative to the protected handle, and report uncertain durability as failure.
- A retry with the same credential may complete or recognize the existing identical record. Never overwrite a different record. Reads must reject links, non-regular files and oversized records.
- The next transaction must observe either the complete record or no record. Before returning an existing record, reads must ensure it and its directory are synchronised, including after an earlier uncertain publication.

## Errors and remediation

Setup distinguishes these conditions and names the remedy for each. Messages never include credential bytes.

- Store not provisioned: run the provisioning command as an administrator.
- Provisioned for a different account: provision the store for the enrolling account.
- Wrong owner or unsafe permissions on a named component: re-provision after removing the offending object.
- Reparse point or unsupported volume: re-provision on a fixed local NTFS volume.
- Anchor mismatch (store replaced): treat the store as untrusted; retire and re-provision.
- Existing different credential: enrolment is refused and the existing credential is kept.
- Uncertain save: a retry is safe; do not delete files.

## IT recovery procedure

Recovery requires the authority actions below before local state is removed. A revoked deployment cannot enrol again, so these procedures create a new deployment and credential; they never overwrite an existing usable record.

1. Designated profile deleted or account replaced: the administrator retires the old credential with the enrolment authority, removes the old `<SID>` leaf and anchor, provisions for the new account, and enrols again.
2. Machine reimaged: the same as (1) on the new image, with the old credential retired.
3. Credential rotation: no in-place overwrite ever. Retire with the authority, remove the leaf, re-provision, and re-enrol.

## Authority recovery decisions

The licensing authority as built (`ee/services/licensing`, `firm.go`) supplies these decisions:

- A second account enrols the same installation: the authority stores only SHA-256 of the credential per deployment. The same credential again answers 204; a different credential answers 409 and changes nothing, so a second account that generates its own credential cannot enrol that deployment. The pilot supports one designated account per installation.
- Retirement and revocation: an operator runs `licensing firm revoke <deployment>`. The credential is refused by every firm-facing service on its next call, and that deployment cannot enrol again, so recovery enrols a new deployment. `licensing bundle bind` moves a paid grant's digest after out-of-band verification. There is no firm-side rotation and credentials do not expire.
- Setup integration: this change wires real enrolment into Setup behind `protected-store`. The qualification below applies to the existing protected store, not the new Setup flow; Windows/MSVC compilation and Windows runtime qualification of that flow remain outstanding.

Known limitation, deferred on purpose to the next version (#446): the designated account is the security boundary for the whole firm stack, not only this store, because Firm Setup starts the stack with `wslc` as that account. Malware running as that account is out of scope. Use a dedicated designated account that nobody uses for mail, browsing or installs.

## Evidence so far

The creation-time descriptor primitive passed in a controlled synthetic fixture on Windows Pro build 26300 / NTFS. Handle readback showed the requested owner and protected owner-only DACL immediately after exclusive creation. A collision left the original descriptor and sentinel unchanged. Both open and create refused an existing junction name and the synthetic target remained empty. The parent was fixture-owned, not constructed by a production `VerifiedDir` bootstrap. A second native fixture independently passed restart acceptance for the same NTFS volume/file ID, rejection of a same-name replacement with copied owner/DACL, and rejection of a final junction. Its expected identity was passed by the trusted synthetic parent, not loaded from a production protected provisioning record; its original handle was held to prevent immediate file ID reuse. No second-principal access test ran.

`cap-std` type-checked for a safe subset and passed one synthetic smoke test on Windows Pro build 26300 on NTFS (Rust 1.98.1): exclusively create a temporary file, write and sync it, then verify a competing create leaves the old bytes unchanged. This host build is newer than the current prerequisite classifier recognizes. This result proves neither directory-entry power-loss durability nor protected-directory and ACL behavior. Its exposed directory operations do not supply the complete contract: sandbox containment is not rejection of all reparse tags, and ordinary rename is not no-replace publication. `winsafe` also does not expose the complete handle/ACL boundary; the inspected ACL wrapper does not establish owner and effective rights on its own.

Native synthetic results on Windows Pro build 26300 / NTFS: a WinSafe prototype read the owner and a populated DACL on an open ordinary file handle. The `SetFileInformationByHandle(FileRenameInfo)` prototype returned `ERROR_INVALID_PARAMETER` for the tested directory-relative handle call. In the same harness, omitting the root handle moved the fixture into the process working directory rather than the source directory. Neither call is a qualified publication primitive. A separate native `NtSetInformationFile` prototype then passed one same-directory, no-replace test on that host: with the process working directory elsewhere, the file landed beside its source, and a collision left both fixtures unchanged. This establishes the tested operation, not crash durability or general filesystem support; it is not wired into the application. Microsoft documents same-directory rename for the [native `FILE_RENAME_INFORMATION`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_file_rename_information) when the root handle is null and the name is a simple component. The separate scratch fixtures for competing exclusive creation and process interruption before publication passed. `cap-fs-ext` 4.0.3 `open_dir_nofollow` opened the ordinary fixture directory and rejected one NTFS junction on the same host. This establishes neither rejection of every reparse type nor creation-time ACL enforcement, trusted ancestry, or credential isolation.

## Windows qualification checklist

Run only with generated synthetic metadata and credentials, a disposable local directory, and two standard accounts. Record results without credential bytes.

| Check | Passing evidence | Status |
| --- | --- | --- |
| Provision and enrol | An administrator provisions the store for the designated SID; that account then completes synthetic enrolment as a standard user without elevation, and the final reader opens the verified record. | Passed: provisioning, repeat and unknown-account refusal, standard-user enrol without elevation, verified read. |
| Restart | After restart the same record is returned and the anchor and ancestry checks pass. | Passed: after a restart the store reopened, pending and usable digests unchanged, a same-name replacement was refused with `AnchorMismatch`, and enrolment worked again. |
| Account isolation | Second standard account cannot read, replace or redirect store, pending record or any ancestor. | Passed: 24 attacks by a second standard account refused (read, write, delete, rename, junction, ACL and owner changes, own leaf in `CredentialStore`); the credential stayed unchanged. The second account also could not reach the first account's `wslc` session or its storage. |
| Invalid storage | Each of these fails closed with its named error and changes nothing: wrong owner, unsafe DACL, inherited/null DACL, unsupported or network volume, junction/symlink/mount point/hard link/alternate stream at any component, squatted `Linchpin` directory. | Passed for wrong owner, extra principal, inherited DACL, user-changeable DACL, missing or wrong anchor, same-name replacement, junction and symlink at the leaf, junctions at `CredentialStore` and `Linchpin`, unsafe or wrongly owned ancestors, hard link, symlink and broad ACL on `usable`, corrupt `pending`, and a squatted `Linchpin`. Not run: null DACL (driver cannot construct it; unit-tested), unsupported or network volume and mount point (no second volume), alternate-stream runtime selection (no such path; names with `:` are refused). |
| Repeat or competing enrolment | Working credential byte-identical, no bytes in logs. | Passed: repeat accept keeps the credential byte-identical (digest-only evidence); a different deployment is refused; a second writer is refused while the lock is held. |
| Interrupted save | Before publication and around the publication boundary; after restart either valid record or recoverable state, never a second remote secret, never a partial usable record. | Passed: exit after staging and exit after the authority accepted keep the pending record and publish no usable record; retries after unavailable, server error and deny keep the state. Not run: an injected stop at the exact publication boundary. |
| Power loss after reported success | Record interruption method and limits. | Not run. Mitigation: file data and the directory entry are flushed before success is reported. |
| IT recovery rehearsal | IT completes the documented recovery procedure on a disposable installation. | Passed by the qualification driver: remove leaf and anchor, re-provision, re-enrol with a new credential. Not run: retirement with the authority (the harness uses a stub transport) and a rehearsal by IT staff. |

Each result must record the Windows edition and build, the filesystem, the Linchpin commit.

Recorded run: Windows 11 Pro build 26300, NTFS, WSL and `wslc` 3.0.5, commit `ab75ebdf7` (125 passed, 0 failed, 1 blocked, 7 not run) with `deploy/firm/windows/qualify/run-over-ssh.sh`, plus the restart check on the same commit. Synthetic credentials and SHA-256 digests only.

## Enrolment in Setup

The Setup wizard (`linchpin-bootstrap`) includes a **Firm enrolment** step between Device and Stack.
When the user arrives at that step, Setup:

1. Offers a "Protect the credential folder" button, which launches
   `linchpin-provision-credential-store.exe` through a UAC elevation prompt, then calls
   `WindowsBackend::diagnose()` to report whether the store is ready.
2. Offers an "Enrol this installation" button, which calls `installation_deployment()` (staging a UUID
   v4 deployment on first use), then calls `enrol()` over HTTPS to the configured authority.

The authority origin is baked in at build time via the `LINCHPIN_ENROL_ORIGIN` environment variable
(exposed through `enrolment::configured_origin()`). A build without that variable set cannot enrol;
Setup shows a plain message instead of a disabled button.

The `protected-store` Cargo feature enables the protected credential store and gates enrolment in Setup.
`windows-pilot` implies `protected-store`. The `production` feature exists and implies `protected-store`.
It does not by itself qualify production initialization (T04) or release trust (T05). The existing synthetic pilot stages remain synthetic and are not production qualification.

Handing the credential to the firm stack is not wired yet; that handoff remains T03.
