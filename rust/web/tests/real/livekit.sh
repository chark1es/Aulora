#!/usr/bin/env bash
# Starts the LiveKit of a deployment for 21-call.spec.mjs, in a container named web-livekit.
# Its settings are those of the engine's own trial, and it tells the server who comes and goes.
set -euo pipefail
image=livekit/livekit-server:v1.14.1@sha256:d5156d09b1053fd51a11d4cb568031185813044ea6a93a19363705fa270b1b3c
# The address at which the browsers and LiveKit reach each other.
address=$(ip -4 route get 192.0.2.1 | grep -oP 'src \K\S+')
config=$(mktemp -d)/livekit.yaml
sed "s/ADDRESS/$address/" ../call/livekit.yaml > "$config"
cat >> "$config" <<YAML
token_revocation:
  enabled: true
  ttl: 11m10s
webhook:
  api_key: fixture
  urls: ["http://127.0.0.1:38200/v2/calls/livekit"]
YAML
chmod 644 "$config"
# Docker Hub answers with an error now and then.
for wait in 5 20 60 0; do docker pull -q "$image" && break; sleep "$wait"; done
docker run -d --name web-livekit --network host -v "$config:/livekit.yaml:ro" "$image" \
  --config /livekit.yaml --node-ip "$address"
for _ in {1..30}; do
  if curl -fsS http://127.0.0.1:7880/ > /dev/null; then exit 0; fi
  sleep 1
done
docker logs web-livekit 2>&1 | tail -30
echo "LiveKit didn't start" >&2
exit 1
