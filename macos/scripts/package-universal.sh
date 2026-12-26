#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
macos_dir="$(cd "$script_dir/.." && pwd)"
root_dir="$(cd "$macos_dir/.." && pwd)"

app_name="${APP_NAME:-TypeClaw}"
build_dir="${BUILD_DIR:-$macos_dir/build/release}"
cargo_target_dir="${CARGO_TARGET_DIR:-$root_dir/target}"
macos_deployment_target="${MACOS_DEPLOYMENT_TARGET:-13.0}"
codesign_identity="${CODESIGN_IDENTITY:--}"
archs="${TYPECLAW_MACOS_ARCHS:-arm64 x86_64}"
typeclaw_version="${TYPECLAW_VERSION:-$("$root_dir/scripts/typeclaw-version.sh")}"
typeclaw_bundle_version="${TYPECLAW_BUNDLE_VERSION:-$("$root_dir/scripts/typeclaw-bundle-version.sh")}"

app_bundle="$build_dir/$app_name.app"
app_executable="$app_bundle/Contents/MacOS/$app_name"
module_cache_dir="$build_dir/clang-module-cache"
dist_dir="$build_dir/dist"
zip_path="$dist_dir/$app_name-macos-universal.zip"

rust_target_for_arch() {
    case "$1" in
        arm64) echo "aarch64-apple-darwin" ;;
        x86_64) echo "x86_64-apple-darwin" ;;
        *) echo "unsupported macOS arch: $1" >&2; return 2 ;;
    esac
}

swift_target_for_arch() {
    echo "$1-apple-macosx$macos_deployment_target"
}

require_rust_target() {
    local target="$1"
    if ! rustup target list --installed | grep -qx "$target"; then
        echo "missing Rust target '$target'; install it with: rustup target add $target" >&2
        return 2
    fi
}

build_rust_staticlib() {
    local rust_target="$1"
    CARGO_TARGET_DIR="$cargo_target_dir" cargo build --release -p typeclaw-ffi --target "$rust_target"
}

build_swift_executable() {
    local arch="$1"
    local rust_target="$2"
    local output="$3"
    make -C "$macos_dir" agent-executable RUST_PROFILE=release \
        "APP_EXECUTABLE=$output" "MODULE_CACHE_DIR=$module_cache_dir/$arch" \
        "RUST_LIB_DIR=$cargo_target_dir/$rust_target/release" \
        "SWIFT_TARGET_FLAGS=-target $(swift_target_for_arch "$arch")"
}

codesign_bundle() {
    if [[ "$codesign_identity" != "-" ]]; then
        echo "error: TypeClaw release packaging is ad-hoc only; set CODESIGN_IDENTITY=-" >&2
        return 2
    fi
    local codesign_args=(--force --sign "$codesign_identity")

    codesign "${codesign_args[@]}" "$app_bundle"
    codesign --verify --strict --verbose=2 "$app_bundle"
}

create_zip() {
    mkdir -p "$dist_dir"
    rm -f "$zip_path"
    ditto -c -k --keepParent "$app_bundle" "$zip_path"
}

rm -rf "$app_bundle"
make -C "$macos_dir" bundle-resources "BUILD_DIR=$build_dir" "APP_NAME=$app_name" \
    "TYPECLAW_VERSION=$typeclaw_version" "TYPECLAW_BUNDLE_VERSION=$typeclaw_bundle_version"

app_arch_outputs=()
for arch in $archs; do
    rust_target="$(rust_target_for_arch "$arch")"
    require_rust_target "$rust_target"
    build_rust_staticlib "$rust_target"

    arch_dir="$build_dir/$arch"
    arch_app_exec="$arch_dir/$app_name"
    build_swift_executable "$arch" "$rust_target" "$arch_app_exec"
    app_arch_outputs+=("$arch_app_exec")
done

xcrun lipo -create "${app_arch_outputs[@]}" -output "$app_executable"
chmod 755 "$app_executable"

for arch in $archs; do
    xcrun lipo "$app_executable" -verify_arch "$arch"
done

codesign_bundle
create_zip

file "$app_executable"
echo "app: $app_bundle"
echo "zip: $zip_path"
