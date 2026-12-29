#!/usr/bin/env bash
# Postgres and MinIO for the tests, in containers that live for one CI job.
# Expects the AULORA_FILES_* variables of the workflow.
set -euo pipefail

# An outgoing connection of the machine can have any port from 32768 on, unless it is kept free.
if [[ ${CI:-} ]]; then sudo sysctl -qw net.ipv4.ip_local_reserved_ports=55432,55433,59000; fi

# Statistics for some hundreds of test databases outgrow the default
# 64 MB. No test needs the server to survive a power cut, and waiting for
# the disk at each commit takes most of the time.
docker run -d --name files-pg --shm-size=512m \
  -p 127.0.0.1:55433:5432 -e POSTGRES_PASSWORD=fixture \
  postgres:17.12@sha256:00bac32e99d4924150fa2a55aa5ae7ef0cea493b04f9484af55219ca20152a57 \
  -c max_connections=500 -c fsync=off -c full_page_writes=off
docker run -d --name files-s3 -p 127.0.0.1:59000:9000 \
  -e MINIO_ROOT_USER=fixture -e MINIO_ROOT_PASSWORD=fixture-secret --tmpfs /data:mode=1777 \
  sourcemation/minio@sha256:49161f4220ddb9326484ec86f167b61cacb16b7e7cb5293da2ebc0a4bfef6982 \
  server /data
for _ in {1..60}; do
  if docker exec files-pg pg_isready -h 127.0.0.1 -U postgres &&
    curl -fsS "$AULORA_FILES_S3_ENDPOINT/minio/health/ready"; then exit 0; fi
  sleep 1
done
docker logs files-pg
docker logs files-s3
exit 1
