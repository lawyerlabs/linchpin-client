package main

import (
	"bytes"
	"errors"
	"io"
	"os"

	"filippo.io/age"
)

const limit = 16 << 20
const cipherLimit = 17 << 20

var rejected = errors.New("archive rejected")

func main() {
	if err := run(); err != nil {
		if errors.Is(err, rejected) {
			os.Exit(10)
		}
		os.Exit(20)
	}
}
func run() error {
	if len(os.Args) != 3 {
		return errors.New("usage")
	}
	switch os.Args[1] {
	case "keygen":
		id, e := age.GenerateX25519Identity()
		if e != nil {
			return e
		}
		f, e := os.OpenFile(os.Args[2], os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
		if e != nil {
			return e
		}
		_, e = io.WriteString(f, id.String())
		if e == nil {
			e = f.Sync()
		}
		return errors.Join(e, f.Close())
	case "recipient":
		b, e := os.ReadFile(os.Args[2])
		if e != nil {
			return e
		}
		id, e := age.ParseX25519Identity(string(b))
		if e != nil {
			return e
		}
		_, e = io.WriteString(os.Stdout, id.Recipient().String())
		return e
	case "encrypt":
		b, e := os.ReadFile(os.Args[2])
		if e != nil {
			return e
		}
		recipient, e := age.ParseX25519Recipient(string(b))
		if e != nil {
			return e
		}
		data, e := io.ReadAll(io.LimitReader(os.Stdin, limit+1))
		if e != nil || len(data) > limit {
			return errors.New("invalid plaintext")
		}
		w, e := age.Encrypt(os.Stdout, recipient)
		if e != nil {
			return e
		}
		if _, e = w.Write(data); e != nil {
			return e
		}
		return w.Close()
	case "decrypt":
		b, e := os.ReadFile(os.Args[2])
		if e != nil {
			return e
		}
		id, e := age.ParseX25519Identity(string(b))
		if e != nil {
			return e
		}
		ciphertext, e := io.ReadAll(io.LimitReader(os.Stdin, cipherLimit+1))
		if e != nil {
			return e
		}
		if len(ciphertext) > cipherLimit {
			return rejected
		}
		r, e := age.Decrypt(bytes.NewReader(ciphertext), id)
		if e != nil {
			return rejected
		}
		plain, e := io.ReadAll(io.LimitReader(r, limit+1))
		if e != nil || len(plain) > limit {
			return rejected
		}
		_, e = os.Stdout.Write(plain)
		return e
	}
	return errors.New("usage")
}
