# syntax=docker/dockerfile:1
# Candidate only; build from a clean, reviewed repository-root context.
FROM docker.io/library/golang@sha256:5de7c99eb78ca5e515a4c340235d0955ec5964a5071c492c15503d7c267da473 AS build
ARG TARGETARCH
RUN test "$TARGETARCH" = amd64
WORKDIR /src
COPY deploy/firm/edge/main.go ./edge/main.go
COPY deploy/firm/recipient-relay/ ./recipient-relay/
RUN CGO_ENABLED=0 GOTOOLCHAIN=local GO111MODULE=off go build -trimpath -o /out/edge ./edge && \
    cd recipient-relay && CGO_ENABLED=0 GOTOOLCHAIN=local go build -mod=readonly -trimpath -o /out/recipient-relay .

# The upstream amd64 archive contains two binaries and systemd files; only
# tailscaled is copied into the final image. ADD verifies the archive digest.
ADD --checksum=sha256:c5913f5e0ffe507759df6bdc318c6668b808dd798dd48ccdb085403c3b702eb7 https://pkgs.tailscale.com/stable/tailscale_1.106.6_amd64.tgz /tmp/tailscale.tgz
RUN tar -xzf /tmp/tailscale.tgz -C /tmp tailscale_1.106.6_amd64/tailscaled tailscale_1.106.6_amd64/tailscale && \
    install -d -m 0700 /out/pilot-state

FROM scratch AS tailscale
COPY --from=build /out/edge /out/recipient-relay /opt/linchpin/bin/
COPY --from=build /tmp/tailscale_1.106.6_amd64/tailscaled /opt/linchpin/bin/tailscaled
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY deploy/firm/edge/LICENSE-TAILSCALE /opt/linchpin/notices/LICENSE-TAILSCALE
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/edge"]

# Separate candidate for an interactive, private Windows staff pilot.
FROM scratch AS windows-pilot
COPY --from=build /tmp/tailscale_1.106.6_amd64/tailscale /opt/linchpin/bin/tailscale
COPY --from=build /tmp/tailscale_1.106.6_amd64/tailscaled /opt/linchpin/bin/tailscaled
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build --chown=10001:10001 /out/pilot-state/ /var/lib/tailscale/
COPY deploy/firm/edge/LICENSE-TAILSCALE /opt/linchpin/notices/LICENSE-TAILSCALE
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
USER 10001:10001
ENTRYPOINT ["/opt/linchpin/bin/tailscaled", "--tun=userspace-networking", "--state=/var/lib/tailscale/tailscaled.state", "--socket=/var/lib/tailscale/tailscaled.sock"]
