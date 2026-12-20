#!/bin/sh
# Install Proton into PREFIX (default ~/.local): bin/proton, bin/proton-studio,
# the Claude Code plugin in share/proton, and Studio's icon and menu entry.
#
#   ./install.sh [PREFIX]              install
#   ./install.sh --uninstall [PREFIX]  remove what it installed
#
# It runs from a release archive (binaries in bin/) or from the source tree
# after `cargo build --release` (binaries in target/release/).
set -eu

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
	rm -f "$prefix/bin/proton" "$prefix/bin/proton-studio" "$desktop" \
		"$icons/scalable/apps/proton-studio.svg" "$icons/512x512/apps/proton-studio.png"
	rm -rf "$prefix/share/proton"
	refresh
	echo "removed proton and proton-studio from $prefix"
	exit 0
fi

bin=$here/bin
[ -x "$bin/proton-studio" ] || bin=$here/target/release
for b in proton proton-studio; do
	[ -x "$bin/$b" ] || { echo "error: no $b in $here/bin or $here/target/release" >&2; exit 1; }
	install -Dm755 "$bin/$b" "$prefix/bin/$b"
done
rm -rf "$prefix/share/proton/plugin"
mkdir -p "$prefix/share/proton"
cp -r "$here/plugin" "$prefix/share/proton/plugin"
install -Dm644 "$here/proton.svg" "$icons/scalable/apps/proton-studio.svg"
install -Dm644 "$here/proton.png" "$icons/512x512/apps/proton-studio.png"
mkdir -p "$(dirname "$desktop")"
cat > "$desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Proton Studio
Comment=Design an app's data and access rules, and prove them
Exec=$prefix/bin/proton-studio --recent
Icon=proton-studio
Categories=Development;
StartupWMClass=proton-studio
Terminal=false
ENTRY
refresh
echo "installed proton and proton-studio into $prefix/bin"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "note: $prefix/bin is not on PATH" ;; esac
