#!/bin/sh
# PROTOTYPE. Runs both ledgers in containers, at the same time, and compares them.
# Usage: ./run.sh <linchpin checkout at 40df3c9> [folder with the Rust 1.95.0 musl archives]
set -eu
GO_REF=$(cd "$1" && pwd); DIST=${2:-$HOME/.cache/ledgerproto}; HERE=$(cd "$(dirname "$0")" && pwd); cd "$HERE"
python3 gen_cases.py; rm -f go.json rust.json
docker build -q -t ledgerproto-rust -f Dockerfile.rust "$DIST" >/dev/null
mkdir -p "$GO_REF/ee/finance/internal/ledgerproto"; cp go-harness/run_test.go "$GO_REF/ee/finance/internal/ledgerproto/"
NET=ledgerproto-net; PG=ledgerproto-pg
cleanup() { docker rm -f $PG >/dev/null 2>&1 || true; docker network rm $NET >/dev/null 2>&1 || true; }
trap cleanup EXIT; cleanup
docker network create $NET >/dev/null
docker run -d --name $PG --network $NET -e POSTGRES_USER=test -e POSTGRES_PASSWORD=test -e POSTGRES_DB=testdb postgres:16-alpine >/dev/null
until docker exec $PG pg_isready -q -h 127.0.0.1 -U test -d testdb; do sleep 0.3; done
docker run --rm --network $NET -v "$GO_REF:/src" -v "$HERE:/proto" -v ledgerproto-gomod:/go/pkg/mod -v ledgerproto-gocache:/root/.cache/go-build -w /src \
  -e CGO_ENABLED=0 -e DATABASE_URL="postgres://test:test@$PG:5432/testdb?sslmode=disable" -e CASES=/proto/cases.json -e OUT=/proto/go.json \
  golang:1.26.11-alpine go test -buildvcs=false -count=1 -v -tags=integration -run TestCases ./ee/finance/internal/ledgerproto/ >go.log 2>&1 & G=$!
docker run --rm -v "$HERE:/proto" -v ledgerproto-cargo:/root/.cargo/registry -v ledgerproto-target:/target -e CARGO_TARGET_DIR=/target -w /proto \
  ledgerproto-rust cargo run --release -- cases.json rust.json /target/scratch >rust.log 2>&1 & R=$!
wait $R || { tail -40 rust.log; exit 1; }
grep -E 'cases took|cross-check|refused |ACCEPTED|^warning' rust.log
wait $G || { tail -40 go.log; exit 1; }
grep -E 'cases took|^ok|FAIL' go.log
python3 compare.py
