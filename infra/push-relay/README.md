# Aulora push relay

A small, dependency-free Node service that forwards **content-free wakeups** to
APNs, FCM and UnifiedPush. It exists so people who install the official store
builds of Aulora get mobile push, like Mattermost's HPNS.

Status: **implemented for Phase 5**. The HTTP contract, validation, auth, APNs
JWT signing, FCM and UnifiedPush adapters and the Convex routing action are all
in the repo and unit-tested. Contacting real Apple/Google endpoints needs
credentials and a real device, so live delivery still needs device testing.

## Why it has to exist

iOS and stock Android only deliver push through APNs and FCM, whose credentials
belong to the **app builder**, not the self-hoster. The relay holds those
credentials and forwards only opaque `{ serverId, channelId, messageId, kind }` metadata.
That wakeup carries no message content: Aulora encrypts server-side and the app
fetches and decrypts authorized content from its own server, so the relay cannot
read anything it carries. Self-hosters building their own apps can point
`PUSH_RELAY_URL` at their own relay, or disable mobile push entirely.

## Contract

`POST /v1/wake`

```http
Authorization: Bearer <PUSH_RELAY_TOKEN>
Content-Type: application/json

{
  "v": 1 | 2,
  "serverId": "<opaque>",
  "channelId": "<opaque>",
  "messageId": "<opaque>",
  "kind": "message" | "call" | "seen" | "ended",
  "platform": "ios" | "android" | "unifiedpush",
  "token": "<APNs/FCM token, or a UnifiedPush endpoint URL>"
}
```

Responses:

| Status | Body | Meaning |
| --- | --- | --- |
| 202 | `{"accepted":true,"provider":"apns"}` | Provider accepted the wake |
| 400 | `{"error":"bad-request", …}` | Malformed body / unknown platform / extra fields |
| 401 | `{"error":"unauthorized"}` | Missing or wrong bearer token |
| 404/405 | `{"error":"not-found"}` / `method-not-allowed` | Wrong path or method |
| 410 | `{"error":"endpoint-refused", …}` | The relay doesn't send to this UnifiedPush endpoint. The answer never says why |
| 413 | `{"error":"payload-too-large"}` | Body exceeded 8 KiB |
| 502 | `{"error":"delivery-failed","status":…}` | Provider rejected the wake |
| 503 | `{"error":"provider-unavailable"}` | No provider configured for that platform |

`seen` and `ended` need `"v": 2`. They tell an app of 2.0 that something it shows is over, because it
was read elsewhere or a call stopped ringing. The phone shows and plays nothing for them, and the app
asks its server what to take away. **On an iPhone this is a best effort:** Apple may delay or drop them.
A server that gets a 400 for one sends no more of them for a day, so update the relay before or
together with a 2.0 server.

Only the six fields above (plus `v`) are accepted; unknown fields are
rejected, so a caller cannot smuggle a payload through the relay. The
downstream body is rebuilt from the allowlist, never forwarded verbatim.

## Configuration (environment)

The relay itself needs `PUSH_RELAY_TOKEN`; every provider is optional and only
enables when its settings are complete.

| Variable | Purpose |
| --- | --- |
| `PUSH_RELAY_TOKEN` | Shared bearer secret (required) |
| `PUSH_RELAY_PORT` | Listen port (default `8790`) |
| `APNS_KEY_ID`, `APNS_TEAM_ID`, `APNS_TOPIC`, `APNS_KEY_P8` \| `APNS_KEY_PATH`, `APNS_ENVIRONMENT` | iOS via APNs token auth |
| `FCM_PROJECT_ID`, `FCM_SERVICE_ACCOUNT_JSON` or `FCM_SERVICE_ACCOUNT_PATH` | Android via FCM HTTP v1 with automatic OAuth token renewal |
| `FCM_ACCESS_TOKEN` | Short-lived Android token for testing |
| `UNIFIEDPUSH_ENABLED=1` | Accept UnifiedPush endpoints (no Google/Apple) |
| `UNIFIEDPUSH_ALLOWED_HOSTS` | Hosts that may use `http` or a private address, see below |

No credential has a default and none is committed. A service-account path must
exist inside the relay container; inline JSON works without a volume mount.
`PUSH_RELAY_URL` and
`PUSH_RELAY_TOKEN` are also read by the Convex action that routes wakeups.

## Where UnifiedPush wakes may go

A UnifiedPush endpoint is a URL that a member's app registered. So that nobody can point the
relay at its own network, it sends a wake only if

- the URL is `https`, and
- the name resolves to public addresses only. Private, loopback, link-local, multicast and other
  special addresses are refused, in IPv4, IPv6 and IPv4 inside IPv6.

It connects to the addresses it checked, doesn't follow redirects, gives up after 10 seconds and
never reads the answer's body.

**A UnifiedPush server on your home network** needs an entry in `UNIFIEDPUSH_ALLOWED_HOSTS`. Up to
release 1.9.1 it worked without one. List hosts as the endpoint URL names them, separated by commas:

```sh
UNIFIEDPUSH_ALLOWED_HOSTS=ntfy.home.lan:8080,192.168.1.20
```

A listed host may use `http` and private or loopback addresses. Without a port, only 80 and 443
are allowed. Link-local addresses stay refused. Every member can make the relay send a wake to a
listed host, so list only the push server. The relay logs entries it can't read when it starts.

APNs and FCM always use the fixed hosts of Apple and Google.

## Compose profile

The service is **off by default** behind a Compose profile:

```powershell
docker compose --profile push-relay up -d --build
```

Without `PUSH_RELAY_URL`/`PUSH_RELAY_TOKEN` set for the backend, the Convex
`notifications.dispatchMobileForMessage` action no-ops, so ordinary sends never
fail on a deployment without mobile push.

## Development

```powershell
node --test "test/**/*.test.mjs"   # no credentials needed
node src/server.mjs                # start (requires PUSH_RELAY_TOKEN)
```

## Not verifiable without devices

- Real APNs/FCM/UnifiedPush delivery, and APNs token-auth against Apple.
- [All pairs](test/versions.test.mjs) of an old or new server with an old or new relay are tested up to
  what Apple and Google get, and not on a phone.
- Background notifications of 1.x use generic call/message labels. A 2.0 server sends `"v": 2`.
  Android then gets only data, and the app shows what it finds on its own server. On an iPhone
  the generic label stays until the app's extension has replaced it.
