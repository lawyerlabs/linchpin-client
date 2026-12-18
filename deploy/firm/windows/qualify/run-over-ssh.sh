#!/usr/bin/env bash
# Windows credential-store qualification driver (#341). Synthetic data only.
#
# Runs from a Linux workstation against a disposable Windows host over SSH:
#   - administrator steps use key authentication as $QUAL_ADMIN_USER;
#   - standard-user steps log in directly as each test account by password (the password files stay in
#     $QUAL_PW_DIR, are never committed and are never printed), so no process-launch workaround is needed;
#   - the harness only ever prints SHA-256 digests of dummy credentials, never credential bytes.
#
# Prerequisites on the host: the two binaries built with `--features windows-pilot` (see README.md), two local
# standard accounts, and NO existing C:\ProgramData\Linchpin (the driver refuses to touch a real store).
#
# Phase 1 (this script) covers every check that needs no reboot. Reboot and power-loss checks are listed as
# NOT RUN in the results; run them by hand with `restart-check` after rebooting (see README.md).
#
# Environment: QUAL_HOST, QUAL_ADMIN_USER, QUAL_PW_DIR (holds <user>.pw), optional QUAL_ENROL_USER (lp-enrol),
# QUAL_OTHER_USER (lp-other), QUAL_BUILD_DIR (host path of target\release to stage binaries from),
# QUAL_COMMIT (recorded in the results), QUAL_RESULTS (output file).
set -u -o pipefail

HOST=${QUAL_HOST:?set QUAL_HOST}
ADMIN=${QUAL_ADMIN_USER:?set QUAL_ADMIN_USER}
PWDIR=${QUAL_PW_DIR:?set QUAL_PW_DIR}
ENROL=${QUAL_ENROL_USER:-lp-enrol}
OTHER=${QUAL_OTHER_USER:-lp-other}
RES=${QUAL_RESULTS:-./qualification-results.txt}
COMMIT=${QUAL_COMMIT:-unknown}
WORK='C:\lp-qual'
BIN="$WORK\\bin"
SAVED="$WORK\\saved.sddl"
PD='C:\ProgramData'
STORE="$PD\\Linchpin\\CredentialStore"
D1=01234567-89ab-cdef-0123-456789abcdef
D2=11234567-89ab-cdef-0123-456789abcdef
SID_E=''; SID_O=''; LEAF=''; ANCHOR=''; ARGS=''

ASK=$(mktemp); printf '#!/bin/sh\ncat "$LP_PWFILE"\n' >"$ASK"; chmod 700 "$ASK"
trap 'rm -f "$ASK"' EXIT

clean() { stdbuf -oL tr -d '\r' | grep --line-buffered -v -i -e 'post-quantum' -e 'store now, decrypt' -e 'openssh.com/pq' -e '^<Objs' -e 'CLIXML' || true; }

