# Rebased Staff Web HTTPS verification

The #351 branch was verified on its rebase onto `linchpin-apps-dev` at `1c7654716`. Workspace formatting, all 97 Staff Web tests, and scoped Clippy passed on Linux. A synthetic sign-in and sign-out against real local Auth verified that Staff Web returns unavailable without the local CA and accepts the same session with that CA.

The Sign browser rehearsal built the Sign WASM from the checkout and ran the accepted-send and lost-response recovery cases in headless Chrome. Its two HTTPS stubs use distinct CAs: configured Auth trust permits session delegation and Sign admission, while platform trust permits the hosted product calls. Both cases sent one synthetic request and produced one fake mail acceptance; recovery fetched status without resending. This is not a live provider, Windows Edge, or public Funnel qualification.
