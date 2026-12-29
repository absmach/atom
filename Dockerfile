ARG ATOM_VERSION=dev
ARG ATOM_REVISION=unknown

# The console, a static app: the same files whatever machine the image is for.
FROM --platform=$BUILDPLATFORM node:24.15.0-bookworm-slim AS console
WORKDIR /app
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY ui/package.json ui/
COPY packages/access/package.json packages/access/
COPY packages/canvas/package.json packages/canvas/
COPY packages/database/package.json packages/database/
COPY packages/records/package.json packages/records/
COPY packages/ui/package.json packages/ui/
# A member of the workspace too: the lockfile names it.
COPY proton/apps/studio/package.json proton/apps/studio/
RUN --mount=type=cache,target=/pnpm-store,sharing=locked \
    pnpm config set store-dir /pnpm-store \
    && pnpm install --frozen-lockfile
COPY packages packages
COPY ui ui
RUN pnpm build

# The version of rust-toolchain.toml: CI compares them.
FROM rust:1.100.1-alpine AS base
# BuildKit apk cache lets repeated builds skip re-downloading the toolchain
# packages when the tag hasn't rolled forward. `--no-cache` is dropped so
# apk actually writes to /etc/apk/cache, which is the cache mount target.
RUN --mount=type=cache,target=/etc/apk/cache,sharing=locked \
    apk add build-base cmake musl-dev openssl-dev perl pkgconfig protobuf-dev
ARG CARGO_BUILD_JOBS=2
ENV CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS} CARGO_INCREMENTAL=0
WORKDIR /app
# Build the dependencies alone first: the manifests, an empty main, and the
# generated gRPC bindings (atom-proto and its protos, which rarely change), so
# this layer stays cached until one of them does.
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY proto proto
COPY crates/atom-proto crates/atom-proto
COPY crates/atom-core/Cargo.toml crates/atom-core/
COPY crates/atom-storage/Cargo.toml crates/atom-storage/
COPY crates/atom-callout/Cargo.toml crates/atom-callout/
COPY crates/atom-platform/Cargo.toml crates/atom-platform/
COPY crates/atom-domain/Cargo.toml crates/atom-domain/
COPY crates/atom-pki/Cargo.toml crates/atom-pki/
COPY crates/atom-files/Cargo.toml crates/atom-files/
COPY crates/atom-broker/Cargo.toml crates/atom-broker/
COPY crates/atom-api/Cargo.toml crates/atom-api/
COPY crates/atom-app/Cargo.toml crates/atom-app/
COPY crates/atom-js/Cargo.toml crates/atom-js/
# proton-core and proton-script are Proton's, in its own workspace under
# proton/: their manifests inherit from Proton's Cargo.toml, the only other file
# cargo reads there.
COPY proton/Cargo.toml proton/
COPY proton/crates/proton-core/Cargo.toml proton/crates/proton-core/
COPY proton/crates/proton-script/Cargo.toml proton/crates/proton-script/
COPY crates/atom/Cargo.toml crates/atom/
RUN for lib in atom-core atom-storage atom-callout atom-platform atom-domain \
        atom-pki atom-files atom-broker atom-api atom-app atom-js; do \
        mkdir crates/$lib/src && touch crates/$lib/src/lib.rs; \
    done \
    && for lib in proton-core proton-script; do \
        mkdir proton/crates/$lib/src && touch proton/crates/$lib/src/lib.rs; \
    done \
    && mkdir crates/atom/src && echo "fn main() {}" > crates/atom/src/main.rs

FROM base AS deps-release
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo build --release \
    && rm -rf crates/atom/src && find crates proton/crates -path '*/src/lib.rs' -empty -delete

FROM base AS deps-dev
ENV CARGO_INCREMENTAL=1
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo build \
    && rm -rf crates/atom/src && find crates proton/crates -path '*/src/lib.rs' -empty -delete

