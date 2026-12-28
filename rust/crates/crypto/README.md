# aulora-crypto

The server's encryption library for Aulora 2.0: envelopes, root keys and their versions, large
files, second factors and password hashes. It opens everything that 1.x sealed. It does no network
or database work. The server injects an HTTP client and implements the storage traits.

This is encryption at rest on a server that the operator controls. It is not end-to-end encryption.

## Formats

| Value | Format | Why |
| --- | --- | --- |
| Text columns | 1.x `aulora-sse-v1.<version>.<iv>.<ciphertext>` | Nothing about it needs to change, and one format means one reader |
| Thumbnails and other small blobs | 1.x binary header with one tag | As above |
| Attachments | **New** chunked format, `"v":2` in the same binary header | 1.x has one tag at the end of the file, so no byte can be released safely before all of it is read |
| Second factors | 1.x text format under two new scopes | It already names a key version and authenticates scope and record |

Both 1.x formats use a data key from HKDF-SHA256 (root key, workspace salt, `default` in 1.x, then
version and scope) and AES-256-GCM with a random 96-bit IV. The tag also covers
`aulora-sse-v1|<scope>|<version>|<record>`. `Context` builds that, and `scope` lists every 1.x scope
with the ID it bound. Keep the original IDs through the import: a message is bound to its channel, a
file to `sealedStorageId` and a thumbnail to that ID plus `:thumb`.

The chunked format derives a key per file from a random 32-byte salt. Each 64 KiB chunk has its own
tag. The nonce holds the chunk number and a final flag, and every chunk authenticates the header and
context, so chunks can't be changed, reordered, repeated, moved to another file or cut off.

Rotate before one scope has sealed 2³² values under one version, which is the limit for random IVs.

## Opening and sealing

```rust,ignore
let ring = Keyring::load(&providers, &registry.list().await?).await;
let sealed = ring.seal_string(&Context::message(channel_id), body)?;
let body = ring.open_string(&Context::message(channel_id), &sealed)?;
```

| Error | Meaning |
| --- | --- |
| `NotSealed` | A legacy row that was never encrypted. Nothing passes it through silently |
| `UnknownFormat`, `UnknownVersion` | An envelope format, or a key version, that this server doesn't know |
| `NotConfigured`, `KeyUnavailable` | The version is registered but its key isn't configured, or its manager failed |
| `WrongKey` | The configured key failed the version's recorded check. No data was tried |
| `Unauthentic` | The tag didn't match. The key was right if `key_proven` is set |
| `WrongContext`, `Tampered` | From `diagnose`, see below |

**A single GCM tag can't tell a wrong record ID from altered bytes.** `Keyring::diagnose` takes the
contexts that a value might belong to instead. It returns `WrongContext` if one of them opens it and
`Tampered` if none does. Use it in the importer and for support, not on every read.

Sealing needs an active version whose key has been proven, so a changed key can't produce data that
nothing opens later.

For attachments use `ChunkSealer`. To read, collect bytes until `FileHead::parse` returns a head:

- `Chunked`: feed the rest to `ChunkOpener`. Whatever it outputs is authentic. Abort the response if
  `finish` fails, because the file is then incomplete.
- `Whole`, from 1.x: read the object twice. `WholeVerifier` checks the tag and `WholeOpener` decrypts
  the second read, and stops if the object changed in between. Both use about 1 MiB of memory.

To convert a 1.x file, pipe `WholeOpener` into `ChunkSealer`, open the result, then swap the object.

## Recognizing without storing

`Keyring::fingerprint` is an HMAC-SHA256 under a key that is derived for one purpose, as
`aulora-mac-v1.<version>.<tag>`. A plain hash of something short, such as a message or a code, lets
anyone with a copy of the database try guesses. This one needs the root key, which isn't in the database.

`Keyring::matches` uses the version that the value names, so it also works after a rotation. If that
version's key is gone, it returns an error and never a no.

