#!/usr/bin/env bash
#
# Build MotlySCL for macOS and assemble a self-contained `MotlySCL.app`.
#
#   ./scripts/build-macos.sh                 # release, native arch, ad-hoc signed
#   ./scripts/build-macos.sh --universal     # Apple Silicon + Intel in one binary
#   ./scripts/build-macos.sh --debug --open  # quick debug build, launch afterwards
#   ./scripts/build-macos.sh --dmg           # also produce dist/MotlySCL-<ver>.dmg
#
set -euo pipefail

APP_NAME="MotlySCL"
BUNDLE_ID="org.motlysuana.MotlySCL"
BINARY_NAME="motly-scl"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="$ROOT_DIR/desktop"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/$APP_NAME.app"

PROFILE="release"
CARGO_FLAGS=(--release --locked)
UNIVERSAL=0
SIGN=1
MAKE_DMG=0
OPEN_AFTER=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug)     PROFILE="debug"; CARGO_FLAGS=(--locked); shift ;;
    --universal) UNIVERSAL=1; shift ;;
    --no-sign)   SIGN=0; shift ;;
    --dmg)       MAKE_DMG=1; shift ;;
    --open)      OPEN_AFTER=1; shift ;;
    -h|--help)   sed -n '2,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This script targets macOS." >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$DESKTOP_DIR/Cargo.toml" | head -1)"
[[ -n "$VERSION" ]] || { echo "could not read version from Cargo.toml" >&2; exit 1; }
BUILD_NUMBER="$(date +%Y%m%d%H%M)"

echo "==> MotlySCL $VERSION ($PROFILE)"

# Prints the built binary path on stdout; all progress goes to stderr so the
# caller can use command substitution safely.
build_target() {
  local target="$1"
  echo "==> cargo build ${CARGO_FLAGS[*]} --target $target" >&2
  ( cd "$DESKTOP_DIR" && cargo build "${CARGO_FLAGS[@]}" --target "$target" ) >&2 || return $?
  echo "$DESKTOP_DIR/target/$target/$PROFILE/$BINARY_NAME"
}

mkdir -p "$DIST_DIR"
rm -rf "$APP_DIR"

if [[ "$UNIVERSAL" == "1" ]]; then
  for target in aarch64-apple-darwin x86_64-apple-darwin; do
    if ! rustup target list --installed | grep -qx "$target"; then
      echo "==> installing Rust target $target" >&2
      rustup target add "$target" >&2
    fi
  done
  ARM_BIN="$(build_target aarch64-apple-darwin)"
  INTEL_BIN="$(build_target x86_64-apple-darwin)"
  FAT_BIN="$DIST_DIR/$BINARY_NAME-universal"
  lipo -create -output "$FAT_BIN" "$ARM_BIN" "$INTEL_BIN"
  echo "==> lipo: $(lipo -archs "$FAT_BIN")"
else
  NATIVE_TARGET="$(rustc -vV | sed -n 's/^host: //p')"
  FAT_BIN="$(build_target "$NATIVE_TARGET")"
fi

echo "==> assembling $APP_NAME.app"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
install -m 0755 "$FAT_BIN" "$APP_DIR/Contents/MacOS/$APP_NAME"

echo "==> verifying macOS dynamic library linkage"
if otool -arch all -L "$APP_DIR/Contents/MacOS/$APP_NAME" | grep -E '^[[:space:]]+(/opt/homebrew|/usr/local|@rpath|/Library/Frameworks)'; then
  echo "ERROR: non-system dynamic library linked into $APP_NAME.app!" >&2
  otool -arch all -L "$APP_DIR/Contents/MacOS/$APP_NAME" >&2
  exit 1
fi

# Prefer the committed macOS-squircle icon; regenerate it from the artwork only
# when it is missing (see scripts/make-macos-icon.py).
ICNS_SRC="$ROOT_DIR/packaging/macos/AppIcon.icns"
if [[ -f "$ICNS_SRC" ]]; then
  cp "$ICNS_SRC" "$APP_DIR/Contents/Resources/AppIcon.icns"
elif [[ -f "$DESKTOP_DIR/assets/icon.png" ]]; then
  echo "==> packaging/macos/AppIcon.icns missing, generating from assets/icon.png"
  ICONSET="$DIST_DIR/AppIcon.iconset"
  rm -rf "$ICONSET"
  mkdir -p "$ICONSET"
  for size in 16 32 64 128 256 512; do
    sips -z "$size" "$size" "$DESKTOP_DIR/assets/icon.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  done
  for size in 16 32 128 256 512; do
    doubled=$((size * 2))
    sips -z "$doubled" "$doubled" "$DESKTOP_DIR/assets/icon.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
  rm -rf "$ICONSET"
fi

sed -e "s/__VERSION__/$VERSION/g" -e "s/__BUILD__/$BUILD_NUMBER/g" \
  "$ROOT_DIR/packaging/macos/Info.plist" > "$APP_DIR/Contents/Info.plist"
printf 'APPL????' > "$APP_DIR/Contents/PkgInfo"
plutil -lint "$APP_DIR/Contents/Info.plist" >/dev/null

# Keep the license texts reachable from the bundle's Resources folder.
for doc in LICENSE THIRD_PARTY_NOTICES.md; do
  [[ -f "$ROOT_DIR/$doc" ]] && cp "$ROOT_DIR/$doc" "$APP_DIR/Contents/Resources/"
done

if [[ "$SIGN" == "1" ]]; then
  # Ad-hoc signature: required for the app to keep a stable identity for TCC and
  # for a future Developer ID / notarization pass to be a drop-in replacement.
  echo "==> codesign (ad-hoc)"
  codesign --force --deep --sign - --identifier "$BUNDLE_ID" "$APP_DIR" >/dev/null
  codesign --verify --deep --strict "$APP_DIR"
fi

ZIP_PATH="$DIST_DIR/$APP_NAME-$VERSION-macos.zip"
rm -f "$ZIP_PATH"
ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$ZIP_PATH"
echo "==> $ZIP_PATH ($(du -h "$ZIP_PATH" | cut -f1))"

if [[ "$MAKE_DMG" == "1" ]]; then
  DMG_PATH="$DIST_DIR/$APP_NAME-$VERSION-macos.dmg"
  rm -f "$DMG_PATH"
  (
    STAGE="$(mktemp -d)"
    trap 'rm -rf "$STAGE"' EXIT
    ditto "$APP_DIR" "$STAGE/$APP_NAME.app"
    ln -s /Applications "$STAGE/Applications"
    for attempt in 1 2 3; do
      hdiutil create -volname "$APP_NAME $VERSION" -srcfolder "$STAGE" -ov -quiet -format UDZO "$DMG_PATH" && break
      [[ "$attempt" -lt 3 ]] || exit 1
      sleep 2
    done
  )
  echo "==> $DMG_PATH ($(du -h "$DMG_PATH" | cut -f1))"
fi

# SHA-256 checksums for the release page.
(
  cd "$DIST_DIR" && shopt -s nullglob
  SUM_FILES=(./*.zip ./*.dmg)
  if (( ${#SUM_FILES[@]} > 0 )); then
    shasum -a 256 "${SUM_FILES[@]}" > SHA256SUMS.txt
  fi
)
[[ -s "$DIST_DIR/SHA256SUMS.txt" ]] && cat "$DIST_DIR/SHA256SUMS.txt"

echo "==> done: $APP_DIR"
if [[ "$OPEN_AFTER" == "1" ]]; then
  open "$APP_DIR"
fi
