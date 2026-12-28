# The images of a 2.0 server. Build with `rust/` as the context:
#   docker build -f rust/deploy/Dockerfile --target server -t aulora-server rust
# `push` and `speech` also need the programs in `infra/`: --build-context infra=infra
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
# and the checksums are those of pdf-pages/fetch.sh and pdf-pages/pdfium.sha256.
FROM scratch AS pdfium-amd64
ADD --checksum=sha256:c6574db9540041abed514ec5ab51a764a281b9c36bee764b81397ac39ead63a8 \
  https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8230/pdfium-linux-x64.tgz /pdfium.tgz
FROM scratch AS pdfium-arm64
ADD --checksum=sha256:2aa7b6864f8640a3d529ccbb9658c57c43a95eb311e0e6eafcf663dd44ae5842 \
  https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8230/pdfium-linux-arm64.tgz /pdfium.tgz
FROM pdfium-${TARGETARCH} AS pdfium-archive
FROM rust AS pdfium
COPY --from=pdfium-archive /pdfium.tgz /pdfium.tgz
# For Chinese, Japanese and Korean whose own font isn't in a PDF.
ADD --checksum=sha256:56d3edfb377a8bc3c4b77f4476405c770173c0e31221ad7c77d0a8e1f3039a3e \
  https://raw.githubusercontent.com/aosp-mirror/platform_frameworks_base/5fdb80059e6cb1ffb3590ac3415c9072c1a8b17c/data/fonts/DroidSansFallback.ttf /DroidSansFallback.ttf
COPY pdf-pages/DroidSansFallback-NOTICE.txt /DroidSansFallback-NOTICE.txt
# For Greek, Cyrillic and Hebrew.
ADD --checksum=sha256:7191c669bf38899f73a2094ed00f7b800553364f90e2637010a69c0e268f25d0 \
  https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz /liberation.tgz
