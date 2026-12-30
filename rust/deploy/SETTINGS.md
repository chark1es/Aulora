# Settings

<!-- Written by `aulora settings` from rust/crates/operator/src/settings.rs. -->

They live in the `.env` file next to `compose.yaml`. After a change run `docker compose up -d` there. It starts again exactly what needs the change, and `docker compose restart` doesn't. `auloractl check` names what still runs without it.

🔒 marks a secret. Aulora never shows or logs one.

## Workspace and first owner

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_SITE_URL` | required | The public address, such as `https://team.example.com`, without a path. It must be https, except for localhost. |
| `WORKSPACE_NAME` | Aulora | The workspace's name when `OWNER_EMAIL` claims it. An owner can change it later. |
| `OWNER_EMAIL` |  | The first owner. The installer also sends the test mail there. |
| `OWNER_NAME` | the workspace's name | The first owner's name. |
| `OWNER_PASSWORD` 🔒 |  | Creates the first owner without a setup token. The installer removes it once the account exists. |
| `SETUP_TOKEN` 🔒 |  | A fixed setup token of at least 16 characters. Without it, `aulora setup-token` makes one that works for a day. |

## Addresses and TLS

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_HTTP_BIND` | 127.0.0.1:8080 | Where the proxy takes plain HTTP. The installer sets `0.0.0.0:80` if the proxy has the certificate. |
| `AULORA_HTTPS_BIND` | 127.0.0.1:8443 | Where the proxy takes HTTPS. It answers only if `AULORA_TLS` is `on`. |
| `AULORA_TLS` | off | `on` if the bundled proxy has the certificate, `off` if another proxy in front of it has. |
| `AULORA_TLS_DIR` | an empty volume | A folder with `tls.crt` and `tls.key`. After a renewal run `auloractl reload-certificate`. |
| `AULORA_OUTER_PROXIES` |  | Addresses or CIDR ranges of proxies in front of the bundled one, as the bundled one sees them. Only these may say who a visitor is. |
| `AULORA_PROXY_ADDRESS` | 172.31.238.2 | The bundled proxy's own address. The server believes it, so nothing else may have it. |
| `AULORA_FRONT_SUBNET` | 172.31.238.0/28 | The network between proxy and server. Change it together with the two settings around it if it collides with yours. |
| `AULORA_FRONT_RANGE` | 172.31.238.8/29 | Where the other containers in that network get their addresses. It must not contain the proxy's. |
| `AULORA_MAX_UPLOAD` | 100m | The largest request that the proxy lets through. It doesn't limit files, because they arrive in parts of 4 MiB. Keep it above 8m. |
| `AULORA_LEGACY_HOSTS` |  | Host names that 1.x had for its API, with spaces between them, but never the one of `AULORA_SITE_URL`. They only tell old apps to update. Keep their DNS and certificates through 2.x. |
| `AULORA_LEGACY_ORIGIN` |  | The address of the old Convex API, such as `https://convex.example.com`, as 1.x advertised it. Leave it empty on a new installation. |

