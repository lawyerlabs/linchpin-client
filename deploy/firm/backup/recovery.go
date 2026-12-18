package backup

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"strings"

	"filippo.io/age"
)

const recoveryChecksumLabel = "checksum:"

// recoveryChecksum is a short printable digest of a recovery identity line. It
// is not a secret: it exists only to reject a mistyped re-entry of the printed
// sheet before the identity is trusted.
func recoveryChecksum(identityLine string) string {
	sum := sha256.Sum256([]byte(identityLine))
	return hex.EncodeToString(sum[:4])
}

// GenerateRecoveryKey returns a fresh X25519 identity and the printable
// recovery sheet a firm keeps offline: the age identity string and a short
// checksum line. The identity belongs on that sheet alone and is never written
// into an archive or a backup destination.
func GenerateRecoveryKey() (*age.X25519Identity, string, error) {
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		return nil, "", err
	}
	line := identity.String()
	sheet := line + "\n" + recoveryChecksumLabel + " " + recoveryChecksum(line) + "\n"
	return identity, sheet, nil
}

// ParseRecoverySheet reads back a sheet from GenerateRecoveryKey. It rejects a
// sheet whose checksum does not match its identity line and any text that is
// not a sheet, so a mistyped re-entry cannot be accepted as a key.
func ParseRecoverySheet(text string) (*age.X25519Identity, error) {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	if len(lines) != 2 {
		return nil, errors.New("recovery sheet: want an identity line and a checksum line")
	}
	identityLine := strings.TrimSpace(lines[0])
	checksum, ok := strings.CutPrefix(strings.TrimSpace(lines[1]), recoveryChecksumLabel)
	if !ok {
		return nil, errors.New("recovery sheet: missing checksum")
	}
	if checksum = strings.TrimSpace(checksum); checksum != recoveryChecksum(identityLine) {
		return nil, errors.New("recovery sheet: checksum mismatch")
	}
	identity, err := age.ParseX25519Identity(identityLine)
	if err != nil {
		return nil, errors.New("recovery sheet: invalid identity")
	}
	return identity, nil
}
