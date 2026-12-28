# The three images of a 2.0 server. Build with `rust/` as the context:
#   docker build -f rust/deploy/Dockerfile --target server -t aulora-server rust
FROM rust:1.100.0-slim-trixie@sha256:24516ae4487ab804e3db145c93f7240e58e225587ab9b7c62ea31a218727bf67 AS build
# The image has exactly this toolchain, so nothing is downloaded for it.
ENV RUSTUP_TOOLCHAIN=1.100.0
WORKDIR /src
COPY . .
ARG AULORA_VERSION=0.0.0-dev
# Public keys of releases, base64, with commas between them.
ARG AULORA_RELEASE_KEYS=
# `rehearsal` adds a migration, so that CI can test an update that has one.
ARG FEATURES=
# The caches only make a second build on the same machine faster.
RUN --mount=type=cache,target=/src/target --mount=type=cache,target=/usr/local/cargo/registry \
  AULORA_VERSION="$AULORA_VERSION" AULORA_RELEASE_KEYS="$AULORA_RELEASE_KEYS" \
    cargo build --release --locked -p aulora-backend --features "$FEATURES" \
  && cp target/release/aulora /aulora

# No shell, no package manager, and an account without rights.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS server
COPY --from=build /aulora /aulora
COPY crates/ui-gpui/assets/fonts/dmsans-OFL.txt /licenses/dmsans-OFL.txt
USER 65532:65532
EXPOSE 38200
ENTRYPOINT ["/aulora"]

# The same program next to pg_dump and pg_restore of the bundled Postgres.
FROM postgres:17.11@sha256:ff87138949ad9a46f32ff23bd6852b52ce024a13dffe9b4087be98292cdd3b4f AS tools
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /aulora /aulora
COPY crates/ui-gpui/assets/fonts/dmsans-OFL.txt /licenses/dmsans-OFL.txt
RUN install -d -o postgres -g postgres -m 0700 /backup
USER postgres
ENTRYPOINT ["/aulora"]
CMD ["help"]

FROM nginx:1.30.0-alpine@sha256:0272e4604ed93c1792f03695a033a6e8546840f86e0de20a884bb17d2c924883 AS proxy
COPY deploy/proxy/nginx.conf /etc/nginx/nginx.conf
COPY deploy/proxy/files.conf deploy/proxy/fresh.conf deploy/proxy/headers.conf \
  deploy/proxy/legacy.conf deploy/proxy/legacy-host.conf deploy/proxy/page.conf deploy/proxy/server.conf \
  deploy/proxy/site.conf deploy/proxy/tls.conf /etc/nginx/aulora/
# What the web client replaces: these two pages, and its files beside them.
COPY deploy/proxy/index.html deploy/proxy/guest.html /srv/aulora/
COPY deploy/proxy/start.sh deploy/proxy/certificate.sh /
USER 101:101
EXPOSE 8080 8443
ENTRYPOINT ["/start.sh"]
CMD []
