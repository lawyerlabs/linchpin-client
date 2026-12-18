package providerconn

import (
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"time"
)

const (
	OpenRouterCallbackPath = "/settings/providers/openrouter/callback"
	connectTTL             = 10 * time.Minute
	pendingLimit           = 128
	exchangeResponseLimit  = 16 << 10
	openRouterSite         = "https://openrouter.ai"
)

var (
	ErrConnectState   = errors.New("OpenRouter connection attempt is no longer valid; start again")
	ErrExchange       = errors.New("OpenRouter key exchange failed")
	ErrOutcomeUnknown = errors.New("OpenRouter may have issued a key; inspect and revoke unused keys at OpenRouter before retrying")
)

// ConnectStart is not a JSON response. Set State only in a Secure, HttpOnly,
// SameSite=Lax cookie; send only AuthorizationURL to the browser as a destination.
type ConnectStart struct {
	AuthorizationURL string
	ExpiresAt        time.Time
	State            string `json:"-"`
}

type connectAttempt struct {
	token, verifier, generation string
	expires                     time.Time
}

// BeginOpenRouter creates a server-side, session-bound, short-lived PKCE attempt.
// A new attempt replaces any unconsumed one from the same admin session.
func (s *Store) BeginOpenRouter(a Actor, disclosure string) (ConnectStart, error) {
	var start ConnectStart
	err := s.withAdmin(a, func() error {
		if disclosure != s.disclosure.current {
			return ErrDisclosure
		}
		now := s.now()
		if s.pending == nil {
			s.pending = make(map[Actor]connectAttempt)
		}
		for actor, attempt := range s.pending {
			if !now.Before(attempt.expires) {
				delete(s.pending, actor)
			}
		}
		if _, replacing := s.pending[a]; !replacing && len(s.pending) >= pendingLimit {
			return ErrUnavailable
		}
		attempt := connectAttempt{randomToken(), randomToken(), s.data.Connections[OpenRouter].Generation, now.Add(connectTTL)}
		s.pending[a] = attempt
		challenge := sha256.Sum256([]byte(attempt.verifier))
		q := url.Values{
			"callback_url":          {s.cfg.Origin + OpenRouterCallbackPath},
			"code_challenge":        {base64.RawURLEncoding.EncodeToString(challenge[:])},
			"code_challenge_method": {"S256"},
		}
		start = ConnectStart{openRouterSite + "/auth?" + q.Encode(), attempt.expires, attempt.token}
		return nil
	})
	return start, err
}

// CompleteOpenRouter consumes the attempt before sending the authorization code.
// The exchange holds no local locks. Commit re-checks admin admission and the
// starting connection generation so a delayed reply cannot undo another edit.
func (s *Store) CompleteOpenRouter(ctx context.Context, a Actor, state, code string) (Status, error) {
	var attempt connectAttempt
	if err := s.withAdmin(a, func() error {
		pending, ok := s.pending[a]
		if !ok || subtle.ConstantTimeCompare([]byte(pending.token), []byte(state)) != 1 {
			return ErrConnectState
		}
		delete(s.pending, a)
		if !s.currentAttempt(pending) || len(code) > 1024 || !validKey(code) {
			return ErrConnectState
		}
		attempt = pending
		return nil
	}); err != nil {
		return Status{}, err
	}

	key, err := s.exchange(ctx, code, attempt.verifier)
	if err != nil {
		return Status{}, errors.Join(ErrOutcomeUnknown, err)
	}
	var result Status
	err = s.withAdmin(a, func() error {
		if ctx.Err() != nil || !s.currentAttempt(attempt) {
			return ErrConnectState
		}
		var saveErr error
		result, saveErr = s.put(a, OpenRouter, key)
		return saveErr
	})
	if err != nil {
		return Status{}, errors.Join(ErrOutcomeUnknown, err)
	}
	return result, nil
}

func (s *Store) currentAttempt(a connectAttempt) bool {
	return s.now().Before(a.expires) && s.data.Connections[OpenRouter].Generation == a.generation
}

// Direct TLS only: don't inherit environment proxy settings, follow redirects,
// or let admin input control either of the two provider URLs.
var directExchange = &http.Transport{DisableKeepAlives: true, MaxResponseHeaderBytes: 32 << 10}

func (s *Store) exchange(ctx context.Context, code, verifier string) (string, error) {
	body, err := json.Marshal(map[string]string{"code": code, "code_verifier": verifier, "code_challenge_method": "S256"})
	if err != nil {
		return "", ErrExchange
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, openRouterSite+"/api/v1/auth/keys", bytes.NewReader(body))
	if err != nil {
		return "", ErrExchange
	}
	req.Header.Set("Content-Type", "application/json")
	transport := s.exchangeTransport
	if transport == nil {
		transport = directExchange
	}
	c := http.Client{Transport: transport, Timeout: 15 * time.Second,
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err := c.Do(req)
	if err != nil {
		return "", ErrExchange
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", ErrExchange
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, exchangeResponseLimit+1))
	defer clear(data)
	var reply struct {
		Key string `json:"key"`
	}
	if err != nil || len(data) > exchangeResponseLimit || json.Unmarshal(data, &reply) != nil || !validKey(reply.Key) {
		return "", ErrExchange
	}
	return reply.Key, nil
}