## Mail

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_EMAIL_FROM` | required | The sender, such as `Aulora <aulora@example.com>`. |
| `SMTP_HOST` | required without Resend | The relay's host name. |
| `SMTP_PORT` | 587, or 465 for `implicit` | The relay's port. |
| `SMTP_TLS` | starttls | `starttls`, `implicit` or `none`. With `none` no password is allowed. |
| `SMTP_USER` |  | The relay's user name. |
| `SMTP_PASSWORD` 🔒 |  | The relay's password. |
| `RESEND_API_KEY` 🔒 |  | Sends through Resend and not SMTP. |
| `AULORA_EMAIL_PROVIDER` | whichever is set | `smtp` or `resend`, if both are set. |

## Sign-in

| Setting | Default | What it does |
| --- | --- | --- |
| `AUTH_LOCAL_ENABLED` | true | Whether people can sign in with a password. |
| `AUTH_LOCAL_SIGNUP` | true | Whether people can register with a password. Invitations and allowed domains still decide who may join. |
| `AUTH_MIN_PASSWORD_LENGTH` | the server's own | The shortest password for new accounts. |
| `AUTH_RATE_LIMIT_MAX` | 120 | Sign-in requests in a minute from one address. |
| `AULORA_ALLOW_UI_ENV_OVERRIDES` | true | `false` stops owners from replacing the settings of this section in the app. |
| `GITHUB_CLIENT_ID` |  | Sign-in with GitHub. |
| `GITHUB_CLIENT_SECRET` 🔒 |  | Sign-in with GitHub. |
| `GOOGLE_CLIENT_ID` |  | Sign-in with Google. |
| `GOOGLE_CLIENT_SECRET` 🔒 |  | Sign-in with Google. |
| `MICROSOFT_CLIENT_ID` |  | Sign-in with Microsoft. |
| `MICROSOFT_CLIENT_SECRET` 🔒 |  | Sign-in with Microsoft. |
| `MICROSOFT_TENANT_ID` | any tenant | Limits sign-in with Microsoft to one tenant. |
| `APPLE_CLIENT_ID` |  | Sign-in with Apple. |
| `APPLE_CLIENT_SECRET` 🔒 |  | Sign-in with Apple. |
| `OIDC_DISPLAY_NAME` | SSO | What the button of your own provider says. |
| `OIDC_ISSUER` |  | The issuer of your own OpenID Connect provider. |
| `OIDC_DISCOVERY_URL` | from the issuer | Its discovery document, if it isn't in the usual place. |
| `OIDC_CLIENT_ID` |  | The client ID there. |
| `OIDC_CLIENT_SECRET` 🔒 |  | The client secret there. |
| `OIDC_SCOPES` | openid profile email | What to ask for. |
| `OIDC_TRUST_EMAIL` | false | `true` if your provider's addresses are always verified. |
| `OIDC_GROUP_CLAIM` |  | The claim that lists someone's groups. |
| `OIDC_GROUP_ROLE_MAP` |  | Which group gets which role, as a JSON object. |

## Chat

| Setting | Default | What it does |
| --- | --- | --- |
| `SEND_RATE_LIMIT` | 30 | How many messages somebody can send in a burst. |
| `SEND_RATE_WINDOW_MS` | 10000 | In how many milliseconds that many can be sent again. |

## Encryption keys

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_EKM_PROVIDER` | local | Who holds the root key: `local`, `vault`, `aws-kms`, `gcp-kms` or `http`. |
| `AULORA_ENCRYPTION_KEY` 🔒 | generated | The root key of `local`: 32 bytes in base64. **Without it no backup can be read.** Keep a copy away from this machine. |
| `INSTANCE_SECRET` 🔒 |  | Only for a server from 1.x that had no `AULORA_ENCRYPTION_KEY`: its root key. **Without it no backup can be read.** |
| `AULORA_ENCRYPTION_KEY_VERSION` | 1 | Which version new data is sealed with. Raise it for a new key and keep the old one below. |
| `AULORA_RETIRED_KEYS` 🔒 |  | Older versions: a JSON object from version to the settings that differ for it. |
| `AULORA_EKM_KEY_ID` | aulora-kek | The key's name in the manager. |
| `AULORA_KEK_WRAPPED` 🔒 |  | The root key as the manager sealed it. |
| `VAULT_ADDR` |  | Vault's address. The bundled one is `http://vault:8200`. |
| `VAULT_TOKEN` 🔒 |  | A token that may only decrypt with this one key. |
| `VAULT_TRANSIT_MOUNT` | transit | Where Vault's transit engine is mounted. |
| `VAULT_NAMESPACE` |  | Vault's namespace. |
| `AWS_REGION` |  | The region of AWS KMS. |
| `AWS_ACCESS_KEY_ID` 🔒 |  | An AWS account that may only decrypt with this one key. |
| `AWS_SECRET_ACCESS_KEY` 🔒 |  | Its secret. |
| `AWS_SESSION_TOKEN` 🔒 |  | For temporary AWS credentials. |
| `AWS_KMS_KEY_ID` |  | The key in AWS KMS. |
| `GCP_KMS_KEY_NAME` |  | The key in Google Cloud KMS. |
| `EKM_PROXY_URL` |  | Your own key service, for `http`. |
| `EKM_PROXY_TOKEN` 🔒 |  | The token for it, or an access token for Google Cloud KMS. |

## Database

