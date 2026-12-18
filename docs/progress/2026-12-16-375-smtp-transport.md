# 2026-12-16 — #375 SMTP transport

- `linchpin-sendmail` adds `SmtpTransport` behind `MailTransport` and a shared
  `MailDelivery` setting: `{ "executable": ... }` or `{ "smtp": { ... } }`.
  Auth `email_delivery` and linchpin-web `sign.mail` both use it. Per #377,
  firm SMTP is for Sign and Share mail; Auth notices stay on the Linchpin relay
  (`firm-sendmail`), and Auth SMTP is an operator option only.
- Own client over `std::net` and rustls (ring, OS verifier); no SMTP library.
  New dev-only dependency `rcgen` for test certificates.
- Result mapping: failure before the final `.` is written, or a 4xx/5xx reply
  to it, is `Failed`; no reply, a drop or an unexpected reply after it is
  `Timeout`. Only 250 is acceptance.
- AUTH PLAIN, or LOGIN when PLAIN is not offered. Non-ASCII messages need
  8BITMIME (`BODY=8BITMIME`), otherwise `Failed`. Lone CR and LF become CRLF.
- Firm image: `linchpin-web` and `auth` stages copy the CA bundle from the
  pinned build stage; the pinned Debian runtime base has none.
- Tests: scripted loopback stub with per-test certificates (24 unit tests),
  including LOGIN-only server, 8BITMIME present/absent and bare CR.
- Acceptance: Mailpit (loopback, plain) received one synthetic Auth code and one
  synthetic Sign invitation. Container STARTTLS: from the built `linchpin-web`
  firm image, one synthetic 8-bit message to a reserved `example.com` address
  through a public-CA SMTP relay (port 587, STARTTLS, AUTH) returned `Ok(())`,
  meaning the relay accepted it with 250. Mailbox receipt is not observed (the
  domain does not deliver). With the CA bundle hidden, the transport refused to
  build, so the service refuses to start.
- Mailbox receipt: one Sign invitation from `send_invitation`, sent from the
  same image through the same relay, arrived in an operator-controlled test
  mailbox (operator confirmed). Its signing link was a placeholder, so no
  signing was exercised.
