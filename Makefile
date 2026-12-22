# Atom and Proton Studio: build, publish, install. `make` lists the targets.

IMAGE ?= ghcr.io/absmach/atom
# What `make release` publishes: the newest release tag, vX.Y.Z or proton-vX.Y.Z.
TAG ?= $(shell git describe --tags --abbrev=0 --match 'v[0-9]*' --match 'proton-v[0-9]*' 2>/dev/null)
RELEASE = $(patsubst v%,%,$(patsubst proton-%,%,$(TAG)))
# What `make up` runs: what `make latest` and `make dev` build.
ATOM_IMAGE ?= $(IMAGE):latest

# Where `make install` puts Studio, and FEATURES=bundled to compile Z3 in
# where the system has none.
PREFIX ?= $(HOME)/.local
FEATURES ?=
# The project `make studio` opens.
PROJECT ?= examples/proton-app
# The ports of `make run`, beside those of `make up`.
HTTP_PORT ?= 8090
UI_PORT ?= 3000

# $(call build,VERSION,COMMIT): the image holds the server and its console.
build = docker build --build-arg ATOM_VERSION="$(1)" --build-arg ATOM_REVISION="$(2)"
HEAD_BUILD = $(call build,$(shell git describe --tags --always --dirty),$(shell git rev-parse HEAD))
COMPOSE = ATOM_IMAGE="$(ATOM_IMAGE)" docker compose --profile default

.DEFAULT_GOAL := help
.PHONY: help release latest dev install clean up down logs db run studio test \
	test-atom test-proton test-web proto dist studio-build web-deps

help: ## List the targets
	@awk -F ':.*## ' '/^[a-z-]+:.*## / { printf "  make %-9s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

# Built from the tag's files, whatever is checked out here.
release: ## Build the newest release tag's image and push it to ghcr.io
	scripts/check-release-tag.sh "$(TAG)"
	git archive "$(TAG)" | $(call build,$(RELEASE),$$(git rev-parse "$(TAG)^{commit}")) \
		--no-cache --target release -t "$(IMAGE):$(RELEASE)" -
	docker push "$(IMAGE):$(RELEASE)"

latest: ## Build this checkout's image and push it as :latest
	$(HEAD_BUILD) --target release -t "$(IMAGE):latest" .
	docker push "$(IMAGE):latest"

dev: ## Build this checkout's image as :latest, unoptimized and not pushed
	$(HEAD_BUILD) --target dev -t "$(IMAGE):latest" .

install: studio-build ## Build Proton Studio and its CLI and install them into ~/.local
	proton/install.sh "$(PREFIX)"

clean: ## Remove what the builds made
	cargo clean
	cd proton && cargo clean
	rm -rf proton/dist proton/apps/studio/dist ui/dist docs/.next docs/out docs/dist

up: .env ## Start PostgreSQL and Atom in Docker, on :8080
	scripts/pki-material.sh
	$(COMPOSE) up -d postgres atom
	@port=$$(sed -n 's/^ATOM_HTTP_PORT=//p' .env); echo "Console: http://localhost:$${port:-8080}/console/"

down: ## Stop them
	$(COMPOSE) down

logs: ## Follow Atom's log
	$(COMPOSE) logs -f atom

db: .env ## Start PostgreSQL alone, for cargo run
	$(COMPOSE) up -d postgres

# Beside `make up`, on the same PostgreSQL. Ctrl-C stops both.
run: db web-deps ## Run Atom and its console from source, on :8090 and :3000
	@trap 'kill 0' INT TERM EXIT; \
	LISTEN_ADDR=0.0.0.0:$(HTTP_PORT) ATOM_PUBLIC_BASE_URL=http://localhost:$(HTTP_PORT) cargo run & \
	(cd ui && ATOM_URL=http://127.0.0.1:$(HTTP_PORT) pnpm dev --port $(UI_PORT)) & \
	wait

# Agents started from Studio reach Proton through the `proton` beside it.
studio: web-deps ## Run Studio from source on PROJECT
	pnpm --fail-if-no-match --filter proton-studio-web build
	cd proton && cargo build -p proton-cli
	cd proton && cargo run -p proton-desktop $(if $(FEATURES),--features $(FEATURES)) -- "$(abspath $(PROJECT))"

test: test-atom test-proton test-web ## Run the tests that need no database

test-atom:
	cargo test --locked

test-proton:
	cd proton && cargo test --locked --workspace

test-web: web-deps
	pnpm test

# The Rust bindings are made by each build; this makes the gRPC reference.
proto: ## Lint Atom's protos and regenerate apidocs/grpc-reference.md
	buf lint
	buf generate

dist: studio-build ## Pack Studio's release archive and installers into proton/dist
	FEATURES="$(FEATURES)" proton/dist.sh $(VERSION)

studio-build: web-deps
	pnpm --fail-if-no-match --filter proton-studio-web build
	cd proton && cargo build --release -p proton-cli -p proton-server -p proton-desktop \
		--features proton-server/embed$(if $(FEATURES),$(comma)proton-desktop/$(FEATURES))

web-deps:
	pnpm install --frozen-lockfile

.env:
	cp .env.example .env
	@echo "Made .env for local use: change its secrets before anyone else uses this Atom."

comma := ,
