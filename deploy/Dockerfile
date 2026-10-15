# syntax=docker/dockerfile:1
#
# Everything the event's server runs, built from the repository root by
# deploy/docker-compose.yml. Two images come out:
#
#   api  the Rust server
#   web  Caddy with the admin panel built in: HTTPS, the panel, and /v1
#        passed on to the API

# -------------------------------------------------------------------- api

FROM rust:1.98.1-bookworm AS server-build
WORKDIR /src
# rust-toolchain.toml also asks for the Android targets, which the server
# does not need; naming the toolchain here skips downloading them.
ENV RUSTUP_TOOLCHAIN=1.98.1
COPY . .
RUN cargo build --release --locked --manifest-path crates/server/Cargo.toml --bin pm-server

FROM debian:bookworm-slim AS api
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=server-build /src/crates/server/target/release/pm-server /usr/local/bin/pm-server
# Not root: the server needs no rights on the machine.
USER 10001
ENV BIND_ADDR=0.0.0.0:8080
EXPOSE 8080
CMD ["pm-server"]

# ------------------------------------------------------------------ panel

FROM node:22-bookworm-slim AS panel-build
WORKDIR /src/apps/web
COPY apps/web/package.json apps/web/package-lock.json ./
RUN npm ci
COPY apps/web/ ./
# Type check, the codec test against Rust, then the build. No VITE_API_URL:
# served by Caddy, the panel calls the address it was loaded from.
RUN npm run build

FROM caddy:2.10-alpine AS web
COPY deploy/Caddyfile /etc/caddy/Caddyfile
COPY --from=panel-build /src/apps/web/dist /srv/panel