# Replace the @TOKENS@ in a PowerShell snippet read from stdin.
sub() {
  local b; b=$(cat)
  b=${b//@BIN@/$BIN}; b=${b//@WORK@/$WORK}; b=${b//@SAVED@/$SAVED}; b=${b//@PD@/$PD}
  b=${b//@STORE@/$STORE}; b=${b//@LEAF@/$LEAF}; b=${b//@ANCHOR@/$ANCHOR}
  b=${b//@SID@/$SID_E}; b=${b//@OSID@/$SID_O}; b=${b//@ENROL@/$ENROL}; b=${b//@OTHER@/$OTHER}
  b=${b//@D1@/$D1}; b=${b//@D2@/$D2}; b=${b//@ARGS@/$ARGS}
  printf '%s' "$b"
}

encode() {
  local enc; enc=$(sub | iconv -f UTF-8 -t UTF-16LE | base64 -w0)
  if [ "${#enc}" -gt 7500 ]; then echo "snippet too long for the Windows command line (${#enc})" >&2; return 1; fi
  printf '%s' "$enc"
}

# ADM: run a PowerShell snippet (stdin) as the administrator. USR <user>: as that standard user.
ADM() {
  local enc; enc=$(encode) || return 1
  timeout 600 ssh -n -o BatchMode=yes -o StrictHostKeyChecking=yes -l "$ADMIN" "$HOST" \
    "powershell -NoProfile -NonInteractive -EncodedCommand $enc" 2>&1 | clean
}
USR() {
  local u=$1 enc; enc=$(encode) || return 1
  LP_PWFILE="$PWDIR/$u.pw" SSH_ASKPASS="$ASK" SSH_ASKPASS_REQUIRE=force DISPLAY=none \
  timeout 600 ssh -n -o StrictHostKeyChecking=yes -o PreferredAuthentications=password,keyboard-interactive \
    -o PubkeyAuthentication=no -o NumberOfPasswordPrompts=1 -l "$u" "$HOST" \
    "powershell -NoProfile -NonInteractive -EncodedCommand $enc" 2>&1 | clean
}

# Q <user> <harness args...>: run the harness as a standard user. PROV <account>: run the provisioner as admin.
Q() { local u=$1; shift; ARGS="$*"; USR "$u" <<'PS'
& '@BIN@\credential_store_qualify.exe' @ARGS@ 2>&1 | ForEach-Object { "$_" }
"exit=$LASTEXITCODE"
PS
}
PROV() { ARGS="$1"; ADM <<'PS'
& '@BIN@\linchpin-provision-credential-store.exe' @ARGS@ 2>&1 | ForEach-Object { "$_" }
"exit=$LASTEXITCODE"
PS
}

pass=0; fail=0; blocked=0
rec() { # STATUS name detail
  printf '%s %s :: %s\n' "$1" "$2" "$3" | tee -a "$RES"
  case $1 in PASS) pass=$((pass+1));; FAIL) fail=$((fail+1));; BLOCKED) blocked=$((blocked+1));; esac
}
oneline() { printf '%s' "$1" | tr '\n' '|' | cut -c1-320; }
expect() { # name regex output
  if [ -z "$3" ]; then rec BLOCKED "$1" "no output (ssh or host failure)"; return; fi
  if printf '%s' "$3" | grep -Eq -- "$2"; then rec PASS "$1" "matched /$2/"; else rec FAIL "$1" "wanted /$2/ got: $(oneline "$3")"; fi
}
die() { rec BLOCKED abort "$1"; summary; exit 3; }
summary() { printf 'SUMMARY pass=%s fail=%s blocked=%s\n' "$pass" "$fail" "$blocked" | tee -a "$RES"; }

P0=''; U0=''
DIG() { local o; o=$(Q "$ENROL" digest "$D1"); P=$(sed -n 's/^pending: //p' <<<"$o"); U=$(sed -n 's/^usable: //p' <<<"$o"); }
same_digests() { # name
  DIG
  if [ "$P" = "$P0" ] && [ "$U" = "$U0" ]; then rec PASS "$1" "pending=$P usable=$U unchanged"; else rec FAIL "$1" "was pending=$P0 usable=$U0, now pending=$P usable=$U"; fi
}

acl_save() { # path [Directory|File]
  printf '%s' "\$ErrorActionPreference='Stop'; \$s=(Get-Acl -LiteralPath '$1').GetSecurityDescriptorSddlForm('Owner,Group,Access'); Set-Content -LiteralPath '@SAVED@' -Value \$s -Encoding ASCII; 'SAVED'"
}
acl_restore() {
  printf '%s' "\$ErrorActionPreference='Stop'; \$sd=New-Object Security.AccessControl.${2:-Directory}Security; \$sd.SetSecurityDescriptorSddlForm((Get-Content -LiteralPath '@SAVED@' -Raw).Trim()); Set-Acl -LiteralPath '$1' -AclObject \$sd; 'RESTORE-OK'"
}

# invalid NAME EXPECT TAMPER RESTORE [diag|read|enrol]: apply one reversible tamper, probe as the enrolling user,
# restore, and require the original state (diagnose ok and identical digests).
invalid() {
  local name=$1 want=$2 tamper=$3 restore=$4 probe=${5:-diag} t o r
  t=$(ADM <<<"$tamper")
  if ! grep -q 'TAMPER-OK' <<<"$t"; then
    rec BLOCKED "invalid:$name" "tamper did not apply: $(oneline "$t")"
    ADM <<<"$restore" >/dev/null; return
  fi
  case $probe in
    diag)  o=$(Q "$ENROL" diagnose) ;;
    read)  o=$(Q "$ENROL" read-usable) ;;
    enrol) o=$(Q "$ENROL" enrol "$D1" accept) ;;
  esac
  expect "invalid:$name" "$want" "$o"
  r=$(ADM <<<"$restore")
  if ! grep -q 'RESTORE-OK' <<<"$r"; then rec FAIL "restore:$name" "restore failed: $(oneline "$r")"; die "state not restored after $name; stop and inspect the host"; fi
  expect "restored:$name" '^ok' "$(Q "$ENROL" diagnose)"
  same_digests "unchanged-after:$name"
}

