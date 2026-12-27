# Draft activation and approval in Admin

The External Plugins pages now also manage Draft (lawyerlabs/linchpin-ops#83,
ADR 0026). An administrator can activate or renew the Draft licence, review and
approve the Draft version that comes with Linchpin, enable, disable or uninstall
it, and choose the staff who can use it.

A firm can have the Draft licence, the External Plugins licence, or both. A Draft
reply no longer changes the Plugins link for staff.

After expiry, the pages say which work staff can still do. An administrator can
still disable Draft and remove staff access. A new Linchpin release can bring a
new Draft version. The administrator must approve and enable it, also after
expiry, before staff can open drafts again.

A server without Draft, or with an older plugin service, shows no Draft part.

The tests use synthetic keys and receipts. Draft stays unavailable until a signed
manifest and its public key are in a release.
