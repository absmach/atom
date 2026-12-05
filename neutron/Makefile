# Neutron: build, run, install and clean.
#
#   make build    the neutron CLI, the Studio UI and the desktop app (release)
#   make run      build, then open the desktop app on PROJECT
#   make install  build, then install into PREFIX: bin/neutron,
#                 bin/neutron-studio, share/neutron/studio and
#                 share/neutron/plugin (the Claude Code plugin)
#   make uninstall
#   make bundle   installable packages of the desktop app (cargo-tauri)
#   make clean    remove build outputs, caches and temporary files
#
# Variables: PROJECT (default examples/projects), PREFIX (default ~/.local).
# Neutron links the system Z3 (Arch: pacman -S z3; Debian/Ubuntu: apt install
# libz3-dev; macOS: brew install z3). The desktop app needs WebKitGTK 4.1 on
# Linux.

PROJECT ?= examples/projects
PREFIX  ?= $(HOME)/.local
PNPM    ?= pnpm
STUDIO  := apps/studio

.PHONY: build ui run install uninstall bundle clean

build: ui
	cargo build --release -p neutron-cli -p neutron-desktop

ui:
	cd $(STUDIO) && $(PNPM) install --frozen-lockfile && $(PNPM) run build

run: build
	target/release/neutron-studio $(PROJECT)

install: build
	install -Dm755 target/release/neutron $(PREFIX)/bin/neutron
	install -Dm755 target/release/neutron-studio $(PREFIX)/bin/neutron-studio
	rm -rf $(PREFIX)/share/neutron/studio
	mkdir -p $(PREFIX)/share/neutron
	cp -r $(STUDIO)/build $(PREFIX)/share/neutron/studio
	rm -rf $(PREFIX)/share/neutron/plugin
	cp -r plugin $(PREFIX)/share/neutron/plugin
	@echo "installed neutron and neutron-studio into $(PREFIX)/bin"
	@case ":$$PATH:" in *":$(PREFIX)/bin:"*) ;; *) echo "note: $(PREFIX)/bin is not on PATH";; esac

uninstall:
	rm -f $(PREFIX)/bin/neutron $(PREFIX)/bin/neutron-studio
	rm -rf $(PREFIX)/share/neutron

bundle: ui
	cd apps/desktop && cargo tauri build

clean:
	cargo clean
	rm -rf apps/desktop/gen $(STUDIO)/build $(STUDIO)/node_modules $(STUDIO)/.svelte-kit $(STUDIO)/.vite
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
