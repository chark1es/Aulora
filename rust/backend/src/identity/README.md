# Identity

Accounts, sign-in, second factors, sessions, the first owner and sign-in settings. The wire types
and every address are in [`aulora_api::identity`](../../../crates/api/src/identity.rs).

## What must stay true

- **One answer.** An unknown address, a wrong password and an account without a password look the
  same, and all of them cost one Argon2id and one scrypt check. Registration, reset and "send the
  code again" answer the same for a taken and a free address. Its owner learns the rest by mail.
- **An address is proven before it counts.** An account with a password exists only after the
  mailed code. The code works only with the secret that the asking client got.
- **Single use is one statement.** Every token is stored as a digest, and the mailed code as a keyed one,
  because eight digits can be guessed. Each is used up by `DELETE … RETURNING`
  or under a row lock, together with what it allows. It is valid while `expires_at > now`.
- **A checked password must still be the current one** when the session starts, so a sign-in can't
  slip in behind a password change.
- **Whatever ends sessions first ends the sign-ins that wait for a second factor.** One in its last step
  holds its row, so the end waits for it and then finds its session too. `sessions::end` does both, and
  `end_replaced` also removes links for a new password. A sign-in with a provider holds the row of that
  identity in the same way, so whoever removes the identity finds the session.
- **A ban outlives the account.** `create` and `link` refuse what belonged to somebody who is banned, once it is
  proven. Deleting the account and disconnecting a provider call `access::keep_out` before anything goes.
- **Every way in asks for the second factor,** providers included. 1.x didn't ask after a provider.
- **Limits by network use `limit::take_from`,** which also counts the /56 and the /48 around an IPv6 address.
- **Failures count.** Limits use a connection of their own, and a wrong code commits its count
  before the request fails.

## Joining accounts

A provider identity is the pair of issuer and subject. A known one always opens its own account,
whatever its address says later. A new one joins the account with the same address if the provider
says that the address is verified, or `OIDC_TRUST_EMAIL` vouches for the provider. Otherwise the
person must type a mailed code first.

Microsoft's plain `email` claim never counts as verified, because any tenant can write any address.

If nobody had proven the address of the existing account, whoever set it up may be someone else. A
sign-in from outside then removes its password, providers and sessions, and a reset by mail removes
its providers. The answer and a mail both say what went. The second factor stays. This can only
concern accounts from 1.x and the first owner.

Nothing goes if the person starts from the account itself. They can confirm their address with a
mailed code, or connect a provider with `/v2/auth/connect`. That is the same visit as for a sign-in,
collected by a session that recently confirmed itself. The provider must use the account's address.

## Providers

`GET /v2/auth/start` sends the system browser to a provider, and the callback keeps what it learned
for two minutes. Only the client that knows the verifier can collect it with `/v2/auth/exchange`.
Nothing is created or linked before that. The callback addresses are those of 1.x, so operators
don't have to register new ones.

## Sessions

A session ends 30 days after its last use. A native client keeps its token, and a browser gets a cookie
that its scripts can't read.

**Why a session is over.** Its device has to know whether to delete what somebody wrote there. So a 401 has a
`reason` beside its `code`, and so has the socket's last frame, `signInRequired`. It is
[`SessionOver`](../../../crates/api/src/lib.rs), and stands in the session's own row.

| Reason | When | The device |
| --- | --- | --- |
| `ended` | Signed out, from there or elsewhere. Also once the account is deleted or disabled, or was removed or banned after its session had ended in another way | Deletes everything |
| `password_changed` | The password was changed or reset, or went when somebody proved that the address is theirs | Keeps the sealed drafts |
| `ran_out` | Nobody used it for 30 days | Keeps them |
| none | The server doesn't know, or a second factor was recovered | Keeps them |

- **A restore gives no reason,** because it can't tell what has happened since the backup. Whatever ends sessions
  without saying why does the same, so forgetting it costs nobody their drafts. A reason from before the backup
  stands, also if its account has no place in the workspace any more: it can have come back since.
- **It is known for 90 days after the end,** for a phone that lay in a drawer. Meanwhile the row says whose it was, when
  it began and ended, and why, and no longer which device it was. After that the server doesn't know the token any more.
- **Only whoever shows the token hears it.** A made-up one is answered like none at all, and so is the cookie of an
  ended session: a browser sends that for the next person too. The answer says nothing about other sessions, or who did
  it.
- **Being removed or banned ends no session.** The person stays signed in without a place in the workspace, and the
  client hears that from its streams.

**How long the cookie lives.** 400 days, the most that browsers accept, counted from each sign-in. This
says nothing about the session: only the server knows when that ends. No answer renews the cookie, so
somebody who uses Aulora daily has to sign in again after 400 days. A renewal could meet the cookie of
the next person, as the following part explains.

**Answers and the cookie.** An answer can arrive after somebody else has signed in in the same browser.
So no answer deletes the cookie, and only a new session sets it. The cookie of an ended session is
treated like an unknown one and like none at all. The next sign-in replaces it.

If a sign-in also ends older sessions, its cookie goes out at once and the body follows three seconds
later. A proxy that holds back the headers brings the old delay back. nginx is told not to. Two
sign-ins in one browser at the same moment can still arrive in the other order, and the later answer
wins. The server can't prevent that with one cookie.

**When the answer comes.** Whatever ends the access of somebody or something else answers after three
seconds, and then nothing more reaches the ended sessions: another device, all others, a new password,
a removed account. Signing oneself out answers right after the commit. That promises less:

- No request that starts after the answer works with this session.
- Its open sockets, also in other tabs and at other servers, can still get what was allowed before,
  for less than two seconds. After that nothing more comes, and they close.
- The answer to a command that the socket had sent before can come later than that.

## Second factors

Authenticator codes (SHA-1, six digits, 30 seconds, one step of drift) and ten backup codes. A step
is accepted once. Five wrong codes in a row rest the factor for 15 minutes.

The database refuses to delete or weaken a confirmed factor without a grant that works once. The
trigger comes from [the crypto crate](../../../crates/crypto/README.md#second-factors). It holds
because the server's role owns none of these tables. A grant follows only

- a code of the factor itself
- deleting the account, from a session that recently showed the factor
- an owner who recently confirmed (`identity.recover_factor`), or
- an operator at the machine: `aulora recover-factor <email>`.

A password reset makes no grant and signs nobody in.

## First start

`aulora setup-token` prints a token that works for a day, and `--rotate` replaces it. `SETUP_TOKEN`
sets a fixed one of at least 16 characters. `OWNER_EMAIL` and `OWNER_PASSWORD` claim the server
without anyone at a screen. Nobody else can join until an owner's test mail was accepted by a relay.

A rejected claim is in the audit log as `setup.claim.rejected`, with the reason and the network address,
and never with what was tried. An hour gets 20 entries, and the newest one counts the others as `more`.
Tries on a server that has an owner aren't logged, as in 1.x.

## Mail

An owner's settings, or `RESEND_API_KEY`, or `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`,
`SMTP_PASSWORD` and `SMTP_TLS` (`starttls`, `implicit` or `none`), with `AULORA_EMAIL_FROM`. The
SMTP gateway of 1.x isn't needed. Unlike 1.x, STARTTLS is required and never optional, and a password
is never sent without encryption.
