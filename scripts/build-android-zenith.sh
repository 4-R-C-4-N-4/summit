#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../zenith"
out="${1:?usage: build-android-zenith.sh OUTPUT_DIRECTORY}"
npm ci --ignore-scripts --no-audit --no-fund
npm run build -- --outDir "$out/zenith" --emptyOutDir

dist="$out/zenith"
index="$dist/index.html"
[[ -f "$index" ]] || { echo "Zenith build did not produce $index" >&2; exit 1; }

# Fail if any HTML/CSS/JS asset actually references a remote http(s) URL
# (loaded via url(), href=, or src=), since the mobile WebView is fully offline.
offenders="$(grep -rEl 'url\([^)]*https?://|(href|src)=["'"'"']https?://' "$dist" || true)"
if [[ -n "$offenders" ]]; then
  echo "ERROR: zenith build references remote http(s) URLs in:" >&2
  echo "$offenders" >&2
  exit 1
fi

# Verify every local asset referenced from index.html (./... href/src paths)
# actually exists in the built output.
missing=0
while IFS= read -r ref; do
  [[ -z "$ref" ]] && continue
  rel="${ref#./}"
  if [[ ! -f "$dist/$rel" ]]; then
    echo "ERROR: referenced asset missing: $rel" >&2
    missing=1
  fi
done < <(grep -oE '(href|src)="\./[^"]+"' "$index" | sed -E 's/^(href|src)="//; s/"$//')

if [[ "$missing" -ne 0 ]]; then
  exit 1
fi

echo "zenith build OK: fully offline, all referenced assets present"
