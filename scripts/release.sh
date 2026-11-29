#!/usr/bin/env bash
# Build a universal (Apple Silicon + Intel) Mailvern.dmg + signed updater artifacts
# and publish them as a GitHub Release.
#
#   npm run release                build, then create release v<version> with assets attached
#   npm run release -- --build-only   build without publishing
#
# The version comes from src-tauri/tauri.conf.json. Bump it (and package.json and
# src-tauri/Cargo.toml) in a commit before releasing.
#
# Signing key: set TAURI_SIGNING_PRIVATE_KEY (and TAURI_SIGNING_PRIVATE_KEY_PASSWORD if
# encrypted) or save your private key at ~/.tauri/mailvern.key.
set -euo pipefail

cd "$(dirname "$0")/.."
# rustup's cargo isn't always on PATH on this Mac.
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

build_only=false
[ "${1:-}" = "--build-only" ] && build_only=true

version=$(node -p 'require("./src-tauri/tauri.conf.json").version')
tag="v$version"
target=universal-apple-darwin
dmg="target/$target/release/bundle/dmg/Mailvern_${version}_universal.dmg"
tarball="target/$target/release/bundle/macos/Mailvern.app.tar.gz"
sig="${tarball}.sig"
latest_json="target/$target/release/bundle/macos/latest.json"

die() { echo "error: $*" >&2; exit 1; }

for f in package.json src-tauri/Cargo.toml; do
  grep -Eq "^ *\"?version\"? *[:=] *\"$version\"" "$f" || die "$f doesn't have version $version (tauri.conf.json does)"
done

if [ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ] && [ -f "$HOME/.tauri/mailvern.key" ]; then
  export TAURI_SIGNING_PRIVATE_KEY="$(cat "$HOME/.tauri/mailvern.key")"
fi

if ! $build_only; then
  command -v gh >/dev/null || die "the GitHub CLI (gh) is needed to publish"
  [ -z "$(git status --porcelain)" ] || die "commit or stash your changes first"
  [ "$(git branch --show-current)" = main ] || die "release from main"
  git fetch -q origin main
  [ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || die "push main first (HEAD isn't origin/main)"
  ! gh release view "$tag" >/dev/null 2>&1 || die "release $tag already exists; bump the version"
fi

rustup target list --installed | grep -q x86_64-apple-darwin || rustup target add x86_64-apple-darwin
rustup target list --installed | grep -q aarch64-apple-darwin || rustup target add aarch64-apple-darwin

echo "Building Mailvern $version ($target)…"
npm run tauri build -- --target "$target"
[ -f "$dmg" ] || die "build finished but $dmg is missing"
echo "Built $dmg ($(du -h "$dmg" | cut -f1))"

assets=("$dmg")
if [ -f "$tarball" ] && [ -f "$sig" ]; then
  node -e '
    const fs = require("fs");
    const [version, tag, sigPath, outPath] = process.argv.slice(1);
    const signature = fs.readFileSync(sigPath, "utf8").trim();
    const url = `https://github.com/geraeldo/mailvern/releases/download/${tag}/Mailvern.app.tar.gz`;
    const manifest = {
      version,
      notes: `See https://github.com/geraeldo/mailvern/releases/tag/${tag}`,
      pub_date: new Date().toISOString(),
      platforms: {
        "darwin-aarch64": { signature, url },
        "darwin-x86_64": { signature, url },
      },
    };
    fs.writeFileSync(outPath, JSON.stringify(manifest, null, 2) + "\n");
  ' "$version" "$tag" "$sig" "$latest_json"
  echo "Built updater artifacts: $tarball, $sig, $latest_json"
  assets+=("$tarball" "$sig" "$latest_json")
else
  echo "Warning: updater signature missing (set TAURI_SIGNING_PRIVATE_KEY or ~/.tauri/mailvern.key to include auto-update artifacts)." >&2
fi

$build_only && exit 0

read -r -p "Publish $tag to GitHub Releases from $(git rev-parse --short HEAD)? [y/N] " ok
[ "$ok" = y ] || [ "$ok" = Y ] || { echo "Not published."; exit 0; }

gh release create "$tag" "${assets[@]}" \
  --target "$(git rev-parse HEAD)" \
  --title "Mailvern $version" \
  --generate-notes
