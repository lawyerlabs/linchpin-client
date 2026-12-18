package providerconn

import "encoding/base64"

func validToken(s string) bool {
	if len(s) != 43 {
		return false
	}
	b, err := base64.RawURLEncoding.Strict().DecodeString(s)
	return err == nil && len(b) == 32
}

// Validate even authenticated records: malformed snapshots must not become a
// policy lookup or an outbound credential. The audit may have a pruned prefix.
func (s snapshot) valid(disclosure disclosurePolicy) bool {
	if s.Version != snapshotVersion || s.Connections == nil || len(s.Audit) > auditLimit || len(s.SyntheticRuns) > auditLimit {
		return false
	}
	for _, run := range s.SyntheticRuns {
		if endpoint(run.Provider) == "" || run.At.IsZero() {
			return false
		}
	}
	refs, generations := map[string]bool{}, map[string]bool{}
	for p, r := range s.Connections {
		if endpoint(p) == "" || r.Provider != p || !validToken(r.Generation) || generations[r.Generation] {
			return false
		}
		generations[r.Generation] = true
		if r.Connected {
			if !validToken(r.Ref) || refs[r.Ref] || !validKey(r.Key) || !disclosure.known(r.AcknowledgedVersion) {
				return false
			}
			refs[r.Ref] = true
		} else if r.Ref != "" || r.Key != "" || r.AcknowledgedVersion != "" {
			return false
		}
	}
	type acknowledgment struct{ ref, version string }
	last := map[Provider]acknowledgment{}
	for _, e := range s.Audit {
		if _, ok := s.Connections[e.Provider]; !ok || e.At.IsZero() || e.Admin == "" || len(e.Admin) > 128 {
			return false
		}
		previous, seen := last[e.Provider]
		known := seen || len(s.Audit) < auditLimit
		switch e.Action {
		case "connect", "rotate":
			if !validToken(e.Ref) || !disclosure.known(e.AcknowledgedVersion) {
				return false
			}
			if known && (e.Action == "connect" && previous.ref != "" || e.Action == "rotate" && e.Ref != previous.ref) {
				return false
			}
			last[e.Provider] = acknowledgment{e.Ref, e.AcknowledgedVersion}
		case "disconnect":
			if e.AcknowledgedVersion != "" || (e.Ref != "" && !validToken(e.Ref)) || (known && e.Ref != previous.ref) {
				return false
			}
			last[e.Provider] = acknowledgment{}
		default:
			return false
		}
	}
	for p, r := range s.Connections {
		previous, seen := last[p]
		if (seen && previous != (acknowledgment{r.Ref, r.AcknowledgedVersion})) || (!seen && len(s.Audit) < auditLimit) {
			return false
		}
	}
	return true
}
