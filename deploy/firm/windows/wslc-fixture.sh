#!/bin/sh
set -eu
umask 077
licence_json() {
    printf '{"origin":"%s","deployment_id":"%s","credential_file":"/fixture/firm.credential"}' "$1" "$2"
}
host=staff.example.invalid
if [ "$1" = web ]; then
    host=${3:-$host}
else
    host=${2:-$host}
fi
case "$host" in *[!a-z0-9.-]*|'') exit 2;; esac
case "$1" in
    prepare)
        install -d -m 0700 -o 10001 -g 10001 /auth/data /share/data
        chown 10001:10001 /fixture
        chmod 0700 /fixture
        cd /fixture
        openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj '/CN=Synthetic rehearsal CA' -addext 'basicConstraints=critical,CA:TRUE' -keyout /tmp/fixture-ca.key -out ca.pem 2>/dev/null
        openssl req -new -newkey rsa:2048 -nodes -subj '/CN=localhost' -keyout server.key -out /tmp/fixture.csr 2>/dev/null
        printf 'subjectAltName=IP:127.0.0.1,DNS:localhost\nextendedKeyUsage=serverAuth\n' >/tmp/fixture.ext
        openssl x509 -req -in /tmp/fixture.csr -CA ca.pem -CAkey /tmp/fixture-ca.key -CAcreateserial -days 30 -extfile /tmp/fixture.ext -out server.pem 2>/dev/null
        mail=/bin/true
        if [ "$host" != staff.example.invalid ]; then
            cat >sendmail <<'MAIL'