# Parts of PDFium whose licence isn't in the archive, or not in full.
COPY pdf-pages/OpenJPEG-LICENSE.txt pdf-pages/libcxx-LICENSE.txt pdf-pages/libcxxabi-LICENSE.txt /pdfium-licenses/
RUN mkdir /pdfium && tar -xzf /pdfium.tgz -C /pdfium --no-same-owner \
  && install -Dm 0644 /DroidSansFallback.ttf /out/usr/lib/aulora/DroidSansFallback.ttf \
  && install -Dm 0644 /DroidSansFallback-NOTICE.txt /out/licenses/DroidSansFallback-NOTICE.txt \
  && mkdir /liberation && tar -xzf /liberation.tgz -C /liberation --strip-components=1 --no-same-owner \
  && install -Dm 0644 /liberation/LiberationSans-Regular.ttf /out/usr/lib/aulora/LiberationSans-Regular.ttf \
  && install -Dm 0644 /liberation/LICENSE /out/licenses/LiberationSans-LICENSE.txt \
  && install -Dm 0644 /pdfium/lib/libpdfium.so /out/usr/lib/aulora/libpdfium.so \
  && mkdir -p /out/licenses && cp -R /pdfium/licenses /out/licenses/pdfium \
  && cp /pdfium-licenses/* /out/licenses/pdfium/ \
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

# The parts are checked as in rust-web.yml. Its job `size` decides about the size, and here a
# part that is too large is only named. Node's Brotli is what the sizes are measured with.
FROM --platform=$BUILDPLATFORM node:22.23.4-trixie-slim@sha256:be1e2a3dc2c4fd68cdfadad2a696a280e0d2749098bee509230174d72fb768c6 AS web-files
COPY --from=web-build /src/web/dist/web /client
COPY --from=web-build /licences/aulora-web-licenses.txt /licences.txt
COPY web/tests/parts.mjs web/tests/budget.mjs deploy/web/pack.mjs /
RUN node /parts.mjs /client && node /budget.mjs /client --warn && node /pack.mjs /client /licences.txt /out \
  && chmod -R a+rX /out
FROM scratch AS web
COPY --from=web-files /out/ /

# What each image contains of a system: every package with its version, its licence and the place
# of its source, and our offer to send the source. The build stops if a licence that has to be
# given along isn't there. Whoever adds a package to an image does it in its stage `-base`, so
# that it is on the list.
FROM python:3.12.16-slim@sha256:df5f432ededef71dda688441d1e57f631b2427541ac6cce5cf65da41745d3f76 AS python
FROM python AS packages
COPY deploy/release/sources.py /
COPY deploy/licenses/alpine /alpine
COPY deploy/licenses/source-offer.txt /out/
RUN mkdir /out/common && cd /usr/share/common-licenses \
  && cp -L GPL-1 GPL-2 GPL-3 LGPL-2 LGPL-2.1 LGPL-3 Apache-2.0 MPL-2.0 /out/common/ && chmod -R a+rX /out

# No shell, no package manager, and an account without rights.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS server-base
FROM packages AS server-list
RUN --mount=type=bind,from=server-base,target=/image python3 -B /sources.py aulora-server /image /alpine /out
FROM scratch AS server-packages
COPY --from=server-list /out/ /
FROM server-base AS server
COPY --from=server-packages / /licenses/system/
COPY --from=build /aulora /aulora
COPY --from=pdfium /out/ /
COPY crates/ui-gpui/assets/fonts/dmsans-OFL.txt /licenses/dmsans-OFL.txt
USER 65532:65532
EXPOSE 38200
ENTRYPOINT ["/aulora"]

# The same program next to pg_dump and pg_restore of the bundled Postgres.
FROM postgres:17.12@sha256:00bac32e99d4924150fa2a55aa5ae7ef0cea493b04f9484af55219ca20152a57 AS tools-base
FROM packages AS tools-list
RUN --mount=type=bind,from=tools-base,target=/image python3 -B /sources.py aulora-tools /image /alpine /out
FROM scratch AS tools-packages
COPY --from=tools-list /out/ /
FROM tools-base AS tools
COPY --from=tools-packages / /licenses/system/
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /aulora /aulora
COPY crates/ui-gpui/assets/fonts/dmsans-OFL.txt /licenses/dmsans-OFL.txt
RUN install -d -o postgres -g postgres -m 0700 /backup
USER postgres
ENTRYPOINT ["/aulora"]
CMD ["help"]

FROM nginx:1.30.9-alpine@sha256:83cc137be6094da4a311e2882a048eb15d463ff06250f4c05dd611d27468bdce AS proxy-base
FROM packages AS proxy-list
RUN --mount=type=bind,from=proxy-base,target=/image python3 -B /sources.py aulora-proxy /image /alpine /out
FROM scratch AS proxy-packages
COPY --from=proxy-list /out/ /
FROM proxy-base AS proxy
COPY --from=proxy-packages / /licenses/system/
COPY deploy/proxy/nginx.conf /etc/nginx/nginx.conf
COPY deploy/proxy/assets.conf deploy/proxy/files.conf deploy/proxy/fresh.conf deploy/proxy/headers.conf \
  deploy/proxy/legacy.conf deploy/proxy/legacy-host.conf deploy/proxy/page.conf deploy/proxy/server.conf \
  deploy/proxy/site.conf deploy/proxy/tls.conf /etc/nginx/aulora/
COPY --from=web / /
COPY deploy/proxy/start.sh deploy/proxy/certificate.sh /
# For the files of the versions before. A new volume belongs to whoever owns this.
RUN install -d -o 101 -g 101 /kept
USER 101:101
EXPOSE 8080 8443
ENTRYPOINT ["/start.sh"]
CMD []

# Wakes phones through Apple and Google. It has no package but Node, and writes nothing.
FROM node:22.24.0-alpine@sha256:83d923b3c7447fd998cbada9d918d67f64efc7375a104f4ce681f0e8cd496400 AS push-base
FROM packages AS push-list
RUN --mount=type=bind,from=push-base,target=/image python3 -B /sources.py aulora-push /image /alpine /out
FROM scratch AS push-packages
COPY --from=push-list /out/ /
FROM push-base AS push
COPY --from=push-packages / /licenses/system/
WORKDIR /app
COPY --from=infra push-relay/package.json ./
COPY --from=infra push-relay/src ./src
ENV NODE_ENV=production PUSH_RELAY_PORT=8790
USER node
EXPOSE 8790
CMD ["node", "src/server.mjs"]

# Turns voices into text. The model isn't in it: an owner downloads that into a volume. FastAPI
# can send measurements away if a variable names a place, and here it never does.
FROM python AS speech-base
ENV PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1 PIP_NO_CACHE_DIR=1 \
  OTEL_SDK_DISABLED=true MODELS_DIR=/models HF_HOME=/models/hf-cache XDG_CACHE_HOME=/models/hf-cache
RUN groupadd --system --gid 10002 transcriber \
  && useradd --system --uid 10002 --gid transcriber --home-dir /home/transcriber --create-home transcriber \
  && mkdir -p /app /models/hf-cache && chown -R transcriber:transcriber /app /models /home/transcriber
WORKDIR /app
# Every package with its checksum. pip takes no other, and runs no program of theirs to build one.
COPY deploy/speech-requirements.txt ./requirements.txt
# The build fails here, and not the first download of a model, if these can't be loaded.
RUN pip install --no-cache-dir --require-hashes --only-binary :all: -r requirements.txt \
  && pip check && python -c "import onnx_asr, huggingface_hub, numpy"
FROM packages AS speech-list
RUN --mount=type=bind,from=speech-base,target=/image python3 -B /sources.py aulora-speech /image /alpine /out
FROM scratch AS speech-packages
COPY --from=speech-list /out/ /
FROM speech-base AS speech
COPY --from=speech-packages / /licenses/system/
COPY --from=infra --chown=transcriber:transcriber transcriber/app ./app
# The program was written for an older FastAPI. If it doesn't fit this one, the build says so.
RUN python -c "import app.main"
USER transcriber
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/health', timeout=3)"]
CMD ["uvicorn", "app.main:app", "--host", "0.0.0.0", "--port", "8787"]
