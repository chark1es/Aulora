#!/usr/bin/env bash
# Starts the Postgres that stage.mjs uses, in a container named web-pg.
set -euo pipefail
image=postgres:17.11@sha256:ff87138949ad9a46f32ff23bd6852b52ce024a13dffe9b4087be98292cdd3b4f
# Docker Hub answers with an error now and then.
for wait in 5 20 60 0; do docker pull -q "$image" && break; sleep "$wait"; done
docker run -d --name web-pg -p 127.0.0.1:55432:5432 -e POSTGRES_PASSWORD=fixture "$image"
for _ in {1..30}; do
  if docker exec web-pg pg_isready -h 127.0.0.1 -U postgres; then exit 0; fi
  sleep 1
done
echo "Postgres didn't start" >&2
exit 1