#!/bin/sh
set -eu
umask 077
tmp=$(mktemp /state/data/.synthetic-mail.XXXXXXXX)
cat >"$tmp"
mv -f "$tmp" /state/data/synthetic-mail.txt
MAIL
            chown 10001:10001 sendmail
            chmod 0500 sendmail
            mail=/fixture/sendmail
        fi
        cat >auth.json <<JSON
{"server_address":"https://$host","rp_id":"$host","allowed_origins":["https://$host"],"tls":"private_firm","private_tls":{"certificate":"/fixture/server.pem","ca":"/fixture/ca.pem","key":"/fixture/server.key"},"bind_address":"127.0.0.1:8080","staff_bind_address":"127.0.0.1:8083","data_directory":"/state/data","email_delivery":{"executable":"$mail"}}
JSON
        chown 10001:10001 ca.pem server.key server.pem auth.json
        ;;
    product-id)
        printf 'lps_%s\n' "$(openssl rand -hex 16)"
        ;;
    web)
        case "$2" in lpa_*) ;; *) exit 2;; esac
        case "$2" in *[!a-zA-Z0-9_-]*) exit 2;; esac
        deployment=$4
        origin=$5
        case "$deployment" in *[!0-9a-f-]*|'') exit 2;; esac
        printf '%s' "$deployment" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        [ "$deployment" != 00000000-0000-0000-0000-000000000000 ]
        case "$origin" in https://*) ;; *) exit 2;; esac
        case "$origin" in *[!A-Za-z0-9.:/_-]*|'') exit 2;; esac
        for product in "$6" "$7"; do
            case "$product" in *[!a-z0-9_]*|'') exit 2;; esac
            printf '%s' "$product" | grep -Eq '^lps_[0-9a-f]{32}$'
        done
        licence=$(licence_json "$origin" "$deployment")
        printf '{"listen":"127.0.0.1:7000","auth_origin":"https://127.0.0.1:8080","auth_ca_file":"/fixture/ca.pem","auth_installation_id":"%s","audience":"linchpin:app:session","service_credential_file":"/fixture/web.credential","expected_hostname":"%s","plan":{"sign_origin":"https://sign.example.invalid","sign_credential_file":"/fixture/sign.credential","share_origin":"https://share.example.invalid","share_credential_file":"/fixture/share.credential","admission":{"sign_installation_id":"%s","share_installation_id":"%s"}},"licence":%s}\n' "$2" "$host" "$6" "$7" "$licence" >/fixture/web.json
        chown 10001:10001 /fixture/web.json
        ;;
    licence)
        deployment=$2
        origin=$3
        case "$deployment" in *[!0-9a-f-]*|'') exit 2;; esac
        printf '%s' "$deployment" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        [ "$deployment" != 00000000-0000-0000-0000-000000000000 ]
        case "$origin" in https://*) ;; *) exit 2;; esac
        case "$origin" in *[!A-Za-z0-9.:/_-]*|'') exit 2;; esac
        expected=$(licence_json "$origin" "$deployment")
        [ -f /fixture/web.json ]
        actual=$(awk '
            function bad() { exit 2 }
            function ws( c) { while (p <= n && (c = substr(s, p, 1)) ~ /[ \t\r\n]/) p++ }
            function string( c, out) {
                ws(); if (substr(s, p, 1) != "\"") bad(); p++; out = ""
                while (p <= n) {
                    c = substr(s, p++, 1)
                    if (c == "\"") return out
                    if (c == "\\" || c ~ /[\000-\037]/) bad()
                    out = out c
                }
                bad()
            }
            function value( c, start) {
                ws(); c = substr(s, p, 1)
                if (c == "\"") { string(); return }
                if (c == "{") { object(); return }
                if (c == "[") { array(); return }
                start = p
                while (p <= n && substr(s, p, 1) !~ /[ \t\r\n,\]}]/) p++
                if (substr(s, start, p - start) !~ /^(true|false|null|-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?)$/) bad()
            }
            function object( key) {
                p++; ws(); if (substr(s, p, 1) == "}") { p++; return }
                while (1) {
                    key = string(); ws(); if (substr(s, p++, 1) != ":") bad(); value(); ws()
                    if (substr(s, p, 1) == "}") { p++; return }
                    if (substr(s, p++, 1) != ",") bad()
                }
            }
            function array() {
                p++; ws(); if (substr(s, p, 1) == "]") { p++; return }
                while (1) {
                    value(); ws(); if (substr(s, p, 1) == "]") { p++; return }
                    if (substr(s, p++, 1) != ",") bad()
                }
            }
            {
                s = s $0 "\n"
            }
            END {
                n = length(s); p = 1; ws(); if (substr(s, p++, 1) != "{") bad()
                while (1) {
                    ws(); if (substr(s, p, 1) == "}") { p++; break }
                    key = string(); if (++seen[key] != 1) bad(); ws(); if (substr(s, p++, 1) != ":") bad(); ws()
                    start = p; value()
                    if (key == "licence") { if (++licences != 1) bad(); licence = substr(s, start, p - start) }
                    ws(); if (substr(s, p, 1) == "}") { p++; break }
                    if (substr(s, p++, 1) != ",") bad()
                }
                ws(); if (p != n + 1 || licences != 1) bad()
                print licence
            }
        ' /fixture/web.json) || exit 2
        [ "$actual" = "$expected" ]
        input=$(mktemp /fixture/.firm-input.XXXXXXXX)
        candidate=$(mktemp /fixture/.firm-credential.XXXXXXXX)
        trap 'rm -f "$input" "$candidate"' EXIT
        cat >"$input"
        size=$(wc -c <"$input")
        case "$size" in
            43) cat "$input" >"$candidate";;
            44)
                [ "$(tail -c 1 "$input" | od -An -t u1 | tr -d ' ')" = 10 ]
                dd if="$input" of="$candidate" bs=43 count=1 status=none
                ;;
            *) exit 2;;
        esac
        grep -Eq '^[A-Za-z0-9_-]{43}$' "$candidate"
        tail -c 1 "$candidate" | grep -Eq '^[AEIMQUYcgkosw048]$'
        chown 10001:10001 "$candidate"
        chmod 0600 "$candidate"
        target=/fixture/firm.credential
        if [ -e "$target" ] || [ -L "$target" ]; then
            [ -f "$target" ] && [ ! -L "$target" ] && [ "$(stat -c '%a:%u:%g' "$target")" = 600:10001:10001 ] && cmp -s "$candidate" "$target"
        else
            ln "$candidate" "$target"
        fi
        ;;
    check)
        status() {
            expected=$1; method=$2; port=$3; path=$4
            shift 4
            i=0
            while [ "$i" -lt 15 ]; do
                actual=$(curl -s --max-time 2 -o /dev/null -w '%{http_code}' -X "$method" -H "Host: $host" "$@" "http://127.0.0.1:$port$path") || actual=000
                if [ "$actual" = "$expected" ]; then return; fi
                if [ "$actual" != 000 ]; then break; fi
                i=$((i + 1))
                sleep 1
            done
            printf '%s %s expected %s, got %s\n' "$method" "$path" "$expected" "$actual" >&2
            exit 1
        }
        status 200 GET 7000 /health
        status 200 GET 8083 /login
        if [ "$host" != staff.example.invalid ]; then
            curl -sS --max-time 5 --cacert /fixture/ca.pem -o /dev/null https://127.0.0.1:8080/
        fi
        status 404 POST 8083 /internal/v1/admission/check
        status 401 GET 7000 /app/ -H "Cookie: __Host-auth-session=$(printf '%064d' 0)"
        status 401 GET 8081 /api/v1/shares
        status 404 GET 8082 /api/v1/shares
        status 404 POST 8082 /api/v1/devices/enrol
        status 200 GET 8082 /assets/viewer.js
        echo 'PASS: Auth, Web and Share responded and the recipient listener refused staff routes.'
        ;;
    code)
        file=/auth/data/synthetic-mail.txt
        claimed=$(mktemp /auth/data/.pilot-code.XXXXXXXX)
        trap 'rm -f "$claimed"' EXIT
        mv -f "$file" "$claimed"
        [ -n "$(find "$claimed" -mmin -10 -print)" ]
        sed -n 's/^Your sign-in code is \([0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]\)\. It can be used once and expires in 10 minutes\.$/\1/p' "$claimed"
        ;;
    *) exit 2;;
esac
