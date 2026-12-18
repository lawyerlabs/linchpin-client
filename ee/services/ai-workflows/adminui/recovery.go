//go:build linux

package adminui

import (
	"crypto/subtle"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"time"
)

const recoveryTTL = 10 * time.Minute

type recoveryWindow struct {
	id    string // audit correlation only, not a credential
	code  [32]byte
	until time.Time
}

// StartRecovery is called only by the local serve command before accepting
// requests. The state lock is already held. No grant is written to disk.
func (c *Console) StartRecovery() (string, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.unavailable || c.operatorWindowClosed || !c.marker.Enrolled || c.disk.Credential == nil {
		return "", errors.New("operator recovery requires a fresh console with enrolled admin state")
	}
	if len(c.disk.Additional) >= maxRecoveryAdditional {
		return "", errors.New("admin capacity reached; recovery will not remove an existing credential")
	}
	code := token()
	c.recovery = &recoveryWindow{id: token(), code: digest(code), until: c.now().Add(recoveryTTL)}
	c.operatorWindowClosed = true
	log.Printf("operator recovery opened recovery=%s", c.recovery.id)
	return code, nil
}

func (c *Console) beginRecovery(w http.ResponseWriter, r *http.Request, pending ceremony, body []byte) {
	var payload struct{ Code string }
	window := c.recovery
	if window == nil || !c.now().Before(window.until) || json.Unmarshal(body, &payload) != nil {
		reject(w, 401)
		return
	}
	supplied := digest(payload.Code)
	if subtle.ConstantTimeCompare(supplied[:], window.code[:]) != 1 {
		reject(w, 401)
		return
	}
	options, data, err := c.wa.BeginRegistration(admin{id: randomID()})
	if err != nil {
		reject(w, 500)
		return
	}
	if window.until.Before(data.Expires) {
		data.Expires = window.until
	}
	// Exchange the grant once for the browser-bound, purpose-specific ceremony.
	c.recovery = nil
	pending.data, pending.recoveryID = data, window.id
	c.startCeremony(w, r, pending, options)
	log.Printf("operator recovery claimed recovery=%s", window.id)
}

func (c *Console) finishRecovery(w http.ResponseWriter, pending ceremony, body []byte) {
	if pending.recoveryID == "" || !c.marker.Enrolled {
		reject(w, 401)
		return
	}
	if status := c.enrollAdditional(pending.data, body, maxRecoveryAdditional); status != http.StatusNoContent {
		reject(w, status)
		return
	}
	log.Printf("operator recovery enrolled recovery=%s admin=%s", pending.recoveryID, adminID(pending.data.UserID))
	w.WriteHeader(http.StatusNoContent)
}