| Setting | Default | What it does |
| --- | --- | --- |
| `POSTGRES_PASSWORD` 🔒 | generated | The bundled Postgres's administrator. Only the setup and operator containers get it. After a change run `auloractl install`, because Postgres itself reads it only once. |
| `AULORA_DB_OWNER_PASSWORD` 🔒 | generated | The role that owns the tables and migrates them. The server never gets it. |
| `AULORA_DB_SERVER_PASSWORD` 🔒 | generated | The role that serves. It can't change tables or the guard of second factors. |
| `AULORA_DB_BACKUP_PASSWORD` 🔒 | generated | The role that reads everything for backups. |
| `DATABASE_URL` 🔒 | the bundled Postgres | The serving role's address, for a Postgres of your own. |
| `AULORA_MIGRATION_DATABASE_URL` 🔒 | the bundled Postgres | The owning role's address, for a Postgres of your own. |
| `AULORA_BACKUP_DATABASE_URL` 🔒 | the bundled Postgres | The backup role's address, for a Postgres of your own. It needs `pg_read_all_data`. |
| `AULORA_ADMIN_DATABASE_URL` 🔒 | the bundled Postgres | A role that may create roles and databases. Set it to nothing if you made them yourself. A restore needs it. |

## File storage

| Setting | Default | What it does |
| --- | --- | --- |
| `S3_ENDPOINT_URL` | the bundled MinIO | Any store that speaks S3. |
| `S3_BUCKET` | aulora | The bucket for uploaded files. |
| `S3_REGION` | us-east-1 | The bucket's region. |
| `S3_ACCESS_KEY` | aulora | The account there. The bundled MinIO takes it as its own. |
| `S3_SECRET_KEY` 🔒 | generated | Its secret. |
| `FILE_RETENTION_DAYS` |  | For how many days replaced versions of a file keep their content, at least 30. Without it they stay. A version that somebody brings back in Google Drive can go together with the older one that has the same content. |
| `UPLOAD_MAX_BYTES` | 26214400 | The largest upload, until an owner saves a limit in the app. |
| `UPLOAD_RATE_LIMIT` | 300 | How many uploads somebody can begin in a burst. If only the next one is set, 30. |
| `UPLOAD_RATE_WINDOW_MS` | 30000 | In how many milliseconds that many can begin again. If only the one before is set, 60000. |
| `DOCUMENT_MEMORY_MB` | half of the machine's | Memory for reading and changing documents and for drawing pages of PDFs, all together, from 128 to 2048. A PDF whose pages are drawn takes 256 and twice its size. |
| `DOCUMENT_SECONDS` | 30 | How long reading or changing one document may take. |
| `DOCUMENT_WORKER` | the server itself | The program that reads documents. Only for tests and special builds. |
| `PDF_PREVIEWS` | true | `false` draws no pages of a PDF for the web and phones. They then offer to save the file. |
| `PDFIUM_LIBRARY` | the one in the image | PDFium, which draws pages for the web and phones. Without the file no pages are drawn. |

## Calls

| Setting | Default | What it does |
| --- | --- | --- |
| `LIVEKIT_URL` | the site's `/livekit` | Where apps reach LiveKit, as `wss://`. |
| `LIVEKIT_API_URL` |  | Where the server reaches LiveKit. The bundled one is `http://livekit:7880`. Without it calls are off. |
| `LIVEKIT_API_KEY` |  | The name of the key that both share. |
| `LIVEKIT_API_SECRET` 🔒 | generated with calls | The key that both share. |
| `AULORA_CALL_ALONE_TIMEOUT_SECONDS` | 300 | How long someone may be alone in a call before it ends for them, from 60 to 86400. |
| `LIVEKIT_VIDEO_CODECS` | mime: video/vp8, mime: video/vp9, mime: video/av1 | The codecs for cameras and shares, as LiveKit's configuration names them. Every camera uses VP8, so it comes first. Not every app can show H.264, so it isn't there. `auloractl install --set LIVEKIT_VIDEO_CODECS=vp8,vp9` writes this form itself. |
| `NODE_IP` | found by the installer | The one IPv4 address that apps send sound and pictures to. From there, 7881/tcp and 7882/udp have to lead to this machine. Behind a router or the NAT of a cloud it is the public address, and in a private network this machine's own. The relay then lets packets through to a private one, and to no other private address. The installer sets it where it can tell without asking anyone outside. Without it and without `LIVEKIT_STUN_SERVERS` there are no calls. |
| `LIVEKIT_STUN_SERVERS` |  | STUN servers for calls, such as `stun.example.com:3478`, with commas between them. By default there is none, so nobody outside is asked. If you name one, every app in a call asks it for its own address. Without `NODE_IP`, LiveKit asks it too: behind NAT it then finds the public address, and in a private network the wrong one. Whoever runs the server learns these addresses. |
| `TURN_URLS` |  | Relays for networks that block direct media, with commas between them, such as `turn:team.example.com:3478`. The installer adds `turns:` on port 5349, over TLS, if the server has its own certificate. |
| `TURN_SECRET` 🔒 | generated with a relay | The secret that server and relay share. |
| `TURN_TTL_SECONDS` | 3600 | How long the relay accepts one sign-in. |
| `TURN_REALM` | aulora | The relay's realm. |

