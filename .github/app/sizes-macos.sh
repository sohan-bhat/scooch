#!/usr/bin/env bash
set -eu

bundle="$1"
root="$(cd "$(dirname "$0")/../.." && pwd)"
ui="$root/crates/scooch-app/ui"
work="$(mktemp -d)"
mount="$work/mount"
mkdir -p "$mount"
dmg=$(ls "$bundle"/*.dmg | head -1)
hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$dmg" >/dev/null
finish() {
  hdiutil detach "$mount" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap finish EXIT

app="$mount/Scooch.app"
helper="$app/Contents/Helpers/Scooch.app"

row() {
  printf '| %s | %s |\n' "$1" "$2"
}

slices() {
  local label="$1" file="$2"
  if lipo -info "$file" | grep -q '^Non-fat'; then
    row "$label $(lipo -archs "$file")" "$(stat -f %z "$file")"
    return
  fi
  lipo -detailed_info "$file" | awk -v label="$label" '/^architecture/ { arch = $2 } /^ +size / { printf "| %s %s | %s |\n", label, arch, $2 }'
}

(cd "$ui" && npm ci --ignore-scripts --no-audit --no-fund >/dev/null && npm run build >/dev/null)

echo "## Bundle sizes"
echo
echo "| part | bytes |"
echo "|---|---|"
row "$(basename "$dmg")" "$(stat -f %z "$dmg")"
if [ -f "$bundle/Scooch.app.tar.gz" ]; then
  row "Scooch.app.tar.gz" "$(stat -f %z "$bundle/Scooch.app.tar.gz")"
fi
row "Scooch.app installed" "$(($(du -sk "$app" | cut -f1) * 1024))"
row "scooch-app" "$(stat -f %z "$app/Contents/MacOS/scooch-app")"
slices "scooch-app" "$app/Contents/MacOS/scooch-app"
row "Helpers/Scooch.app installed" "$(($(du -sk "$helper" | cut -f1) * 1024))"
slices "scooch helper" "$helper/Contents/MacOS/scooch"
row "icon.icns in the app" "$(stat -f %z "$app/Contents/Resources/icon.icns")"
row "icon.icns in the helper" "$(stat -f %z "$helper/Contents/Resources/icon.icns")"
for file in "$ui"/dist/index.html "$ui"/dist/assets/*; do
  raw=$(stat -f %z "$file")
  packed=$(node -e 'const zlib = require("node:zlib"); const fs = require("node:fs"); process.stdout.write(String(zlib.brotliCompressSync(fs.readFileSync(process.argv[1])).length))' "$file")
  row "web asset $(basename "$file"), brotli $packed" "$raw"
done
for file in "$ui"/src/fonts/*.woff2; do
  row "font $(basename "$file"), inlined in the CSS" "$(stat -f %z "$file")"
done
