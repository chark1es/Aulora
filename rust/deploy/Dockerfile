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

# The web client. No processor is in what it makes, so it runs on that of the machine that
# builds. A release makes it once, and gives it to the images of both processors in place of
# the stage `web` (--build-context web=<folder>). The tools are those of rust-web.yml.
FROM scratch AS bindgen-amd64
ADD --checksum=sha256:98086fb6ceb07d67906c476c7d1ea86fa1a0c6b8ccf5d1023acdaf7088fec862 \
  https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.131/wasm-bindgen-0.2.131-x86_64-unknown-linux-musl.tar.gz /bindgen.tgz
FROM scratch AS bindgen-arm64
ADD --checksum=sha256:7fee020e871fe4dc66dbda572e7a12f3d7d8178e026f7f287802d0c44daf5b42 \
  https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.131/wasm-bindgen-0.2.131-aarch64-unknown-linux-musl.tar.gz /bindgen.tgz
FROM bindgen-${BUILDARCH} AS bindgen
FROM --platform=$BUILDPLATFORM rust:1.100.0-slim-trixie@sha256:24516ae4487ab804e3db145c93f7240e58e225587ab9b7c62ea31a218727bf67 AS web-build
ENV RUSTUP_TOOLCHAIN=1.100.0
# ring compiles C for the browser, and Python writes the licences. Debian as it was on the
# day that this image was made of it, so that the same compiler comes each time.
RUN sed -i 's|^URIs: http://deb.debian.org/\(debian[a-z-]*\)$|URIs: http://snapshot.debian.org/archive/\1/20261123T000000Z|' \
    /etc/apt/sources.list.d/debian.sources \
  && grep -c '^URIs: http://snapshot.debian.org/archive/debian' /etc/apt/sources.list.d/debian.sources | grep -qx 2 \
  && apt-get -o Acquire::Check-Valid-Until=false -o Acquire::Retries=5 update \
  && apt-get -o Acquire::Retries=5 install -y --no-install-recommends clang llvm python3 \
  && rustup target add wasm32-unknown-unknown
COPY --from=bindgen /bindgen.tgz /bindgen.tgz
# It cuts the client into parts, and brings its own lock file.
ADD --checksum=sha256:0d301082e27eb836f18aae1d1c643f5aded266d2ba746ab51e4b396cadade9ff \
  https://static.crates.io/crates/wasm_split_cli_support/wasm_split_cli_support-0.2.5.crate /split.crate
RUN mkdir /tools \
  && tar -xzf /bindgen.tgz -C /tools --strip-components=1 --no-same-owner \
  && tar -xzf /split.crate -C /tmp --no-same-owner \
  && cargo install --locked --features build-binary --root /usr/local --path /tmp/wasm_split_cli_support-0.2.5 \
  && install -m 0755 /tools/wasm-bindgen /usr/local/bin/wasm-bindgen
WORKDIR /src
COPY . .
ENV CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar
RUN cd web && ./build.sh aulora-web web parts \
  && TARGETS=wasm32-unknown-unknown VERSION=web python3 -B ../deploy/release/release.py crates aulora-web /licences

# The size and the parts are checked as in rust-web.yml, and Node's Brotli is what the sizes
# are measured with.
FROM --platform=$BUILDPLATFORM node:22.23.4-trixie-slim@sha256:be1e2a3dc2c4fd68cdfadad2a696a280e0d2749098bee509230174d72fb768c6 AS web-files
COPY --from=web-build /src/web/dist/web /client
COPY --from=web-build /licences/aulora-web-licenses.txt /licences.txt
COPY web/tests/parts.mjs web/tests/budget.mjs deploy/web/pack.mjs /
RUN node /parts.mjs /client && node /budget.mjs /client && node /pack.mjs /client /licences.txt /out \
  && chmod -R a+rX /out
FROM scratch AS web
COPY --from=web-files /out/ /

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
COPY deploy/proxy/assets.conf deploy/proxy/files.conf deploy/proxy/fresh.conf deploy/proxy/headers.conf \
  deploy/proxy/legacy.conf deploy/proxy/legacy-host.conf deploy/proxy/page.conf deploy/proxy/server.conf \
  deploy/proxy/site.conf deploy/proxy/tls.conf /etc/nginx/aulora/
COPY --from=web / /
COPY deploy/proxy/start.sh deploy/proxy/certificate.sh /
COPY deploy/licenses/proxy.txt /licenses/packages.txt
# Alpine's packages come without the texts of their licences.
COPY --from=build /usr/share/common-licenses/ /licenses/common/
# For the files of the versions before. A new volume belongs to whoever owns this.
RUN install -d -o 101 -g 101 /kept
USER 101:101
EXPOSE 8080 8443
ENTRYPOINT ["/start.sh"]
CMD []
