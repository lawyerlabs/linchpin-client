module linchpin.local/firm-fixture-roles

go 1.25.0

require (
 filippo.io/age v1.4.0
 linchpin.local/firm-backup-fixture v0.0.0
)

require (
 filippo.io/hpke v0.4.0 // indirect
 golang.org/x/crypto v0.55.0 // indirect
 golang.org/x/sys v0.47.0 // indirect
)

replace linchpin.local/firm-backup-fixture => ../../backup
