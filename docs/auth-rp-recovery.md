# Auth sign-in domain changes and passkey recovery

This is a private-pilot procedure, rehearsed with a synthetic virtual
authenticator in #185, not production qualification. Real email,
operator certificate trust, deployment and backup/restore qualification remain
separate release decisions. Use synthetic identities and fake mail for rehearsal.

## Distinguish the server origin from the passkey RP

`server_address` is the exact HTTPS browser origin. This pilot permits one
`allowed_origins` entry, equal to that origin. `rp_id` is the passkey relying-party
domain: the server hostname or a permitted label-boundary parent, never an IP or
public suffix. These values are read-only while serving; changing them requires
a restart. Startup records a secret-free `configuration_loaded` audit before
listening and refuses to serve if that audit cannot be written.

Changing the browser origin invalidates in-progress ceremonies for the old
origin. Existing passkeys can remain usable if their RP domain is unchanged and
valid for the new hostname. With the ADR's stable tailnet RP domain, a Tailscale
machine-hostname change need not change the passkey RP. Changing the RP itself
makes old RP credentials unusable for new sign-ins; users register a new passkey
under the new RP after recovery.

Browser session cookies are host-only. They do not move to another hostname.
When only the RP changes on the same browser origin, existing live sessions can
continue until normal expiry or revocation. Do not promise that an old-host
administrator session can administer the new origin after an origin change.

## Prepare recovery before a change

1. Confirm the intended canonical HTTPS origin and RP relationship, private
   routing and browser certificate trust. Keep the previous configuration for
   rollback; do not add permissive CORS or temporarily broaden the origin list.
2. Sign in two active administrators independently. Before enabling strict
   new-device policy, the service requires another administrator with a current
   live session and either email eligibility (never registered a passkey) or a
   live passkey for the current RP. An account row alone is insufficient. This
   server check cannot prove that a human has retained their authenticator or
   future mailbox access; rehearse recovery with the actual operators.
3. If the RP will change, plan how affected staff recover. With strict policy
   off, fresh emailed-code proof can establish a new session for re-registration.
   With strict policy on, a user who has ever registered a passkey needs either
   a usable passkey or a single-use administrator recovery code plus fresh inbox
   proof. Removing the last passkey never clears that requirement.
4. Before changing to a different browser hostname, grant recovery codes for
   the administrators who must regain access first. Codes expire after 15
   minutes and are shown once. Give each code directly through an approved
   private channel; keep it out of tickets, logs, URLs and persistent notes.
   Issue ordinary staff grants later in small batches after an administrator
   has recovered at the new origin, rather than letting every grant expire
   during the change.

## Change and verify

1. Preserve the identity database and its persistent HMAC key. Use an
   operator-managed SQLite-consistent backup within the approved encrypted
   storage boundary; this document does not supply a qualified restore or
   credential-invalidation command.
2. Stop the owned service, update the operator configuration and private HTTPS
   endpoint, then restart. Verify the `configuration_loaded` event and private
   reachability. No configuration value, recovery code or credential belongs
   in the audit log.
3. At the new origin, recover an administrator first if needed. A recovery
   grant invalidates older pending email transactions; start a fresh emailed-code
   transaction *after* the grant, then enter both the new sign-in code and the
   administrator recovery code. Grant consumption, email proof consumption,
   session creation, notice enqueue and audit commit atomically. A grant cannot
   sign in by itself or be used for another member.
4. Register a new passkey for the current RP from the authenticated account
   page. Keep another usable administrator session available while checking
   sign-out and a fresh passkey sign-in. Confirm the old RP key fails when the
   RP changed. If only the origin changed while the RP stayed stable, confirm
   whether the existing passkey still works instead of assuming it was lost.
5. Recover the second administrator and then affected staff. Expired, replaced
   or consumed recovery codes require a new administrator grant and another
   fresh email-code transaction. Staff who have never registered a passkey
   remain eligible for email sign-in even with strict policy enabled.
6. Review the secret-free `recovery_granted`, `recovery_used`,
   `passkey_registered`, `passkey_sign_in`, `sign_in` and notice-delivery audit
   outcomes. Every new session queues its notice atomically; delivery failure
   retries independently, and sign-in success is not proof of mail delivery.

The pilot rate limits still apply during migration: a 10/hour email/passkey-start
budget for each client and a 160/hour subnet budget. With
`"staff_proxy": "tailscale_serve"` (the guided setup sets it), the staff listener
counts each tailnet device. Without it, all clients behind the proxy share one
budget. Email addresses also have their own issuance limits. Plan small rehearsals and
staged recovery, respect resend cooldowns, and do not clear counters to bypass
these limits. Production delivery is not qualified by this procedure.

## Failure and rollback limits

An old RP credential remains stored until explicitly removed; an RP change is
not a destructive credential purge. Remove obsolete keys only after new access
is verified. The ever-registered marker persists across removal and policy
changes. Disablement cancels pending ceremonies and recovery grants; re-enabling
a member restores neither sessions nor pending authentication state.

If a configuration change fails, restoring the previous configuration while
preserving the current database can restore its former RP/origin compatibility;
it does not undo credential revocations or removals. Do not restore an older
identity database merely to resurrect access: that can resurrect credentials or
proofs already consumed since the backup. A restore requires a separately
qualified invalidation procedure.

If every administrator loses usable access and all prepared recovery grants
expire, unattended recovery is unsupported in this pilot. Bootstrap refuses an
existing firm and is not a recovery mechanism. Do not bypass authorization with
manual database edits or assume that tailnet membership grants account access.
Neither browser identity nor this recovery procedure grants Sign/Share product
permissions or authorizes a production rollout.
