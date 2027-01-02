#!/bin/sh
# Install Atom Studio into PREFIX (default ~/.local): bin/atom, bin/proton-server,
# bin/atom-studio, the Claude Code plugin in share/proton, what completes the
# commands in bash, fish and zsh, and, on Linux, Studio's icon and menu entry.
# Studio's pages are built into the programs.
#
#   ./install.sh [PREFIX]                install
#   ./install.sh --setup [--yes] [PREFIX]
#                                        set this machine up: what Studio needs,
#                                        Docker with Compose, Node.js and
#                                        TypeScript, Studio itself (from here,
#                                        or the release), and the images of
#                                        Atom and PostgreSQL
#   ./install.sh --download [PREFIX]     fetch and install the release
#   ./install.sh --update [PREFIX]       the same, and fetch Atom's image where
#                                        there is Docker: what `atom update`
#                                        runs, from the newer release
#   ./install.sh --uninstall [PREFIX]    remove what it installed
#
# It runs from a release archive (binaries in bin/) or from the source tree
# after `make studio-build` (binaries in proton/target/release/), and, for
# --setup and --download, from anywhere:
#
#   curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/install.sh | sh -s -- --setup
#
# --setup asks before it installs anything, unless --yes. ATOM_IMAGE and
# PROTON_PG_IMAGE name other images than Atom's and PostgreSQL's. ATOM_ASK=no
# asks nothing and takes it for no.
set -eu

version=2.0.0-rc.9
atom_image=${ATOM_IMAGE:-ghcr.io/absmach/atom:$version}
pg_image=${PROTON_PG_IMAGE:-postgres:18.4-alpine}
node_image=node:24-bookworm-slim

say() { printf '%s\n' "$*"; }
# What is done now. Studio shows it, and how far it is, from what follows on
# standard error: the percentage of curl's bar and the layers Docker names.
step() { printf '==> %s\n' "$*" >&2; }
fail() {
	printf 'error: %s\n' "$*" >&2
	exit 1
}

mode=install
yes=false
prefix=
for a in "$@"; do
	case "$a" in
	--setup) mode=setup ;;
	--download) mode=download ;;
	--update) mode=update ;;
	--uninstall) mode=uninstall ;;
	--yes | -y) yes=true ;;
	-*) fail "no option $a: see the top of install.sh" ;;
	*) prefix=$a ;;
	esac
done
prefix=${prefix:-$HOME/.local}

# This machine: linux or macos, and its processor.
case "$(uname -s)" in
Linux) os=linux ;;
Darwin) os=macos ;;
*) fail "Atom Studio runs on Linux and macOS, not $(uname -s)" ;;
esac
case "$(uname -m)" in
x86_64 | amd64) arch=x86_64 ;;
arm64 | aarch64) arch=aarch64 ;;
*) arch=$(uname -m) ;;
esac

# Where this script is, when it is a file: piped to sh, it is nowhere.
here=
case "$0" in */install.sh | install.sh) here=$(cd "$(dirname "$0")" && pwd) ;; esac

# The programs, and the folder of what goes with them: beside this script in a
# release archive, in proton/ in the source tree.
local_bin() {
	[ -n "$here" ] || return 1
	if [ -x "$here/bin/atom-studio" ]; then
		bin=$here/bin from=$here
	elif [ -x "$here/proton/target/release/atom-studio" ]; then
		bin=$here/proton/target/release from=$here/proton
	else
		return 1
	fi
}

# Stop where the release has nothing for this machine.
prebuilt() {
	readme=https://github.com/absmach/atom/blob/v2/proton/README.md
	case "$os-$arch" in
	linux-x86_64 | macos-aarch64) ;;
	*) fail "there is no prebuilt Atom Studio for $os $arch: build it from source, as $readme says" ;;
	esac
}