Random secrets of 128 bits and more, such as session tokens, can keep a plain hash. Don't use a
fingerprint for what must outlive its key version, because it can't be made again without the value.

## Root keys

`Providers::from_env` reads the 1.x variables. Differences from 1.x:

- An unknown `AULORA_EKM_PROVIDER` or an unusable `AULORA_ENCRYPTION_KEY` is an error. 1.x fell back
  to the local provider for the first.
- `AULORA_RETIRED_KEYS` configures historical versions. It is a JSON object from version to the
  variables that differ for it. An empty value unsets a variable.
- AWS requests are signed with Signature Version 4 and read `AWS_ACCESS_KEY_ID`,
  `AWS_SECRET_ACCESS_KEY` and optionally `AWS_SESSION_TOKEN`. 1.x could not sign them. Instance roles
  aren't supported.
- `GCP_KMS_KEY_NAME` can be a plain resource name. It still needs an access token in
  `EKM_PROXY_TOKEN`, which expires, so a restart needs a fresh one.

**Moving a local key into a key manager changes the root key.** 1.x derived a local root from
`AULORA_ENCRYPTION_KEY` but used an unwrapped key directly, even when it was the same 32 bytes. Give
the managed key a new version and keep the old one:

```sh
AULORA_EKM_PROVIDER=vault
AULORA_ENCRYPTION_KEY_VERSION=2
AULORA_RETIRED_KEYS='{"1":{"AULORA_EKM_PROVIDER":"local"}}'
```

If a 1.x server changed its key or provider without a new version, that version holds data under two
roots. Open the older rows with a second `Keyring` loaded from the old settings.

The server's `HttpClient` must verify TLS and must not follow redirects. `Remote` applies one timeout
to the whole unwrap, follows only 307 and 308 on the same origin, never redirects a signed request,
and caps the response. Provider errors hold a status code at most.

## Versions and rotation

`REGISTRY_SQL` creates the registry. It stores no key material, only a sealed constant per version
that proves its key. `Keyring::readiness` reports each version as `Ready`, `Unproven` or `Blocked`
with the reason. After a restart that is what the server can really read.

To rotate, configure the new version, keep the old one in `AULORA_RETIRED_KEYS`, restart and call
`rotate`. It

1. fetches the new key and records the version as pending with its check
2. fetches the key of **every** version again and opens each check, as a restart would
3. activates the version in one transaction and retires the old one.

Any failure leaves the old version active. Call `rotate` again to continue. Rotating back to a retired
version undoes it. If several server processes run, restart all of them with the new configuration
first. Each of them calls `Keyring::refresh` once another version is active. `Keyring::retry` asks again for
versions whose manager was away, and for nothing else.

A new version of an unchanged local key gives new data keys but no protection if that key leaked.

`reseal` then moves text columns to the active version. It replaces a row only after opening the old
envelope and the new one, and only if the row hasn't changed. It saves a cursor after each page and
stops at the first row that fails. The server's [`reseal.rs`](../../backend/src/reseal.rs) runs it for every
sealed column, counts what fails and goes on after it, and says when no row needs the old key any more. Keep
the key for as long as a backup needs it.

**Import from 1.x.** Load the ring with every version found in the data, verify the records by opening
them, then call `attest`. Rotation is refused until each version has been proven that way.

## Second factors

Both open M2 decisions are settled here.

**Encryption.** TOTP secrets and backup codes use the 1.x text envelope with the scopes `factor.totp`
and `factor.backup` and the account ID as the record. The key version is in the envelope, and account
and purpose are authenticated. They rotate and re-seal like any other column, with
`Purpose::context`. `Keyring::convert_factor` replaces the imported `SHA-256(BETTER_AUTH_SECRET)`
sealing. It returns the new envelopes only after both old values opened and both new ones opened to
the same content. If it fails, store the account as `recovery_required`. Remove `BETTER_AUTH_SECRET`
once every factor is converted.

