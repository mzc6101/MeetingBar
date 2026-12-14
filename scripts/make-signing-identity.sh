#!/usr/bin/env bash
# Creates a local, self-signed code-signing identity for MeetingBar in its own
# keychain under secrets/ (git-ignored). Signing every build with the same
# identity keeps macOS permissions (Accessibility) granted across rebuilds;
# ad-hoc signatures change with every build and silently lose them.
# Run once; scripts/install.sh uses the identity when it exists.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=secrets
keychain="$PWD/$dir/signing.keychain-db"
name="MeetingBar Local Signing"
[ -f "$keychain" ] && { echo "Already set up: $keychain"; exit 0; }
mkdir -p "$dir"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
password=$(openssl rand -hex 24)
cat > "$work/cert.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $name
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CNF
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$work/cert.cnf" -keyout "$work/key.pem" -out "$work/cert.pem" 2>/dev/null
openssl pkcs12 -export -inkey "$work/key.pem" -in "$work/cert.pem" -name "$name" -out "$work/id.p12" -passout pass:"$password"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings "$keychain"   # no auto-lock
security unlock-keychain -p "$password" "$keychain"
security import "$work/id.p12" -k "$keychain" -P "$password" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
printf '%s' "$password" > "$dir/signing-password"
chmod 600 "$dir/signing-password" "$keychain"
echo "Created \"$name\" in $keychain"
