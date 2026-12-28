# M0e: calls on a real LiveKit server

A harness for the [two-device call](../../docs/rust-redesign/architecture.md#m0-work-packages)
and the operator benchmark. It runs the [call engine](../crates/media/README.md)
itself, with a [stand-in](src/control.rs) for the server's call control.

**No M0e result exists yet.** CI runs a short version with synthetic media on one
machine, which shows that the harness and the engine work together. The runs that
count need the owner's devices.

## What CI checks

`aulora-m0e smoke` starts two participants against LiveKit 1.14.1, once directly
and once through forced TURN. Each hears the other's tone and sees the other's
colour, after which:

- a screen is shared with its sound
- the room is deleted, and both come back with new grants
- the server restarts, and both recover (direct run only)
- one moves to a second device, and the first is told why it stopped
- the other is removed, falls silent and can't join again
- LiveKit refuses the token of the old seat, of the removed member and one that
  expired, and still accepts a valid one

Then `bench` runs 15-second cases to exercise the measurements.

### The short run's numbers

**Not Checkpoint evidence.** Two synthetic participants and the server shared one
GitHub-hosted `ubuntu-24.04` runner for 15 seconds a case, in a development build.
From [this run](https://github.com/chark1es/Aulora/actions/runs/52205901890) of
`0668d563` on 2026-12-28:

| | 2 audio, direct | 2 video, direct | 2 video, relay |
| --- | --- | --- | --- |
| Each client's peak memory | not kept | 113 and 104 MiB | 109 and 105 MiB |
| Each client's mean CPU, of one core | not kept | 27% and 26% | 30% and 28% |
| Server's peak memory | 99 MiB | 99 MiB | 93 MiB |
| Server's CPU, of all cores | 1% | 2% | 3% |
| Into the server, everyone together | 0.13 Mbps | 3.10 Mbps | 3.14 Mbps |
| Out of the server, everyone together | 0.12 Mbps | 0.26 Mbps | 0.28 Mbps |
| Disconnects | 0 | 0 | 0 |

- **The traffic says nothing about real cameras.** The synthetic one shows a plain
  colour with a moving bar, which compresses to almost nothing. That is also true
  of a long `bench` run, so its worksheet understates what video costs.
- `bench` reports nearly every picture as dropped, because no window draws them.
  The count of pictures is the one to read: 25 to 28 a second here.

## Run it

Build from `rust/crates/media`, as its README says, with `--release`. Set
`LIVEKIT_URL`, `LIVEKIT_API_KEY` and `LIVEKIT_API_SECRET`. Without them it uses
the public test values in [livekit.yaml](livekit.yaml), whose server takes calls
only from its own machine and needs `--node-ip` with that machine's address.

Warnings go to standard error. `M0E_LOG_FILE=run.log` also keeps what the SDK and
the engine log in detail. Tokens are cut out, but addresses are not.

**Two devices**, 30 minutes for each pair, started within a minute of each other:

```sh
aulora-m0e join --call pair-1 --name mac --devices real --media video --seconds 1800 --out results
aulora-m0e join --call pair-1 --name win --devices real --media video --seconds 1800 --out results
```

The plan also asks for a scrolling chat during the call, which means running the
desktop app beside it. Each side writes a CSV row a second and a JSON summary.

**Operator benchmark**, on the server's own machine:

```sh
for n in 2 8; do for media in audio video; do for path in direct relay; do
  aulora-m0e bench --participants $n --media $media --path $path --seconds 1800 \
    --sfu-pid "$(docker inspect -f '{{.State.Pid}}' livekit)" --sfu-cores 2 --out results
done; done; done
aulora-m0e worksheet --out results --server-per-hour 0.02 --egress-per-gib 0.01
```

Eight synthetic cameras need a strong machine. If the participants starve the
server, start them elsewhere with `join` and the same `--call`.

## What it judges

| | Limit | Judged on |
| --- | --- | --- |
| Client memory | 800 MiB peak, 50 MiB growth after minute 5 | every run; growth past 5 minutes |
| Client CPU | 150% mean | runs past 5 minutes |
| Server memory | 512 MiB peak | every run with `--sfu-pid` |
| Server CPU | 80% of `--sfu-cores` over any 60 seconds | runs of a minute or more |
| Disconnects | none | every run |

The worksheet counts the bytes that participants measured on the wire, once each.
TURN runs inside LiveKit and its second hop stays on the machine. With a separate
TURN server, add its traffic. The server's hourly rate is printed, not divided,
because how many rooms share a server is the operator's decision.
