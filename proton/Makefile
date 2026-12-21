# Proton: build, run, install and clean.
#
#   make run      build (debug), then open Studio on PROJECT
#   make run-next build (debug), then open the new Studio on PROJECT
#   make test     run the test suite
#   make pages    build the new Studio's pages (needs pnpm), into apps/studio/dist
#   make build    the proton CLI, Studio and the new Studio, optimized
#   make install  build, then install into PREFIX: bin/proton,
#                 bin/proton-server (for `proton serve`), bin/proton-studio,
#                 bin/proton-studio-next,
#                 share/proton/plugin (the Claude Code plugin),
#                 share/proton/studio (the new Studio's pages), and the
#                 Studios' icons and menu entries
#   make uninstall
#   make dist     build, then pack a release archive into dist/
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
CARGO_FEATURES := $(if $(FEATURES),--features proton-gpui/$(FEATURES) --features proton-desktop/$(FEATURES))

.PHONY: run run-next test pages build install uninstall dist clean

run:
	cargo run -p proton-gpui $(CARGO_FEATURES) -- $(PROJECT)

run-next: pages
	cargo run -p proton-desktop $(CARGO_FEATURES) -- $(PROJECT)

test:
	cargo test --workspace

# The pages are one project of the pnpm workspace at the repository's root.
pages:
	cd .. && pnpm install --frozen-lockfile && pnpm --filter proton-studio build

build: pages
	cargo build --release -p proton-cli -p proton-server -p proton-gpui -p proton-desktop $(CARGO_FEATURES)

install: build
	./install.sh $(PREFIX)

uninstall:
	./install.sh --uninstall $(PREFIX)

# A release archive for this machine's OS and CPU: the binaries, the plugin,
# the icon and install.sh, in dist/. CI builds it with FEATURES=bundled.
VERSION ?= $(shell git describe --tags --match 'proton-v*' 2>/dev/null | sed 's/^proton-v//' || echo dev)
DIST    := proton-$(or $(VERSION),dev)-$(shell uname -s | tr A-Z a-z)-$(shell uname -m)
dist: build
	rm -rf dist/$(DIST) dist/$(DIST).tar.gz
	mkdir -p dist/$(DIST)/bin
	install -m755 target/release/proton target/release/proton-server target/release/proton-studio target/release/proton-studio-next dist/$(DIST)/bin
	cp -r plugin install.sh proton.svg proton.png dist/$(DIST)/
	cp -r apps/studio/dist dist/$(DIST)/studio
	printf '%s\n' 'Proton $(or $(VERSION),dev)' '' \
		'./install.sh            installs into ~/.local (or ./install.sh PREFIX)' \
		'./install.sh --uninstall  removes it again' > dist/$(DIST)/README
	tar -C dist -czf dist/$(DIST).tar.gz $(DIST)
	cd dist && sha256sum $(DIST).tar.gz > $(DIST).tar.gz.sha256
	@echo "wrote dist/$(DIST).tar.gz"

clean:
	cargo clean
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
