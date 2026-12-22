# Proton: build, run, install and clean.
#
#   make run      build (debug), then open Studio on PROJECT
#   make test     run the test suite
#   make pages    build Studio's pages (needs pnpm), into apps/studio/dist
#   make build    the proton CLI, its server and Studio, optimized
#   make install  build, then install into PREFIX: bin/proton,
#                 bin/proton-server (for `proton serve`), bin/proton-studio,
#                 share/proton/plugin (the Claude Code plugin), and
#                 Studio's icon and menu entry. Studio's pages are built
#                 into proton-server and proton-studio
#   make uninstall
#   make dist     build, then pack a release archive into dist/
#   make packages build, then a .deb and an AppImage of Studio, or on macOS
#                 a .dmg of its app, with proton and proton-server inside,
#                 into dist/
#   make clean    remove build outputs, caches and temporary files
#
# Variables: PROJECT (default examples/projects), PREFIX (default ~/.local),
# FEATURES (FEATURES=bundled compiles Z3 from source and links it statically,
# for a binary that runs without a Z3 install; it takes several minutes).
#
# Proton links the system Z3 (Arch: pacman -S z3; Debian/Ubuntu: apt install
# libz3-dev; macOS: brew install z3).

PROJECT  ?= examples/projects
PREFIX   ?= $(HOME)/.local
FEATURES ?=
CARGO_FEATURES := $(if $(FEATURES),--features proton-desktop/$(FEATURES))

.PHONY: run test pages build install uninstall dist packages clean

# Agents started from Studio reach Proton through the `proton` beside it.
run: pages
	cargo build -p proton-cli
	cargo run -p proton-desktop $(CARGO_FEATURES) -- $(PROJECT)

test:
	cargo test --workspace

# The pages are one project of the pnpm workspace at the repository's root.
pages:
	cd .. && pnpm install --frozen-lockfile && pnpm --fail-if-no-match --filter proton-studio-web build

build: pages
	cargo build --release -p proton-cli -p proton-server -p proton-desktop --features proton-server/embed $(CARGO_FEATURES)

install: build
	./install.sh $(PREFIX)

uninstall:
	./install.sh --uninstall $(PREFIX)

# A release archive for this machine's OS and CPU: the binaries, the plugin,
# the icon and install.sh, in dist/. CI builds it with FEATURES=bundled.
VERSION ?= $(shell git describe --tags --match 'proton-v*' 2>/dev/null | sed 's/^proton-v//' || echo dev)
# As install.sh --download names them: linux or macos, x86_64 or aarch64.
HOST_OS   := $(shell uname -s | tr A-Z a-z | sed 's/darwin/macos/')
HOST_ARCH := $(shell uname -m | sed 's/arm64/aarch64/')
DIST    := proton-$(or $(VERSION),dev)-$(HOST_OS)-$(HOST_ARCH)
SHA256  := $(shell command -v sha256sum >/dev/null 2>&1 && echo sha256sum || echo shasum -a 256)
dist: build
	rm -rf dist/$(DIST) dist/$(DIST).tar.gz
	mkdir -p dist/$(DIST)/bin
	install -m755 target/release/proton target/release/proton-server target/release/proton-studio dist/$(DIST)/bin
	cp -r plugin install.sh proton.svg proton.png dist/$(DIST)/
	printf '%s\n' 'Proton $(or $(VERSION),dev)' '' \
		'./install.sh            installs into ~/.local (or ./install.sh PREFIX)' \
		'./install.sh --setup    also installs what it needs, Docker and Node.js, and pulls Atom' \
		'./install.sh --uninstall  removes it again' > dist/$(DIST)/README
	tar -C dist -czf dist/$(DIST).tar.gz $(DIST)
	cd dist && $(SHA256) $(DIST).tar.gz > $(DIST).tar.gz.sha256
	@echo "wrote dist/$(DIST).tar.gz"

# Tauri's bundler: `cargo tauri` here, the npm package in CI.
TAURI ?= cargo tauri
comma := ,
TAURI_FEATURES := --features embed$(if $(FEATURES),$(comma)$(FEATURES))
packages: build
	rm -rf target/release/bundle
	mkdir -p dist
ifeq ($(HOST_OS),macos)
	cd apps/desktop && $(TAURI) build --bundles app,dmg $(TAURI_FEATURES)
	cp target/release/bundle/dmg/*.dmg dist/proton-studio-$(or $(VERSION),dev)-$(HOST_OS)-$(HOST_ARCH).dmg
	@ls dist/*.dmg
else
	cd apps/desktop && $(TAURI) build --bundles deb,appimage $(TAURI_FEATURES)
	cp target/release/bundle/deb/*.deb target/release/bundle/appimage/*.AppImage dist/
	@ls dist/*.deb dist/*.AppImage
endif

clean:
	cargo clean
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