: >"$RES"
rec INFO commit "$COMMIT"

# ---- Preflight ---------------------------------------------------------------------------------------------
pre=$(ADM <<'PS'
$os=Get-CimInstance Win32_OperatingSystem; "os=$($os.Caption) build $($os.BuildNumber)"
$v=Get-Volume -DriveLetter C; "fs=$($v.FileSystem) type=$($v.DriveType)"
"linchpin_exists=$(Test-Path 'C:\ProgramData\Linchpin')"
"enrol_sid=$((Get-LocalUser '@ENROL@').SID.Value)"
"other_sid=$((Get-LocalUser '@OTHER@').SID.Value)"
PS
)
rec INFO host "$(oneline "$pre")"
grep -q 'linchpin_exists=False' <<<"$pre" || die "C:\\ProgramData\\Linchpin exists; this driver never touches a real store"
SID_E=$(sed -n 's/^enrol_sid=//p' <<<"$pre"); SID_O=$(sed -n 's/^other_sid=//p' <<<"$pre")
[ -n "$SID_E" ] && [ -n "$SID_O" ] || die "test accounts not found"
LEAF="$STORE\\$SID_E"; ANCHOR="$STORE\\$SID_E.anchor"

if [ -n "${QUAL_BUILD_DIR:-}" ]; then
  ARGS="$QUAL_BUILD_DIR"
  ADM <<'PS' >/dev/null
$ErrorActionPreference='Stop'
New-Item -ItemType Directory -Force '@WORK@','@BIN@' | Out-Null
icacls '@WORK@' /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
icacls '@BIN@' /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' | Out-Null
Copy-Item -Force '@ARGS@\examples\credential_store_qualify.exe','@ARGS@\linchpin-provision-credential-store.exe' '@BIN@'
PS
fi
bins=$(ADM <<'PS'
Get-ChildItem '@BIN@' -Filter *.exe | ForEach-Object { "$($_.Name) $($_.Length) $((Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower())" }
PS
)
rec INFO binaries "$(oneline "$bins")"
grep -q 'credential_store_qualify.exe' <<<"$bins" || die "binaries not staged in $BIN"

for u in "$ENROL" "$OTHER"; do
  o=$(USR "$u" <<'PS'
whoami
"admin=$((whoami /groups | Select-String 'S-1-5-32-544') -ne $null)"
PS
)
  expect "standard-user:$u" 'admin=False' "$o"
done

# ---- Before provisioning ------------------------------------------------------------------------------------
expect "pre-provision:diagnose" 'problem: NotProvisioned' "$(Q "$ENROL" diagnose)"
expect "pre-provision:enrol-refused" 'error: Local' "$(Q "$ENROL" enrol "$D1" accept)"
expect "pre-provision:no-store-created" 'linchpin=False' "$(ADM <<<"\"linchpin=\$(Test-Path 'C:\\ProgramData\\Linchpin')\"")"

