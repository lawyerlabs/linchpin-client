#!/bin/sh
set -eu
umask 077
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
    web)
        case "$2" in lpa_*) ;; *) exit 2;; esac
        case "$2" in *[!a-zA-Z0-9_-]*) exit 2;; esac
        printf '{"listen":"127.0.0.1:7000","auth_origin":"https://127.0.0.1:8080","auth_ca_file":"/fixture/ca.pem","auth_installation_id":"%s","audience":"linchpin:web:session","service_credential_file":"/fixture/web.credential","expected_hostname":"%s"}\n' "$2" "$host" >/fixture/web.json
        chown 10001:10001 /fixture/web.json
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