# Fetch the release for this machine and run its install.sh.
download() {
	prebuilt
	base=https://github.com/absmach/atom/releases/download/v$version
	dir=atom-$version-$os-$arch
	tmp=$(mktemp -d)
	trap 'rm -rf "$tmp"' EXIT
	(
		cd "$tmp"
		step "Downloading Atom Studio $version"
		curl -fSL -# "$base/$dir.tar.gz" -o "$dir.tar.gz" ||
			fail "release $version has no files for $os $arch here: those for macOS can come some hours after the others"
		curl -fsSL "$base/$dir.tar.gz.sha256" -o "$dir.tar.gz.sha256"
		if command -v sha256sum >/dev/null 2>&1; then
			sha256sum -c "$dir.tar.gz.sha256"
		else
			shasum -a 256 -c "$dir.tar.gz.sha256"
		fi
		step "Installing Atom Studio $version"
		tar -xzf "$dir.tar.gz"
	)
	if $yes; then set -- --yes; else set --; fi
	"$tmp/$dir/install.sh" "$@" "$prefix"
}

# As root: this user if it is, else through sudo.
root() {
	if [ "$(id -u)" = 0 ]; then
		"$@"
	elif command -v sudo >/dev/null 2>&1; then
		sudo "$@"
	else
		fail "installing needs root: run this as root, or install sudo"
	fi
}

# Yes, unless the person says no; --yes says yes, and nobody to ask is no.
agree() {
	$yes && return 0
	[ "${ATOM_ASK:-}" != no ] || return 1
	(: </dev/tty) 2>/dev/null || return 1
	printf '%s [Y/n] ' "$1" >/dev/tty
	read -r answer </dev/tty || return 1
	case "$answer" in "" | y | Y | yes | Yes) return 0 ;; *) return 1 ;; esac
}

has() { command -v "$1" >/dev/null 2>&1; }

# A shared library this machine has.
has_library() {
	PATH=$PATH:/sbin:/usr/sbin ldconfig -p 2>/dev/null | grep -q "$1"
}

# The package manager, and the names of what Atom needs in it. Debian's and
# Ubuntu's npm brings hundreds of packages, and often a Node.js that is too old:
# there it comes from nodejs.org.
packages() {
	pm=
	if [ "$os" = macos ]; then
		has brew && pm=brew
	else
		for p in apt-get dnf pacman zypper; do
			if has $p; then
				pm=$p
				break
			fi
		done
	fi
	case "$pm" in
	apt-get)
		webkit=libwebkit2gtk-4.1-0 docker=docker.io node=nodejs.org
		# Ubuntu's docker-compose is the first, which Docker does not know.
		if grep -qE '^ID(_LIKE)?=.*ubuntu' /etc/os-release; then
			compose="docker-compose-v2 docker-buildx"
		else
			compose="docker-cli docker-compose docker-buildx"
		fi
		;;
	dnf) webkit=webkit2gtk4.1 docker=moby-engine compose="docker-compose docker-buildx" node="nodejs nodejs-npm" ;;
	pacman) webkit=webkit2gtk-4.1 docker=docker compose="docker-compose docker-buildx" node="nodejs npm" ;;
	zypper) webkit=libwebkit2gtk-4_1-0 docker=docker compose="docker-compose docker-buildx" node="nodejs-default npm-default" ;;
	brew) webkit='' docker='' compose='' node=node ;;
	*) webkit='' docker='' compose='' node='' ;;
	esac
	# Docker's own packages have names of their own.
	if dpkg -s docker-ce >/dev/null 2>&1 || rpm -q docker-ce >/dev/null 2>&1; then
		compose="docker-compose-plugin docker-buildx-plugin"
	fi
}

install_packages() {
	case "$pm" in
	apt-get)
		root env DEBIAN_FRONTEND=noninteractive apt-get update -q
		root env DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends "$@"
		;;
	dnf) root dnf install -y "$@" ;;
	pacman) root pacman -S --needed --noconfirm "$@" ;;
	zypper) root zypper --non-interactive install "$@" ;;
	brew) brew install "$@" ;;
	esac
}

