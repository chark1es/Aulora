//! Every setting of a deployment. The installer, the reference in
//! `rust/deploy/SETTINGS.md` and the tests of the Compose files read this list.
use std::fmt::Write;

/// Who receives a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Server,
    Proxy,
    /// The backup service.
    Backup,
    /// The one-shot containers that act as the database's owner.
    Owner,
    LiveKit,
    Turn,
    Transcriber,
    PushRelay,
    Postgres,
    Storage,
    /// Compose itself, or `auloractl`.
    Host,
}

#[derive(Clone, Copy, Debug)]
pub struct Setting {
    pub name: &'static str,
    pub group: &'static str,
    /// Never shown, logged or repeated in a message.
    pub secret: bool,
    pub default: &'static str,
    pub help: &'static str,
    pub to: &'static [To],
}

const fn set(
    group: &'static str,
    name: &'static str,
    default: &'static str,
    to: &'static [To],
    help: &'static str,
) -> Setting {
    Setting {
        name,
        group,
        secret: false,
        default,
        help,
        to,
    }
}
const fn secret(
    group: &'static str,
    name: &'static str,
    default: &'static str,
    to: &'static [To],
    help: &'static str,
) -> Setting {
    Setting {
        name,
        group,
        secret: true,
        default,
        help,
        to,
    }
}

const SERVER: &[To] = &[To::Server];
const KEYS: &[To] = &[To::Server, To::Owner];
const FILES: &[To] = &[To::Server, To::Owner, To::Backup];
const EVERYWHERE: &[To] = &[To::Server, To::Owner, To::Backup, To::Proxy];
const SAVES: &[To] = &[To::Backup, To::Owner];
const NIGHTS: &[To] = &[To::Server, To::Backup, To::Owner];
/// The import from 1.x compares how people signed in there and will here, the key
/// that browsers know, and whether summaries can still be written.
const PEOPLE: &[To] = &[To::Server, To::Owner];
const HOST: &[To] = &[To::Host];
const PHONES: &[To] = &[To::PushRelay];

pub(crate) const WORKSPACE: &str = "Workspace and first owner";
pub(crate) const NETWORK: &str = "Addresses and TLS";
pub(crate) const MAIL: &str = "Mail";
pub(crate) const SIGN_IN: &str = "Sign-in";
pub(crate) const CHAT: &str = "Chat";
pub(crate) const MOVE: &str = "Moving from 1.x";
pub(crate) const ENCRYPTION: &str = "Encryption keys";
const DATABASE: &str = "Database";
pub(crate) const OBJECTS: &str = "File storage";
pub(crate) const CALLS: &str = "Calls";
const MEETINGS: &str = "Meetings";
pub(crate) const PUSH: &str = "Push notifications";
pub(crate) const CONNECTED: &str = "Connected accounts";
const BOTS: &str = "Bots";
const BACKUPS: &str = "Backups";
const UPDATES: &str = "Versions and updates";
const LIMITS: &str = "Memory and processor";
pub(crate) const LICENSE: &str = "Commercial license";

/// What the installer makes up if it isn't set.
const MADE: &str = "generated";

