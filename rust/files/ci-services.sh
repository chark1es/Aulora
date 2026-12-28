#!/usr/bin/env bash
# Postgres and MinIO for the tests, in containers that live for one CI job.
# Expects the AULORA_FILES_* variables of the workflow.
set -euo pipefail

# Statistics for some hundreds of test databases outgrow the default
# 64 MB. No test needs the server to survive a power cut, and waiting for
# the disk at each commit takes most of the time.
docker run -d --name files-pg --shm-size=512m \
  -p 127.0.0.1:55433:5432 -e POSTGRES_PASSWORD=fixture \
  postgres:17.11@sha256:ff87138949ad9a46f32ff23bd6852b52ce024a13dffe9b4087be98292cdd3b4f \
  -c max_connections=500 -c fsync=off -c full_page_writes=off
docker run -d --name files-s3 -p 127.0.0.1:59000:9000 \
  -e MINIO_ROOT_USER=fixture -e MINIO_ROOT_PASSWORD=fixture-secret --tmpfs /data:mode=1777 \
  sourcemation/minio@sha256:538065d2dd0ef360fe3f22f25d2384e6bae9075b6d2603cb5587193bd73e6276 \
  server /data
for _ in {1..60}; do
  if docker exec files-pg pg_isready -h 127.0.0.1 -U postgres &&
    curl -fsS "$AULORA_FILES_S3_ENDPOINT/minio/health/ready"; then exit 0; fi
  sleep 1
done
docker logs files-pg
docker logs files-s3
exit 1
