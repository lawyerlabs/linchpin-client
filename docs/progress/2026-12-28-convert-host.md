# Convert: the host part for typed files

`linchpin-app` can change one PDF or Word file to text. `POST /app/convert/api/files`
takes the file and answers with the text of each page. It is off by default, and there
is no screen. OCR is off, so it needs neither ONNX Runtime nor the models.

- Each file is read in a child process with limits for memory, processor time, open
  files and sockets. The pattern is the one of Apply in the Draft service.
- The host stores nothing. The answer is the only copy, so a result needs no expiry,
  cleanup or second access check.
- A page that was not read has a mark in the text, and the first line of the text says
  that it is incomplete.
- The [specification](../specs/staff-browser-conversion.md#first-part-typed-files-ocr-off)
  has the limits and the measurements behind them.

Found, not changed here:

- `doc-convert` states a limit of 4,194,304 characters for a Word file, but a file with
  6 million characters passed. The limit for the text of a result (8 MB) covers this
  in the app.
- `deploy/compose/edge.conf` sets no body size, so nginx refuses a body above 1 MB. The
  desktop release sends requests to the app without this proxy.

Next: the screens.
