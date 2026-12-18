# #384 Firm defaults for Sign invitations

- Administrators set the invitation subject and message in `/app/admin` (save, reset, server-rendered preview). Fields: `{sender_name}`, `{document_title}`, `{firm_name}`; others are refused.
- The server always adds the signing link and safety text after the message. Subjects have no control characters and are RFC 2047-encoded when non-ASCII.
- New drafts start with the firm default message from `GET /app/sign/api/defaults`; saved drafts keep their own message.
