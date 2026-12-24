# Build from a clean repository-root context; defaults are immutable public bases.
# If overriding, validate the digest reference before handing it to BuildKit.
ARG RUST_IMAGE=docker.io/library/rust@sha256:6258907abe69656e41cd992e0b705cdcfabcbbe3db374f92ed2d47121282d4a1
ARG RUNTIME_IMAGE=docker.io/library/debian@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e

FROM ${RUST_IMAGE} AS build-tools
ARG RUST_IMAGE
ARG RUNTIME_IMAGE
RUN for image in "$RUST_IMAGE" "$RUNTIME_IMAGE"; do \
      printf '%s\n' "$image" | grep -Eq '^[^[:space:]@]+@sha256:[0-9a-f]{64}$' || exit 1; \
    done
WORKDIR /src
COPY . .
ENV CARGO_TARGET_DIR=/target
RUN rustup target add wasm32-unknown-unknown \
    && cargo install --locked wasm-bindgen-cli --version 0.2.129
FROM build-tools AS rust-build
RUN cargo build --locked --release -p linchpin-auth-server -p linchpin-app \
    && sh scripts/build-web-share-module.sh /out/staff-share-module \
    && sh scripts/build-web-sign-module.sh /out/staff-sign-module \
    && mkdir -p /out/bin \
    && cp /target/release/auth-server /target/release/linchpin-app /out/bin/

# The Draft editor comes from another repository. Give its bundle with
# `--build-context draft-editor=FOLDER`. Without it, this stage is empty and the app has no editor.
FROM scratch AS draft-editor

FROM ${RUNTIME_IMAGE} AS app
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
# CA roots for SMTP certificate checks (#375); the runtime base ships none.
COPY --from=rust-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=rust-build /out/bin/linchpin-app /opt/linchpin/bin/linchpin-app
COPY --from=rust-build /out/staff-share-module/ /opt/linchpin/staff-share-module/
COPY --from=rust-build /out/staff-sign-module/ /opt/linchpin/staff-sign-module/
COPY --from=draft-editor / /opt/linchpin/draft-editor/
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/linchpin-app"]

FROM ${RUNTIME_IMAGE} AS auth
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
# CA roots for SMTP certificate checks (#375); the runtime base ships none.
COPY --from=rust-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=rust-build /out/bin/auth-server /opt/linchpin/bin/auth-server
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/auth-server"]

# Reuses the dependencies that rust-build compiled.
FROM rust-build AS plugins-build
RUN cargo build --locked --release -p linchpin-plugins-service

FROM ${RUNTIME_IMAGE} AS plugins
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY ee/LICENSE /opt/linchpin/notices/EE-LICENSE
COPY --from=rust-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=plugins-build /target/release/linchpin-plugins-service /opt/linchpin/bin/linchpin-plugins-service
COPY ee/services/plugins/draft-package/ /opt/linchpin/draft-package/
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/linchpin-plugins-service"]

# Reuses the dependencies that rust-build compiled.
FROM rust-build AS draft-build
RUN cargo build --locked --release -p linchpin-draft-service --bin linchpin-draft-service

FROM ${RUNTIME_IMAGE} AS draft
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY ee/LICENSE /opt/linchpin/notices/EE-LICENSE
COPY --from=rust-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=draft-build /target/release/linchpin-draft-service /opt/linchpin/bin/linchpin-draft-service
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/linchpin-draft-service"]

FROM build-tools AS share-build
RUN cargo build --locked --release -p linchpin-share-server \
    && sh scripts/build-share-viewer.sh /out/share-viewer

FROM ${RUNTIME_IMAGE} AS share
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY ee/LICENSE /opt/linchpin/notices/EE-LICENSE
COPY --from=share-build /target/release/share-server /opt/linchpin/bin/share-server
COPY --from=share-build /out/share-viewer/ /opt/linchpin/share-viewer/
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/share-server"]
