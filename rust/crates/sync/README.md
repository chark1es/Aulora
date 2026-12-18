# Send order

For one author using one locked journal, successful operations commit in
durable enqueue order. The server processes commands serially on each
socket. Current-epoch sends can pipeline even when an earlier Ack is lost.
On reconnect the worker replays the outstanding prefix before new work.
Each completed write starts its own 600–800 ms retry timer. An Ack removes
only its operation. A process restart restores order and resets timers.

An uncertain save blocks transmission until confirmed. An old-epoch send
blocks later sends even before Expired arrives. Checking then waits for
history. An Ack clears the entry. Absent waits for explicit retry with the
same body and ID at the original position under the current epoch. A
Conflict marks the entry Failed and releases successors. Explicit resend
of a Failed entry creates a new message with a new ID at the tail.

This guarantee covers one profile and stream. See the
[server runbook](../../server/README.md) for the multi-device limitation.
