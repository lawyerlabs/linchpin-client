FROM ubuntu@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd
# CA roots for SMTP certificate checks (#375); the base image has none.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY LICENSE-MIT LICENSE-APACHE NOTICE /opt/linchpin/notices/
COPY auth-server linchpin-app /opt/linchpin/bin/
