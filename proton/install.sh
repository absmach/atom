#!/bin/sh
# Install Proton into PREFIX (default ~/.local): bin/proton, bin/proton-server,
# bin/proton-studio, the Claude Code plugin and Studio's pages in share/proton,
# and Studio's icon and menu entry.
#
#   ./install.sh [PREFIX]              install
#   ./install.sh --download [PREFIX]   fetch and install the Linux release
#   ./install.sh --uninstall [PREFIX]  remove what it installed
#
# It runs from a release archive (binaries in bin/) or from the source tree
# after `cargo build --release` (binaries in target/release/).
set -eu

if [ "${1:-}" = "--download" ]; then
	shift
	if [ "$(uname -s)-$(uname -m)" != Linux-x86_64 ]; then
		echo "The prebuilt Proton package requires Linux x86_64." >&2
		exit 1
	fi
	version=2.0.0-rc.1
	base=https://github.com/absmach/atom/releases/download/proton-v$version
	dir=proton-$version-linux-x86_64
	tmp=$(mktemp -d)
	trap 'rm -rf "$tmp"' EXIT
	(
		cd "$tmp"
		curl -fSL "$base/$dir.tar.gz" -o "$dir.tar.gz"
		curl -fsSL "$base/$dir.tar.gz.sha256" -o "$dir.tar.gz.sha256"
		sha256sum -c "$dir.tar.gz.sha256"
		tar -xzf "$dir.tar.gz"
	)
	"$tmp/$dir/install.sh" "$@"
	exit 0
fi

here=$(cd "$(dirname "$0")" && pwd)
remove=false
if [ "${1:-}" = "--uninstall" ]; then
	remove=true
	shift
fi
prefix=${1:-$HOME/.local}
icons=$prefix/share/icons/hicolor
desktop=$prefix/share/applications/proton-studio.desktop

refresh() {
	gtk-update-icon-cache -q -f -t "$icons" 2>/dev/null || true
	update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
}

if $remove; then
	rm -f "$prefix/bin/proton" "$prefix/bin/proton-server" "$prefix/bin/proton-studio" "$desktop" \
		"$icons/scalable/apps/proton-studio.svg" "$icons/512x512/apps/proton-studio.png"
	rm -rf "$prefix/share/proton"
	refresh
	echo "removed proton and proton-studio from $prefix"
	exit 0
fi

bin=$here/bin
[ -x "$bin/proton-studio" ] || bin=$here/target/release
for b in proton proton-server proton-studio; do
	[ -x "$bin/$b" ] || { echo "error: no $b in $here/bin or $here/target/release" >&2; exit 1; }
	install -Dm755 "$bin/$b" "$prefix/bin/$b"
done
rm -rf "$prefix/share/proton/plugin"
mkdir -p "$prefix/share/proton"
cp -r "$here/plugin" "$prefix/share/proton/plugin"
# Studio's pages: studio/ in an archive, the build in the source tree.
pages=$here/studio
[ -f "$pages/index.html" ] || pages=$here/apps/studio/dist
[ -f "$pages/index.html" ] || { echo "error: no Studio pages in $here/studio or $here/apps/studio/dist: run make pages" >&2; exit 1; }
rm -rf "$prefix/share/proton/studio"
cp -r "$pages" "$prefix/share/proton/studio"
install -Dm644 "$here/proton.svg" "$icons/scalable/apps/proton-studio.svg"
install -Dm644 "$here/proton.png" "$icons/512x512/apps/proton-studio.png"
mkdir -p "$(dirname "$desktop")"
cat > "$desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Proton Studio
Comment=Design an app's data and access rules, and prove them
Exec=$prefix/bin/proton-studio
Icon=proton-studio
Categories=Development;
StartupWMClass=proton-studio
Terminal=false
ENTRY
refresh
echo "installed proton and proton-studio into $prefix/bin"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "note: $prefix/bin is not on PATH" ;; esac
