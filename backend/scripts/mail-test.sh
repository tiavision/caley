#!/usr/bin/env bash
# A throwaway IMAP and SMTP server for the mail tests against real ones (src/email/mail_server_tests.rs): Dovecot and
# OpenSMTPD as installed on this machine (Debian: dovecot-imapd, opensmtpd), on 127.0.0.1 with a certificate of their
# own, which only the tests trust. Needs root (OpenSMTPD does): a container is the place for it.
#
#   scripts/mail-test.sh                # start
#   set -a; . ./.mail-test.env; set +a
#   cargo test mail_server -- --test-threads=1
#   scripts/mail-test.sh stop
set -euo pipefail

OUT="$(cd "$(dirname "$0")/.." && pwd)/.mail-test.env"
DIR=/tmp/caley-mail-test
DOVECOT=(dovecot -c "$DIR/dovecot.conf")

stop() {
  [[ -f "$DIR/dovecot.conf" ]] && "${DOVECOT[@]}" stop 2>/dev/null || true
  [[ -f "$DIR/smtpd.pid" ]] && kill "$(cat "$DIR/smtpd.pid")" 2>/dev/null || true
  rm -rf "$DIR" "$OUT"
}
stop
if [[ "${1:-}" == "stop" ]]; then exit 0; fi

mkdir -p "$DIR/mail"
chmod 755 "$DIR"
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=caley mail test" -keyout "$DIR/ca.key" -out "$DIR/ca.pem" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" -keyout "$DIR/key.pem" -out "$DIR/csr.pem" 2>/dev/null
openssl x509 -req -in "$DIR/csr.pem" -CA "$DIR/ca.pem" -CAkey "$DIR/ca.key" -CAcreateserial -days 30 \
  -extfile <(echo "subjectAltName=DNS:localhost") -out "$DIR/cert.pem" 2>/dev/null
chmod 600 "$DIR/key.pem"
getent passwd vmail >/dev/null || useradd --system --no-create-home vmail
chown vmail "$DIR/mail"

# (no mailbox but the inbox: an account without a Sent or Drafts folder)
cat > "$DIR/dovecot.conf" <<EOF
base_dir = $DIR/run
log_path = $DIR/dovecot.log
protocols = imap
listen = 127.0.0.1
ssl = required
ssl_cert = <$DIR/cert.pem
ssl_key = <$DIR/key.pem
mail_location = maildir:$DIR/mail/%n
userdb {
  driver = static
  args = uid=vmail gid=vmail home=$DIR/mail/%n allow_all_users=yes
}
passdb {
  driver = static
  args = password=secret
}
service imap-login {
  inet_listener imap {
    port = 0
  }
  inet_listener imaps {
    port = 1993
  }
}
namespace inbox {
  inbox = yes
}
EOF
"${DOVECOT[@]}"

echo "alice $(smtpctl encrypt secret)" > "$DIR/credentials"
chmod 644 "$DIR/credentials"
cat > "$DIR/smtpd.conf" <<EOF
pki localhost cert "$DIR/cert.pem"
pki localhost key "$DIR/key.pem"
table credentials file:$DIR/credentials
table people { "@example.org" = vmail, "@example.com" = vmail }
listen on 127.0.0.1 port 465 smtps pki localhost auth <credentials>
listen on 127.0.0.1 port 1587 tls-require pki localhost auth <credentials>
action "deliver" mda "cat > $DIR/mail/in-\$(date +%s%N)" virtual <people>
match auth from any for any action "deliver"
EOF
smtpd -d -f "$DIR/smtpd.conf" > "$DIR/smtpd.log" 2>&1 &
echo $! > "$DIR/smtpd.pid"
sleep 1

cat > "$OUT" <<EOF
MAIL_TEST_CA=$DIR/ca.pem
MAIL_TEST_IN=$DIR/mail
EOF
echo "ready: $OUT"
