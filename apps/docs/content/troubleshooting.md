# Troubleshooting

Run server commands from `infra/docker` unless a section says otherwise. Start with:

```sh
docker compose ps
docker compose logs --tail=100 setup convex-backend web
```

Redact logs before sharing them. Never post `.env`, admin keys, passwords, or chat exports.

## Docker is missing or not running

Check `docker info` and `docker compose version`. The installer needs Compose v2.24 or newer. On Windows, use Docker Desktop with Linux containers and PowerShell 7. If a command is not on PATH, restart the shell after installing it.

## Setup fails or sign-in has no methods

Read the setup logs and confirm the backend is healthy. Check owner credentials and public origins in `.env`. The owner password must have at least 16 characters for the installer.

After a configuration-only change:

```sh
docker compose run --rm setup
```

After a source-code change, rebuild the images that contain the code:

```sh
./deploy.sh
```

Re-running setup does not reset the existing owner's password or create another workspace.

## Discovery fails

Open `https://your-host/.well-known/aulora.json`. It should return JSON, not an HTML login page or proxy error. The web container forwards this path to Convex HTTP actions on port 3211. Rebuild `web` and `setup` and verify the backend functions were deployed. If your edge serves a static document instead, check setup's well-known volume. The advertised `convexUrl` must work from the client's network, not just inside Docker.

If setup reports `Permission denied` for `/web-well-known` or `/host/.env`, rebuild the setup image and use the updated Compose configuration. A short root bootstrap prepares output ownership, then drops to the `aulora` user without capabilities before deploying functions or initializing the workspace. Confirm its logs reach `[setup] done`.

A phone's `localhost` refers to the phone. Docker service names are also unavailable outside the Compose network. Use reachable public URLs.

## Workspace stays on the loading screen

Check the discovery document's `convexUrl` and the client's network requests.
The loading screen waits for workspace subscriptions over the Convex WebSocket.
If that origin returns an HTTP error or cannot connect, workspace data will not load.
After about ten seconds the client stops waiting and offers **Try again**, **Use a
different server** and, for a saved server, **Remove this server**.

The shipped web gateway serves the API and WebSocket at the main workspace URL.
Its discovery document advertises `SITE_URL` for those connections. Rebuild
`web` and `setup` to deploy the gateway discovery behavior, then reconnect to
replace a client's previously saved API URL. If you serve discovery directly
from the backend, check that `CONVEX_CLOUD_ORIGIN` matches the domain assigned
to `convex-backend` in Coolify, with container port 3210.

## Sign-in loops or OAuth callback errors

Check that `SITE_URL` matches the browser origin, including scheme and port. Add extra web origins to `TRUSTED_ORIGINS` when appropriate and re-run setup. Keep `/api/auth/*` on the web origin and forward it to Convex's HTTP-actions port 3211.

Register the callback URL used by your configured provider exactly. The backend must be able to reach its configured HTTP-actions/JWKS origin. Check DNS, TLS, forwarded protocol headers, and WebSocket proxy support.

If desktop sign-in gets stuck after Google returns, check both the preflight and POST response for `/api/auth/native/exchange`. Both must include `Access-Control-Allow-Origin` for the app's origin (on Windows, usually `http://tauri.localhost`). A POST can return 200 and consume its single-use code while the webview blocks access to the token because that header is missing. Restart sign-in after fixing the response; refreshing the old Google callback can produce `state_mismatch` because its state was already consumed.

## Uploads fail

Check the per-file and total quotas in Instance admin and the reverse proxy's upload-body limit. Verify MinIO/object-storage health and bucket credentials. The bundled nginx limit is 25 MB; align it with application quotas if changing the maximum.

If encrypted files or messages stop decrypting, restore the correct master key and key version from your secure backup. Do not generate a replacement key and expect old data to recover.

## Voice connects without media

Allow microphone/camera access in the app and OS. Use HTTPS for remote clients. Test another network. Restrictive NAT or firewalls can require a TURN server; configure `AULORA_ICE_SERVERS` in `.env` and re-run setup.

## Background blur or enhanced noise suppression is unavailable

Both run in WebAssembly on your device. They need WebGL 2 (blur) and a current browser or the desktop app. The settings show a message when a feature cannot run, and the call carries on with your plain camera or the browser's standard noise suppression. Voice isolation also needs a one-time download of its model from Hugging Face; if the download fails, check that your network or proxy allows `huggingface.co` and `*.hf.co`, then try again. If Voice isolation could not start, your microphone uses Enhanced or Standard instead. When its files could not load, Aulora retries in the background (and when your connection returns) and switches over without a reload; if it crashed, reload the page to try it again. If the model went missing (for example your browser cleared its storage), the settings offer to download it again. If you host the web app behind your own proxy, its Content-Security-Policy must allow `'wasm-unsafe-eval'` in `script-src` and serve `.wasm` files as `application/wasm`, and its `connect-src` must allow `https://huggingface.co https://*.hf.co` if you want Voice isolation to download; see [proxy/README.md](https://github.com/chark1es/Aulora/blob/main/infra/docker/proxy/README.md).

## Screen shares are choppy or the sharer's connection struggles

A share sent straight to each viewer uses the sharer's upload once per viewer. For regular streaming to many people, ask the administrator to enable the optional streaming server (see [self-hosting](self-hosting.md)), or lower the **Resolution** and **Frame rate** under **Settings → Voice & video** (for example 720p at 15 fps).

## Notifications do not arrive

Check permissions, focus mode, channel mutes, and whether the desktop process is still running. Mobile background delivery requires a correctly configured relay and APNs/FCM credentials for the installed app. Device push is not validated by a simulator build. See the [user guide](user-guide.md).

## Updates are unavailable

Public GitHub release feeds require published assets and an accessible repository. Workspace download/restart controls require the host watcher. A dirty checkout prevents server updates. Follow [updates](updates.md) and inspect watcher logs.

## Before opening an issue

Include the version or commit, platform, deployment method, reproduction steps, expected behavior, actual behavior, and redacted logs. Distinguish browser, desktop, mobile, and server failures. Report security issues privately to [cnguyen@spwnd.dev](mailto:cnguyen@spwnd.dev).

## Collect client debug logs

Open **Your settings → Debug logs** on web or desktop, or **You → Debug logs**
on mobile. Errors and warnings are recorded and listed automatically, newest
first, including failures the app caught and showed as an alert or inline
message. Clear logs, repeat the failing action, then enter the steps and expected
result. Download the JSON report on web/desktop or copy it on mobile.

The buffer keeps the newest 200 errors and warnings, up to 256 KiB, and discards
older entries. Logs stay in memory for the current session and are cleared on
reload or restart, so export before restarting. Nothing is uploaded automatically.
Reports contain timestamps, error stacks when available, client version, and your
reproduction notes. Common secrets are scrubbed, but review the report for private
information before sharing. Native crashes that terminate the app cannot be
recovered from this session buffer.

On web and desktop, right-click an empty area and choose **Debug logs**. This
works on the connect and sign-in screens with no server session. Text fields
keep their normal editing menus. Desktop link and media menus also include
**Debug logs**; app-specific row menus keep their existing actions.

Logs are cleared on successful sign-out, account deletion, and when changing or
removing server profiles. In a browser, Shift+right-click opens the native
browser menu; keyboard context-menu actions also keep the native menu. Mobile
log export currently requires opening settings after sign-in.