## Meetings

| Setting | Default | What it does |
| --- | --- | --- |
| `TRANSCRIBER_TOKEN` 🔒 |  | The secret that the server shares with the transcriber. Without it there are no transcripts. `auloractl transcriber on` makes one. On Coolify, setting it is what turns the transcriber on. |
| `TRANSCRIBER_URL` | http://transcriber:8787 | Where the server reaches the transcriber. Set it only for one of your own. |
| `TRANSCRIBER_MEMORY_LIMIT` | 2g | How much memory the transcriber may use. Its model takes up to 1.5 GB. |
| `TRANSCRIBER_CPUS` | 2 | How many processors it may use. Docker refuses more than the machine has. |
| `TRANSCRIBER_THREADS` | chosen by itself | How many threads work on one piece of sound. |
| `TRANSCRIBER_MAX_STREAMS` | 32 | How many voices it takes at the same time. |
| `SUMMARY_ALLOWED_HOSTS` |  | Hosts in the own network that may write summaries of meetings, as `host` or `host:port` with commas between them. Without a port only 80 and 443. A model on this machine is `host.docker.internal:11434`, for example, and has to listen for more than this machine. |

## Push notifications

| Setting | Default | What it does |
| --- | --- | --- |
| `VAPID_PUBLIC_KEY` | generated | By this key browsers know the server. Keep the pair from 1.x, and never change it: everyone's browser notifications would end. |
| `VAPID_PRIVATE_KEY` 🔒 | generated | Its private half. |
| `VAPID_SUBJECT` | the public address | Whom push services can ask about this server, as `https://` or `mailto:`. |
| `DEVICE_RETENTION_DAYS` | 180 | After how many days without use a device gets no more notifications. 0 keeps every device. |
| `UNIFIEDPUSH_ENABLED` | true | Whether this server wakes phones without Apple and Google through UnifiedPush. It asks the push server that each phone names, and needs no push relay for that. `false` turns it off. |
| `UNIFIEDPUSH_ALLOWED_HOSTS` |  | UnifiedPush servers in the own network that phones may use, as `host` or `host:port` with commas between them. Every other one has to be at a public https address. |
| `PUSH_RELAY_URL` |  | The relay that wakes phones through Apple and Google. It never sees content. Without one, these phones get no notifications while they sleep. `auloractl push-relay on` starts the bundled one and sets this. |
| `PUSH_RELAY_TOKEN` 🔒 |  | The token for it. |
| `PUSH_RELAY_ENABLED` | true | `false` wakes no phones, although a relay is set up. |
| `AULORA_SERVER_ID` | the public address | The name of this server in a wake. Phones learn it from the server. |
| `AULORA_PUSH_RELAY` |  | Only on Coolify: `1` starts the bundled push relay. Set `PUSH_RELAY_URL` to `http://push-relay:8790` and a `PUSH_RELAY_TOKEN` too. |
| `APNS_KEY_ID` |  | For the bundled relay: Apple's name of the key that wakes iPhones. Only who published the app has such a key. |
| `APNS_TEAM_ID` |  | The team at Apple that it belongs to. |
| `APNS_KEY_P8` 🔒 |  | The key itself: the whole text of the .p8 file, with `\n` for each new line. |
| `APNS_TOPIC` | dev.spwnd.aulora | The bundle ID of the app. |
| `APNS_ENVIRONMENT` | production | `sandbox` for apps that were installed from Xcode. |
| `FCM_PROJECT_ID` |  | For the bundled relay: the project at Google that wakes Android phones. |
| `FCM_SERVICE_ACCOUNT_JSON` 🔒 |  | The whole text of the file with its service account. |
| `PUSH_RELAY_MEMORY_LIMIT` | 256m | How much memory the bundled relay may use. |
| `PUSH_RELAY_CPUS` | 1 | How many processors it may use. Docker refuses more than the machine has. |

