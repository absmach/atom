# Proton: build, run, install and clean.
#
#   make run      build (debug), then open Studio on PROJECT
#   make test     run the test suite
#   make build    the proton CLI and Studio, optimized
#   make install  build, then install into PREFIX: bin/proton,
#                 bin/proton-studio and share/proton/plugin (the Claude
#                 Code plugin)
#   make uninstall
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
CARGO_FEATURES := $(if $(FEATURES),--features proton-gpui/$(FEATURES))

.PHONY: run test build install uninstall clean

run:
	cargo run -p proton-gpui $(CARGO_FEATURES) -- $(PROJECT)

test:
	cargo test --workspace

build:
	cargo build --release -p proton-cli -p proton-gpui $(CARGO_FEATURES)

install: build
	install -Dm755 target/release/proton $(PREFIX)/bin/proton
	install -Dm755 target/release/proton-studio $(PREFIX)/bin/proton-studio
	rm -rf $(PREFIX)/share/proton/studio $(PREFIX)/share/proton/plugin
	mkdir -p $(PREFIX)/share/proton
	cp -r plugin $(PREFIX)/share/proton/plugin
	@echo "installed proton and proton-studio into $(PREFIX)/bin"
	@case ":$$PATH:" in *":$(PREFIX)/bin:"*) ;; *) echo "note: $(PREFIX)/bin is not on PATH";; esac

uninstall:
	rm -f $(PREFIX)/bin/proton $(PREFIX)/bin/proton-studio
	rm -rf $(PREFIX)/share/proton

clean:
	cargo clean
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
