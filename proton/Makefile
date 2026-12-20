# Proton: build, run, install and clean.
#
#   make run      build (debug), then open Studio on PROJECT
#   make test     run the test suite
#   make build    the proton CLI and Studio, optimized
#   make install  build, then install into PREFIX: bin/proton,
#                 bin/proton-studio and share/proton/plugin (the Claude
#                 Code plugin), and Studio's icon and menu entry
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
	install -Dm644 proton.svg $(PREFIX)/share/icons/hicolor/scalable/apps/proton-studio.svg
	install -Dm644 proton.png $(PREFIX)/share/icons/hicolor/512x512/apps/proton-studio.png
	mkdir -p $(PREFIX)/share/applications
	printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Proton Studio' \
		'Comment=Design an app'"'"'s data and access rules, and prove them' \
		'Exec=$(PREFIX)/bin/proton-studio --recent' 'Icon=proton-studio' \
		'Categories=Development;' 'StartupWMClass=proton-studio' 'Terminal=false' \
		> $(PREFIX)/share/applications/proton-studio.desktop
	-gtk-update-icon-cache -q -f -t $(PREFIX)/share/icons/hicolor 2>/dev/null
	-update-desktop-database -q $(PREFIX)/share/applications 2>/dev/null
	@echo "installed proton and proton-studio into $(PREFIX)/bin"
	@case ":$$PATH:" in *":$(PREFIX)/bin:"*) ;; *) echo "note: $(PREFIX)/bin is not on PATH";; esac

uninstall:
	rm -f $(PREFIX)/bin/proton $(PREFIX)/bin/proton-studio
	rm -rf $(PREFIX)/share/proton
	rm -f $(PREFIX)/share/icons/hicolor/scalable/apps/proton-studio.svg \
		$(PREFIX)/share/icons/hicolor/512x512/apps/proton-studio.png \
		$(PREFIX)/share/applications/proton-studio.desktop
	-gtk-update-icon-cache -q -f -t $(PREFIX)/share/icons/hicolor 2>/dev/null

clean:
	cargo clean
	find . -path ./.git -prune -o \( -name '*.db' -o -name '*.sqlite' -o -name '*.sqlite-journal' -o -name '*.tmp' -o -name '.DS_Store' -o -name '.z3-trace' \) -type f -print -exec rm -f {} +
