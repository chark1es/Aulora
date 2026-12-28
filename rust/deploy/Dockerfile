# The three images of a 2.0 server. Build with `rust/` as the context:
#   docker build -f rust/deploy/Dockerfile --target server -t aulora-server rust
FROM rust:1.100.0-slim-trixie@sha256:24516ae4487ab804e3db145c93f7240e58e225587ab9b7c62ea31a218727bf67 AS rust
FROM rust AS build
# The image has exactly this toolchain, so nothing is downloaded for it.
ENV RUSTUP_TOOLCHAIN=1.100.0
WORKDIR /src
COPY . .
ARG AULORA_VERSION=0.0.0-dev
# Public keys of releases, base64, with commas between them.
ARG AULORA_RELEASE_KEYS=
# `rehearsal` adds a migration, so that CI can test an update that has one.
ARG FEATURES=
# The caches only make a second build on the same machine faster. Cargo goes by the time of a
# file and not by its content, so after a build of other sources it would take what those made
# for these. Our own files are therefore new each time, and only the packages of others are kept.
RUN --mount=type=cache,target=/src/target --mount=type=cache,target=/usr/local/cargo/registry \
  find . -path ./target -prune -o -type f -exec touch {} + \
  && AULORA_VERSION="$AULORA_VERSION" AULORA_RELEASE_KEYS="$AULORA_RELEASE_KEYS" \
    cargo build --release --locked -p aulora-backend --features "$FEATURES" \
  && cp target/release/aulora /aulora

# PDFium draws pages for the web and phones, in a process that can reach nothing. The version
# and both checksums are those of pdf-pages/fetch.sh and pdf-pages/pdfium.sha256.
FROM scratch AS pdfium-amd64
ADD --checksum=sha256:c6574db9540041abed514ec5ab51a764a281b9c36bee764b81397ac39ead63a8 \
  https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8230/pdfium-linux-x64.tgz /pdfium.tgz
FROM scratch AS pdfium-arm64
ADD --checksum=sha256:2aa7b6864f8640a3d529ccbb9658c57c43a95eb311e0e6eafcf663dd44ae5842 \
  https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8230/pdfium-linux-arm64.tgz /pdfium.tgz
FROM pdfium-${TARGETARCH} AS pdfium-archive
FROM rust AS pdfium
COPY --from=pdfium-archive /pdfium.tgz /pdfium.tgz
RUN mkdir /pdfium && tar -xzf /pdfium.tgz -C /pdfium --no-same-owner \
  && install -Dm 0644 /pdfium/lib/libpdfium.so /out/usr/lib/aulora/libpdfium.so \
  && mkdir -p /out/licenses && cp -R /pdfium/licenses /out/licenses/pdfium \
  && cp /pdfium/LICENSE /out/licenses/pdfium/LICENSE && chmod -R a+rX /out

# No shell, no package manager, and an account without rights.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS server
COPY --from=build /aulora /aulora
COPY --from=pdfium /out/ /
COPY crates/ui-gpui/assets/fonts/dmsans-OFL.txt /licenses/dmsans-OFL.txt
COPY deploy/licenses/server.txt /licenses/packages.txt
USER 65532:65532
EXPOSE 38200
ENTRYPOINT ["/aulora"]

# pg_dump and pg_restore of the bundled Postgres, and the few libraries that they need.
FROM postgres:17.11@sha256:ff87138949ad9a46f32ff23bd6852b52ce024a13dffe9b4087be98292cdd3b4f AS postgres
COPY deploy/tools/collect.sh /collect.sh
RUN --mount=from=server,source=/var/lib/dpkg/status.d,target=/server /collect.sh

# The server's image with them. It has no shell either.
FROM server AS tools
COPY --from=postgres /out/ /
COPY deploy/licenses/tools.txt /licenses/packages.txt
# The server's folder is closed to this user, who has always owned the backups.
WORKDIR /
USER 999:999
# A library that is missing or too old ends the build here.
RUN ["/usr/bin/pg_dump", "--version"]
RUN ["/usr/bin/pg_restore", "--version"]
ENTRYPOINT ["/aulora"]
CMD ["help"]

FROM nginx:1.30.0-alpine-slim@sha256:2fb5d772cea6ef1a8dab525df1b9485289eee167d26af9613fce27a12c060caa AS proxy
COPY deploy/proxy/nginx.conf /etc/nginx/nginx.conf
COPY deploy/proxy/files.conf deploy/proxy/fresh.conf deploy/proxy/headers.conf \
  deploy/proxy/legacy.conf deploy/proxy/legacy-host.conf deploy/proxy/page.conf deploy/proxy/server.conf \
  deploy/proxy/site.conf deploy/proxy/tls.conf /etc/nginx/aulora/
# What the web client replaces: these two pages, and its files beside them.
COPY deploy/proxy/index.html deploy/proxy/guest.html /srv/aulora/
COPY deploy/proxy/start.sh deploy/proxy/certificate.sh /
COPY deploy/licenses/proxy.txt /licenses/packages.txt
# Alpine's packages come without the texts of their licences.
COPY --from=build /usr/share/common-licenses/ /licenses/common/
USER 101:101
EXPOSE 8080 8443
ENTRYPOINT ["/start.sh"]
CMD []