# Node.js from nodejs.org, beside atom. Each step only after the one before:
# `set -e` does not count in what is called with `||`.
install_node() {
	case "$arch" in x86_64) cpu=x64 ;; aarch64) cpu=arm64 ;; *) return 1 ;; esac
	site=https://nodejs.org/dist/latest-v24.x
	at=$(mktemp -d) || return 1
	step "Downloading Node.js"
	curl -fsSL "$site/SHASUMS256.txt" -o "$at/all" &&
		grep "linux-$cpu.tar.gz\$" "$at/all" >"$at/sum" &&
		file=$(sed 's/.* //' "$at/sum") &&
		curl -fSL -# "$site/$file" -o "$at/$file" &&
		(cd "$at" && sha256sum -c sum) &&
		mkdir -p "$prefix" &&
		tar -xzf "$at/$file" -C "$prefix" --no-same-owner --strip-components=1 \
			"${file%.tar.gz}/bin" "${file%.tar.gz}/lib" &&
		"$prefix/bin/node" --version
	ended=$?
	rm -f "$at/all" "$at/sum" "$at/${file:-all}"
	rmdir "$at"
	return $ended
}

# Docker as this user, or as root while this user is not in its group yet.
docker_as() {
	if docker info >/dev/null 2>&1; then
		docker "$@"
	elif [ "$(id -u)" != 0 ] && has sudo && sudo docker info >/dev/null 2>&1; then
		sudo docker "$@"
	else
		return 1
	fi
}

pull() {
	step "Downloading $1"
	docker_as pull "$1" >&2
}

update() {
	download
	if has docker && docker info >/dev/null 2>&1; then
		pull "$atom_image" ||
			say "not pulled: the first run of an app fetches it"
	fi
	say "Atom Studio is $version now. Start Studio and your coding agents again."
}

setup() {
	# Before anything is installed.
	local_bin || prebuilt
	packages
	say "Setting Atom up on $os $arch${pm:+, with $pm}."
	want=
	later=
	if [ "$os" = linux ] && ! has_library libwebkit2gtk-4.1.so.0; then
		if [ -n "$webkit" ]; then
			want="$want $webkit"
		else
			later="$later\n  WebKitGTK 4.1, which Studio's window needs"
		fi
	fi
	for t in curl tar; do
		has $t || { [ -n "$pm" ] && want="$want $t" || later="$later\n  $t"; }
	done
	[ "$pm" = apt-get ] && [ ! -d /etc/ssl/certs ] && want="$want ca-certificates"
	new_docker=false
	new_node=false
	if ! has docker; then
		if [ -n "$docker" ] && agree "Install Docker, which runs PostgreSQL and Atom?"; then
			want="$want $docker $compose"
			new_docker=true
		else
			later="$later\n  Docker, which runs PostgreSQL and Atom: https://docs.docker.com/get-docker/"
		fi
	elif ! docker compose version >/dev/null 2>&1; then
		if [ -n "$compose" ]; then
			want="$want $compose"
		else
			later="$later\n  Docker Compose, which starts them: https://docs.docker.com/compose/install/"
		fi
	fi
	if ! has node && [ ! -x "$prefix/bin/node" ]; then
		if [ -n "$node" ] && agree "Install Node.js, which builds and serves an app's own UI?"; then
			if [ "$node" = nodejs.org ]; then
				new_node=true
			else
				want="$want $node"
			fi
		else
			later="$later\n  Node.js 20 or newer, for an app's own UI: https://nodejs.org"
		fi
	fi
	if [ -n "$want" ]; then
		say "Atom needs:$want"
		agree "Install them with $pm?" || fail "nothing installed; install them and run this again"
		# shellcheck disable=SC2086 # the names are words
		install_packages $want
	fi

	if $new_docker && [ "$os" = linux ]; then
		if has systemctl && [ -d /run/systemd/system ]; then
			root systemctl enable --now docker
		fi
		if [ "$(id -u)" != 0 ] && ! id -nG | grep -qw docker; then
			root usermod -aG docker "$(id -un)"
			later="$later\n  sign out and in again: you are in Docker's group from then on"
		fi
	fi

	if $new_node; then
		install_node || later="$later\n  Node.js 20 or newer, for an app's own UI: https://nodejs.org. It failed here"
	fi
	# It may be there, and on PATH only in the next session.
	path=$PATH
	PATH=$prefix/bin:$PATH
	if has node; then
		major=$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)
		[ "$major" -ge 20 ] ||
			later="$later\n  Node.js $(node --version) is older than an app's UI needs: 20 or newer from https://nodejs.org"
	fi
	# Beside atom, so not as root.
	if has npm && ! has tsc && [ ! -x "$prefix/bin/tsc" ] &&
		agree "Install TypeScript, which checks the types of an app's own code?"; then
		npm install -g --silent --prefix "$prefix" typescript ||
			later="$later\n  npm install -g typescript: it failed here"
	fi
	PATH=$path

	if local_bin; then
		install_studio
	else
		download
	fi

	if ! has docker; then
		:
	elif docker_as version >/dev/null 2>&1; then
		for image in "$pg_image" "$atom_image" "$node_image"; do
			pull "$image" || later="$later\n  docker pull $image: it failed here"
		done
	else
		later="$later\n  start Docker, then: docker pull $pg_image && docker pull $atom_image && docker pull $node_image"
	fi

	if [ -n "$later" ]; then
		printf 'Still to do by hand:%b\n' "$later"
	fi
	say "Atom is set up. Studio is in $prefix/bin and, on Linux, in the applications menu."
}

