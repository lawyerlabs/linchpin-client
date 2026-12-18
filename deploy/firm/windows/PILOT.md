# Windows staff installer pilot

Use a disposable Windows 11 x64 Pro or Enterprise host with WSLC and a tailnet
approved for synthetic testing. Keep client data out of this installation.
This pilot uses a dummy mailbox and confirms private staff access. Complete
the run within 30 days of initialization, before the synthetic internal
certificate expires. The pilot has no certificate renewal workflow.

Build this launcher with `build-launcher.ps1 -SyntheticPilot`. That switch
selects the dedicated synthetic release verifier. The standard build accepts
only the normal release keys. The pilot signing key is not a production key.
The helper builds the executable; assemble it with the signed `release.json`
and `release-images/` before handing the pilot to an operator.

The release operator supplies `LinchpinSetup.exe`, the approved signed
`release.json`, and `release-images/` together in one directory. The image
metadata directory holds the original manifest and config bytes for every
signed role, named as described in [LOCAL-OCI.md](../rehearsal/LOCAL-OCI.md).
The approved Linux/amd64 images must already be available through the registry
and the host must have approved registry access. The `init` role in this pilot
is built from `wslc-fixture.Dockerfile` with this directory as its build
context. The `tailscale` role is the `windows-pilot` edge target. Use Auth and
Web images that contain fresh initialization and the administrator onboarding
route. The launcher does not supply or request registry credentials.

1. Open Setup and check prerequisites. Sign into the approved tailnet using the
   Windows Tailscale application. If Windows asks you to restart after a WSL
   change, reopen Setup afterwards.
2. Check the approved release and compare the shown revision with the approved
   pilot. Select **Download approved images**.
3. Select **Connect Linchpin to Tailscale**. Approve the device using the link
   that appears in Setup. Keep the approval URL private.
4. Select **Start synthetic Linchpin pilot**, then **Open administrator
   onboarding**. Request a Linchpin sign-in code for
   `admin@example.invalid` and select **Read synthetic sign-in code** in Setup.
   Enter the code in the browser. After sign-in, confirm the browser reaches
   **Admin → Get started**.
5. Restart Windows. Reopen Setup, recheck the same release, and reconnect.
   Confirm that Setup reuses the identical staff device and service state,
   then sign in again. Record the release revision and whether each stage
   succeeded. Keep device approval links and sign-in codes out of evidence.

A partial initialization can leave named volumes and stopped containers.
Preserve the pilot record and state for inspection. Setup refuses to
repeat initialization over an incomplete record or resume against a different
release. Do not remove volumes to make a run appear successful.
