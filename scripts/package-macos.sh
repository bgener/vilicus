#!/bin/bash
# Called only on a fresh GitHub-hosted Mac, after compiling both binaries.
set -euo pipefail
umask 077
work=$(mktemp -d)
keychain="$work/signing.keychain-db"
cleanup() {
  if [[ -f "$keychain" ]]; then security delete-keychain "$keychain"; fi
  rm -f "$work/cert.p12" "$work/notary.p8" "$work/result.json"
  rmdir "$work" || true
}
trap cleanup EXIT

identity="${APPLE_IDENTITY:-}"
flags=(--sign -)
if [[ -n "$identity" ]]; then
  [[ "$identity" == "Developer ID Application: "* ]] || exit 1
  : "${CERT_P12:?}" "${CERT_PASSWORD:?}" "${NOTARY_KEY:?}" "${NOTARY_ISSUER:?}" "${NOTARY_KEY_ID:?}"
  printf %s "$CERT_P12" | base64 -D > "$work/cert.p12"
  printf %s "$NOTARY_KEY" | base64 -D > "$work/notary.p8"
  password=$(openssl rand -hex 32)
  security create-keychain -p "$password" "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  security import "$work/cert.p12" -k "$keychain" -P "$CERT_PASSWORD" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
  flags=(--sign "$identity" --keychain "$keychain" --options runtime --timestamp)
elif [[ -n "${CERT_P12:-}${CERT_PASSWORD:-}${NOTARY_KEY:-}${NOTARY_KEY_ID:-}${NOTARY_ISSUER:-}" ]]; then
  echo 'Incomplete Apple signing configuration. Refusing an ad-hoc fallback.' >&2
  exit 1
else
  echo 'Using ad-hoc code signing. Developer ID and notarization are not configured.'
fi
unset CERT_P12 CERT_PASSWORD NOTARY_KEY

for arch in arm64 x64; do
  dir="mac-$arch"
  file="$dir/vilicus"
  cpu="$arch"
  if [[ "$arch" == x64 ]]; then cpu=x86_64; fi
  [[ "$(lipo -archs "$file")" == "$cpu" ]]
  chmod 755 "$file"
  codesign --force --identifier io.github.drussilla.vilicus "${flags[@]}" "$file"
  codesign --verify --strict --verbose "$file"
  cp LICENSE assets/fonts/Cascadia-LICENSE.txt "$dir/"
  cp crates/web/static/vendor/LICENSE "$dir/xterm-LICENSE.txt"
  archive="vilicus-$PACKAGE_ID-macos-$arch.zip"
  (cd "$dir" && /usr/bin/zip -X -q "../$archive" vilicus LICENSE Cascadia-LICENSE.txt xterm-LICENSE.txt)
  if [[ -n "$identity" ]]; then
    xcrun notarytool submit "$archive" --key "$work/notary.p8" --key-id "$NOTARY_KEY_ID" \
      --issuer "$NOTARY_ISSUER" --wait --output-format json > "$work/result.json"
    [[ "$(plutil -extract status raw "$work/result.json")" == Accepted ]]
  fi
done
