# Neutron: build, run, install and clean.
#
#   make run      build (debug), then open Studio on PROJECT
#   make test     run the test suite
#   make build    the neutron CLI and Studio, optimized
#   make install  build, then install into PREFIX: bin/neutron,
#                 bin/neutron-studio and share/neutron/plugin (the Claude
#                 Code plugin)
#   make uninstall
#   make clean    remove build outputs, caches and temporary files
#
# Variables: PROJECT (default examples/projects), PREFIX (default ~/.local),
# FEATURES (FEATURES=bundled compiles Z3 from source and links it statically,
# for a binary that runs without a Z3 install; it takes several minutes).
#
# Neutron links the system Z3 (Arch: pacman -S z3; Debian/Ubuntu: apt install
# libz3-dev; macOS: brew install z3).

PROJECT  ?= examples/projects
PREFIX   ?= $(HOME)/.local
FEATURES ?=
CARGO_FEATURES := $(if $(FEATURES),--features neutron-gpui/$(FEATURES))

.PHONY: run test build install uninstall clean

run:
	cargo run -p neutron-gpui $(CARGO_FEATURES) -- $(PROJECT)

test:
	cargo test --workspace

build:
	cargo build --release -p neutron-cli -p neutron-gpui $(CARGO_FEATURES)

install: build
	install -Dm755 target/release/neutron $(PREFIX)/bin/neutron
	install -Dm755 target/release/neutron-studio $(PREFIX)/bin/neutron-studio
	rm -rf $(PREFIX)/share/neutron/studio $(PREFIX)/share/neutron/plugin
	mkdir -p $(PREFIX)/share/neutron
	cp -r plugin $(PREFIX)/share/neutron/plugin
	@echo "installed neutron and neutron-studio into $(PREFIX)/bin"
	@case ":$$PATH:" in *":$(PREFIX)/bin:"*) ;; *) echo "note: $(PREFIX)/bin is not on PATH";; esac

uninstall:
	rm -f $(PREFIX)/bin/neutron $(PREFIX)/bin/neutron-studio
	rm -rf $(PREFIX)/share/neutron

clean:
	cargo clean
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
