# Staff pilot download

Added a workflow that builds the desktop staff image for Intel/AMD and ARM,
installs it in real containers, and can publish a signed image and a zip for law
firms. Publishing is off until an owner enables it. The source build moved to
`compose.build.yaml`. See `docs/operations/staff-pilot.md`.

The image has the licence texts of all its parts. An unlisted licence stops the build.
