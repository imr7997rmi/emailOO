#!/bin/sh
# Publica <App>-latest.zip y <App>-latest.json en el servidor de apps.
# Uso: scripts/publish-update.sh <App> [ruta/al/App.app]
# La clave SSH NO va en el repo: por defecto ~/.ssh/nivvoo-suite.
# El servidor y el usuario tampoco: NIVVOO_SSH_HOST y NIVVOO_SSH_USER (en CI,
# secretos del repo). Sin ellos solo se generan el ZIP y el feed.
# El feed se firma con la clave Ed25519 de NIVVOO_UPDATE_KEY (por defecto
# ~/.ssh/emailoo-update-signing.pem; en CI, el secreto UPDATE_SIGNING_KEY);
# la app rechaza actualizaciones sin firma válida.
set -e

APP="${1:?Uso: publish-update.sh <App> [ruta/al/App.app]}"
BUNDLE="${2:-dist/$APP.app}"
PUBLIC_BASE="${NIVVOO_APPS_URL:-https://www.nivvoo.com/apps}"
KEY="${NIVVOO_SSH_KEY:-$HOME/.ssh/nivvoo-suite}"
HOST="${NIVVOO_SSH_HOST:-}"
USER="${NIVVOO_SSH_USER:-}"
SIGNING_KEY="${NIVVOO_UPDATE_KEY:-$HOME/.ssh/emailoo-update-signing.pem}"
OPENSSL="${OPENSSL:-$(command -v /opt/homebrew/opt/openssl@3/bin/openssl || command -v /usr/local/opt/openssl@3/bin/openssl || command -v openssl)}"

[ -d "$BUNDLE" ] || { echo "No existe $BUNDLE" >&2; exit 1; }
[ -f "$SIGNING_KEY" ] || { echo "Falta la clave de firma: $SIGNING_KEY" >&2; exit 1; }

PLIST="$BUNDLE/Contents/Info.plist"
VERSION=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$PLIST")
BUILD=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$PLIST")
ZIP="dist/$APP-latest.zip"
JSON="dist/$APP-latest.json"
NOTES_FILE="dist/$APP-latest-notes.txt"

mkdir -p dist
rm -f "$ZIP"
ditto -c -k --sequesterRsrc --keepParent "$BUNDLE" "$ZIP"
SHA=$(shasum -a 256 "$ZIP" | awk '{print $1}')
# Ed25519 over the SHA-256 hex string (needs OpenSSL 3; LibreSSL cannot).
printf '%s' "$SHA" > "$ZIP.sha"
SIGNATURE=$("$OPENSSL" pkeyutl -sign -inkey "$SIGNING_KEY" -rawin -in "$ZIP.sha" | base64 | tr -d '\n')
rm -f "$ZIP.sha"
[ -n "$SIGNATURE" ] || { echo "No se pudo firmar la actualización" >&2; exit 1; }
SIZE=$(stat -f%z "$ZIP")
NOTES=""
[ -f "$NOTES_FILE" ] && NOTES=$(cat "$NOTES_FILE")

python3 - "$JSON" "$APP" "$VERSION" "$BUILD" "${NIVVOO_ZIP_URL:-$APP-latest.zip}" "$SHA" "$SIZE" "$NOTES" "$SIGNATURE" <<'PY'
import json, sys
out, app, version, build, url, sha, size, notes, signature = sys.argv[1:]
with open(out, "w") as f:
    json.dump({
        "name": app,
        "version": version,
        "build": build,
        "url": url,
        "file": f"{app}-latest.zip",
        "sha256": sha,
        "size": int(size),
        "notes": notes,
        "signature": signature,
    }, f, indent=2, ensure_ascii=False)
    f.write("\n")
PY

if [ -z "$HOST" ] || [ -z "$USER" ]; then
  echo "NIVVOO_SSH_HOST/NIVVOO_SSH_USER sin definir: no se sube al servidor."
  echo "Generados: $ZIP y $JSON"
  exit 0
fi
if [ ! -s "$KEY" ]; then
  echo "Sin clave SSH ($KEY): no se sube al servidor."
  exit 0
fi
sftp -q -i "$KEY" -P 22 -o BatchMode=yes -o StrictHostKeyChecking=accept-new "$USER@$HOST" <<SFTP
put "$ZIP" /apps/$APP-latest.zip
put "$JSON" /apps/$APP-latest.json
SFTP

echo "Publicado $APP $VERSION ($BUILD):"
echo "  $PUBLIC_BASE/$APP-latest.json"
echo "  $PUBLIC_BASE/$APP-latest.zip  ($SIZE bytes, sha256 $SHA)"
