#!/usr/bin/env bash
# Собирает установщик dist/<название>-Setup.exe. Нужны Rust, NSIS, curl и unzip.
set -euo pipefail
cd "$(dirname "$0")"

TARGET="${TARGET:-x86_64-pc-windows-gnu}"

constant() { sed -n "s/^pub const $2: &str = \"\(.*\)\";/\1/p" "crates/core/src/$1.rs"; }
APP_NAME="$(constant lib APP_NAME)"
CORE_VERSION="$(constant mihomo VERSION)"
CORE_SHA256="$(constant mihomo EXE_SHA256)"
APP_VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"

FILES=dist/files
rm -rf "$FILES"
mkdir -p "$FILES" dist/cache

# Сборка amd64-v1 работает на любом 64-битном процессоре, обычная amd64 — только на новых.
ARCHIVE="mihomo-windows-amd64-v1-$CORE_VERSION.zip"
[ -f "dist/cache/$ARCHIVE" ] || curl --fail --location --output "dist/cache/$ARCHIVE" \
    "https://github.com/MetaCubeX/mihomo/releases/download/$CORE_VERSION/$ARCHIVE"
unzip -p "dist/cache/$ARCHIVE" mihomo-windows-amd64-v1.exe > "$FILES/mihomo.exe"
echo "$CORE_SHA256  $FILES/mihomo.exe" | sha256sum --check --quiet

cargo build --release --locked --target "$TARGET"
cp "target/$TARGET/release/zonevpn-app.exe" "$FILES/$APP_NAME.exe"
cp "target/$TARGET/release/zonevpn-service.exe" "$FILES/$APP_NAME Service.exe"
{
    echo "Сетевое ядро mihomo $CORE_VERSION поставляется без изменений."
    echo "Исходный код: https://github.com/MetaCubeX/mihomo/tree/$CORE_VERSION"
    echo
    cat installer/mihomo-LICENSE.txt
} > "$FILES/mihomo-LICENSE.txt"

makensis -V2 -WX -INPUTCHARSET UTF8 "-DAPP_NAME=$APP_NAME" "-DAPP_VERSION=$APP_VERSION" \
    "-DFILES=$PWD/$FILES" "-DOUTPUT=$PWD/dist/$APP_NAME-Setup.exe" installer/setup.nsi
echo "Готово: dist/$APP_NAME-Setup.exe"