```rust,ignore
let sealed = ring.convert_factor(&auth_secret, account, LegacyFactor { secret, backup_codes })?;
let secret = ring.open_totp_secret(account, &sealed.totp_secret)?;
// Lock the row first, and store the re-sealed codes in the same transaction.
let mut codes = ring.open_backup_codes(account, &sealed.backup_codes)?;
let accepted = codes.redeem(submitted);
```

**Deletion.** `FACTOR_GUARD_SQL` creates the `factors` table and triggers that refuse to weaken it.
Copy it into an identity migration. Without a grant, Postgres rejects

- deleting a confirmed factor, including through `ON DELETE CASCADE`
- setting it back to `pending`, or clearing or replacing its secret
- moving it to another account
- leaving `recovery_required`, which only a `verified_recovery` grant allows
- truncating the table, always.

A grant is a row in `factor_removals`. Postgres sets its times: it lasts ten minutes and works once,
for one account. Insert it only after a verified second factor (`authorized_removal`, also for account
deletion) or a completed recovery (`verified_recovery`), with the ID of that verification as `proof`.
The transaction that uses it must name it:

```sql
SELECT set_config('aulora.factor_removal', $grant_id, true);
DELETE FROM factors WHERE account = $1;
```

A password reset inserts no grant, so it can't remove a factor even by mistake. The identity package
must also

- add foreign keys from `account` to its accounts table, and from `proof` to its verifications
- derive "needs a second factor" from this table. A second copy of that flag would not be guarded.

The guard only holds with the [database roles](#database-roles) below.

The guard stops mistakes, partial flows and direct writes. It can't stop a compromised server, which
could insert a grant. One gap is left on purpose: a new secret under **another** key version looks
like a re-seal, because Postgres can't see the plaintext.

## Database roles

**The installer must set up two Postgres roles. The server must not connect as the role that owns the
factor tables,** because an owner can drop or disable the guard's triggers.

| Role | Used by | Rights |
| --- | --- | --- |
| Migration role | Setup and upgrades only | Owns the schema and every table and function in it |
| Server role | The running server | `LOGIN` and the grants below. Not a superuser, not a member of the migration role, and owner of nothing |

Give each its own password and connection string, and don't pass the migration one to the server. After
the migrations, the migration role grants exactly this:

```sql
GRANT USAGE ON SCHEMA public TO aulora_server;
GRANT SELECT, INSERT, UPDATE, DELETE ON factors TO aulora_server;
GRANT SELECT, INSERT ON factor_removals TO aulora_server;
GRANT SELECT, INSERT, UPDATE ON encryption_keys, reseal_cursors TO aulora_server;
```

The names and schema are examples. The server role also needs `CONNECT` on the database, which Postgres
gives to every role by default. Don't use `GRANT ALL`, `ON ALL TABLES` or default privileges that cover
these tables: `UPDATE` on `factor_removals` would let the server reuse a grant. The server role needs no
rights on the guard's functions. Other packages add grants for their own tables.

## Passwords

`password::verify` accepts Better Auth's scrypt hashes and Argon2id. `password::hash` writes Argon2id
with 19 MiB, two passes and one lane. After a successful login, replace the hash if `needs_rehash` says
so, and only if the stored hash is still the one that was verified. Both functions block for tens of
milliseconds. Call them from a blocking thread behind a limit.

## Secrets in memory

`Secret` and `RootKey` are wiped on drop and print as `[redacted]`. AES key schedules, derived keys and
buffered file plaintext are wiped too. Not wiped: the internal state of the HKDF, HMAC and GHASH
crates, copies that `serde_json` makes while parsing, and text that `open_string` returns.

1.x cached opened text because it decrypted whole pages again on every change. That cache isn't ported.
It would keep message text in memory to save microseconds.

## Tests

`fixtures/v1.json` holds values that the 1.x TypeScript and Better Auth sealed with synthetic keys.
CI runs `fixtures/generate.ts` and fails if its output differs. To change it, edit the generator, then
copy the new file from the failed job's log or artifact. The Postgres tests need
`AULORA_TEST_DATABASE_URL` and are skipped without it.
