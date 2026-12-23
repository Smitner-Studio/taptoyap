#!/usr/bin/env bash
# Make the free certificate Tap to Yap is signed with on this Mac (`task mac-cert`). It is
# self-signed and good on this Mac only; its key is made here and kept in the login keychain.
set -euo pipefail

name="Tap to Yap Local Signing"
keychain="$HOME/Library/Keychains/login.keychain-db"

if /usr/bin/security find-identity -v -p codesigning | grep -qF "\"$name\""; then
  echo "mac-cert: ok, \"$name\" is already there"
  exit 0
fi

cat << 'SAY'
macOS will ask you two things:

  1. Now: your password, to trust the new certificate for signing code. Nothing else is trusted.
  2. At each build: "codesign wants to sign using key ..." Type your password and pick Allow.
     Always Allow ends the asking, but then any program you run could sign itself as Tap to Yap
     and use what you allowed it.

To undo it, delete "Tap to Yap Local Signing" in Keychain Access.

SAY

dir=$(mktemp -d)
trap 'rm -rf "${dir:?}"' EXIT
cat > "$dir/cert.conf" << CONF
[req]
distinguished_name = subject
x509_extensions = signing
prompt = no
[subject]
CN = $name
[signing]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CONF
# macOS's own openssl: the keychain does not read the format a newer one writes.
/usr/bin/openssl req -x509 -newkey rsa:2048 -sha256 -nodes -days 3650 \
  -config "$dir/cert.conf" -keyout "$dir/key.pem" -out "$dir/cert.pem" 2> /dev/null
# The file lives for a moment in a private directory; the keychain wants a password on it.
/usr/bin/openssl pkcs12 -export -name "$name" -inkey "$dir/key.pem" -in "$dir/cert.pem" \
  -out "$dir/cert.p12" -passout pass:taptoyap
/usr/bin/security import "$dir/cert.p12" -k "$keychain" -P taptoyap -T /usr/bin/codesign
if ! /usr/bin/security add-trusted-cert -r trustRoot -p codeSign -k "$keychain" "$dir/cert.pem"; then
  # A second try would leave two of the same name, which codesign refuses to choose between.
  /usr/bin/security delete-identity -c "$name" "$keychain" > /dev/null || true
  echo "mac-cert: the certificate was not trusted, so it is removed again; run this once more" >&2
  exit 1
fi

/usr/bin/security find-identity -v -p codesigning | grep -F "\"$name\"" ||
  { echo "mac-cert: macOS does not list the certificate as valid for signing" >&2; exit 1; }
# What an ad hoc build was allowed does not carry over, but would still show as allowed.
/usr/bin/tccutil reset All studio.smitner.taptoyap > /dev/null 2>&1 || true
echo "mac-cert: ok, now run: task app-install"
