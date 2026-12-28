# What a client's error log leaves out

Every client keeps a short log of what went wrong, on the device and in memory. Somebody can copy or save it, and may
put it into a public issue. [`redact`](src/lib.rs) takes out what could identify a person, a server or a secret:
addresses, links, hosts, file paths, IDs, tokens and passwords. It rather takes out too much.

It is a second line of defence. Never write message text, names or credentials into a log.

The desktop's log is in [`diagnostics`](../ui-gpui/src/diagnostics.rs), and the web's in
[`log`](../../web/crates/client/src/log.rs).
