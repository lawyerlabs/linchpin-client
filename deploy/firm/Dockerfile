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
    && sh scripts/build-web-convert-module.sh /out/staff-convert-module \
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
COPY --from=rust-build /out/staff-convert-module/ /opt/linchpin/staff-convert-module/
COPY --from=draft-editor / /opt/linchpin/draft-editor/
# The guided setup and its earlier backups use these names.
RUN ln -s staff-share-module /opt/linchpin/share && ln -s staff-sign-module /opt/linchpin/sign \
    && ln -s staff-convert-module /opt/linchpin/convert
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

# The backend of the CanLII plugin.
FROM rust-build AS canlii-build
RUN cargo build --locked --release -p linchpin-canlii-plugin

FROM ${RUNTIME_IMAGE} AS canlii
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY --from=rust-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=canlii-build /target/release/linchpin-canlii-plugin /opt/linchpin/bin/linchpin-canlii-plugin
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/linchpin-canlii-plugin"]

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

# The guided setup of deploy/compose. The stack folder has the scripts.
FROM ${RUNTIME_IMAGE} AS init
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates openssl python3 && rm -rf /var/lib/apt/lists/*
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY ee/LICENSE /opt/linchpin/notices/EE-LICENSE
COPY --from=rust-build /out/bin/auth-server /opt/linchpin/bin/auth-server
COPY --from=share-build /target/release/share-server /opt/linchpin/bin/share-server
USER 10001:10001
ENTRYPOINT ["/usr/bin/python3"]

FROM golang@sha256:d82c8c8dab5c865232fec0667bc1d1e7796800739ec1cac0c9ba88dd744adeb0 AS backup-build
WORKDIR /src
COPY deploy/firm/backup/ .
RUN CGO_ENABLED=0 GOTOOLCHAIN=local GOFLAGS=-mod=readonly go build -trimpath -o /linchpin-backup ./stackbackup \
    && mkdir /notices && cp /usr/local/go/LICENSE /notices/GO-STANDARD-LIBRARY.txt \
    && for file in licenses/*.txt; do cp "$file" "/notices/GO-LIBRARY-$(basename "$file")"; done

FROM ${RUNTIME_IMAGE} AS backup
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY --from=backup-build /notices/ /opt/linchpin/notices/
COPY --from=backup-build /linchpin-backup /opt/linchpin/bin/linchpin-backup
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/linchpin-backup"]
