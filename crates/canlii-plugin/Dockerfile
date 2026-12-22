# Build from repository root with -f crates/canlii-plugin/Dockerfile.
FROM docker.io/library/rust@sha256:6258907abe69656e41cd992e0b705cdcfabcbbe3db374f92ed2d47121282d4a1 AS build
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p linchpin-canlii-plugin

FROM docker.io/library/debian@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /src/target/release/linchpin-canlii-plugin /usr/local/bin/linchpin-canlii-plugin
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
ENV CANLII_LISTEN=0.0.0.0:8443
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/linchpin-canlii-plugin"]
