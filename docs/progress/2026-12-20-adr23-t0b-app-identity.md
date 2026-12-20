# ADR 0023 T0b application identity

The browser application uses the `linchpin-app` package and binary, the
`app` release image role, and the `linchpin:app:session` Auth audience.
Release schema 1 is rejected. The historical schema-1 and synthetic pilot
envelopes remain rejection fixtures.

The signed release producer and the Setup consumer must move together for
the next pilot. Issue fresh service credentials for the new Auth audience.
The old synthetic pilot manifest remains archived. The rename does not
publish a release or deploy an image.