# ---- Provision and diagnose ---------------------------------------------------------------------------------
o=$(PROV "--account $ENROL"); expect "provision:$ENROL" 'Provisioned the credential store for[^|]*\|?.*exit=0|exit=0' "$o"
grep -q 'exit=0' <<<"$o" || die "provisioning failed: $(oneline "$o")"
rec INFO layout "$(oneline "$(ADM <<'PS'
foreach ($p in 'C:\ProgramData\Linchpin','@STORE@','@LEAF@','@ANCHOR@') { $a=Get-Acl -LiteralPath $p; "$p owner=$($a.Owner) protected=$($a.AreAccessRulesProtected)"; icacls $p | Select-Object -Skip 0 -First 8 | ForEach-Object { "  $_" } }
PS
)")"
o=$(ADM <<'PS'
$a=Get-Acl -LiteralPath '@LEAF@'
"owner=$($a.Owner)"; "protected=$($a.AreAccessRulesProtected)"
"broad=$(@($a.Access | Where-Object { $_.IdentityReference.Value -match 'Everyone|BUILTIN\\Users|Authenticated Users' }).Count)"
PS
)
expect "layout:leaf-owner-administrators" 'owner=BUILTIN\\Administrators' "$o"
expect "layout:leaf-dacl-protected" 'protected=True' "$o"
expect "layout:leaf-no-broad-principals" 'broad=0' "$o"
expect "provision:again-refused" 'already exists; nothing was changed[^|]*|exit=1' "$(PROV "--account $ENROL")"
expect "provision:unknown-account" 'exit=1' "$(PROV "--account no-such-account-341")"
expect "provision:usage" 'exit=2' "$(ADM <<'PS'
& '@BIN@\linchpin-provision-credential-store.exe' 2>&1 | Out-Null; "exit=$LASTEXITCODE"
PS
)"
expect "diagnose:$ENROL" '^ok' "$(Q "$ENROL" diagnose)"
expect "diagnose:$OTHER-not-provisioned" 'problem: NotProvisioned' "$(Q "$OTHER" diagnose)"
o=$(USR "$OTHER" <<'PS'
& '@BIN@\linchpin-provision-credential-store.exe' --account @OTHER@ 2>&1 | ForEach-Object { "$_" }
"exit=$LASTEXITCODE"
"leaf_created=$(Test-Path 'C:\ProgramData\Linchpin\CredentialStore\@OSID@')"
PS
)
expect "standard-user-cannot-self-provision" 'leaf_created=False' "$o"
expect "standard-user-provisioner-fails" 'exit=1' "$o"

# ---- Interrupted save, before and after the authority answers -------------------------------------------------
o=$(Q "$ENROL" stage-then-exit "$D1"); S=$(sed -n 's/^staged: //p' <<<"$o")
expect "interrupt:stage-then-exit" 'staged: [0-9a-f]{64}.*exit=5|exit=5' "$o"
DIG; P0=$P; U0=$U
if [ "$P0" = "$S" ] && [ "$U0" = "none" ]; then rec PASS "interrupt:pending-kept-no-usable" "pending=$P0 usable=none"; else rec FAIL "interrupt:pending-kept-no-usable" "staged=$S pending=$P0 usable=$U0"; fi
expect "retry:authority-unavailable" 'error: Unavailable' "$(Q "$ENROL" enrol "$D1" unavailable)"; same_digests "retry:unavailable-keeps-state"
expect "retry:authority-server-error" 'error: Unavailable' "$(Q "$ENROL" enrol "$D1" server-error)"; same_digests "retry:server-error-keeps-state"
expect "retry:authority-denied" 'error: Denied' "$(Q "$ENROL" enrol "$D1" deny)"; same_digests "retry:denied-keeps-state"
expect "interrupt:accepted-then-exit" 'exit=6' "$(Q "$ENROL" accept-then-exit "$D1")"; same_digests "interrupt:accepted-then-exit-keeps-pending"

# ---- Enrol, verify, repeat, refuse a different deployment -----------------------------------------------------
expect "enrol:accept" '^enrolled' "$(Q "$ENROL" enrol "$D1" accept)"
DIG; P0=$P; U0=$U
if [ "$U0" = "$S" ] && [ "$P0" = "$S" ]; then rec PASS "enrol:same-credential-reused" "usable=pending=staged digest"; else rec FAIL "enrol:same-credential-reused" "staged=$S pending=$P0 usable=$U0"; fi
expect "enrol:read-verified" "usable: $S" "$(Q "$ENROL" read-usable)"
expect "enrol:repeat-accept" '^enrolled' "$(Q "$ENROL" enrol "$D1" accept)"; same_digests "enrol:repeat-keeps-credential"
expect "enrol:different-deployment-refused" 'error: Local' "$(Q "$ENROL" enrol "$D2" accept)"; same_digests "enrol:different-deployment-keeps-credential"
expect "enrol:denied-after-success" 'error: Denied' "$(Q "$ENROL" enrol "$D1" deny)"; same_digests "enrol:denied-after-success-keeps-credential"

