#!/usr/bin/env bash
# Starts the Postgres that stage.mjs uses, in a container named web-pg.
set -euo pipefail
# An outgoing connection of the machine can have any port from 32768 on, unless it is kept free.
if [[ ${CI:-} ]]; then sudo sysctl -qw net.ipv4.ip_local_reserved_ports=55432,55433,59000; fi
image=postgres:17.12@sha256:00bac32e99d4924150fa2a55aa5ae7ef0cea493b04f9484af55219ca20152a57
# Docker Hub answers with an error now and then.
for wait in 5 20 60 0; do docker pull -q "$image" && break; sleep "$wait"; done
docker run -d --name web-pg -p 127.0.0.1:55432:5432 -e POSTGRES_PASSWORD=fixture "$image"
for _ in {1..30}; do
  if docker exec web-pg pg_isready -h 127.0.0.1 -U postgres; then exit 0; fi
  sleep 1
done
echo "Postgres didn't start" >&2
exit 1