pub const SETTINGS: &[Setting] = &[
    set(
        WORKSPACE,
        "AULORA_SITE_URL",
        "required",
        EVERYWHERE,
        "The public address, such as `https://team.example.com`, without a path. It must be https, except for localhost.",
    ),
    set(
        WORKSPACE,
        "WORKSPACE_NAME",
        "Aulora",
        SERVER,
        "The workspace's name when `OWNER_EMAIL` claims it. An owner can change it later.",
    ),
    set(
        WORKSPACE,
        "OWNER_EMAIL",
        "",
        SERVER,
        "The first owner. The installer also sends the test mail there.",
    ),
    set(
        WORKSPACE,
        "OWNER_NAME",
        "the workspace's name",
        SERVER,
        "The first owner's name.",
    ),
    secret(
        WORKSPACE,
        "OWNER_PASSWORD",
        "",
        SERVER,
        "Creates the first owner without a setup token. The installer removes it once the account exists.",
    ),
    secret(
        WORKSPACE,
        "SETUP_TOKEN",
        "",
        SERVER,
        "A fixed setup token of at least 16 characters. Without it, `aulora setup-token` makes one that works for a day.",
    ),
    set(
        NETWORK,
        "AULORA_HTTP_BIND",
        "127.0.0.1:8080",
        HOST,
        "Where the proxy takes plain HTTP. The installer sets `0.0.0.0:80` if the proxy has the certificate.",
    ),
    set(
        NETWORK,
        "AULORA_HTTPS_BIND",
        "127.0.0.1:8443",
        HOST,
        "Where the proxy takes HTTPS. It answers only if `AULORA_TLS` is `on`.",
    ),
    set(
        NETWORK,
        "AULORA_TLS",
        "off",
        &[To::Proxy, To::Turn],
        "`on` if the bundled proxy has the certificate, `off` if another proxy in front of it has.",
    ),
    set(
        NETWORK,
        "AULORA_TLS_DIR",
        "an empty volume",
        HOST,
        "A folder with `tls.crt` and `tls.key`. After a renewal run `auloractl reload-certificate`.",
    ),
    set(
        NETWORK,
        "AULORA_OUTER_PROXIES",
        "",
        SERVER,
        "Addresses or CIDR ranges of proxies in front of the bundled one, as the bundled one sees them. Only these may say who a visitor is.",
    ),
    set(
        NETWORK,
        "AULORA_PROXY_ADDRESS",
        "172.31.238.2",
        SERVER,
        "The bundled proxy's own address. The server believes it, so nothing else may have it.",
    ),
    set(
        NETWORK,
        "AULORA_FRONT_SUBNET",
        "172.31.238.0/28",
        HOST,
        "The network between proxy and server. Change it together with the two settings around it if it collides with yours.",
    ),
    set(
        NETWORK,
        "AULORA_FRONT_RANGE",
        "172.31.238.8/29",
        HOST,
        "Where the other containers in that network get their addresses. It must not contain the proxy's.",
    ),
    set(
        NETWORK,
        "AULORA_MAX_UPLOAD",
        "100m",
        &[To::Proxy, To::Server],
        "The largest request that the proxy lets through. It doesn't limit files, because they arrive in parts of 4 MiB. Keep it above 8m.",
    ),
    set(
        NETWORK,
        "AULORA_LEGACY_HOSTS",
        "",
        &[To::Proxy],
        "Host names that 1.x had for its API, with spaces between them, but never the one of `AULORA_SITE_URL`. They only tell old apps to update. Keep their DNS and certificates through 2.x.",
    ),
    set(
        NETWORK,
        "AULORA_LEGACY_ORIGIN",
        "",
        SERVER,
        "The address of the old Convex API, such as `https://convex.example.com`, as 1.x advertised it. Leave it empty on a new installation.",
    ),
    set(
        MAIL,
        "AULORA_EMAIL_FROM",
        "required",
        SERVER,
        "The sender, such as `Aulora <aulora@example.com>`.",
    ),
    set(
        MAIL,
        "SMTP_HOST",
        "required without Resend",
        SERVER,
        "The relay's host name.",
    ),
    set(
        MAIL,
        "SMTP_PORT",
        "587, or 465 for `implicit`",
        SERVER,
        "The relay's port.",
    ),
    set(
        MAIL,
        "SMTP_TLS",
        "starttls",
        SERVER,
        "`starttls`, `implicit` or `none`. With `none` no password is allowed.",
    ),
    set(MAIL, "SMTP_USER", "", SERVER, "The relay's user name."),
    secret(MAIL, "SMTP_PASSWORD", "", SERVER, "The relay's password."),
    secret(
        MAIL,
        "RESEND_API_KEY",
        "",
        SERVER,
        "Sends through Resend and not SMTP.",
    ),
    set(
        MAIL,
        "AULORA_EMAIL_PROVIDER",
        "whichever is set",
        SERVER,
        "`smtp` or `resend`, if both are set.",
    ),
    set(
        SIGN_IN,
        "AUTH_LOCAL_ENABLED",
        "true",
        PEOPLE,
        "Whether people can sign in with a password.",
    ),
    set(
        SIGN_IN,
        "AUTH_LOCAL_SIGNUP",
        "true",
        PEOPLE,
        "Whether people can register with a password. Invitations and allowed domains still decide who may join.",
    ),
    set(
        SIGN_IN,
        "AUTH_MIN_PASSWORD_LENGTH",
        "the server's own",
        PEOPLE,
        "The shortest password for new accounts.",
    ),
    set(
        SIGN_IN,
        "AUTH_RATE_LIMIT_MAX",
        "120",
        PEOPLE,
        "Sign-in requests in a minute from one address.",
    ),
    set(
        SIGN_IN,
        "AULORA_ALLOW_UI_ENV_OVERRIDES",
        "true",
        PEOPLE,
        "`false` stops owners from replacing the settings of this section in the app.",
    ),
    set(
        SIGN_IN,
        "GITHUB_CLIENT_ID",
        "",
        PEOPLE,
        "Sign-in with GitHub.",
    ),
    secret(
        SIGN_IN,
        "GITHUB_CLIENT_SECRET",
        "",
        PEOPLE,
        "Sign-in with GitHub.",
    ),
    set(
        SIGN_IN,
        "GOOGLE_CLIENT_ID",
        "",
        PEOPLE,
        "Sign-in with Google.",
    ),
    secret(
        SIGN_IN,
        "GOOGLE_CLIENT_SECRET",
        "",
        PEOPLE,
        "Sign-in with Google.",
    ),
    set(
        SIGN_IN,
        "MICROSOFT_CLIENT_ID",
        "",
        PEOPLE,
        "Sign-in with Microsoft.",
    ),
    secret(
        SIGN_IN,
        "MICROSOFT_CLIENT_SECRET",
        "",
        PEOPLE,
        "Sign-in with Microsoft.",
    ),
    set(
        SIGN_IN,
        "MICROSOFT_TENANT_ID",
        "any tenant",
        PEOPLE,
        "Limits sign-in with Microsoft to one tenant.",
    ),
    set(
        SIGN_IN,
        "APPLE_CLIENT_ID",
        "",
        PEOPLE,
        "Sign-in with Apple.",
    ),
    secret(
        SIGN_IN,
        "APPLE_CLIENT_SECRET",
        "",
        PEOPLE,
        "Sign-in with Apple.",
    ),
    set(
        SIGN_IN,
        "OIDC_DISPLAY_NAME",
        "SSO",
        PEOPLE,
        "What the button of your own provider says.",
    ),
    set(
        SIGN_IN,
        "OIDC_ISSUER",
        "",
        PEOPLE,
        "The issuer of your own OpenID Connect provider.",
    ),
    set(
        SIGN_IN,
        "OIDC_DISCOVERY_URL",
        "from the issuer",
        PEOPLE,
        "Its discovery document, if it isn't in the usual place.",
    ),
    set(
        SIGN_IN,
        "OIDC_CLIENT_ID",
        "",
        PEOPLE,
        "The client ID there.",
    ),
    secret(
        SIGN_IN,
        "OIDC_CLIENT_SECRET",
        "",
        PEOPLE,
        "The client secret there.",
    ),
    set(
        SIGN_IN,
        "OIDC_SCOPES",
        "openid profile email",
        PEOPLE,
        "What to ask for.",
    ),
    set(
        SIGN_IN,
        "OIDC_TRUST_EMAIL",
        "false",
        PEOPLE,
        "`true` if your provider's addresses are always verified.",
    ),
    set(
        SIGN_IN,
        "OIDC_GROUP_CLAIM",
        "",
        PEOPLE,
        "The claim that lists someone's groups.",
    ),
    set(
        SIGN_IN,
        "OIDC_GROUP_ROLE_MAP",
        "",
        PEOPLE,
        "Which group gets which role, as a JSON object.",
    ),
    set(
        CHAT,
        "SEND_RATE_LIMIT",
        "30",
        SERVER,
        "How many messages somebody can send in a burst.",
    ),
    set(
        CHAT,
        "SEND_RATE_WINDOW_MS",
        "10000",
        SERVER,
        "In how many milliseconds that many can be sent again.",
    ),
    set(
        ENCRYPTION,
        "AULORA_EKM_PROVIDER",
        "local",
        KEYS,
        "Who holds the root key: `local`, `vault`, `aws-kms`, `gcp-kms` or `http`.",
    ),
    secret(
        ENCRYPTION,
        "AULORA_ENCRYPTION_KEY",
        MADE,
        KEYS,
        "The root key of `local`: 32 bytes in base64. **Without it no backup can be read.** Keep a copy away from this machine.",
    ),
    secret(
        ENCRYPTION,
        "INSTANCE_SECRET",
        "",
        KEYS,
        "Only for a server from 1.x that had no `AULORA_ENCRYPTION_KEY`: its root key. **Without it no backup can be read.**",
    ),
    set(
        ENCRYPTION,
        "AULORA_ENCRYPTION_KEY_VERSION",
        "1",
        KEYS,
        "Which version new data is sealed with. Raise it for a new key and keep the old one below.",
    ),
    secret(
        ENCRYPTION,
        "AULORA_RETIRED_KEYS",
        "",
        KEYS,
        "Older versions: a JSON object from version to the settings that differ for it.",
    ),
    set(
        ENCRYPTION,
        "AULORA_EKM_KEY_ID",
        "aulora-kek",
        KEYS,
        "The key's name in the manager.",
    ),
    secret(
        ENCRYPTION,
        "AULORA_KEK_WRAPPED",
        "",
        KEYS,
        "The root key as the manager sealed it.",
    ),
    set(
        ENCRYPTION,
        "VAULT_ADDR",
        "",
        KEYS,
        "Vault's address. The bundled one is `http://vault:8200`.",
    ),
    secret(
        ENCRYPTION,
        "VAULT_TOKEN",
        "",
        KEYS,
        "A token that may only decrypt with this one key.",
    ),
    set(
        ENCRYPTION,
        "VAULT_TRANSIT_MOUNT",
        "transit",
        KEYS,
        "Where Vault's transit engine is mounted.",
    ),
    set(
        ENCRYPTION,
        "VAULT_NAMESPACE",
        "",
        KEYS,
        "Vault's namespace.",
    ),
    set(ENCRYPTION, "AWS_REGION", "", KEYS, "The region of AWS KMS."),
    secret(
        ENCRYPTION,
        "AWS_ACCESS_KEY_ID",
        "",
        KEYS,
        "An AWS account that may only decrypt with this one key.",
    ),
    secret(ENCRYPTION, "AWS_SECRET_ACCESS_KEY", "", KEYS, "Its secret."),
    secret(
        ENCRYPTION,
        "AWS_SESSION_TOKEN",
        "",
        KEYS,
        "For temporary AWS credentials.",
    ),
    set(
        ENCRYPTION,
        "AWS_KMS_KEY_ID",
        "",
        KEYS,
        "The key in AWS KMS.",
    ),
    set(
        ENCRYPTION,
        "GCP_KMS_KEY_NAME",
        "",
        KEYS,
        "The key in Google Cloud KMS.",
    ),
    set(
        ENCRYPTION,
        "EKM_PROXY_URL",
        "",
        KEYS,
        "Your own key service, for `http`.",
    ),
    secret(
        ENCRYPTION,
        "EKM_PROXY_TOKEN",
        "",
        KEYS,
        "The token for it, or an access token for Google Cloud KMS.",
    ),
    secret(
        DATABASE,
        "POSTGRES_PASSWORD",
        MADE,
        &[To::Postgres, To::Owner],
        "The bundled Postgres's administrator. Only the setup and operator containers get it. After a change run `auloractl install`, because Postgres itself reads it only once.",
    ),
    secret(
        DATABASE,
        "AULORA_DB_OWNER_PASSWORD",
        MADE,
        &[To::Owner],
        "The role that owns the tables and migrates them. The server never gets it.",
    ),
    secret(
        DATABASE,
        "AULORA_DB_SERVER_PASSWORD",
        MADE,
        &[To::Server, To::Owner],
        "The role that serves. It can't change tables or the guard of second factors.",
    ),
    secret(
        DATABASE,
        "AULORA_DB_BACKUP_PASSWORD",
        MADE,
        SAVES,
        "The role that reads everything for backups.",
    ),
    secret(
        DATABASE,
        "DATABASE_URL",
        "the bundled Postgres",
        &[To::Server, To::Owner],
        "The serving role's address, for a Postgres of your own.",
    ),
    secret(
        DATABASE,
        "AULORA_MIGRATION_DATABASE_URL",
        "the bundled Postgres",
        &[To::Owner],
        "The owning role's address, for a Postgres of your own.",
    ),
    secret(
        DATABASE,
        "AULORA_BACKUP_DATABASE_URL",
        "the bundled Postgres",
        SAVES,
        "The backup role's address, for a Postgres of your own. It needs `pg_read_all_data`.",
    ),
    secret(
        DATABASE,
        "AULORA_ADMIN_DATABASE_URL",
        "the bundled Postgres",
        &[To::Owner],
        "A role that may create roles and databases. Set it to nothing if you made them yourself. A restore needs it.",
    ),
    set(
        OBJECTS,
        "S3_ENDPOINT_URL",
        "the bundled MinIO",
        FILES,
        "Any store that speaks S3.",
    ),
    set(
        OBJECTS,
        "S3_BUCKET",
        "aulora",
        FILES,
        "The bucket for uploaded files.",
    ),
    set(
        OBJECTS,
        "S3_REGION",
        "us-east-1",
        FILES,
        "The bucket's region.",
    ),
    set(
        OBJECTS,
        "S3_ACCESS_KEY",
        "aulora",
        &[To::Server, To::Owner, To::Backup, To::Storage],
        "The account there. The bundled MinIO takes it as its own.",
    ),
    secret(
        OBJECTS,
        "S3_SECRET_KEY",
        MADE,
        &[To::Server, To::Owner, To::Backup, To::Storage],
        "Its secret.",
    ),
    set(
        OBJECTS,
        "FILE_RETENTION_DAYS",
        "",
        SERVER,
        "For how many days replaced versions of a file keep their content, at least 30. Without it they stay. A version that somebody brings back in Google Drive can go together with the older one that has the same content.",
    ),
    set(
        OBJECTS,
        "UPLOAD_MAX_BYTES",
        "26214400",
        SERVER,
        "The largest upload, until an owner saves a limit in the app.",
    ),
    set(
        OBJECTS,
        "UPLOAD_RATE_LIMIT",
        "300",
        SERVER,
        "How many uploads somebody can begin in a burst. If only the next one is set, 30.",
    ),
    set(
        OBJECTS,
        "UPLOAD_RATE_WINDOW_MS",
        "30000",
        SERVER,
        "In how many milliseconds that many can begin again. If only the one before is set, 60000.",
    ),
    set(
        OBJECTS,
        "DOCUMENT_MEMORY_MB",
        "half of the machine's",
        SERVER,
        "Memory for reading and changing documents and for drawing pages of PDFs, all together, from 128 to 2048. A PDF whose pages are drawn takes 256 and twice its size.",
    ),
    set(
        OBJECTS,
        "DOCUMENT_SECONDS",
        "30",
        SERVER,
        "How long reading or changing one document may take.",
    ),
    set(
        OBJECTS,
        "DOCUMENT_WORKER",
        "the server itself",
        SERVER,
        "The program that reads documents. Only for tests and special builds.",
    ),
    set(
        OBJECTS,
        "PDF_PREVIEWS",
        "true",
        SERVER,
        "`false` draws no pages of a PDF for the web and phones. They then offer to save the file.",
    ),
    set(
        OBJECTS,
        "PDFIUM_LIBRARY",
        "the one in the image",
        SERVER,
        "PDFium, which draws pages for the web and phones. Without the file no pages are drawn.",
    ),
    set(
        CALLS,
        "LIVEKIT_URL",
        "the site's `/livekit`",
        &[To::Server, To::Proxy],
        "Where apps reach LiveKit, as `wss://`.",
    ),
    set(
        CALLS,
        "LIVEKIT_API_URL",
        "",
        SERVER,
        "Where the server reaches LiveKit. The bundled one is `http://livekit:7880`. Without it calls are off.",
    ),
    set(
        CALLS,
        "LIVEKIT_API_KEY",
        "",
        &[To::Server, To::LiveKit],
        "The name of the key that both share.",
    ),
    secret(
        CALLS,
        "LIVEKIT_API_SECRET",
        "generated with calls",
        &[To::Server, To::LiveKit],
        "The key that both share.",
    ),
    set(
        CALLS,
        "AULORA_CALL_ALONE_TIMEOUT_SECONDS",
        "300",
        SERVER,
        "How long someone may be alone in a call before it ends for them, from 60 to 86400.",
    ),
    set(
        CALLS,
        "LIVEKIT_VIDEO_CODECS",
        "mime: video/vp8, mime: video/vp9, mime: video/av1",
        &[To::Server, To::LiveKit],
        "The codecs for cameras and shares, as LiveKit's configuration names them. Every camera uses VP8, so it comes first. Not every app can show H.264, so it isn't there. `auloractl install --set LIVEKIT_VIDEO_CODECS=vp8,vp9` writes this form itself.",
    ),
    set(
        CALLS,
        "NODE_IP",
        "found by the installer",
        &[To::Server, To::LiveKit, To::Turn],
        "The one IPv4 address that apps send sound and pictures to. From there, 7881/tcp and 7882/udp have to lead to this machine. Behind a router or the NAT of a cloud it is the public address, and in a private network this machine's own. The relay then lets packets through to a private one, and to no other private address. The installer sets it where it can tell without asking anyone outside. Without it and without `LIVEKIT_STUN_SERVERS` there are no calls.",
    ),
    set(
        CALLS,
        "LIVEKIT_STUN_SERVERS",
        "",
        &[To::Server, To::LiveKit],
        "STUN servers for calls, such as `stun.example.com:3478`, with commas between them. By default there is none, so nobody outside is asked. If you name one, every app in a call asks it for its own address. Without `NODE_IP`, LiveKit asks it too: behind NAT it then finds the public address, and in a private network the wrong one. Whoever runs the server learns these addresses.",
    ),
    set(
        CALLS,
        "TURN_URLS",
        "",
        SERVER,
        "Relays for networks that block direct media, with commas between them, such as `turn:team.example.com:3478`. The installer adds `turns:` on port 5349, over TLS, if the server has its own certificate.",
    ),
    secret(
        CALLS,
        "TURN_SECRET",
        "generated with a relay",
        &[To::Server, To::Turn],
        "The secret that server and relay share.",
    ),
    set(
        CALLS,
        "TURN_TTL_SECONDS",
        "3600",
        SERVER,
        "How long the relay accepts one sign-in.",
    ),
    set(
        CALLS,
        "TURN_REALM",
        "aulora",
        &[To::Turn],
        "The relay's realm.",
    ),
    secret(
        MEETINGS,
        "TRANSCRIBER_TOKEN",
        "",
        &[To::Server, To::Transcriber],
        "The secret that the server shares with the transcriber. Without it there are no transcripts. `auloractl transcriber on` makes one. On Coolify, setting it is what turns the transcriber on.",
    ),
    set(
        MEETINGS,
        "TRANSCRIBER_URL",
        "http://transcriber:8787",
        SERVER,
        "Where the server reaches the transcriber. Set it only for one of your own.",
    ),
    set(
        MEETINGS,
        "TRANSCRIBER_MEMORY_LIMIT",
        "2g",
        &[To::Transcriber],
        "How much memory the transcriber may use. Its model takes up to 1.5 GB.",
    ),
    set(
        MEETINGS,
        "TRANSCRIBER_CPUS",
        "2",
        &[To::Transcriber],
        "How many processors it may use. Docker refuses more than the machine has.",
    ),
    set(
        MEETINGS,
        "TRANSCRIBER_THREADS",
        "chosen by itself",
        &[To::Transcriber],
        "How many threads work on one piece of sound.",
    ),
    set(
        MEETINGS,
        "TRANSCRIBER_MAX_STREAMS",
        "32",
        &[To::Transcriber],
        "How many voices it takes at the same time.",
    ),
    set(
        MEETINGS,
        "SUMMARY_ALLOWED_HOSTS",
        "",
        PEOPLE,
        "Hosts in the own network that may write summaries of meetings, as `host` or `host:port` with commas between them. Without a port only 80 and 443. A model on this machine is `host.docker.internal:11434`, for example, and has to listen for more than this machine.",
    ),
    set(
        PUSH,
        "VAPID_PUBLIC_KEY",
        "generated",
        PEOPLE,
        "By this key browsers know the server. Keep the pair from 1.x, and never change it: everyone's browser notifications would end.",
    ),
    secret(
        PUSH,
        "VAPID_PRIVATE_KEY",
        "generated",
        SERVER,
        "Its private half.",
    ),
    set(
        PUSH,
        "VAPID_SUBJECT",
        "the public address",
        SERVER,
        "Whom push services can ask about this server, as `https://` or `mailto:`.",
    ),
    set(
        PUSH,
        "DEVICE_RETENTION_DAYS",
        "180",
        SERVER,
        "After how many days without use a device gets no more notifications. 0 keeps every device.",
    ),
    set(
        PUSH,
        "UNIFIEDPUSH_ENABLED",
        "true",
        SERVER,
        "Whether this server wakes phones without Apple and Google through UnifiedPush. It asks the push server that each phone names, and needs no push relay for that. `false` turns it off.",
    ),
    set(
        PUSH,
        "UNIFIEDPUSH_ALLOWED_HOSTS",
        "",
        SERVER,
        "UnifiedPush servers in the own network that phones may use, as `host` or `host:port` with commas between them. Every other one has to be at a public https address.",
    ),
    set(
        PUSH,
        "PUSH_RELAY_URL",
        "",
        SERVER,
        "The relay that wakes phones through Apple and Google. It never sees content. Without one, these phones get no notifications while they sleep. `auloractl push-relay on` starts the bundled one and sets this.",
    ),
    secret(
        PUSH,
        "PUSH_RELAY_TOKEN",
        "",
        &[To::Server, To::PushRelay],
        "The token for it.",
    ),
    set(
        PUSH,
        "PUSH_RELAY_ENABLED",
        "true",
        SERVER,
        "`false` wakes no phones, although a relay is set up.",
    ),
    set(
        PUSH,
        "AULORA_SERVER_ID",
        "the public address",
        SERVER,
        "The name of this server in a wake. Phones learn it from the server.",
    ),
    set(
        PUSH,
        "AULORA_PUSH_RELAY",
        "",
        HOST,
        "Only on Coolify: `1` starts the bundled push relay. Set `PUSH_RELAY_URL` to `http://push-relay:8790` and a `PUSH_RELAY_TOKEN` too.",
    ),
    set(
        PUSH,
        "APNS_KEY_ID",
        "",
        PHONES,
        "For the bundled relay: Apple's name of the key that wakes iPhones. Only who published the app has such a key.",
    ),
    set(
        PUSH,
        "APNS_TEAM_ID",
        "",
        PHONES,
        "The team at Apple that it belongs to.",
    ),
    secret(
        PUSH,
        "APNS_KEY_P8",
        "",
        PHONES,
        "The key itself: the whole text of the .p8 file, with `\\n` for each new line.",
    ),
    set(
        PUSH,
        "APNS_TOPIC",
        "dev.spwnd.aulora",
        PHONES,
        "The bundle ID of the app.",
    ),
    set(
        PUSH,
        "APNS_ENVIRONMENT",
        "production",
        PHONES,
        "`sandbox` for apps that were installed from Xcode.",
    ),
    set(
        PUSH,
        "FCM_PROJECT_ID",
        "",
        PHONES,
        "For the bundled relay: the project at Google that wakes Android phones.",
    ),
    secret(
        PUSH,
        "FCM_SERVICE_ACCOUNT_JSON",
        "",
        PHONES,
        "The whole text of the file with its service account.",
    ),
    set(
        PUSH,
        "PUSH_RELAY_MEMORY_LIMIT",
        "256m",
        PHONES,
        "How much memory the bundled relay may use.",
    ),
    set(
        PUSH,
        "PUSH_RELAY_CPUS",
        "1",
        PHONES,
        "How many processors it may use. Docker refuses more than the machine has.",
    ),
    set(
        CONNECTED,
        "GITHUB_APP_CLIENT_ID",
        "",
        SERVER,
        "A GitHub App of your own. Without it, an owner can register one in the app. It isn't the one for signing in.",
    ),
    secret(
        CONNECTED,
        "GITHUB_APP_CLIENT_SECRET",
        "",
        SERVER,
        "Its secret.",
    ),
    set(
        CONNECTED,
        "GITHUB_APP_SLUG",
        "",
        SERVER,
        "Its name in GitHub's addresses. It shows people where to install the app.",
    ),
    secret(
        CONNECTED,
        "GITHUB_APP_WEBHOOK_SECRET",
        "",
        SERVER,
        "The secret of its webhook. Without it the server asks GitHub every 15 minutes.",
    ),
    set(
        CONNECTED,
        "GOOGLE_CALENDAR_CLIENT_ID",
        "",
        SERVER,
        "Connecting Google Calendar.",
    ),
    secret(
        CONNECTED,
        "GOOGLE_CALENDAR_CLIENT_SECRET",
        "",
        SERVER,
        "Connecting Google Calendar.",
    ),
    set(
        CONNECTED,
        "GOOGLE_CALENDAR_PUSH",
        "on",
        SERVER,
        "`off` if Google can't reach this server. It then reads calendars every 10 minutes.",
    ),
    set(
        CONNECTED,
        "GOOGLE_DRIVE_CLIENT_ID",
        "",
        SERVER,
        "Connecting Google Drive. It needs a Google Cloud project of its own.",
    ),
    secret(
        CONNECTED,
        "GOOGLE_DRIVE_CLIENT_SECRET",
        "",
        SERVER,
        "Connecting Google Drive.",
    ),
    set(
        BOTS,
        "AULORA_HOSTED_BOTS",
        "false",
        SERVER,
        "`true` lets a bot runner use this server, together with the token below. The runner isn't part of this deployment.",
    ),
    secret(
        BOTS,
        "BOT_RUNNER_TOKEN",
        "",
        SERVER,
        "The token that the runner shows.",
    ),
    set(
        BACKUPS,
        "BACKUP_ENABLED",
        "true",
        NIGHTS,
        "Whether a backup is made every night. Owners can ask for one in either case.",
    ),
    set(
        BACKUPS,
        "BACKUP_HOUR_UTC",
        "3",
        SAVES,
        "The hour of the nightly backup, in UTC.",
    ),
    set(
        BACKUPS,
        "BACKUP_RETENTION",
        "7",
        SAVES,
        "How many whole backups to keep, here and off site. The last one of each day counts for itself, so with 7 there can be up to 13. Each has a dump of the database of its own, and stored files are there only once. `auloractl check` says how much they take.",
    ),
    set(
        BACKUPS,
        "BACKUP_PATH",
        "a Docker volume",
        HOST,
        "A folder for backups. User 999 must be able to write there.",
    ),
    set(
        BACKUPS,
        "BACKUP_SEPARATE_DISK",
        "false",
        SAVES,
        "`true` if `BACKUP_PATH` is on another disk than Docker's data. It silences the warning.",
    ),
    set(
        BACKUPS,
        "BACKUP_S3_ENDPOINT_URL",
        "",
        SAVES,
        "An S3 store somewhere else, for a second copy of each backup. Never the bucket with the uploaded files.",
    ),
    set(
        BACKUPS,
        "BACKUP_BUCKET",
        "aulora-backups",
        SAVES,
        "The bucket there.",
    ),
    set(
        BACKUPS,
        "BACKUP_S3_REGION",
        "us-east-1",
        SAVES,
        "The bucket's region.",
    ),
    secret(
        BACKUPS,
        "BACKUP_S3_ACCESS_KEY",
        "",
        SAVES,
        "The account there.",
    ),
    secret(BACKUPS, "BACKUP_S3_SECRET_KEY", "", SAVES, "Its secret."),
    set(
        UPDATES,
        "AULORA_VERSION",
        "set by the installer",
        HOST,
        "The version that is installed.",
    ),
    set(
        UPDATES,
        "AULORA_SERVER_IMAGE",
        "set by the installer",
        HOST,
        "The server's image, by digest.",
    ),
    set(
        UPDATES,
        "AULORA_TOOLS_IMAGE",
        "set by the installer",
        HOST,
        "The image for setup, backups and restores, by digest.",
    ),
    set(
        UPDATES,
        "AULORA_PROXY_IMAGE",
        "set by the installer",
        HOST,
        "The proxy's image, by digest.",
    ),
    set(
        UPDATES,
        "AULORA_SPEECH_IMAGE",
        "set by the installer",
        HOST,
        "The transcriber's image, by digest. Another one has to speak the same protocol, and stays when you update. On Coolify each update sets ours again.",
    ),
    set(
        UPDATES,
        "AULORA_PUSH_IMAGE",
        "set by the installer",
        HOST,
        "The push relay's image, by digest. Another one stays when you update. On Coolify each update sets ours again.",
    ),
    set(
        UPDATES,
        "COMPOSE_PROJECT_NAME",
        "aulora",
        HOST,
        "The name of the containers and volumes. Another name is another installation.",
    ),
    set(
        UPDATES,
        "COMPOSE_PROFILES",
        "",
        HOST,
        "Optional services: `calls`, `turn`, `transcriber`, `push-relay` and `vault`, with commas between them.",
    ),
    set(
        UPDATES,
        "AULORA_AUTO_UPDATE",
        "false",
        HOST,
        "`true` downloads new versions by itself. Installing one always waits for an owner.",
    ),
    set(
        UPDATES,
        "AULORA_UPDATE_INTERVAL_SECONDS",
        "21600",
        HOST,
        "How often `auloractl watch` looks for a new version.",
    ),
    set(
        UPDATES,
        "AULORA_UPDATE_CHANNEL",
        "stable",
        SERVER,
        "`beta` offers previews of the next version too. They can have faults. After going back to `stable`, the server stays on its preview until a finished version is newer.",
    ),
    set(
        UPDATES,
        "AULORA_UPDATE_MANIFEST_URL",
        "the newest release",
        SERVER,
        "Where signed releases are announced, whatever the channel. The signature is at the same address with `.sig`.",
    ),
    set(
        UPDATES,
        "AULORA_RELEASE_PUBLIC_KEY",
        "built in",
        SERVER,
        "Trusts your own releases and no others.",
    ),
    set(
        UPDATES,
        "AULORA_MIN_CLIENT_VERSION",
        "2.0.0",
        SERVER,
        "Older apps must update before they can enter.",
    ),
    set(
        UPDATES,
        "AULORA_RECOMMENDED_CLIENT_VERSION",
        "",
        SERVER,
        "Older apps are asked to update.",
    ),
    set(
        UPDATES,
        "AULORA_UPDATE_PROVIDER",
        "the host",
        SERVER,
        "`coolify` if Coolify deploys this server.",
    ),
    set(
        UPDATES,
        "AULORA_COOLIFY_URL",
        "",
        SERVER,
        "Coolify's address.",
    ),
    set(
        UPDATES,
        "AULORA_COOLIFY_APPLICATION_UUID",
        "",
        SERVER,
        "This server's application there.",
    ),
    secret(
        UPDATES,
        "AULORA_COOLIFY_API_TOKEN",
        "",
        SERVER,
        "A token that may change and deploy it.",
    ),
    set(
        LIMITS,
        "POSTGRES_MEMORY_LIMIT",
        "1g",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. Postgres. Its buffers take 128 MB, and each connection some.",
    ),
    set(
        LIMITS,
        "POSTGRES_CPUS",
        "0",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "MINIO_MEMORY_LIMIT",
        "1g",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. The file storage.",
    ),
    set(
        LIMITS,
        "MINIO_CPUS",
        "0",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "AULORA_SERVER_MEMORY_LIMIT",
        "2g",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. The server. Reading documents gets half of its memory. Give it `4g` if people often work on files of 100 MB at the same time.",
    ),
    set(
        LIMITS,
        "AULORA_SERVER_CPUS",
        "0",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "AULORA_PROXY_MEMORY_LIMIT",
        "256m",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. The proxy, and the service that copies its certificate.",
    ),
    set(
        LIMITS,
        "AULORA_PROXY_CPUS",
        "1",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "BACKUP_MEMORY_LIMIT",
        "512m",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. The backups.",
    ),
    set(
        LIMITS,
        "BACKUP_CPUS",
        "1",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "AULORA_OPERATOR_MEMORY_LIMIT",
        "2g",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. `setup`, and single commands such as a restore or the import from 1.x.",
    ),
    set(
        LIMITS,
        "AULORA_OPERATOR_CPUS",
        "0",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "LIVEKIT_MEMORY_LIMIT",
        "1g",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. LiveKit.",
    ),
    set(
        LIMITS,
        "LIVEKIT_CPUS",
        "0",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "TURN_MEMORY_LIMIT",
        "256m",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. The call relay.",
    ),
    set(
        LIMITS,
        "TURN_CPUS",
        "1",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LIMITS,
        "VAULT_MEMORY_LIMIT",
        "512m",
        HOST,
        "Memory for this service, such as `512m` or `2g`. `0` sets no limit. The bundled Vault.",
    ),
    set(
        LIMITS,
        "VAULT_CPUS",
        "1",
        HOST,
        "Processors for it, such as `1.5`. `0` lets it use what is free. Docker refuses more than the machine has.",
    ),
    set(
        LICENSE,
        "AULORA_LICENSE_SERVER_URL",
        "the Aulora licensing server",
        SERVER,
        "Who checks a commercial license key and takes its monthly reports. It must be https.",
    ),
    set(
        LICENSE,
        "AULORA_LICENSE_PUBLIC_KEY",
        "built in",
        SERVER,
        "The public key that it signs its answers with, as PEM with `\\n` for each line break.",
    ),
    secret(
        MOVE,
        "BETTER_AUTH_SECRET",
        "",
        &[To::Owner],
        "The old server's. It opens the second factors for the import. Remove it after the move.",
    ),
    set(
        MOVE,
        "AUDIT_LOG_RETENTION_DAYS",
        "",
        &[To::Owner],
        "For how many days the imported workspace keeps its audit log. 1.x kept it for 180 without this.",
    ),
    set(
        MOVE,
        "AULORA_OPEN_REHEARSAL",
        "",
        PEOPLE,
        "`1` starts a server on a rehearsal of the move, to look at it. It runs no jobs and reaches nobody.",
    ),
];