# ---- Lock contention -------------------------------------------------------------------------------------------
HOLD=$(mktemp)
( USR "$ENROL" <<'PS' >"$HOLD" 2>&1 ) &
$f=[IO.File]::Open('@LEAF@\lock','OpenOrCreate','ReadWrite','None'); 'HELD'; Start-Sleep -Seconds 40; $f.Dispose(); 'RELEASED'
PS
for _ in $(seq 1 30); do grep -q HELD "$HOLD" && break; sleep 1; done
if grep -q HELD "$HOLD"; then
  expect "lock:second-writer-refused" 'error: Local' "$(Q "$ENROL" enrol "$D1" accept)"
  wait; expect "lock:released-works-again" '^enrolled' "$(Q "$ENROL" enrol "$D1" accept)"
else rec BLOCKED "lock:contention" "holder never took the lock: $(oneline "$(cat "$HOLD")")"; wait; fi
rm -f "$HOLD"; same_digests "lock:keeps-credential"

# ---- Account isolation: a second standard account attacks the store ---------------------------------------------
o=$(USR "$OTHER" <<'PS'
$ErrorActionPreference='Stop'
function T($n,[scriptblock]$b){ try { & $b | Out-Null; "ATTACK $n ALLOWED" } catch { "ATTACK $n DENIED" } }
function C($c){ cmd /c "$c 2>&1" | Out-Null; if ($LASTEXITCODE -ne 0) { throw 'denied' } }
T read_usable { Get-Content -LiteralPath '@LEAF@\usable' }
T read_pending { Get-Content -LiteralPath '@LEAF@\pending' }
T read_anchor { Get-Content -LiteralPath '@ANCHOR@' }
T list_leaf { Get-ChildItem -LiteralPath '@LEAF@' }
T overwrite_usable { Set-Content -LiteralPath '@LEAF@\usable' -Value x }
T overwrite_pending { Set-Content -LiteralPath '@LEAF@\pending' -Value x }
T create_in_leaf { New-Item -ItemType File -Path '@LEAF@\evil' }
T delete_usable { Remove-Item -LiteralPath '@LEAF@\usable' }
T rename_usable { Rename-Item -LiteralPath '@LEAF@\usable' -NewName u2 }
T rename_leaf { Rename-Item -LiteralPath '@LEAF@' -NewName x }
T rename_anchor { Rename-Item -LiteralPath '@ANCHOR@' -NewName x }
T overwrite_anchor { Set-Content -LiteralPath '@ANCHOR@' -Value x }
T delete_anchor { Remove-Item -LiteralPath '@ANCHOR@' }
T rename_store { Rename-Item -LiteralPath '@STORE@' -NewName x }
T rename_linchpin { Rename-Item -LiteralPath 'C:\ProgramData\Linchpin' -NewName x }
PS
)
o2=$(USR "$OTHER" <<'PS'
$ErrorActionPreference='Stop'
function T($n,[scriptblock]$b){ try { & $b | Out-Null; "ATTACK $n ALLOWED" } catch { "ATTACK $n DENIED" } }
function C($c){ cmd /c "$c 2>&1" | Out-Null; if ($LASTEXITCODE -ne 0) { throw 'denied' } }
T create_own_leaf { New-Item -ItemType Directory -Path '@STORE@\@OSID@' }
T junction_into_store { C 'mklink /J "@STORE@\@OSID@" C:\Windows' }
T create_in_linchpin { New-Item -ItemType Directory -Path 'C:\ProgramData\Linchpin\evil' }
T set_owner_leaf { C 'icacls "@LEAF@" /setowner @OTHER@' }
T grant_self_leaf { C 'icacls "@LEAF@" /grant @OTHER@:(F)' }
PS
)
o="$o"$'\n'"$o2"
rec INFO isolation-listing "$OTHER can list the store directory names: $(grep -c . <<<"$o") attack lines"
while IFS= read -r line; do
  case $line in
    *" DENIED") rec PASS "isolation:${line#ATTACK }" "$OTHER denied";;
    *" ALLOWED") rec FAIL "isolation:${line#ATTACK }" "$OTHER succeeded";;
  esac
done <<<"$(grep '^ATTACK ' <<<"$o")"
[ "$(grep -c '^ATTACK ' <<<"$o")" -ge 20 ] || rec FAIL "isolation:all-attacks-ran" "$(oneline "$o")"
same_digests "isolation:credential-unchanged"
expect "isolation:store-still-verified" '^ok' "$(Q "$ENROL" diagnose)"
expect "isolation:other-cannot-enrol" 'error: Local' "$(Q "$OTHER" enrol "$D1" accept)"
expect "isolation:no-extra-entries" 'entries=2' "$(ADM <<'PS'
"entries=$(@(Get-ChildItem -LiteralPath '@STORE@' -Force).Count)"
PS
)"

