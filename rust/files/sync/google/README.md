# Google Drive adapter · M0d and M0f

The Drive API v3 behind the sync engine's [`Drive`](../src/drive.rs) trait.

**It has never talked to Google.** Its tests run against
[a fake of the HTTP API](tests/google/mod.rs), written from Google's documentation. The
[live checks](#owed-live) need the owner's test accounts, and none of them is claimed.

| Part | Holds |
| --- | --- |
| [`lib`](src/lib.rs) | Each method of the trait as one request, with its fields and parameters |
| [`http`](src/http.rs) | One request: quota, token, deadline, trace |
| [`upload`](src/upload.rs) | Resumable sessions: chunks, status queries, 308 and `Range` |
| [`error`](src/error.rs) | What each error of Drive's means to the engine |
| [`editors`](src/editors.rs) | Google Docs, Sheets and Slides through their own APIs, for a person who edits one |
| [`native`](src/native.rs) | Google Docs, Sheets and Slides: what they are, and exports of them. Read only |
| [`quota`](src/quota.rs) | Requests in flight for the project and each user, and the pause after a limit |
| [`wire`](src/wire.rs) | Drive's JSON. A missing field makes a reply unreadable |
| [`trace`](src/trace.rs) | What is known of a request afterwards |

## Rules it keeps

- **One scope, `drive.file`.** Every call works on a file the grant has picked or the
  app has made, or on a Changes log. There is no `drives.list` and no search.
- **Nothing is taken away.** No request deletes a file or a revision, and the only
  body `revisions.update` ever gets is `{"keepForever":true}`. Permissions are made or
  deleted only where the engine asks, which is on its own copies.
- **No retries of its own.** The engine journals each job's five and waits between
  them with full jitter. The one exception is a 401: the token is refreshed once. A
  chunk is never sent twice, not even then. Nothing below sends it again either: the
  HTTP client's own retries are off, and an upload's connection is not pooled, since
  hyper repeats a request that it thinks never left on a reused one.
- **Deadlines close the connection.** They cover waiting for a slot, the token, the
  request and its whole answer.
- **`supportsAllDrives=true`** goes with every file, change and permission call on a
  shared-drive item. The revision methods have no such parameter, and Google refuses
  unknown ones. Those calls name the drive in the trace instead (A10).
  `changes.list` on a shared drive also has `driveId` and
  `includeItemsFromAllDrives=true`.
- **Tokens go to one origin.** Redirects are not followed, and a session address
  anywhere else is refused. That address is treated as a token.
- **The trace** has the method, file ID, grant reference, drive, parameter, status,
  outcome and time. No token, session address, mail address, name or content is in it,
  in an error or in a `Debug`.
- **Copies are private** when made: no parent, and `ignoreDefaultVisibility=true`,
  since a Workspace may share new files with its domain.

The server supplies [`Tokens`](src/lib.rs): access tokens by the engine's opaque
reference, from grants it keeps encrypted. OAuth, the Picker and revoking a token at
Google belong to the connection service.

## Choices

- A 403 with a reason nobody expects is a refused request, not lost access. Before it
  stops a link the engine asks for the file itself.
- A 2xx that ends an upload is a completion whatever its body holds. A body that
  lacks a field, breaks off or cannot be read names no revision, which the engine
  records as G8 (K2, K4). A connection that ends before any status says nothing, so
  the engine asks the session what arrived, as Google advises for an interrupted
  upload.
- `Retry-After` is honoured up to 16 seconds. A request that would have to wait longer
  than its deadline is not sent, and counts as rate limited.
- A permission without an address stays in the list as somebody unknown, so a copy is
  withheld rather than shared with too few or too many.

## With real accounts

[`live.sh`](live.sh) runs what checkpoint C asks for: ten races on each kind of drive, the
eight failures, how long uploads of four sizes stay open, and 1,000 linked files with 20
refusals over the limit. Without anything after it, it says what it needs. **One person can
run it alone**, with Docker and Rust 1.100 on the computer. [The program](examples/live.rs) is
the real engine and this adapter on a database of its own.

- **Tokens come from the environment only.** No line that has one in it is printed, and
  nothing is written to disk. Don't put them into a command: a shell keeps those.
- **It touches no file but its own.** There is no way to name one. It makes each file, and
  refuses every request about another before it leaves. At the end its files are in the trash.
- **The second account saves in the real race**, after Aulora's last check and before the
  last part of the upload. Aulora isn't told of it. Afterwards the program looks whether
  Google has that version too, and says that apart.
- **All failures but F5 are made by the program,** which changes what Google has answered.
  The report says so.

| Setting | What it is |
| --- | --- |
| `AULORA_LIVE_CLIENT_ID`, `AULORA_LIVE_CLIENT_SECRET` | A client of the test project, of the kind "Web application". For the playground below it needs `https://developers.google.com/oauthplayground` as a redirect address |
| `AULORA_LIVE_REFRESH_A` | A refresh token of account A with the scope `drive.file` alone, as Aulora has it |
| `AULORA_LIVE_REFRESH_B` | One of account B with the scope `drive`, since B saves into files that A has made. Use an account without private files |
| `AULORA_LIVE_SHARED_DRIVE` | The ID of a shared drive where both may write |

[Google's playground](https://developers.google.com/oauthplayground) gives a refresh token:
under the gear choose "Use your own OAuth credentials", then the scope, then sign in with the
account. **Take both away again afterwards** in each account under "Third-party access".

Whether `drive.file` allows a new file at the top of a shared drive isn't documented. If the
program stops there with 404, that is a finding too.

[The same run against the stand-in](tests/live_run.rs) is a test, so that the program itself
is known to work, and to fail when Aulora loses a version.

## Owed live

For the owner's two test accounts, on My Drive and on a shared drive. Each measurement
of the gate's fixture (m) is among them.

- Revision methods work on shared-drive files without `supportsAllDrives` (A10).
- Whether the 2xx of a status query has a body (A5), and whether a completion names a
  later head (A4).
- Whether a resume after 308 makes exactly one revision (A6), whether a session goes on
  without `Authorization` (A15), and whether status queries keep it alive (A14).
- That the head, bytes and history of a file stay as they are until the last chunk.
- How long the last check and the end of an upload lie apart, by size. The engine keeps
  the times of every upload, and [`upload-windows.sql`](../upload-windows.sql) reports
  them with the median, the longest and how many are missing. They are of the server's
  clock, so let nobody set it during a run. What is still unclear after a lost answer
  has to be settled within ten minutes of the check.
- Whether a pin changes `modifiedTime` or `version` (A7), and what a client-set time
  does to a revision's.
- The error at 200 pins (A11), and the reasons in real 403 answers.
- Whether `permissions.list` answers under `drive.file` for a file the holder does not
  own, and what it shows of inherited and group access.
- That `ignoreDefaultVisibility` keeps a copy private in a Workspace that shares new
  files with its domain, and that `expirationTime` is taken on a copy in My Drive.
- That Changes under `drive.file` shows picked and app-made files, on both kinds of log.
- How long head reads, listings and Changes lag, and how often `version` moves on a
  busy file. The budgets rest on guesses until then.
- The production capture test (10/10), F1–F8, RT1–RT6, and revoke, reconnect and
  re-pick with real consent.
- Real quotas with many links.
- Exports: that `drive.file` allows them for picked documents, also on a shared drive, that
  `modifiedTime` moves with each change and not with a look, and what answers above 10 MB.
