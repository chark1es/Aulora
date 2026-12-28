# Sealed pushes

`aulora-web-push` seals a push so that only the phone or browser it is for can read it, and not the push service in
between: [RFC 8291](https://www.rfc-editor.org/rfc/rfc8291), in the one record that
[RFC 8188](https://www.rfc-editor.org/rfc/rfc8188) calls `aes128gcm`. The server seals for UnifiedPush, and the Android
app opens it.

| Type | Who has it |
| --- | --- |
| `Receiver` | The phone: a key pair and a second secret. `to_bytes` is for a sealed file, and nothing else |
| `Recipient` | The server: the public half and the second secret, as `p256dh` and `auth` |

- **Every push has a key of its own.** The server makes a new pair for each, and forgets it.
- **All short ones have the same size,** 614 bytes, so the push service can't tell a call from a message.
- **What it doesn't say:** who sent it. Whoever has `p256dh` and `auth` can seal one, so the app trusts nothing in a push
  and asks its own server. A VAPID signature tells the push service who sends, and that is in the server.
- **The curve comes from `p256`,** because `ring` makes a key only for a single exchange and can't take one from a file.
  Its authors say that nobody independent has reviewed it. Everything else is `ring`.
- `Receiver::open` takes one record. A push has no room for more.

The tests have the example of RFC 8291.
