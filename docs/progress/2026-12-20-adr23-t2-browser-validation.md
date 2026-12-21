# ADR 0023 T2 browser validation

Headless Chrome 157 loaded the local browser application with a synthetic
administrator session. The fixture used the application and Auth code from
`f041e1c`, which match the rebased PR candidate.

- Keyboard Tab traversal reached the eight Admin section links in order.
  Pressing Enter on System opened the System page and its heading.
- Chrome's accessibility tree exposed the named Admin sections navigation,
  its links, and the System page headings. The active System link carried
  `aria-current="page"`.
- Signing, Sharing, Email, Audit, and System each rendered their expected
  heading and labelled sections. Unavailable and unconfigured states were
  visible where the fixture lacked the corresponding service.
- Clearing the synthetic session cookie returned the System request to
  sign-in. Staff access denial was verified through application integration
  tests.

This was a browser automation run with synthetic data. Human screen-reader
testing and production identity were outside this run.
