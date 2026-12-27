# Compose sample for agent-assisted installs

The staff-only Compose sample documents local image packaging, offline Auth
initialization and recovery, and staging a replacement before a Tailscale
cutover. Auth startup uses an initialized store, with private admission
enabled by the existing CLI flag.

A disposable Compose project using the current development image verified
fresh initialization, ID recovery, credential minting, private route denial,
and authenticated app access with synthetic email capture. The sample's
release image build and external SMTP delivery remain unverified.

The explicit setup profile now runs bootstrap and credential minting in one
offline invocation. A disposable Compose project passed first setup, repeat
setup with no admin inputs, rejection of mismatched recovery inputs, recovery
of the original ID and pending credential, and a normal restart followed by
synthetic sign-in. Both the ID and credential remained stable across retries
and restart.
