FROM docker.io/library/debian@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
RUN apt-get update && apt-get install -y --no-install-recommends openssl curl && rm -rf /var/lib/apt/lists/*
COPY wslc-fixture.sh /fixture-init
ENTRYPOINT ["/bin/sh", "/fixture-init"]
