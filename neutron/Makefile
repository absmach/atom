# Neutron: build, run and clean everything.
#
#   make build   compile the neutron binary (release) and the Studio UI
#   make run     build, then start Neutron Studio on an example project
#   make clean   remove build outputs, caches and temporary files
#   make desktop      build the desktop app (needs WebKitGTK on Linux)
#   make desktop-run  build it, then open it on PROJECT
#   make bundle       installable packages of the desktop app (cargo-tauri)
#
# Variables: PROJECT (default examples/projects), PORT (default 4321).
# The first build compiles Z3 from source and takes a few minutes.

PROJECT ?= examples/projects
PORT    ?= 4321
PNPM    ?= pnpm
STUDIO  := apps/studio
BIN     := target/release/neutron

.PHONY: build run clean ui desktop desktop-run bundle

build: ui
	cargo build --release

ui:
	cd $(STUDIO) && $(PNPM) install --frozen-lockfile && $(PNPM) run build

desktop: ui
	cargo build --release -p neutron-desktop

desktop-run: desktop
	target/release/neutron-studio $(PROJECT)

bundle: ui
	cd apps/desktop && cargo tauri build

run: build
	NEUTRON_STUDIO_DIR=$(CURDIR)/$(STUDIO)/build $(BIN) studio $(PROJECT) --port $(PORT)

clean:
	cargo clean
	rm -rf apps/desktop/gen $(STUDIO)/build $(STUDIO)/node_modules $(STUDIO)/.svelte-kit $(STUDIO)/.vite
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
