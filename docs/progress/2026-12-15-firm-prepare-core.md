# Firm setup preparation core

Added a confirmation-bound, reverified published-v2 image preparation core with a narrow injected image engine and synthetic tests. It never changes containers; a failed or mismatched pull reports completed verified roles and the failed role, although the image cache may have changed. Engine errors are opaque.

This is not an installer or a running stack. There is no production image engine, registry authentication, UI confirmation, persistent acceptance/rollback policy integration, platform-specific digest resolution, container orchestration, or OS glue. An eventual adapter must independently establish the exact repository-qualified immutable image identity and preserve the running stack; simply echoing the requested reference is not verification. No real image pulls were performed.
