# Send order

For one author using one locked journal, successful operations commit in
durable enqueue order. The server processes commands serially on each
socket. Current-epoch sends can pipeline even when an earlier Ack is lost.
On reconnect the worker replays the outstanding prefix before new work.
Each completed write starts its own 600–800 ms retry timer. An Ack removes
only its operation. Both Send and Check acknowledgements pass the original
sequence to the UI. The UI places the row immediately in server order.
Only events and snapshots advance the subscription cursor, so an earlier
event can still arrive between two confirmed sends. Restart restores order
and resets socket timers.

An uncertain save blocks transmission until confirmed. An old-epoch send
blocks later sends even before Expired arrives. Checking then waits for
history. An Ack clears the entry. Absent automatically queues the same body and ID
at the original position for durable binding to the current epoch.
Allow five automatic requeues per entry. Delay the first by 600 ms,
double the base each time and add up to one third jitter. The fifth delay
has a 9.6 s base and a maximum of about 12.8 s.
Restart preserves the count and restarts that delay for a queued retry.
The next Absent or a Conflict marks the entry Failed, announces “Message
not sent” and releases successors. Try again creates a new message with
a new ID and a fresh retry budget at the tail.

This guarantee covers one profile and stream. See the
[server runbook](../../server/README.md) for the multi-device limitation.

**Open M2 decision on late commits.** `Check` reads committed history at
one instant. `Absent` does not fence writes for the operation ID. An
authorized old-epoch Send can stall past the eight-second deadline, then
commit after a reconnect and an Absent reply. The same-ID retry under
the new epoch can then receive Conflict even with an identical body.
The UI can show “Not sent” for a committed message and Try again can
duplicate it under a new ID. Decide whether Check must serialize with
in-flight writes or a reauthorized, identical resend can recover the
original Ack across epochs. Test both commit orders, changed bodies and
revoked access before changing the receipt contract.

## Response deadlines

Subscribe waits for Ready. Only an advancing cursor extends catch-up.
After Ready, a cursor advance or a matching operation reply extends the
eight-second session deadline. An idle Pong extends it only when no reply
is awaited. Each Send or Check also has eight seconds from its first
completed write on this socket to a matching reply. Retransmission,
unrelated events and other replies cannot reset that timer. Expiry of
either deadline closes the socket and starts normal reconnect.

Profile opening and initial restore run synchronously before the worker
starts. The writer thread handles submissions. The worker dispatches
journal locks and filesystem writes to Tokio's blocking pool. A timeout
can drop the socket while a write is running. It cannot interrupt the OS
write. The job owns its reserved UI notification and finishes before a
reconnected session can use the journal. A permanently stuck disk can
therefore still prevent recovery. Terminal denial waits for purge and
notification. Diagnostic stderr and bounded frame parsing are synchronous.
