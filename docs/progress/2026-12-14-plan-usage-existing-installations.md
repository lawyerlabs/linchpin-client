# Plan & usage on existing installations

The combined loopback rehearsal passed using the local stack at `b491b413c`,
the Sign service and fixture at `50a059e45`, and a Share schema-2 binary built
from `origin/linchpin-apps-dev` at `9bdc64775`. Run
`scripts/test-plan-usage.py --help` for the binary inputs. The optional
`--share-legacy` argument enables the upgrade cases.

- The original Share binary created and enrolled two independent synthetic
  installations. One published before upgrade. The other remained unused.
- After migration, the unused installation could explicitly provision Free.
  It counted its first publication and reported four remaining.
- The installation with a legacy publication refused empty accounting and
  new publication. The original recipient link still opened its note.
- The original server refused to open both migrated databases. The newer
  schema prevents an incompatible binary from bypassing accounting on rollback.
- The Sign operator command refused a pre-journal state directory containing
  the original empty uncertain-send list. It left both the plan and journal
  absent. The older service can leave this list after successful dispatch, so
  the list cannot establish zero accepted sends.

The full Sign race suite passed with the native submission probe required.
Go vet and the combined allowance, activation, offline admission, restart,
revocation and failed-configuration rehearsal passed. This was a
loopback-only run with temporary synthetic state. Docker deployment,
Windows, macOS and human screen-reader checks were not run.

The approved reconciliation policy still applies to installations with
unverifiable prior accounting. Keep Share's public edge on its existing
recipient/sender listener. The private edge needs a loopback upstream to plan
management, and the service needs verified HTTPS reachability to Auth.
Owner integration remains pending for the Auth admission and Sign journal
branches and the full Share management listener.