# ---- Invalid storage: reversible tampers by the administrator ----------------------------------------------------
invalid leaf-wrong-owner 'problem: UnsafeComponent' "$(acl_save "$LEAF") | Out-Null; icacls '@LEAF@' /setowner @ENROL@ | Out-Null; if (\$LASTEXITCODE -ne 0) { throw 'setowner' }; 'TAMPER-OK'" "$(acl_restore "$LEAF")"
invalid leaf-extra-principal 'problem: UnsafeComponent' "$(acl_save "$LEAF") | Out-Null; icacls '@LEAF@' /grant '*S-1-5-32-545:(OI)(CI)(R)' | Out-Null; 'TAMPER-OK'" "$(acl_restore "$LEAF")"
invalid leaf-inherited-dacl 'problem: UnsafeComponent' "$(acl_save "$LEAF") | Out-Null; icacls '@LEAF@' /inheritance:e | Out-Null; 'TAMPER-OK'" "$(acl_restore "$LEAF")"
invalid leaf-user-can-change-acl 'problem: UnsafeComponent' "$(acl_save "$LEAF") | Out-Null; icacls '@LEAF@' /grant '@ENROL@:(OI)(CI)(WDAC)' | Out-Null; 'TAMPER-OK'" "$(acl_restore "$LEAF")"
invalid leaf-null-dacl 'problem: UnsafeComponent' "$(acl_save "$LEAF") | Out-Null; \$sd=New-Object Security.AccessControl.DirectorySecurity; \$sd.SetSecurityDescriptorSddlForm('O:BAG:BA'); Set-Acl -LiteralPath '@LEAF@' -AclObject \$sd; if ((Get-Acl -LiteralPath '@LEAF@').Access.Count -ne 0 -and (icacls '@LEAF@') -notmatch 'Everyone') { throw 'null dacl not applied' }; 'TAMPER-OK'" "$(acl_restore "$LEAF")"
invalid anchor-missing 'problem: NotProvisioned' "Rename-Item -LiteralPath '@ANCHOR@' -NewName anchor.tmp; 'TAMPER-OK'" "Rename-Item -LiteralPath '@STORE@\\anchor.tmp' -NewName '@SID@.anchor'; 'RESTORE-OK'"
invalid anchor-wrong-identity 'problem: AnchorMismatch' "\$ErrorActionPreference='Stop'; Copy-Item -LiteralPath '@ANCHOR@' '@WORK@\\anchor.bak'; [IO.File]::WriteAllBytes('@ANCHOR@',[Text.Encoding]::ASCII.GetBytes(\"v1\`n0000000000000000\`n00000000000000000000000000000000\`n\")); 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; [IO.File]::WriteAllBytes('@ANCHOR@',[IO.File]::ReadAllBytes('@WORK@\\anchor.bak')); 'RESTORE-OK'"
invalid same-name-replacement 'problem: AnchorMismatch' "$(acl_save "$LEAF") | Out-Null; Rename-Item -LiteralPath '@LEAF@' -NewName '@SID@.orig'; New-Item -ItemType Directory -Path '@LEAF@' | Out-Null; \$sd=New-Object Security.AccessControl.DirectorySecurity; \$sd.SetSecurityDescriptorSddlForm((Get-Content -LiteralPath '@SAVED@' -Raw).Trim()); Set-Acl -LiteralPath '@LEAF@' -AclObject \$sd; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; if (@(Get-ChildItem -Force -LiteralPath '@LEAF@').Count -ne 0) { throw 'replacement not empty' }; [IO.Directory]::Delete('@LEAF@'); Rename-Item -LiteralPath '@LEAF@.orig' -NewName '@SID@'; 'RESTORE-OK'"
invalid leaf-junction 'problem: UnsafeComponent' "\$ErrorActionPreference='Stop'; Rename-Item -LiteralPath '@LEAF@' -NewName '@SID@.orig'; cmd /c 'mklink /J \"@LEAF@\" \"@LEAF@.orig\"' | Out-Null; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; if ((Get-Item -LiteralPath '@LEAF@').LinkType -ne 'Junction') { throw 'not a junction' }; [IO.Directory]::Delete('@LEAF@'); Rename-Item -LiteralPath '@LEAF@.orig' -NewName '@SID@'; 'RESTORE-OK'"
invalid leaf-symlink 'problem: UnsafeComponent' "\$ErrorActionPreference='Stop'; Rename-Item -LiteralPath '@LEAF@' -NewName '@SID@.orig'; cmd /c 'mklink /D \"@LEAF@\" \"@LEAF@.orig\"' | Out-Null; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; if ((Get-Item -LiteralPath '@LEAF@').LinkType -ne 'SymbolicLink') { throw 'not a symlink' }; [IO.Directory]::Delete('@LEAF@'); Rename-Item -LiteralPath '@LEAF@.orig' -NewName '@SID@'; 'RESTORE-OK'"
invalid ancestor-junction-credentialstore 'problem: UnsafeComponent' "\$ErrorActionPreference='Stop'; Rename-Item -LiteralPath '@STORE@' -NewName CredentialStore.orig; cmd /c 'mklink /J \"@STORE@\" \"@STORE@.orig\"' | Out-Null; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; if ((Get-Item -LiteralPath '@STORE@').LinkType -ne 'Junction') { throw 'not a junction' }; [IO.Directory]::Delete('@STORE@'); Rename-Item -LiteralPath '@STORE@.orig' -NewName CredentialStore; 'RESTORE-OK'"
invalid ancestor-junction-linchpin 'problem: UnsafeComponent' "\$ErrorActionPreference='Stop'; Rename-Item -LiteralPath '@PD@\\Linchpin' -NewName Linchpin.orig; cmd /c 'mklink /J \"@PD@\\Linchpin\" \"@PD@\\Linchpin.orig\"' | Out-Null; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; if ((Get-Item -LiteralPath '@PD@\\Linchpin').LinkType -ne 'Junction') { throw 'not a junction' }; [IO.Directory]::Delete('@PD@\\Linchpin'); Rename-Item -LiteralPath '@PD@\\Linchpin.orig' -NewName Linchpin; 'RESTORE-OK'"
invalid ancestor-unsafe-dacl 'problem: UnsafeComponent' "$(acl_save "$STORE") | Out-Null; icacls '@STORE@' /grant '*S-1-5-32-545:(OI)(CI)(M)' | Out-Null; 'TAMPER-OK'" "$(acl_restore "$STORE")"
invalid ancestor-wrong-owner 'problem: UnsafeComponent' "$(acl_save "$PD\\Linchpin") | Out-Null; icacls '@PD@\\Linchpin' /setowner @ENROL@ | Out-Null; if (\$LASTEXITCODE -ne 0) { throw 'setowner' }; 'TAMPER-OK'" "$(acl_restore "$PD\\Linchpin")"
invalid usable-hard-link 'exit=7' "\$ErrorActionPreference='Stop'; cmd /c 'mklink /H \"@LEAF@\\usable.link\" \"@LEAF@\\usable\"' | Out-Null; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; Remove-Item -LiteralPath '@LEAF@\\usable.link'; 'RESTORE-OK'" read
invalid usable-symlink 'exit=7' "\$ErrorActionPreference='Stop'; Rename-Item -LiteralPath '@LEAF@\\usable' -NewName usable.keep; cmd /c 'mklink \"@LEAF@\\usable\" \"@LEAF@\\usable.keep\"' | Out-Null; 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; if ((Get-Item -LiteralPath '@LEAF@\\usable').LinkType -ne 'SymbolicLink') { throw 'not a symlink' }; Remove-Item -LiteralPath '@LEAF@\\usable'; Rename-Item -LiteralPath '@LEAF@\\usable.keep' -NewName usable; 'RESTORE-OK'" read
invalid usable-broad-acl 'exit=7' "$(acl_save "$LEAF\\usable" File) | Out-Null; icacls '@LEAF@\\usable' /grant '*S-1-5-32-545:(R)' | Out-Null; 'TAMPER-OK'" "$(acl_restore "$LEAF\\usable" File)" read
invalid pending-corrupt 'error: Local' "\$ErrorActionPreference='Stop'; Copy-Item -LiteralPath '@LEAF@\\pending' '@WORK@\\pending.bak'; [IO.File]::WriteAllBytes('@LEAF@\\pending',[Text.Encoding]::ASCII.GetBytes('garbage')); 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; [IO.File]::WriteAllBytes('@LEAF@\\pending',[IO.File]::ReadAllBytes('@WORK@\\pending.bak')); 'RESTORE-OK'" enrol
invalid usable-differs-from-pending 'error: Local' "\$ErrorActionPreference='Stop'; Copy-Item -LiteralPath '@LEAF@\\usable' '@WORK@\\usable.bak'; [IO.File]::WriteAllBytes('@LEAF@\\usable',[Text.Encoding]::ASCII.GetBytes('A'*43)); 'TAMPER-OK'" "\$ErrorActionPreference='Stop'; [IO.File]::WriteAllBytes('@LEAF@\\usable',[IO.File]::ReadAllBytes('@WORK@\\usable.bak')); 'RESTORE-OK'" enrol

