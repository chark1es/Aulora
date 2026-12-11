## Aulora 1.9.0

### Calls

- Calls between people on different networks connect more reliably:
  - When a TURN relay is configured, web, desktop and guest calls use public
    STUN as well as the relay. Before, they used the relay alone.
  - The mobile apps now fetch and refresh TURN credentials too.
- Rejoining a call from the same device after a crash, reload or killed app
  starts a fresh connection. Before, the rejoined person and the others could
  stay connected but hear nothing.
- An optional **Voice isolation** noise suppression level runs the Hush model
  (DeepFilterNet3) on the device. Pick it in Settings → Voice & video →
  Noise suppression, which downloads the 8.6 MB model once. If it can't run,
  calls fall back to Enhanced, then to the browser's own suppression.
- Screen sharing is much smoother. It defaults to 1080p at 60 fps, and
  Settings → Voice & video has **Resolution** (720p to 4K) and **Frame rate**
  (15, 30 or 60 fps) controls. They replace the old quality preset; saved
  presets carry over.
- The desktop call popout no longer shows a black picture in voice-only calls
  or when a channel camera is on.
- Raising output volume above 100% no longer fails when a participant's audio
  arrives late.

### Chat

- Threads, pins and members share one side panel, and opening one closes the
  others. On tablets and phones the panel overlays the conversation and closes
  on Escape.
- On phones, settings, admin, Threads and the addons open from the list.
- Ctrl+K also opens views such as Threads, Kanban, Notes, Scheduled calls,
  Transcripts and the settings pages.
- The chat interface is quieter:
  - direct-message rows take one line,
  - low-contrast role colors fall back to normal text,
  - the mention row tint is gone.

### Self-hosting

- **Coolify** now runs the coturn TURN relay as part of the Aulora stack. Its
  shared secret is generated and passed to the backend automatically.
- The bundled coturn starts again on coturn 4.18, which exits on the removed
  `--no-cli` and `--no-dtls` options.
- The relay refuses private, loopback, link-local and carrier-grade NAT peers,
  and relays UDP only.

### Upgrade notes

- No data migration, discovery API change or minimum-client increase is
  required. Discovery API version remains **1**. Older clients keep working;
  older mobile builds still don't fetch TURN credentials.
- Coolify deployments set their Branch field to `v1.9.0`.
- **Coolify ports:** the stack now publishes `3478/udp`, `3478/tcp` and the
  relay range `49160-49200/udp`. Allow them in the server's firewall.
- **Coolify TURN:** clients use the relay once `TURN_URLS` is set on the
  resource. Point it at an address that isn't behind a CDN proxy such as
  Cloudflare, for example
  `turn:203.0.113.10:3478?transport=udp,turn:203.0.113.10:3478?transport=tcp`.
- **Existing secret:** a `TURN_SECRET` already set on the resource still takes
  precedence over the generated one.
- **Separate coturn:** stop a coturn that runs separately on the same host
  before deploying, because the ports clash.
- Compose installs: the relay range is UDP only. The `turn` profile works
  again on coturn 4.18.
- **Voice isolation and CSP:** the model downloads from Hugging Face.
  Deployments with their own Content-Security-Policy must add
  `https://huggingface.co https://*.hf.co` to `connect-src` to offer it; see
  `infra/docker/proxy/README.md`.