pub fn find(name: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|setting| setting.name == name)
}

/// The reference for operators.
pub fn markdown() -> String {
    let mut out = String::from(
        "# Settings\n\n\
         <!-- Written by `aulora settings` from rust/crates/operator/src/settings.rs. -->\n\n\
         They live in the `.env` file next to `compose.yaml`. After a change run \
         `docker compose up -d` there. It starts again exactly what needs the change, and \
         `docker compose restart` doesn't. `auloractl check` names what still runs without it.\n\n\
         🔒 marks a secret. Aulora never shows or logs one.\n",
    );
    let mut group = "";
    for setting in SETTINGS {
        if setting.group != group {
            group = setting.group;
            let _ = write!(
                out,
                "\n## {group}\n\n| Setting | Default | What it does |\n| --- | --- | --- |\n"
            );
        }
        let lock = if setting.secret { " 🔒" } else { "" };
        let _ = writeln!(
            out,
            "| `{}`{lock} | {} | {} |",
            setting.name, setting.default, setting.help
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    const COMPOSE: &str = include_str!("../../../deploy/compose.yaml");
    const COOLIFY: &str = include_str!("../../../deploy/compose.coolify.yaml");

    /// The names after `${` in a text. Compose leaves `$${` to the container's shell.
    fn used(text: &str) -> BTreeSet<&str> {
        text.match_indices("${")
            .filter(|(at, _)| !text[..*at].ends_with('$'))
            .filter_map(|(at, start)| {
                let rest = &text[at + start.len()..];
                let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
                (end > 0).then(|| &rest[..end])
            })
            .collect()
    }

    /// Each service with its own lines and those of the anchors it merges.
    fn services(file: &str) -> BTreeMap<&str, String> {
        let mut blocks: BTreeMap<&str, String> = BTreeMap::new();
        let mut anchors: BTreeMap<&str, String> = BTreeMap::new();
        let (mut inside, mut current): (bool, Option<(&str, bool)>) = (false, None);
        for line in file.lines() {
            if let Some((_, name)) = line.split_once(": &").filter(|_| line.starts_with("x-")) {
                current = Some((name.trim(), true));
            } else if !line.starts_with([' ', '#']) && !line.is_empty() {
                inside = line == "services:";
                current = None;
            } else if inside && line.starts_with("  ") && !line.starts_with("   ") {
                current = line
                    .trim()
                    .strip_suffix(':')
                    .map(|name| (name, false))
                    .or(current);
            }
            match current {
                Some((name, true)) => anchors.entry(name).or_default().push_str(line),
                Some((name, false)) => {
                    let block = blocks.entry(name).or_default();
                    block.push_str(line);
                    block.push('\n');
                }
                None => {}
            }
        }
        for block in blocks.values_mut() {
            let merged: String = anchors
                .iter()
                .filter(|(name, _)| {
                    block
                        .split('*')
                        .skip(1)
                        .any(|rest| rest.split([',', ']', '\n']).next() == Some(**name))
                })
                .map(|(_, text)| text.as_str())
                .collect();
            block.push_str(&merged);
        }
        blocks
    }

    #[test]
    fn the_reference_is_up_to_date() {
        let written = include_str!("../../../deploy/SETTINGS.md");
        assert!(
            written == markdown(),
            "SETTINGS.md is old. Replace it with:\n{}",
            markdown()
        );
    }

    #[test]
    fn every_name_is_listed_once_and_its_text_fits_a_table() {
        let names: BTreeSet<_> = SETTINGS.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), SETTINGS.len());
        for setting in SETTINGS {
            assert!(crate::env_file::is_name(setting.name));
            assert!(!setting.help.contains(['|', '\n']), "{}", setting.name);
            assert!(!setting.to.is_empty(), "{}", setting.name);
        }
    }

    #[test]
    fn what_sounds_secret_is_secret() {
        for setting in SETTINGS {
            let name = setting.name;
            let sounds = ["PASSWORD", "SECRET", "TOKEN", "DATABASE_URL", "PRIVATE_KEY"]
                .iter()
                .any(|word| name.contains(word))
                && name != "AUTH_MIN_PASSWORD_LENGTH";
            assert!(!sounds || setting.secret, "{name}");
        }
    }

    #[test]
    fn a_variable_of_the_containers_shell_is_no_setting() {
        let text = "a: ${ONE:-${TWO}} $${THREE}$$FOUR$${FIVE:-x}\nb: ${SIX}\n";
        assert_eq!(used(text), BTreeSet::from(["ONE", "SIX", "TWO"]));
    }

    #[test]
    fn compose_uses_only_listed_settings_and_passes_them_on() {
        for file in [COMPOSE, COOLIFY] {
            for name in used(file) {
                // Coolify makes these up itself.
                let known = find(name).is_some() || name.starts_with("SERVICE_PASSWORD_64_");
                assert!(known, "{name} isn't in the list");
            }
        }
        let services = services(COMPOSE);
        let gets = |service: &str| used(&services[service]);
        let places = [
            ("server", To::Server),
            ("proxy", To::Proxy),
            ("backup", To::Backup),
            ("operator", To::Owner),
            ("coturn", To::Turn),
            ("transcriber", To::Transcriber),
            ("push-relay", To::PushRelay),
            ("postgres", To::Postgres),
            ("minio", To::Storage),
        ];
        for (service, place) in places {
            let gets = gets(service);
            for setting in SETTINGS {
                let name = setting.name;
                if setting.to.contains(&place) {
                    assert!(gets.contains(name), "{service} doesn't get {name}");
                } else if setting.secret {
                    assert!(!gets.contains(name), "{service} must not get {name}");
                }
            }
        }
    }

    /// Without auloractl nobody else looks before the first backup.
    #[test]
    fn setup_learns_where_the_second_copy_goes() {
        for file in [COMPOSE, COOLIFY] {
            let setup = used(&services(file)["setup"]).into_iter();
            let setup: BTreeSet<String> = setup.map(str::to_owned).collect();
            for name in [
                "S3_ENDPOINT_URL",
                "S3_BUCKET",
                "BACKUP_S3_ENDPOINT_URL",
                "BACKUP_BUCKET",
            ] {
                assert!(setup.contains(name), "{name}");
            }
        }
    }

    #[test]
    fn the_server_never_learns_who_owns_the_tables() {
        for file in [COMPOSE, COOLIFY] {
            for service in ["server", "backup", "proxy"] {
                let block = &services(file)[service];
                for name in ["ADMIN_DATABASE", "MIGRATION_DATABASE", "DB_OWNER_PASSWORD"] {
                    assert!(!block.contains(name), "{service} has {name}");
                }
            }
        }
    }

    #[test]
    fn livekit_revokes_tokens_and_offers_no_h264() {
        for file in [COMPOSE, COOLIFY] {
            let livekit = &services(file)["livekit"];
            // What `auloractl` writes there, and what stays around it.
            let default = find("LIVEKIT_VIDEO_CODECS").unwrap().default;
            assert_eq!(crate::check::video_codecs(default).as_deref(), Ok(default));
            let list = format!(
                "enabled_codecs: [mime: audio/opus, mime: audio/red, \
                 ${{LIVEKIT_VIDEO_CODECS:-{default}}}, mime: video/rtx]\n"
            );
            assert!(livekit.contains(&list), "{list}");
            // The server tells the apps what LiveKit lets through.
            let server = &services(file)["server"];
            assert!(server.contains("LIVEKIT_VIDEO_CODECS: ${LIVEKIT_VIDEO_CODECS:-}\n"));
            assert!(!livekit.to_lowercase().contains("mime: video/h26"));
            // Without a list, LiveKit names servers of Twilio and Google to every app.
            for line in [
                "use_external_ip: ${NODE_IP:+false #}${LIVEKIT_STUN_SERVERS:+true #}false\n",
                "stun_servers: [${LIVEKIT_STUN_SERVERS:-127.0.0.1:9}]\n",
            ] {
                assert!(livekit.contains(line), "{line}");
            }
            // Without an address it says what to add, and waits. Ended, Docker would start
            // it again and again.
            for line in [
                "if [ -n \"$$NODE_IP$$STUN_SERVERS\" ]; then\n",
                "          exec /livekit-server\n",
                "interfaces: { includes: [THE_WAY_OUT] }\n",
                "while :; do sleep 86400 & wait; done\n",
            ] {
                assert!(livekit.contains(line), "{line}");
            }
            // Its image would ask OpenDNS and others, if our command didn't replace its own.
            let relay = &services(file)["coturn"];
            assert!(relay.contains("    command:\n") && !relay.contains("$(detect"));
            let revocation = livekit.split("token_revocation:").nth(1).unwrap();
            let next: Vec<&str> = revocation.lines().skip(1).take(2).map(str::trim).collect();
            assert_eq!(next, ["enabled: true", "ttl: 11m10s"]);
        }
    }

    /// LiveKit doesn't start if it lacks the key that its webhook names.
    #[test]
    fn livekit_tells_the_server_with_the_key_that_both_share() {
        for file in [COMPOSE, COOLIFY] {
            let livekit = &services(file)["livekit"];
            let keys = livekit.split("LIVEKIT_KEYS: \"").nth(1).unwrap();
            let (name, _) = keys.split_once(": ").unwrap();
            let webhook = livekit.split("webhook:\n").nth(1).unwrap();
            let next: Vec<&str> = webhook.lines().take(2).map(str::trim).collect();
            assert_eq!(next[0], format!("api_key: \"{name}\""));
            assert_eq!(next[1], r#"urls: ["http://server:38200/v2/calls/livekit"]"#);
        }
    }

    /// The lines of a service that switch it on, and all the others.
    fn block(file: &str, service: &str) -> (Vec<String>, Vec<String>) {
        let services = services(file);
        let lines = services[service].lines().map(str::trim);
        let lines = lines.filter(|line| !line.is_empty() && !line.starts_with('#'));
        let switch = |line: &str| {
            ["profiles:", "deploy:", "replicas:"]
                .iter()
                .any(|start| line.starts_with(start))
        };
        // Each file says in its own words where a missing image comes from.
        let alike = |line: &str| match line.split_once(":?") {
            Some((image, _)) if image.starts_with("image: ") => format!("{image}:?"),
            _ => line.to_owned(),
        };
        lines.map(alike).partition(|line| switch(line))
    }

    #[test]
    fn the_push_relay_is_off_by_default_and_serves_only_apple_and_google() {
        let [bundled, coolify] = [COMPOSE, COOLIFY].map(|file| block(file, "push-relay"));
        assert_eq!(bundled.1, coolify.1);
        assert_eq!(bundled.0, ["profiles: [push-relay]"]);
        assert_eq!(coolify.0, ["deploy:", "replicas: 0${AULORA_PUSH_RELAY:+1}"]);
        let text = bundled.1.join("\n");
        // The server asks those by itself.
        assert!(!text.contains("UNIFIEDPUSH"), "{text}");
        assert!(text.contains("mem_limit:") && !text.contains("ports:"));
    }

    /// Another program is exchanged in this service and nowhere else.
    #[test]
    fn the_transcriber_is_off_by_default_and_the_same_in_both_files() {
        let [bundled, coolify] = [COMPOSE, COOLIFY].map(|file| block(file, "transcriber"));
        assert_eq!(bundled.1, coolify.1);
        assert_eq!(bundled.0, ["profiles: [transcriber]"]);
        // Coolify starts no profiles, so the token says it there.
        assert_eq!(coolify.0, ["deploy:", "replicas: 0${TRANSCRIBER_TOKEN:+1}"]);
        let text = bundled.1.join("\n");
        for path in ["ingest", "model", "hello"] {
            assert!(text.contains(&format!("http://server:38200/transcription/{path}")));
        }
        assert!(text.contains("mem_limit:") && !text.contains("ports:"));
    }

    #[test]
    fn every_service_has_limits_with_a_setting_each() {
        for file in [COMPOSE, COOLIFY] {
            for (service, block) in services(file) {
                let setting = crate::limits::setting(service).unwrap();
                for (key, end) in [("mem_limit", "MEMORY_LIMIT"), ("cpus", "CPUS")] {
                    let name = format!("{setting}_{end}");
                    let default = find(&name).unwrap().default;
                    let line = format!("    {key}: ${{{name}:-{default}}}\n");
                    assert!(block.contains(&line), "{service} lacks {line}");
                }
                assert!(block.contains("    cpu_shares: "), "{service}");
            }
        }
    }

    #[test]
    fn every_foreign_image_is_pinned() {
        for file in [COMPOSE, COOLIFY] {
            for line in file.lines() {
                if let Some(image) = line.trim().strip_prefix("image: ") {
                    let pinned = image
                        .trim_end_matches('}')
                        .split_once("@sha256:")
                        .is_some_and(|(_, digest)| digest.len() == 64);
                    // Ours come from the release, and nothing starts without it.
                    let released = image.starts_with("${AULORA_") && image.contains("_IMAGE:?");
                    assert!(pinned || released, "{image}");
                }
            }
        }
    }

    /// Its image makes one argument of each with `eval "echo …"`.
    #[cfg(target_os = "linux")]
    #[test]
    fn no_value_becomes_an_option_or_a_command_of_the_relay() {
        for file in [COMPOSE, COOLIFY] {
            let relay = &services(file)["coturn"];
            let list = relay.split("    command:\n").nth(1).unwrap();
            let lines = list.lines().take_while(|line| line.starts_with("      "));
            let given: Vec<String> = lines
                .filter_map(|line| line.trim().strip_prefix("- "))
                .map(|line| line.trim_matches('\'').replace("$$", "$"))
                .collect();
            assert!(given.len() > 25, "{given:?}");
            for text in &given {
                assert!(!text.contains("${"), "Compose fills in {text}");
            }
            for value in [
                "--synthetic",
                "a --no-auth",
                "$(echo b)",
                "`echo c`",
                "d; echo e",
                "\"f",
            ] {
                let script = r#"for i in "$@"; do printf '%s\0' "$(eval "echo $i")"; done"#;
                let run = std::process::Command::new("bash")
                    .args(["-c", script, "bash"])
                    .args(&given)
                    .env("TURN_SECRET", value)
                    .env("TURN_REALM", value)
                    .env("NODE_IP", value)
                    .env("AULORA_TLS", value)
                    .output()
                    .unwrap();
                assert!(run.stderr.is_empty(), "{run:?}");
                let made = String::from_utf8(run.stdout).unwrap();
                let made: Vec<&str> = made.trim_end_matches('\0').split('\0').collect();
                assert_eq!(made.len(), given.len(), "{value}");
                for name in ["static-auth-secret", "realm", "server-name"] {
                    assert!(
                        made.contains(&format!("--{name}={value}").as_str()),
                        "{made:?}"
                    );
                }
                let own = made.iter().filter(|text| text.contains(value)).count();
                assert_eq!(own, 3, "{value} is somewhere else too: {made:?}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_relay_reaches_one_private_address_and_never_a_range() {
        let argument = |file: &str| {
            let line = file.lines().find(|line| line.contains("--allowed-peer-ip"));
            let line = line.unwrap().trim().strip_prefix("- '").unwrap();
            line.strip_suffix('\'').unwrap().replace("$$", "$")
        };
        assert_eq!(argument(COMPOSE), argument(COOLIFY));
        let expand = |address: &str| {
            let run = std::process::Command::new("bash")
                .args(["-c", r#"eval "echo $1""#, "bash", &argument(COMPOSE)])
                .env("NODE_IP", address)
                .output()
                .unwrap();
            assert!(run.stderr.is_empty(), "{run:?}");
            String::from_utf8(run.stdout).unwrap().trim().to_owned()
        };
        for private in [
            "10.0.0.5",
            "192.168.1.20",
            "172.16.0.1",
            "172.25.0.1",
            "172.31.255.1",
            "100.64.0.1",
            "100.99.1.1",
            "100.115.92.1",
            "100.127.0.1",
        ] {
            assert_eq!(expand(private), format!("--allowed-peer-ip={private}"));
        }
        for other in [
            "",
            "203.0.113.7",
            "172.15.0.1",
            "172.32.0.1",
            "172.2.0.1",
            "100.63.0.1",
            "100.7.1.1",
            "100.128.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "10.0.0.0-10.255.255.255",
            "10.0.0.0/8",
            "10.0.0.1 --no-auth",
            "10.0.0.1$(touch /tmp/x)",
            "10.0.0.1,10.0.0.2",
            "10.0.0.1.2",
        ] {
            assert_eq!(expand(other), "--no-multicast-peers", "{other}");
        }
        for file in [COMPOSE, COOLIFY] {
            // coturn would take LiveKit, at the same address, for itself.
            assert!(!file.contains("- --external-ip"));
            for range in [
                "10.0.0.0-10.255.255.255",
                "100.64.0.0-100.127.255.255",
                "172.16.0.0-172.31.255.255",
                "192.168.0.0-192.168.255.255",
            ] {
                assert!(
                    file.contains(&format!("- --denied-peer-ip={range}\n")),
                    "{range}"
                );
            }
        }
    }

    /// Reads every address in the server's source and in its interface, so that no
    /// feature waits behind the proxy for requests that go to the client's page.
    #[test]
    fn the_proxy_knows_every_address_of_the_server() {
        let site = include_str!("../../../deploy/proxy/site.conf");
        let legacy = include_str!("../../../deploy/proxy/legacy.conf");
        let served = |path: &str| {
            let places = [site, legacy].into_iter().flat_map(str::lines);
            places
                .filter_map(|line| line.strip_prefix("location "))
                .any(|line| {
                    let words: Vec<&str> = line.split(' ').collect();
                    match words[..] {
                        ["=", exact, ..] => exact == path,
                        ["~", "^/call/guest(/|$)", ..] => path == "/call/guest",
                        ["~", ..] => panic!("this test can't read {line}"),
                        // Everything else is the client's.
                        [prefix, ..] => prefix != "/" && path.starts_with(prefix),
                        [] => false,
                    }
                })
        };
        let crates = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let mut folders = ["../backend/src", "api/src", "legacy/src"]
            .map(|folder| std::path::Path::new(crates).join(folder))
            .to_vec();
        let mut found = BTreeSet::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                // A constant, a route and an action of the files, over one line or two.
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                for (at, _) in text.match_indices("\"/") {
                    let before = text[..at].trim_end();
                    let starts = before.ends_with("str =")
                        || before.ends_with(".route(")
                        || before
                            .rsplit_once("action!(")
                            .is_some_and(|(_, name)| name.len() < 20 && name.ends_with(','));
                    let address = text[at + 1..].split('"').next().unwrap();
                    let file = address.contains('.') && !address.starts_with("/.well-known");
                    if starts && !file {
                        found.insert(address.to_owned());
                    }
                }
            }
        }
        let missing: Vec<_> = found.iter().filter(|path| !served(path)).collect();
        assert!(
            missing.is_empty(),
            "site.conf sends these to the client: {missing:?}"
        );
        assert!(found.len() > 90, "only {} addresses", found.len());
        for one in ["/oauth/github", "/call/guest", "/api/webhooks/{id}/{token}"] {
            assert!(found.contains(one), "{one}");
        }
    }

    /// Reads the server's source, so that nobody adds a setting and forgets it.
    /// Any text that looks like a variable's name counts, however it is read.
    #[test]
    fn the_server_reads_only_listed_settings() {
        // Set in the Compose file itself.
        const FIXED: [&str; 4] = [
            "AULORA_LISTEN",
            "AULORA_SEPARATE_ROLES",
            "AULORA_TRUSTED_PROXIES",
            "BACKUP_DIR",
        ];
        // The ends of names such as `GITHUB_CLIENT_ID`.
        const ENDS: [&str; 7] = [
            "CLIENT_ID",
            "CLIENT_SECRET",
            "DISCOVERY_URL",
            "DISPLAY_NAME",
            "GROUP_CLAIM",
            "TENANT_ID",
            "TRUST_EMAIL",
        ];
        // Of the build, its rehearsal and its tests.
        const BUILD: [&str; 5] = [
            // Works only for an address on this machine.
            "AULORA_DRIVE_ENDPOINT",
            // Only 1.x had it. The import says that it stays behind.
            "AULORA_ICE_SERVERS",
            "AULORA_REHEARSE_UNWELL",
            "AULORA_VERSION",
            "CARGO_PKG_VERSION",
        ];
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../backend/src");
        let mut folders = vec![std::path::PathBuf::from(root)];
        let mut found = BTreeSet::new();
        let mut wrong = BTreeSet::new();
        while let Some(folder) = folders.pop() {
            // These also run in the containers of `setup`, `backup` and the import.
            let operations = folder.ends_with("operations") || folder.ends_with("import");
            // Full of words of Google's that look like names. So nothing there may read a setting.
            let google = folder.ends_with("files/live");
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    if !path.ends_with("tests") {
                        folders.push(path);
                    }
                    continue;
                }
                if path.ends_with("tests.rs") || path.ends_with("main.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let text = text.replace("\r\n", "\n");
                let text = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
                if google {
                    if text.to_lowercase().contains("env") {
                        wrong.insert(format!("{} reads a setting", path.display()));
                    }
                    continue;
                }
                for name in text.split('"') {
                    // One that ends in `_` is only the beginning of a name.
                    let shouted = name.contains('_')
                        && !name.ends_with('_')
                        && name.starts_with(|c: char| c.is_ascii_uppercase())
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit());
                    let known = FIXED.contains(&name) || ENDS.contains(&name);
                    if !shouted || known || BUILD.contains(&name) {
                        continue;
                    }
                    found.insert(name.to_owned());
                    match find(name) {
                        None => {
                            wrong.insert(format!("{name} isn't in the list: {}", path.display()));
                        }
                        Some(setting) if !operations && !setting.to.contains(&To::Server) => {
                            wrong.insert(format!("{name} doesn't reach the server"));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!(found.len() > 60, "only {} settings", found.len());
        assert!(found.contains("S3_ENDPOINT_URL"));
    }
}