# Where bash and fish look for what completes a command. Zsh does when its
# fpath has the folder.
in_bash=$prefix/share/bash-completion/completions/atom
in_fish=$prefix/share/fish/vendor_completions.d/atom.fish
in_zsh=$prefix/share/zsh/site-functions/_atom

completions() {
	mkdir -p "$(dirname "$in_bash")" "$(dirname "$in_fish")" "$(dirname "$in_zsh")"
	"$prefix/bin/atom" completions bash >"$in_bash" &&
		"$prefix/bin/atom" completions fish >"$in_fish" &&
		"$prefix/bin/atom" completions zsh >"$in_zsh"
}

refresh() {
	[ "$os" = linux ] || return 0
	gtk-update-icon-cache -q -f -t "$icons" 2>/dev/null || true
	update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
}

icons=$prefix/share/icons/hicolor
desktop=$prefix/share/applications/atom-studio.desktop

uninstall() {
	rm -f "$prefix/bin/atom" "$prefix/bin/proton-server" "$prefix/bin/atom-studio" "$desktop" \
		"$icons/scalable/apps/atom-studio.svg" "$icons/512x512/apps/atom-studio.png" \
		"$in_bash" "$in_fish" "$in_zsh"
	rm -rf "$prefix/share/proton"
	refresh
	say "removed atom and atom-studio from $prefix"
}

install_studio() {
	local_bin || fail "no atom-studio in ${here:-.}/bin or ${here:-.}/proton/target/release: build it, or use --download"
	mkdir -p "$prefix/bin" "$prefix/share/proton"
	for b in atom proton-server atom-studio; do
		[ -x "$bin/$b" ] || fail "no $b in $bin"
		install -m 755 "$bin/$b" "$prefix/bin/$b"
	done
	rm -rf "$prefix/share/proton/plugin"
	cp -R "$from/plugin" "$prefix/share/proton/plugin"
	if [ "$os" = linux ]; then
		mkdir -p "$icons/scalable/apps" "$icons/512x512/apps" "$(dirname "$desktop")"
		install -m 644 "$from/atom-studio.svg" "$icons/scalable/apps/atom-studio.svg"
		install -m 644 "$from/atom-studio.png" "$icons/512x512/apps/atom-studio.png"
		cat >"$desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Atom Studio
Comment=Design an app's data and access rules, and prove them
Exec=$prefix/bin/atom-studio
Icon=atom-studio
Categories=Development;
StartupWMClass=atom-studio
Terminal=false
ENTRY
		refresh
	fi
	completions || say "note: the shell will not complete atom's commands"
	say "installed atom and atom-studio into $prefix/bin"
	case ":$PATH:" in *":$prefix/bin:"*) ;; *) say "note: $prefix/bin is not on PATH" ;; esac
	# The plugin that agents have may be an older one.
	if $yes; then set -- --yes; else set --; fi
	"$prefix/bin/atom" update --agents "$@" ||
		say "the coding agents: run atom update --agents"
}

case "$mode" in
setup) setup ;;
download) download ;;
update) update ;;
uninstall) uninstall ;;
install) install_studio ;;
esac
