#!/usr/bin/env bash
# Keeps the macOS code-signing certificate in 1Password and the release secrets in GitHub.
#   - No item in 1Password yet: creates a self-signed code-signing certificate, stores the .p12
#     and its password in a new 1Password item, then sets the repository secrets from it.
#   - The item exists: sets the repository secrets from it again. It never makes a second
#     certificate, because a new certificate is a new code identity and every user would
#     re-authorize Keychain once more.
# The key exists on disk only in a temporary directory that is deleted on exit.
# See docs/developer/releases.md, "macOS code signing".
#
# Environment:
#   OP_VAULT       1Password vault (default: Private)
#   OP_ITEM_TITLE  1Password item title (default: Not3 Code macOS signing certificate)
#   GH_REPO        repository that gets the secrets (default: HernandoR/not3-rs)
set -euo pipefail

vault="${OP_VAULT:-Private}"
title="${OP_ITEM_TITLE:-Not3 Code macOS signing certificate}"
repo="${GH_REPO:-HernandoR/not3-rs}"
common_name="Not3 Code Self-Signed"
p12_name="not3-signing.p12"

for tool in openssl op gh; do
  command -v "$tool" > /dev/null || {
    echo "error: $tool is not installed" >&2
    exit 1
  }
done
op whoami > /dev/null || {
  echo "error: sign in to 1Password first (op signin, or the desktop app integration)" >&2
  exit 1
}
gh auth status > /dev/null 2>&1 || {
  echo "error: sign in to GitHub first (gh auth login)" >&2
  exit 1
}

umask 077
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if op item get "$title" --vault "$vault" > /dev/null 2>&1; then
  echo "Using the certificate in 1Password: $vault / $title"
  op read --out-file "$work/$p12_name" "op://$vault/$title/$p12_name" > /dev/null
  password="$(op read "op://$vault/$title/password")"
else
  echo "Creating a new certificate: $common_name"
  password="$(openssl rand -base64 24)"
  openssl req -x509 -newkey rsa:2048 -sha256 -days 3650 -nodes \
    -keyout "$work/key.pem" -out "$work/cert.pem" \
    -subj "/CN=$common_name" \
    -addext "basicConstraints=critical,CA:FALSE" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" 2> /dev/null
  # macOS `security import` does not read OpenSSL 3's default PKCS#12 encryption.
  # The ${legacy[@]+...} form keeps bash 3.2 (macOS /bin/bash) from failing on an empty array.
  legacy=()
  if openssl version | grep -q '^OpenSSL 3'; then legacy=(-legacy); fi
  openssl pkcs12 -export ${legacy[@]+"${legacy[@]}"} -name "$common_name" \
    -inkey "$work/key.pem" -in "$work/cert.pem" \
    -out "$work/$p12_name" -passout fd:3 3<<< "$password"

  # The password goes in through a template file, not the command line, so ps never shows it.
  cat > "$work/item.json" << EOF
{
  "title": "$title",
  "category": "PASSWORD",
  "fields": [
    {"id": "password", "type": "CONCEALED", "purpose": "PASSWORD", "label": "password", "value": "$password"},
    {"id": "notesPlain", "type": "STRING", "purpose": "NOTES", "label": "notesPlain",
     "value": "Self-signed macOS code-signing certificate for Not3 Code releases (GitHub secrets MACOS_SIGNING_CERTIFICATE and MACOS_SIGNING_CERTIFICATE_PASSWORD in $repo). Do not replace it: a new certificate makes every user re-authorize Keychain. See docs/developer/releases.md. Created by scripts/macos-signing-cert.sh."}
  ]
}
EOF
  op item create --vault "$vault" --template "$work/item.json" \
    "$p12_name[file]=$work/$p12_name" "certificate.pem[file]=$work/cert.pem" > /dev/null
  echo "Stored in 1Password: $vault / $title"
fi

openssl base64 -A -in "$work/$p12_name" | gh secret set MACOS_SIGNING_CERTIFICATE --repo "$repo"
printf '%s' "$password" | gh secret set MACOS_SIGNING_CERTIFICATE_PASSWORD --repo "$repo"
echo "Set MACOS_SIGNING_CERTIFICATE and MACOS_SIGNING_CERTIFICATE_PASSWORD in $repo"
