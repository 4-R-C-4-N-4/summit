#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 || ( $2 != debug && $2 != release ) ]]; then
  echo "Usage: $0 APK debug|release" >&2
  exit 2
fi
apk=$(realpath "$1")
mode=$2
: "${ANDROID_HOME:?ANDROID_HOME must point to the Android SDK}"
tools="$ANDROID_HOME/build-tools/36.0.0"
[[ -f "$apk" ]] || { echo "APK not found: $apk" >&2; exit 1; }
"$tools/zipalign" -c -P 16 4 "$apk"
badging=$("$tools/aapt" dump badging "$apk")
grep -q "targetSdkVersion:'37'" <<<"$badging" || { echo 'Expected target SDK 37' >&2; exit 1; }
manifest=$("$tools/aapt" dump xmltree "$apk" AndroidManifest.xml)
if [[ $mode == release ]] && grep -Eq 'android:debuggable.*(0xffffffff|0x1|true)' <<<"$manifest"; then
  echo 'Release APK must not be debuggable' >&2; exit 1
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 - "$apk" "$work" <<'PY'
import pathlib, sys, zipfile
apk, out = sys.argv[1:]
with zipfile.ZipFile(apk) as z:
    libs = [i for i in z.infolist() if i.filename.startswith('lib/') and i.filename.endswith('.so')]
    if not libs or any(not i.filename.startswith('lib/arm64-v8a/') for i in libs):
        sys.exit('Expected native libraries for arm64-v8a only')
    names = [i.filename for i in libs]
    if len(names) != len(set(names)):
        sys.exit('Duplicate native library entries')
    for index, info in enumerate(libs):
        pathlib.Path(out, str(index)).write_bytes(z.read(info))
PY
for lib in "$work"/*; do
  readelf -h "$lib" | grep -Eq 'Machine:.*AArch64' || { echo 'Non-AArch64 native library' >&2; exit 1; }
  # Every LOAD segment must have alignment at least 16 KiB.
  readelf -lW "$lib" | python3 -c 'import sys; rows = [line.split() for line in sys.stdin if line.split() and line.split()[0] == "LOAD"]; sys.exit(not rows or any(int(row[-1], 16) < 16384 for row in rows))' || { echo 'Native library lacks 16 KiB LOAD alignment' >&2; exit 1; }
done
echo "APK packaging checks passed ($mode): $apk"
