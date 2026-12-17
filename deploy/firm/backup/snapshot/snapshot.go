// Package snapshot implements a bounded offline scratch snapshot experiment.
// It does not establish source provenance, service quiescence, or durability.
package snapshot

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"reflect"

	"filippo.io/age"
)

const maxContent = 16 << 20
const maxCiphertext = 32 << 20
const header = "LINCHPIN-SCRATCH-SNAPSHOT-V1\x00"

var roleNames = [...]string{"auth", "share", "stack"}

// Digests gives the expected SHA-256 of auth, share, and stack respectively.
// The caller must obtain these from its controlled, quiesced scratch input;
// matching hashes do not prove provenance or quiescence.
type Digests [3][sha256.Size]byte

// singleLink fails closed if the platform does not expose a link count.
func singleLink(info os.FileInfo) bool {
	v := reflect.ValueOf(info.Sys())
	if !v.IsValid() {
		return false
	}
	if v.Kind() == reflect.Pointer {
		if v.IsNil() {
			return false
		}
		v = v.Elem()
	}
	if v.Kind() != reflect.Struct {
		return false
	}
	v = v.FieldByName("Nlink")
	if !v.IsValid() {
		return false
	}
	switch v.Kind() {
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		return v.Uint() == 1
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		return v.Int() == 1
	}
	return false
}

// Seal reads exactly the fixed v1 roles from a private, exclusively controlled,
// quiesced scratch root. No concurrent writer or directory owner is supported.
// It returns ciphertext in memory and does not publish an archive.
func Seal(root *os.Root, recipient *age.X25519Recipient, expected Digests) ([]byte, error) {
	if root == nil || recipient == nil {
		return nil, errors.New("missing input")
	}
	d, err := root.Open(".")
	if err != nil {
		return nil, err
	}
	entries, err := d.ReadDir(-1)
	closeErr := d.Close()
	if err = errors.Join(err, closeErr); err != nil {
		return nil, err
	}
	if len(entries) != len(roleNames) {
		return nil, errors.New("unexpected source entries")
	}
	var payload bytes.Buffer
	payload.WriteString(header)
	total := 0
	for i, name := range roleNames {
		info, err := root.Lstat(name)
		if err != nil {
			return nil, err
		}
		if !info.Mode().IsRegular() || !singleLink(info) || info.Size() < 0 || info.Size() > maxContent-int64(total) {
			return nil, errors.New("invalid source file")
		}
		f, err := root.Open(name)
		if err != nil {
			return nil, err
		}
		opened, statErr := f.Stat()
		if statErr != nil || !os.SameFile(info, opened) || !opened.Mode().IsRegular() || !singleLink(opened) {
			_ = f.Close()
			return nil, errors.New("source changed")
		}
		data, readErr := io.ReadAll(io.LimitReader(f, int64(maxContent-total)+1))
		closeErr := f.Close()
		if err = errors.Join(readErr, closeErr); err != nil {
			return nil, err
		}
		if len(data) > maxContent-total || int64(len(data)) != info.Size() || sha256.Sum256(data) != expected[i] {
			return nil, errors.New("source mismatch")
		}
		total += len(data)
		payload.WriteString(name)
		payload.WriteByte(0)
		var size [4]byte
		binary.BigEndian.PutUint32(size[:], uint32(len(data)))
		payload.Write(size[:])
		payload.Write(data)
	}
	var out bytes.Buffer
	w, err := age.Encrypt(&out, recipient)
	if err != nil {
		return nil, err
	}
	if _, err = w.Write(payload.Bytes()); err != nil {
		return nil, err
	}
	if err = w.Close(); err != nil {
		return nil, err
	}
	if out.Len() > maxCiphertext {
		return nil, errors.New("ciphertext too large")
	}
	return out.Bytes(), nil
}

// Restore authenticates the complete ciphertext and validates all fixed records
// before writing into a fresh private directory under the controlled scratch root.
// The caller owns the returned directory and its cleanup; no durability is claimed.
func Restore(root *os.Root, ciphertext []byte, identity *age.X25519Identity, expected Digests) (dir string, result error) {
	if root == nil || identity == nil || len(ciphertext) > maxCiphertext {
		return "", errors.New("invalid input")
	}
	r, err := age.Decrypt(bytes.NewReader(ciphertext), identity)
	if err != nil {
		return "", errors.New("authentication failed")
	}
	// Header, names, terminators and lengths are strictly bounded overhead.
	plain, err := io.ReadAll(io.LimitReader(r, maxContent+1024))
	if err != nil || len(plain) >= maxContent+1024 {
		return "", errors.New("invalid authenticated payload")
	}
	if !bytes.HasPrefix(plain, []byte(header)) {
		return "", errors.New("invalid header")
	}
	remaining := plain[len(header):]
	var values [3][]byte
	total := 0
	for i, name := range roleNames {
		prefix := []byte(name + "\x00")
		if !bytes.HasPrefix(remaining, prefix) {
			return "", errors.New("invalid role order")
		}
		remaining = remaining[len(prefix):]
		if len(remaining) < 4 {
			return "", errors.New("missing size")
		}
		n := uint64(binary.BigEndian.Uint32(remaining[:4]))
		remaining = remaining[4:]
		if n > uint64(maxContent-total) || n > uint64(len(remaining)) {
			return "", errors.New("invalid size")
		}
		values[i] = remaining[:int(n)]
		remaining = remaining[int(n):]
		total += int(n)
		if sha256.Sum256(values[i]) != expected[i] {
			return "", errors.New("digest mismatch")
		}
	}
	if len(remaining) != 0 {
		return "", errors.New("trailing records")
	}
	var random [16]byte
	if _, err = rand.Read(random[:]); err != nil {
		return "", err
	}
	dir = ".scratch-" + hex.EncodeToString(random[:])
	if err = root.Mkdir(dir, 0700); err != nil {
		return "", err
	}
	scratch := dir
	defer func() {
		if result != nil {
			for _, name := range roleNames {
				e := root.Remove(scratch + "/" + name)
				if e != nil && !errors.Is(e, os.ErrNotExist) {
					result = errors.Join(result, e)
				}
			}
			result = errors.Join(result, root.Remove(scratch))
			dir = ""
		}
	}()
	for i, name := range roleNames {
		f, err := root.OpenFile(dir+"/"+name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
		if err != nil {
			return "", err
		}
		n, writeErr := f.Write(values[i])
		closeErr := f.Close()
		if writeErr == nil && n != len(values[i]) {
			writeErr = io.ErrShortWrite
		}
		if err = errors.Join(writeErr, closeErr); err != nil {
			return "", fmt.Errorf("restore %s: %w", name, err)
		}
	}
	return dir, nil
}
