#!/usr/bin/env bash
# Build AdiStudio release assets: portable zip + SHA256SUMS + provenance.
# Expects the MSVC build and installer to already exist:
#   target/x86_64-pc-windows-msvc/release/AdiStudio.exe (+ VstHost)
#   AdiStudio-Setup.exe (NSIS)
# Usage: packaging/release/make-release.sh [version]
set -euo pipefail
cd "$(dirname "$0")/../.."
VERSION="${1:-$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)}"
EXE="target/x86_64-pc-windows-msvc/release/AdiStudio.exe"
VST="target/x86_64-pc-windows-msvc/release/AdiStudio-VstHost.exe"
LIVECORE="target/x86_64-pc-windows-msvc/release/AdiStudio-LiveCore.exe"
VCAM="vcam/target/x86_64-pc-windows-msvc/release/adistudio_vcam.dll"
SETUP="AdiStudio-Setup.exe"
for f in "$EXE" "$SETUP"; do
  [ -f "$f" ] || { echo "missing $f - build MSVC + installer first" >&2; exit 1; }
done
OUT="release-$VERSION"
rm -rf "$OUT" && mkdir -p "$OUT/AdiStudio"
cp "$EXE" "$OUT/AdiStudio/"
[ -f "$VST" ] && cp "$VST" "$OUT/AdiStudio/"
[ -f "$LIVECORE" ] && cp "$LIVECORE" "$OUT/AdiStudio/"
[ -f "$VCAM" ] && cp "$VCAM" "$OUT/AdiStudio/"
cp -r packaging/scrcpy "$OUT/AdiStudio/scrcpy"
cp LICENSE THIRD_PARTY_NOTICES.md README.md "$OUT/AdiStudio/"
cp packaging/windows/adistudio.ico "$OUT/AdiStudio/" 2>/dev/null || true
cat > "$OUT/PROVENANCE.md" <<EOF
# AdiStudio $VERSION provenance

- Source: https://github.com/0xAstrophile/AdiStudio (tag v$VERSION)
- Built from the tagged source with Rust (MSVC target
  x86_64-pc-windows-msvc, static CRT) on the maintainer build server.
- Installer: NSIS per-user, unsigned (SmartScreen may warn).
- Update verification: the in-app updater only launches a downloaded
  installer after its SHA256 matches this release's SHA256SUMS.txt.
- Third-party components and licenses: THIRD_PARTY_NOTICES.md and
  scrcpy/NOTICE-AdiStudio.txt inside the portable zip.
- Clean-room: no code/assets/bridge/MediaSDK from any reference
  binary are included; reference was observed for features only.
EOF
cp "$OUT/PROVENANCE.md" "$OUT/AdiStudio/"
( cd "$OUT" && zip -qr "AdiStudio-Portable.zip" AdiStudio )
cp "$SETUP" "$OUT/AdiStudio-Setup.exe"
( cd "$OUT" && sha256sum AdiStudio-Setup.exe AdiStudio-Portable.zip > SHA256SUMS.txt && cat SHA256SUMS.txt )
echo "release assets in $OUT/"