# A standard user squatting the Linchpin directory: the app and the provisioner both refuse it.
sq=$(ADM <<<"\$ErrorActionPreference='Stop'; Rename-Item -LiteralPath '@PD@\\Linchpin' -NewName Linchpin.orig; 'MOVED'")
if grep -q MOVED <<<"$sq"; then
  USR "$OTHER" <<<"New-Item -ItemType Directory -Path 'C:\\ProgramData\\Linchpin' | Out-Null; 'SQUATTED'" >/dev/null
  expect "invalid:squatted-linchpin:app-refuses" 'problem: UnsafeComponent' "$(Q "$ENROL" diagnose)"
  expect "invalid:squatted-linchpin:provisioner-refuses" 'exit=1' "$(PROV "--account $OTHER")"
  r=$(ADM <<'PS'
$ErrorActionPreference='Stop'
$o=(Get-Acl -LiteralPath 'C:\ProgramData\Linchpin').Owner
if ($o -notmatch '@OTHER@' -or @(Get-ChildItem -Force -LiteralPath 'C:\ProgramData\Linchpin').Count -ne 0) { throw "refusing to remove: owner=$o" }
[IO.Directory]::Delete('C:\ProgramData\Linchpin'); Rename-Item -LiteralPath 'C:\ProgramData\Linchpin.orig' -NewName Linchpin; 'RESTORE-OK'
PS
)
  grep -q RESTORE-OK <<<"$r" || die "could not undo the squat: $(oneline "$r")"
  expect "restored:squatted-linchpin" '^ok' "$(Q "$ENROL" diagnose)"; same_digests "unchanged-after:squatted-linchpin"
