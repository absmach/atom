ARG ATOM_VERSION=dev
ARG ATOM_REVISION=unknown

FROM node:24.15.0-bookworm-slim AS base
ENV NEXT_TELEMETRY_DISABLED=1
WORKDIR /app
RUN corepack enable

FROM base AS deps
# The context is the repository: the console shares packages with Studio.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY ui/package.json ui/
COPY packages/ui/package.json packages/ui/
COPY packages/database/package.json packages/database/
# BuildKit cache for pnpm's content-addressable store lets repeated builds
# skip re-downloading every package tarball when only lockfile hashes match.
RUN --mount=type=cache,target=/pnpm-store,sharing=locked \
    pnpm config set store-dir /pnpm-store \
    && pnpm install --frozen-lockfile

FROM deps AS builder
COPY packages packages
COPY ui ui
# `public/` holds no tracked assets yet, and git cannot carry an empty
# directory, so create it here: the runner stage copies it unconditionally.
RUN mkdir -p ui/public
# The Next build reads .next/cache to reuse compiled webpack modules across
# builds. Mounting a cache there turns incremental builds into seconds.
RUN --mount=type=cache,target=/app/ui/.next/cache,sharing=locked \
    --mount=type=cache,target=/root/.cache,sharing=locked \
    pnpm build

FROM node:24.15.0-bookworm-slim AS runner
ARG ATOM_VERSION
ARG ATOM_REVISION
# Labels only. The UI reads the running build from the backend's `systemStatus`
# field, so a runtime env var here would be a second, unread source of truth.
LABEL org.opencontainers.image.title="Atom UI" \
  org.opencontainers.image.version="${ATOM_VERSION}" \
  org.opencontainers.image.revision="${ATOM_REVISION}"
ENV HOSTNAME=0.0.0.0
ENV NODE_ENV=production
ENV NEXT_TELEMETRY_DISABLED=1
ENV PORT=3000
WORKDIR /app

RUN groupadd --system --gid 1001 nodejs \
  && useradd --system --uid 1001 --gid nodejs nextjs

COPY --from=builder --chown=nextjs:nodejs /app/ui/public ./ui/public
COPY --from=builder --chown=nextjs:nodejs /app/ui/.next/standalone ./
COPY --from=builder --chown=nextjs:nodejs /app/ui/.next/static ./ui/.next/static

USER nextjs
EXPOSE 3000
CMD ["node", "ui/server.js"]
