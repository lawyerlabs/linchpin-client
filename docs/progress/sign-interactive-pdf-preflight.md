# Interactive PDF forms in Sign

The existing Sign preview worker checks the parsed form and annotation objects before Sign accepts a chosen PDF or reopens its saved draft. It refuses interactive fields and unresolved inspection with the existing file error handling. Confirm the completed values are visible in a separate PDF copy without interactive fields before selecting that copy. Sign does not flatten or alter the original. Empty inert form metadata and ordinary annotations are allowed.

Sign also recognizes a native unsupported-form rejection after the normal request ID and snapshot hash checks. It retains the draft and uses the same guidance. Direct hosted ingress still requires its own check before provider calls. Completed artifact filing and download are independent of new PDF intake.