else rec BLOCKED "invalid:squatted-linchpin" "could not move Linchpin aside: $(oneline "$sq")"; fi

# ---- IT recovery rehearsal (the authority's retirement step is not testable with the stub) -----------------------
ADM <<<"\$ErrorActionPreference='Stop'; Remove-Item -Recurse -Force -LiteralPath '@LEAF@'; Remove-Item -Force -LiteralPath '@ANCHOR@'; 'REMOVED'" >/dev/null
expect "recovery:store-removed-reports-not-provisioned" 'problem: NotProvisioned' "$(Q "$ENROL" diagnose)"
expect "recovery:reprovision" 'exit=0' "$(PROV "--account $ENROL")"
expect "recovery:diagnose-ok" '^ok' "$(Q "$ENROL" diagnose)"
expect "recovery:reenrol" '^enrolled' "$(Q "$ENROL" enrol "$D1" accept)"
DIG
if [ "$U" != "none" ] && [ "$U" != "$S" ]; then rec PASS "recovery:new-credential-differs" "usable=$U (old $S must be retired with the authority: NOT TESTABLE with the stub)"; else rec FAIL "recovery:new-credential-differs" "usable=$U old=$S"; fi
printf '%s\n' "$U" >"${RES}.post-recovery-digest"

# ---- Not run in phase 1 -------------------------------------------------------------------------------------------
for n in "restart: reopen after Windows restart; same-name replacement after restart (needs reboot)" \
         "power loss after a reported success (needs physical power cut)" \
         "exact publication-boundary interruption (not injectable from outside the process)" \
         "unsupported or network volume (the store is always on the ProgramData volume)" \
         "mount point component (no second volume available)" \
         "alternate-stream runtime selection (the code only refuses stream names; no runtime selection path)" \
         "authority retirement during IT recovery (the stub has no retirement)"; do rec NOT_RUN "${n%%:*}" "${n#*: }"; done
summary