## Connected accounts

| Setting | Default | What it does |
| --- | --- | --- |
| `GITHUB_APP_CLIENT_ID` |  | A GitHub App of your own. Without it, an owner can register one in the app. It isn't the one for signing in. |
| `GITHUB_APP_CLIENT_SECRET` 🔒 |  | Its secret. |
| `GITHUB_APP_SLUG` |  | Its name in GitHub's addresses. It shows people where to install the app. |
| `GITHUB_APP_WEBHOOK_SECRET` 🔒 |  | The secret of its webhook. Without it the server asks GitHub every 15 minutes. |
| `GOOGLE_CALENDAR_CLIENT_ID` |  | Connecting Google Calendar. |
| `GOOGLE_CALENDAR_CLIENT_SECRET` 🔒 |  | Connecting Google Calendar. |
| `GOOGLE_CALENDAR_PUSH` | on | `off` if Google can't reach this server. It then reads calendars every 10 minutes. |
| `GOOGLE_DRIVE_CLIENT_ID` |  | Connecting Google Drive. It needs a Google Cloud project of its own. |
| `GOOGLE_DRIVE_CLIENT_SECRET` 🔒 |  | Connecting Google Drive. |

## Bots

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_HOSTED_BOTS` | false | `true` lets a bot runner use this server, together with the token below. The runner isn't part of this deployment. |
| `BOT_RUNNER_TOKEN` 🔒 |  | The token that the runner shows. |

## Backups

| Setting | Default | What it does |
| --- | --- | --- |
| `BACKUP_ENABLED` | true | Whether a backup is made every night. Owners can ask for one in either case. |
| `BACKUP_HOUR_UTC` | 3 | The hour of the nightly backup, in UTC. |
| `BACKUP_RETENTION` | 7 | How many whole backups to keep, here and off site. The last one of each day counts for itself, so with 7 there can be up to 13. Each has a dump of the database of its own, and stored files are there only once. `auloractl check` says how much they take. |
| `BACKUP_PATH` | a Docker volume | A folder for backups. User 999 must be able to write there. |
| `BACKUP_SEPARATE_DISK` | false | `true` if `BACKUP_PATH` is on another disk than Docker's data. It silences the warning. |
| `BACKUP_S3_ENDPOINT_URL` |  | An S3 store somewhere else, for a second copy of each backup. Never the bucket with the uploaded files. |
| `BACKUP_BUCKET` | aulora-backups | The bucket there. |
| `BACKUP_S3_REGION` | us-east-1 | The bucket's region. |
| `BACKUP_S3_ACCESS_KEY` 🔒 |  | The account there. |
| `BACKUP_S3_SECRET_KEY` 🔒 |  | Its secret. |

## Versions and updates

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_VERSION` | set by the installer | The version that is installed. |
| `AULORA_SERVER_IMAGE` | set by the installer | The server's image, by digest. |
| `AULORA_TOOLS_IMAGE` | set by the installer | The image for setup, backups and restores, by digest. |
| `AULORA_PROXY_IMAGE` | set by the installer | The proxy's image, by digest. |
| `AULORA_SPEECH_IMAGE` | set by the installer | The transcriber's image, by digest. Another one has to speak the same protocol, and stays when you update. On Coolify each update sets ours again. |
| `AULORA_PUSH_IMAGE` | set by the installer | The push relay's image, by digest. Another one stays when you update. On Coolify each update sets ours again. |
| `COMPOSE_PROJECT_NAME` | aulora | The name of the containers and volumes. Another name is another installation. |
| `COMPOSE_PROFILES` |  | Optional services: `calls`, `turn`, `transcriber`, `push-relay` and `vault`, with commas between them. |
| `AULORA_AUTO_UPDATE` | false | `true` downloads new versions by itself. Installing one always waits for an owner. |
| `AULORA_UPDATE_INTERVAL_SECONDS` | 21600 | How often `auloractl watch` looks for a new version. |
| `AULORA_UPDATE_CHANNEL` | stable | `beta` offers previews of the next version too. They can have faults. After going back to `stable`, the server stays on its preview until a finished version is newer. |
| `AULORA_UPDATE_MANIFEST_URL` | the newest release | Where signed releases are announced, whatever the channel. The signature is at the same address with `.sig`. |
| `AULORA_RELEASE_PUBLIC_KEY` | built in | Trusts your own releases and no others. |
| `AULORA_MIN_CLIENT_VERSION` | 2.0.0 | Older apps must update before they can enter. |
| `AULORA_RECOMMENDED_CLIENT_VERSION` |  | Older apps are asked to update. |
| `AULORA_UPDATE_PROVIDER` | the host | `coolify` if Coolify deploys this server. |
| `AULORA_COOLIFY_URL` |  | Coolify's address. |
| `AULORA_COOLIFY_APPLICATION_UUID` |  | This server's application there. |
| `AULORA_COOLIFY_API_TOKEN` 🔒 |  | A token that may change and deploy it. |

