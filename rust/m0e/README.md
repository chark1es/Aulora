# M0e: calls on a real LiveKit server

A harness for the [two-device call](../../docs/rust-redesign/architecture.md#m0-work-packages)
and the operator benchmark. It runs the [call engine](../crates/media/README.md)
itself, with a [stand-in](src/control.rs) for the server's call control.

**No M0e result exists yet.** CI runs a short version with synthetic media on one
machine, which shows that the harness and the engine work together. The runs that
count need the owner's devices.

## What CI checks

`aulora-m0e smoke` starts two participants against LiveKit 1.14.1, once directly
and once through a relay, coturn, with nothing direct allowed. Each hears the other's
tone and sees the other's colour, after which:

- a screen is shared with its sound, and moves to VP8 for a viewer who needs it
- the room is deleted, and both come back with new grants
- the server restarts, and both recover (direct run only)
- one moves to a second device, and the first is told why it stopped
- the other is removed, falls silent and can't join again
- LiveKit refuses the token of the old seat, of the removed member and one that
  expired, and still accepts a valid one

**A call contacts nobody else.** LiveKit names public STUN servers of other
companies in every join answer, and CI fails if one packet goes to such a server
during the direct run.

Then `bench` runs 30-second cases to exercise the measurements, one of them in two
halves as if from two machines. It fails if the picture is too easy to encode.

### When only the relayed call fails

`smoke --path relay` can end with `no media connection` although *Ask the relay for an
address* passed. Read *The relay's first packets*: in a healthy run the client's
packets to port 3478 come out of a relay port towards 7882, and **7882 answers that
port**.

**One cause is known.** In
[this run](https://github.com/chark1es/Aulora/actions/runs/52238798058) LiveKit had
opened 7882 on Docker's bridge too, and had picked that socket for the call. Its
checks came from port 16758, because Docker rewrote their address, and it logged
`Dropping packet` for all that came through the relay. A direct call survives that,
so only the relayed one failed. [livekit.yaml](livekit.yaml) now leaves the bridge
out, and CI checks that it does.

An earlier run failed the same way on a machine at AWS. Its log didn't have these
lines yet, so whether that was the same is open.

### The short run's numbers

**Not Checkpoint evidence.** Everything shared one GitHub-hosted `ubuntu-24.04`
runner with 4 cores for 30 seconds a case, in a development build. From
[this run](https://github.com/chark1es/Aulora/actions/runs/52212938993) of
`9a163d79` on 2026-12-28:

| | 2 audio, direct | 2 video, direct | 2 video, relay | 4 video, direct |
| --- | --- | --- | --- | --- |
| Client's peak memory | 35 MiB | 165 MiB | 164 MiB | 203 MiB |
| Client's mean CPU, of one core | 3% | 48% | 48% | 23% |
| Server's peak memory | 96 MiB | 85 MiB | 93 MiB | 99 MiB |
| Server's CPU, of all cores | 1% | 1% | 2% | 2% |
| Each camera, at the size that is watched | | 1.50 Mbps, 720p | 1.49 Mbps, 720p | 0.40 Mbps, 360p |
| Into the server, everyone together | 0.16 Mbps | 4.32 Mbps | 4.47 Mbps | 3.28 Mbps |
| Out of the server, everyone together | 0.16 Mbps | 3.12 Mbps | 3.30 Mbps | 5.91 Mbps |
| Traffic for each participant-hour | 0.067 GiB | 1.557 GiB | 1.630 GiB | 0.963 GiB |
| Disconnects | 0 | 0 | 0 | 0 |

For clients and cameras the table has the highest memory and CPU and the lowest
rate. The cameras show [the picture below](#the-picture) and reach the encoder's
target.

## The picture

The cost of video is mostly traffic, so what the cameras show decides it. `bench`
draws a room with some detail, a figure that sways, talks and waves, and sensor
noise. It comes from a seed in [synthetic.rs](../crates/media/src/synthetic.rs), and
nobody was recorded. It is drawn before the call and then only copied, so drawing it
isn't in the client's CPU. The pictures take about 66 MB of each client's memory.

**The rate taken as realistic is the encoder's own target**, 1.5 Mbps at 720p30 plus
0.55 Mbps for the two smaller sizes. A live encoder lowers its compression until it
fills the target, and the noise and motion of a real camera leave it enough to do.
Two published numbers are close to that total of 2.05 Mbps:

- LiveKit's [benchmark](https://docs.livekit.io/transport/self-hosting/benchmark/)
  measured 233 kB/s, or 1.86 Mbps, from one publisher of looping 720p clips with
  simulcast.
- LiveKit's SDK gives 720p30 a target of 1.7 Mbps before the smaller sizes.

After ten seconds each camera must send at least 70% of the target for the size that
the others watch. That is 720p for two people. More share the window, so they watch
360p, whose target is 0.4 Mbps, and the server asks the cameras to stop sending
720p. Below 70% the run fails as `not evidence`, and the worksheet says why. It says
so too when the participants used more than 85% of the machine's cores, or when the
run was shorter than 30 minutes.

## Run it

Build from `rust/crates/media`, as its README says, with `--release`. Set
`LIVEKIT_URL`, `LIVEKIT_API_KEY` and `LIVEKIT_API_SECRET`. Without them it uses
the public test values in [livekit.yaml](livekit.yaml), whose server takes calls
only from its own machine and needs `--node-ip` with that machine's address.

**For `--path relay`** also set `TURN_URLS`, `TURN_USERNAME` and `TURN_CREDENTIAL`.
The engine uses only relays that it is given, never LiveKit's own. A sign-in for the
installer's coturn, which has to last longer than the run:

```sh
export TURN_URLS="turn:relay.example:3478?transport=udp"
export TURN_USERNAME="$(($(date +%s) + 7200)):m0e"
export TURN_CREDENTIAL="$(printf %s "$TURN_USERNAME" \
  | openssl dgst -sha1 -hmac "$TURN_SECRET" -binary | base64)"
```

Warnings go to standard error. `M0E_LOG_FILE=run.log` also keeps what the SDK and
the engine log in detail. Tokens are cut out, but addresses are not.

`aulora-m0e turn` asks the relay for an address and prints it. That
proves a real allocation, but not that packets pass through it: only a call does.

**Two devices**, 30 minutes for each pair, started within five minutes of each
other. The measurement begins once both are in:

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

Eight cameras need a strong machine. To split them, give each machine a part of the
same call, within five minutes:

```sh
# On the server's machine
aulora-m0e bench --call eight --participants 8 --first 0 --here 2 --media video \
  --path direct --seconds 1800 --sfu-pid "$PID" --sfu-cores 2 --out results
# On another machine, with LIVEKIT_URL and the key and secret set
aulora-m0e bench --call eight --participants 8 --first 2 --here 6 --media video \
  --path direct --seconds 1800 --out results
```

Then copy the second machine's `results` into the first one's and run `worksheet`,
which puts the parts of a call together and says if any are missing.

**The CPU they need** hasn't been measured for eight. Four took 0.22 of a core each,
and more people mean more pictures to decode. Each run prints the cores that its
participants used, and the worksheet has them per participant. Before a long run, do one of 30 seconds with `--participants 8` and multiply: the machine
needs that many cores and a fifth more. On Linux the CSV and the summary also have
the encoder's part of a client's CPU.

## What it judges

| | Limit | Judged on |
| --- | --- | --- |
| Client memory | 800 MiB peak, 50 MiB growth after minute 5 | every run; growth past 5 minutes |
| Client CPU | 150% mean | runs past 5 minutes |
| Server memory | 512 MiB peak | every run with `--sfu-pid` |
| Server CPU | 80% of `--sfu-cores` over any 60 seconds | runs of a minute or more |
| Disconnects | none | every run |

The worksheet counts the bytes that participants measured on the wire, once each.
The second hop of a relay stays on the machine if LiveKit runs there too. Otherwise
add the relay's traffic. `--sfu-pid` measures LiveKit alone, without the relay. The
server's hourly rate is printed, not divided, because how many rooms share a server is the operator's decision.