FROM deps-release AS builder-release
ARG ATOM_VERSION
ARG ATOM_REVISION
ENV ATOM_BUILD_VERSION=${ATOM_VERSION}
ENV ATOM_BUILD_REVISION=${ATOM_REVISION}
COPY . .
# BuildKit cache mounts survive across `docker build` invocations, so
# incremental Rust rebuilds land in seconds after the first build. A new one
# begins with the dependencies built above: empty, it would hide them, and a
# clean machine would build each of them twice.
# The mount shadows /app/target during RUN, so copy the binary out of the
# cache into a stable path the runner stage can COPY --from=.
RUN --mount=type=cache,target=/app/target,from=deps-release,source=/app/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    touch crates/atom/src/main.rs crates/*/src/lib.rs proton/crates/proton-core/src/lib.rs proton/crates/proton-script/src/lib.rs \
    && cargo build --release \
    && cp target/release/atom-server /usr/local/bin/atom-server

FROM deps-dev AS builder-dev
ARG ATOM_VERSION
ARG ATOM_REVISION
ENV ATOM_BUILD_VERSION=${ATOM_VERSION}
ENV ATOM_BUILD_REVISION=${ATOM_REVISION}
COPY . .
RUN --mount=type=cache,target=/app/target,from=deps-dev,source=/app/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    touch crates/atom/src/main.rs crates/*/src/lib.rs proton/crates/proton-core/src/lib.rs proton/crates/proton-script/src/lib.rs \
    && cargo build \
    && cp target/debug/atom-server /usr/local/bin/atom-server

FROM alpine:3.24 AS release
ARG ATOM_VERSION
ARG ATOM_REVISION
LABEL org.opencontainers.image.title="Atom" \
    org.opencontainers.image.version="${ATOM_VERSION}" \
    org.opencontainers.image.revision="${ATOM_REVISION}"
# No runtime ENV for these: the binary has them compiled in via build.rs, so an
# env var here could disagree with what the process actually reports.
RUN --mount=type=cache,target=/etc/apk/cache,sharing=locked \
    apk add ca-certificates libgcc \
    && addgroup -S -g 1000 atom \
    && adduser -S -u 1000 -G atom atom
WORKDIR /app
COPY --from=builder-release /usr/local/bin/atom-server /usr/local/bin/atom-server
COPY migrations ./migrations
COPY email-templates ./email-templates
COPY --from=console /app/ui/dist ./console
# An empty ATOM_UI_DIR serves the API alone.
ENV ATOM_UI_DIR=/app/console
# /app/data is the atom-owned place for state a deployment mounts a volume on,
# such as `ATOM_STORAGE_LOCAL_PATH=/app/data/files`: an empty named volume
# copies the ownership of the directory it is mounted on, so it must exist in
# the image. Bind mounts and Kubernetes volumes keep their own ownership.
RUN mkdir -p /app/data && chown -R atom:atom /app /usr/local/bin/atom-server
USER atom
EXPOSE 8080 8081
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD wget -q -O /dev/null http://127.0.0.1:8080/health/ready || exit 1
CMD ["atom-server"]

FROM alpine:3.24 AS dev
ARG ATOM_VERSION
ARG ATOM_REVISION
LABEL org.opencontainers.image.title="Atom" \
    org.opencontainers.image.version="${ATOM_VERSION}" \
    org.opencontainers.image.revision="${ATOM_REVISION}"
# No runtime ENV for these: the binary has them compiled in via build.rs, so an
# env var here could disagree with what the process actually reports.
RUN --mount=type=cache,target=/etc/apk/cache,sharing=locked \
    apk add ca-certificates libgcc \
    && addgroup -S -g 1000 atom \
    && adduser -S -u 1000 -G atom atom
WORKDIR /app
COPY --from=builder-dev /usr/local/bin/atom-server /usr/local/bin/atom-server
COPY migrations ./migrations
COPY email-templates ./email-templates
COPY --from=console /app/ui/dist ./console
# An empty ATOM_UI_DIR serves the API alone.
ENV ATOM_UI_DIR=/app/console
# /app/data is the atom-owned place for state a deployment mounts a volume on,
# such as `ATOM_STORAGE_LOCAL_PATH=/app/data/files`: an empty named volume
# copies the ownership of the directory it is mounted on, so it must exist in
# the image. Bind mounts and Kubernetes volumes keep their own ownership.
RUN mkdir -p /app/data && chown -R atom:atom /app /usr/local/bin/atom-server
USER atom
EXPOSE 8080 8081
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD wget -q -O /dev/null http://127.0.0.1:8080/health/ready || exit 1
CMD ["atom-server"]
