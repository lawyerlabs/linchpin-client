//go:build linux

package adminui

import (
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"slices"
	"time"

	"github.com/go-webauthn/webauthn/protocol"
	"github.com/go-webauthn/webauthn/webauthn"
)

const inviteTTL = 10 * time.Minute

type invitation struct {
	id      string // independent audit correlation ID, not a bearer secret
	code    [32]byte
	until   time.Time
	claimed bool
}

func adminID(user []byte) string { return base64.RawURLEncoding.EncodeToString(user) }

func (c *Console) beginInvite(w http.ResponseWriter, r *http.Request, pending ceremony, body []byte) {
	if pending.purpose == "invite-issue" {
		signedIn, ok := c.session(r)
		if !ok {
			reject(w, 401)
			return
		}
		_, owner := c.disk.owner(signedIn.user)
		if owner.credential == nil {
			reject(w, 401)
			return
		}
		options, data, err := c.wa.BeginLogin(owner, webauthn.WithUserVerification(protocol.VerificationRequired))
		if err != nil {
			reject(w, 500)
			return
		}
		pending.data = data
		pending.session = cookieID(r, sessionCookie)
		pending.issuer = adminID(owner.id)
		c.startCeremony(w, r, pending, options)
		return
	}
	var payload struct{ Code string }
	if json.Unmarshal(body, &payload) != nil {
		reject(w, 401)
		return
	}
	hash := digest(payload.Code)
	for issuer, record := range c.invites {
		if record.claimed || !c.now().Before(record.until) || subtle.ConstantTimeCompare(hash[:], record.code[:]) != 1 {
			continue
		}
		options, data, err := c.wa.BeginRegistration(admin{id: randomID()})
		if err != nil {
			reject(w, 500)
			return
		}
		record.claimed = true
		c.invites[issuer] = record
		pending.data, pending.issuer, pending.invitationID = data, issuer, record.id
		c.startCeremony(w, r, pending, options)
		return
	}
	reject(w, 401)
}

func (c *Console) finishInvite(w http.ResponseWriter, r *http.Request, pending ceremony, body []byte) {
	if pending.purpose == "invite-issue" {
		c.issueInvite(w, r, pending, body)
		return
	}
	record, ok := c.invites[pending.issuer]
	if !ok || record.id != pending.invitationID || !record.claimed || !c.now().Before(record.until) {
		reject(w, 401)
		return
	}
	if status := c.enrollAdditional(pending.data, body, maxAdditional); status != http.StatusNoContent {
		reject(w, status)
		return
	}
	delete(c.invites, pending.issuer)
	log.Printf("admin invitation redeemed invite=%s issuer=%s admin=%s", record.id, pending.issuer, adminID(pending.data.UserID))
	w.WriteHeader(http.StatusNoContent)
}

// Both invite and recovery callers validate their respective authority before
// using the same registration verifier and atomic credential write.
func (c *Console) enrollAdditional(data *webauthn.SessionData, body []byte, limit int) int {
	if len(c.disk.Additional) >= limit || c.disk.Credential == nil {
		return http.StatusConflict
	}
	parsed, err := protocol.ParseCredentialCreationResponseBytes(body)
	if err != nil || parsed.Response.CollectedClientData.CrossOrigin {
		return http.StatusUnauthorized
	}
	user := data.UserID
	credential, err := c.wa.CreateCredential(admin{id: user}, *data, parsed)
	index, _ := c.disk.owner(user)
	if err != nil || index >= 0 || c.disk.registered(credential.ID) {
		return http.StatusUnauthorized
	}
	next := c.disk
	next.Additional = append(slices.Clone(next.Additional), adminRecord{user, credential})
	if err := c.save(next); err != nil {
		return http.StatusInternalServerError
	}
	return http.StatusNoContent
}

func (c *Console) issueInvite(w http.ResponseWriter, r *http.Request, pending ceremony, body []byte) {
	signedIn, ok := c.session(r)
	if !ok {
		reject(w, 401)
		return
	}
	_, owner := c.disk.owner(signedIn.user)
	if owner.credential == nil {
		reject(w, 401)
		return
	}
	parsed, err := protocol.ParseCredentialRequestResponseBytes(body)
	if err != nil || parsed.Response.CollectedClientData.CrossOrigin {
		reject(w, 401)
		return
	}
	cred, err := c.wa.ValidateLogin(owner, *pending.data, parsed)
	if err != nil || cred.Authenticator.CloneWarning {
		reject(w, 401)
		return
	}
	issuer := adminID(owner.id)
	if existing, ok := c.invites[issuer]; (ok && c.now().Before(existing.until)) || len(c.disk.Additional) >= maxAdditional {
		reject(w, 409)
		return
	}
	if err := c.saveCredential(owner.id, cred); err != nil {
		reject(w, 500)
		return
	}
	code := token()
	record := invitation{id: token(), code: digest(code), until: c.now().Add(inviteTTL)}
	c.invites[issuer] = record
	log.Printf("admin invitation issued invite=%s issuer=%s", record.id, issuer)
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(struct {
		Code string `json:"code"`
	}{code})
}

func (c *Console) cancelInvite(w http.ResponseWriter, r *http.Request) {
	signedIn, ok := c.session(r)
	if !ok {
		reject(w, 401)
		return
	}
	issuer := adminID(signedIn.user)
	// A concurrent verification from another tab must not issue a new code after cancellation.
	for ticket, pending := range c.pending {
		if pending.purpose == "invite-issue" && pending.issuer == issuer {
			delete(c.pending, ticket)
		}
	}
	if record, exists := c.invites[issuer]; exists {
		delete(c.invites, issuer)
		log.Printf("admin invitation cancelled invite=%s issuer=%s", record.id, issuer)
	}
	w.WriteHeader(http.StatusNoContent)
}

func (c *Console) saveCredential(user []byte, credential *webauthn.Credential) error {
	next := c.disk
	index, _ := next.owner(user)
	switch {
	case index < 0:
		return errors.New("passkey owner no longer exists")
	case index == 0:
		next.Credential = credential
	default:
		next.Additional = slices.Clone(next.Additional)
		next.Additional[index-1].Credential = credential
	}
	return c.save(next)
}
