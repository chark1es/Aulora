# Rules for settings and administration

What every client has to decide in the same way about rights, settings, bots and the server. Pure functions over
the wire types of [`aulora-api`](../api/src/lib.rs): no network, no storage, no views and no clock. The server checks
everything again.

**Owner:** the settings worker.

| Module | What it decides |
| --- | --- |
| [`Rights`, `Why`](src/may.rs) | Who may do what, and why not, in words |
| [`Grants`](src/grants.rs) | Rights that two people change at the same time |
| [`words`](src/words.rs) | Rights, states and entries of the audit log, in words |
| [`amount`](src/amount.rs) | Limits in bytes, as people read and write them |
| [`secret`](src/secret.rs) | Tokens, invites and what an AI client needs, made on the device |
| [`bot`](src/bot.rs) | Names of files and variables, rights to think about, and what a deployment changes |
| [`features`](src/features.rs) | The parts of Aulora that a workspace switches on, and what the server lacks for them |
| [`audit`](src/audit.rs) | What an entry of the audit log is about, and what changed, in words |
| [`terms`](src/terms.rs) | How long a timeout or a ban lasts, own codes, and how often an invite works |
| [`variables`](src/variables.rs) | Which of the server's variables someone looks for |

It is part of a web page, so it takes no floating point and no tables of letters.
