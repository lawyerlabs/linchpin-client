// Generates the synthetic v4 release vector. Never use this test-only key for releases.
package main

import (
	"bytes"
	"crypto/ed25519"
	"encoding/base64"
	"fmt"
)

func main() {
	const manifest = `{
    "schema": 4, "product": "linchpin",
    "release_id": "synthetic-stack-interop-v4", "revision": 9007199254740991,
    "release_type": "security", "state": "published",
    "channel": "stable",
    "images": [
      {"role": "app", "reference": "ghcr.io/lawyerlabs/linchpin/app@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
      {"role": "auth", "reference": "ghcr.io/lawyerlabs/linchpin/auth@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
      {"role": "share", "reference": "ghcr.io/lawyerlabs/linchpin/share@sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"},
      {"role": "init", "reference": "ghcr.io/lawyerlabs/linchpin/init@sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"},
      {"role": "backup", "reference": "ghcr.io/lawyerlabs/linchpin/backup@sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"},
      {"role": "tailscale", "reference": "ghcr.io/lawyerlabs/linchpin/tailscale@sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"},
      {"role": "plugins", "reference": "ghcr.io/lawyerlabs/linchpin/plugins@sha256:9999999999999999999999999999999999999999999999999999999999999999"},
      {"role": "draft", "reference": "ghcr.io/lawyerlabs/linchpin/draft@sha256:8888888888888888888888888888888888888888888888888888888888888888"},
      {"role": "canlii", "reference": "ghcr.io/lawyerlabs/linchpin/canlii@sha256:7777777777777777777777777777777777777777777777777777777777777777"}
    ],
    "payloads": [
      {"role": "setup", "sha256": "1111111111111111111111111111111111111111111111111111111111111111"},
      {"role": "docs-msi", "sha256": "2222222222222222222222222222222222222222222222222222222222222222"},
      {"role": "credential-store-provisioner", "sha256": "3333333333333333333333333333333333333333333333333333333333333333"}
    ]
  }`
	key := ed25519.NewKeyFromSeed(bytes.Repeat([]byte{42}, ed25519.SeedSize))
	signature := base64.StdEncoding.EncodeToString(ed25519.Sign(key, []byte("linchpin-release-v4\x00"+manifest)))
	fmt.Printf("{\n  \"key_id\": \"synthetic-release-test\",\n  \"manifest\": %s,\n  \"signature\": %q\n}\n", manifest, signature)
}
