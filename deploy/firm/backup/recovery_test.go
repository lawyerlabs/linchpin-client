package backup

import (
	"strings"
	"testing"
)

func TestGenerateRecoveryKeyRoundTrips(t *testing.T) {
	identity, sheet, err := GenerateRecoveryKey()
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(sheet, identity.String()) {
		t.Fatal("sheet does not carry the identity")
	}
	parsed, err := ParseRecoverySheet(sheet)
	if err != nil {
		t.Fatal(err)
	}
	if parsed.String() != identity.String() {
		t.Fatal("parsed identity differs from the generated identity")
	}
}

func TestParseRecoverySheetRejectsBadSheets(t *testing.T) {
	_, sheet, err := GenerateRecoveryKey()
	if err != nil {
		t.Fatal(err)
	}
	identityLine, checksumLine, _ := strings.Cut(strings.TrimRight(sheet, "\n"), "\n")

	// A checksum that cannot equal the real one, so the case is deterministic.
	realSum := recoveryChecksum(identityLine)
	wrongSum := "0" + realSum[1:]
	if wrongSum == realSum {
		wrongSum = "1" + realSum[1:]
	}
	// A last character that cannot equal the real one, so a single mistyped
	// character is guaranteed and the checksum must catch it.
	replacement := byte('A')
	if identityLine[len(identityLine)-1] == 'A' {
		replacement = 'B'
	}
	mistyped := identityLine[:len(identityLine)-1] + string(replacement)

	cases := map[string]string{
		"empty":          "",
		"garbage":        "not a recovery sheet at all",
		"no checksum":    identityLine + "\n",
		"empty checksum": identityLine + "\nchecksum:\n",
		"wrong checksum": identityLine + "\nchecksum: " + wrongSum + "\n",
		"swapped lines":  checksumLine + "\n" + identityLine + "\n",
		"mistyped key":   mistyped + "\n" + checksumLine,
	}
	for name, text := range cases {
		t.Run(name, func(t *testing.T) {
			if _, err := ParseRecoverySheet(text); err == nil {
				t.Fatal("accepted an invalid recovery sheet")
			}
		})
	}
}

// TestCaptureDestinationHoldsNoIdentityBytes pins the custody invariant: a
// capture destination never contains the recovery identity, whatever else it
// holds.
func TestCaptureDestinationHoldsNoIdentityBytes(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	secret := []byte(id.String())
	entries, err := readDir(dst)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		data, err := dst.ReadFile(entry.Name())
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(data), string(secret)) {
			t.Fatalf("destination entry %s contains the recovery identity", entry.Name())
		}
	}
}
