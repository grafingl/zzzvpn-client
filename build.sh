#!/usr/bin/env bash
# Собирает установщик dist/<версия>/<название>-Setup.exe. Нужны Rust, NSIS, curl и unzip.
set -euo pipefail
cd "$(dirname "$0")"

TARGET="${TARGET:-x86_64-pc-windows-gnu}"

# On Windows use the same PowerShell packager, including NSIS and the Rust shell.
# Git Bash/MSYS may not ship unzip, sha256sum or cygpath.
if [[ "$TARGET" == x86_64-pc-windows-* && ( "$OSTYPE" == cygwin* || "$OSTYPE" == msys* ) ]] && command -v pwsh >/dev/null; then
    if [[ "$(rustc -vV)" != *"host: $TARGET"* ]]; then export CARGO_BUILD_TARGET="$TARGET"; fi
    opts=(-NoProfile -File ./build.ps1 -MakeNSIS "${MAKENSIS:-makensis.exe}")
    if [[ -n "${CORE_ARCHIVE:-}" ]]; then opts+=(-CoreArchive "$CORE_ARCHIVE"); fi
    if [[ "${TESTS:-0}" == 1 ]]; then opts+=(-Tests); fi
    exec pwsh "${opts[@]}"
fi

constant() { sed -n "s/^pub const $2: &str = \"\(.*\)\";/\1/p" "crates/core/src/$1.rs"; }
APP_NAME="$(constant lib APP_NAME)"
CORE_VERSION="$(constant mihomo VERSION)"
CORE_SHA256="$(constant mihomo EXE_SHA256)"
APP_VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"

DISPLAY_VERSION="${APP_VERSION%.0}"
DIST="dist/$APP_VERSION"
mkdir -p "$DIST" dist/cache
STAGE="$(mktemp -d "$DIST/stage-XXXXXXXX")"
FILES="$STAGE/files"
mkdir -p "$FILES/licenses"
# Сборка amd64-v1 работает на любом 64-битном процессоре, обычная amd64 — только на новых.
ARCHIVE="mihomo-windows-amd64-v1-$CORE_VERSION.zip"
SOURCE="${CORE_ARCHIVE:-dist/cache/$ARCHIVE}"
[ -f "$SOURCE" ] || curl --fail --location --output "$SOURCE" \
    "https://github.com/MetaCubeX/mihomo/releases/download/$CORE_VERSION/$ARCHIVE"
unzip -p "$SOURCE" mihomo-windows-amd64-v1.exe > "$FILES/mihomo.exe"
echo "$CORE_SHA256  $FILES/mihomo.exe" | sha256sum --check --quiet

cargo build --release --locked --target "$TARGET"
cp "target/$TARGET/release/zzzvpn-app.exe" "$FILES/$APP_NAME.exe"
cp ASSETS.md README.md "$FILES/"
cp crates/app/assets/audio/*.txt crates/app/assets/fonts/*.txt crates/app/assets/flags-MIT.txt "$FILES/licenses/"
cp "target/$TARGET/release/zzzvpn-service.exe" "$FILES/$APP_NAME Service.exe"
{
    echo "Сетевое ядро mihomo $CORE_VERSION поставляется без изменений."
    echo "Исходный код: https://github.com/MetaCubeX/mihomo/tree/$CORE_VERSION"
    echo
    cat installer/mihomo-LICENSE.txt
} > "$FILES/mihomo-LICENSE.txt"

export ZZZVPN_HELPER="$PWD/$FILES/$APP_NAME Service.exe"
if command -v cygpath >/dev/null; then ZZZVPN_HELPER="$(cygpath -aw "$ZZZVPN_HELPER")"; fi
cargo build --locked --release --target "$TARGET" -p zzzvpn-app --features uninstaller
cp "target/$TARGET/release/zzzvpn-app.exe" "$STAGE/maintenance.exe"
makensis -V2 -WX "-DREMOVER=$PWD/$STAGE/maintenance.exe" -INPUTCHARSET UTF8 "-DAPP_NAME=$APP_NAME" "-DAPP_VERSION=$APP_VERSION" "-DDISPLAY_VERSION=$DISPLAY_VERSION" \
    "-DFILES=$PWD/$FILES" "-DOUTPUT=$PWD/$STAGE/engine.exe" installer/setup.nsi
PAYLOAD="$PWD/$STAGE/engine.exe"
if command -v cygpath >/dev/null; then PAYLOAD="$(cygpath -aw "$PAYLOAD")"; fi
ZZZVPN_PACKAGE="$PAYLOAD" cargo build --locked --release --target "$TARGET" -p zzzvpn-app --features installer
cp "target/$TARGET/release/zzzvpn-app.exe" "$STAGE/$APP_NAME-Setup.exe"
cargo build --locked --release --target "$TARGET" -p zzzvpn-app --features demo-only
cp "target/$TARGET/release/zzzvpn-app.exe" "$STAGE/$APP_NAME-Demo.exe"
cargo build --locked --release --workspace --target "$TARGET"
mv "$STAGE/$APP_NAME-Setup.exe" "$STAGE/$APP_NAME-Demo.exe" "$DIST/"
rm -rf -- "$STAGE"
sha256sum "$DIST/$APP_NAME-Setup.exe" "$DIST/$APP_NAME-Demo.exe"
echo "Готово $DIST"