## Memory and processor

| Setting | Default | What it does |
| --- | --- | --- |
| `POSTGRES_MEMORY_LIMIT` | 1g | Memory for this service, such as `512m` or `2g`. `0` sets no limit. Postgres. Its buffers take 128 MB, and each connection some. |
| `POSTGRES_CPUS` | 0 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `MINIO_MEMORY_LIMIT` | 1g | Memory for this service, such as `512m` or `2g`. `0` sets no limit. The file storage. |
| `MINIO_CPUS` | 0 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `AULORA_SERVER_MEMORY_LIMIT` | 2g | Memory for this service, such as `512m` or `2g`. `0` sets no limit. The server. Reading documents gets half of its memory. Give it `4g` if people often work on files of 100 MB at the same time. |
| `AULORA_SERVER_CPUS` | 0 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `AULORA_PROXY_MEMORY_LIMIT` | 256m | Memory for this service, such as `512m` or `2g`. `0` sets no limit. The proxy, and the service that copies its certificate. |
| `AULORA_PROXY_CPUS` | 1 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `BACKUP_MEMORY_LIMIT` | 512m | Memory for this service, such as `512m` or `2g`. `0` sets no limit. The backups. |
| `BACKUP_CPUS` | 1 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `AULORA_OPERATOR_MEMORY_LIMIT` | 2g | Memory for this service, such as `512m` or `2g`. `0` sets no limit. `setup`, and single commands such as a restore or the import from 1.x. |
| `AULORA_OPERATOR_CPUS` | 0 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `LIVEKIT_MEMORY_LIMIT` | 1g | Memory for this service, such as `512m` or `2g`. `0` sets no limit. LiveKit. |
| `LIVEKIT_CPUS` | 0 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `TURN_MEMORY_LIMIT` | 256m | Memory for this service, such as `512m` or `2g`. `0` sets no limit. The call relay. |
| `TURN_CPUS` | 1 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |
| `VAULT_MEMORY_LIMIT` | 512m | Memory for this service, such as `512m` or `2g`. `0` sets no limit. The bundled Vault. |
| `VAULT_CPUS` | 1 | Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has. |

## Commercial license

| Setting | Default | What it does |
| --- | --- | --- |
| `AULORA_LICENSE_SERVER_URL` | the Aulora licensing server | Who checks a commercial license key and takes its monthly reports. It must be https. |
| `AULORA_LICENSE_PUBLIC_KEY` | built in | The public key that it signs its answers with, as PEM with `\n` for each line break. |

## Moving from 1.x

| Setting | Default | What it does |
| --- | --- | --- |
| `BETTER_AUTH_SECRET` 🔒 |  | The old server's. It opens the second factors for the import. Remove it after the move. |
| `AUDIT_LOG_RETENTION_DAYS` |  | For how many days the imported workspace keeps its audit log. 1.x kept it for 180 without this. |
| `AULORA_OPEN_REHEARSAL` |  | `1` starts a server on a rehearsal of the move, to look at it. It runs no jobs and reaches nobody. |
