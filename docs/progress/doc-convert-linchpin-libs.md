# Document conversion: engine moves to linchpin-libs

ADR 0020 now places the `doc-convert` engine in `lawyerlabs/linchpin-libs` (`MIT OR Apache-2.0`), following the operator's designation of that repository for reusable Linchpin code. This repository consumes it at one merged `rev`. `apps/convert-cli` and the future `ee/services/convert` stay here. The earlier departure from rule 9 is withdrawn.
