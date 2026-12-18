package rehearsal

import (
	"bufio"
	"fmt"
	"os"
	"os/exec"
	"strings"
	"testing"
)

// TestFixtureChild is an opt-in, test-binary-only harness seam.
func TestFixtureChild(t *testing.T) {
	if os.Getenv("LINCHPIN_FIXTURE_CHILD") != "1" {
		return
	}
	h, err := NewRetained()
	if err != nil {
		fmt.Fprintln(os.Stdout, "error")
		os.Exit(1)
	}
	defer h.Close()
	in := bufio.NewReaderSize(os.Stdin, 32)
	out := bufio.NewWriter(os.Stdout)
	for n := 0; n < 8; n++ {
		line, err := in.ReadSlice('\n')
		if err != nil {
			_ = h.Close()
			os.Exit(1)
		}
		switch string(line) {
		case "inspect\n", "confirm\n", "restore\n":
			var r Result
			var operation string
			switch string(line) {
			case "inspect\n":
				operation = "inspected"
				r, err = h.Inspect()
			case "confirm\n":
				operation = "retained"
				r, err = h.Inspect()
			case "restore\n":
				operation = "restored"
				r, err = h.Restore()
			}
			if err != nil {
				fmt.Fprintln(out, "error")
			} else {
				fmt.Fprintf(out, "%s %x %x\n", operation, r.Attempt, r.ArchiveSHA256)
			}
		case "close\n":
			_ = h.Close()
			fmt.Fprintln(out, "closed")
			_ = out.Flush()
			os.Exit(0)
		default:
			fmt.Fprintln(out, "error")
			_ = out.Flush()
			os.Exit(1)
		}
		if out.Flush() != nil {
			_ = h.Close()
			os.Exit(1)
		}
	}
	_ = h.Close()
	os.Exit(1)
}

func TestChildRejectsInvalidCommands(t *testing.T) {
	for _, input := range []string{"restore extra\n", strings.Repeat("x", 40) + "\n", "inspect"} {
		cmd := exec.Command(os.Args[0], "-test.run=^TestFixtureChild$")
		cmd.Env = append(os.Environ(), "LINCHPIN_FIXTURE_CHILD=1")
		cmd.Stdin = strings.NewReader(input)
		output, err := cmd.Output()
		if err == nil || (string(output) != "" && string(output) != "error\n") {
			t.Fatalf("invalid command produced success or evidence: %q", output)
		}
	}
}

func TestChildProtocol(t *testing.T) {
	cmd := exec.Command(os.Args[0], "-test.run=^TestFixtureChild$")
	cmd.Env = append(os.Environ(), "LINCHPIN_FIXTURE_CHILD=1")
	cmd.Stdin = strings.NewReader("inspect\nconfirm\nrestore\nconfirm\nclose\n")
	output, err := cmd.Output()
	if err != nil {
		t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSpace(string(output)), "\n")
	if len(lines) != 5 || !strings.HasPrefix(lines[0], "inspected ") || !strings.HasPrefix(lines[1], "retained ") || !strings.HasPrefix(lines[2], "restored ") ||
		strings.TrimPrefix(lines[0], "inspected ") != strings.TrimPrefix(lines[1], "retained ") ||
		strings.TrimPrefix(lines[0], "inspected ") != strings.TrimPrefix(lines[2], "restored ") || lines[3] != "error" || lines[4] != "closed" {
		t.Fatalf("unexpected protocol output %q", output)
	}
}
