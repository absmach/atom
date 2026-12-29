#!/bin/sh
# Packs what `cargo build --release` made into dist/: the release archive that
# install.sh --download fetches, and Studio's installers, a .deb and an
# AppImage, or on macOS a .dmg. `make dist` builds, then runs this.
#
#   ./dist.sh [VERSION]     default: the last tag's
#
# FEATURES=bundled as the build had it. TAURI names another Tauri CLI.
set -eu
cd "$(dirname "$0")"

version=${1:-$(git describe --tags --match 'v[0-9]*' 2>/dev/null | sed 's/^v//')}
version=${version:-dev}
tauri=${TAURI:-pnpm dlx @tauri-apps/cli@2.13.1}
features=embed${FEATURES:+,$FEATURES}
# As install.sh names them: linux or macos, x86_64 or aarch64.
os=$(uname -s | tr A-Z a-z | sed 's/darwin/macos/')
arch=$(uname -m | sed 's/arm64/aarch64/')
name=atom-$version-$os-$arch

rm -rf "dist/$name" "dist/$name.tar.gz" target/release/bundle
mkdir -p "dist/$name/bin"
install -m755 target/release/atom target/release/proton-server target/release/atom-studio "dist/$name/bin"
cp -R plugin ../install.sh atom-studio.svg atom-studio.png "dist/$name/"
cat >"dist/$name/README" <<README
Atom $version

./install.sh            installs into ~/.local (or ./install.sh PREFIX)
./install.sh --setup    also installs what it needs, Docker and Node.js, and pulls Atom
./install.sh --uninstall  removes it again
README
tar -C dist -czf "dist/$name.tar.gz" "$name"
(
	cd dist
	if command -v sha256sum >/dev/null 2>&1; then sha256sum "$name.tar.gz"; else shasum -a 256 "$name.tar.gz"; fi
) >"dist/$name.tar.gz.sha256"

if [ "$os" = macos ]; then
	(cd apps/desktop && $tauri build --bundles app,dmg --features "$features")
	cp target/release/bundle/dmg/*.dmg "dist/atom-studio-$version-$os-$arch.dmg"
else
	mkdir -p target/completions
	for shell in bash fish zsh; do target/release/atom completions $shell >target/completions/$shell; done
	(cd apps/desktop && $tauri build --bundles deb,appimage --features "$features")
	cp target/release/bundle/deb/*.deb target/release/bundle/appimage/*.AppImage dist/
fi
ls dist
