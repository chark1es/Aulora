"""A call between two people whose networks let nothing through but the call relay.

    call.py <LiveKit> <relay> <seconds> [any]     with LIVEKIT_KEY, LIVEKIT_SECRET and TURN_SECRET

One sends a tone and a green picture, and the other has to hear and see them. Both use
LiveKit's own SDK, told to take relayed ways only. It fails if nothing came in time, or if
anything could have gone past the relay. With `any` they may, so then it has to fail."""
import array
import asyncio
import base64
import hashlib
import hmac
import json
import math
import os
import sys
import time
import traceback

from livekit import rtc

url, relay, patience = sys.argv[1], sys.argv[2], float(sys.argv[3])
anyhow = sys.argv[4:] == ["any"]
key, secret, relay_secret = (os.environ[n] for n in ("LIVEKIT_KEY", "LIVEKIT_SECRET", "TURN_SECRET"))
ROOM = f"aulora-test-{os.urandom(6).hex()}"
WIDTH, HEIGHT, RATE = 320, 240, 48000


def token(who):
    def part(value):
        return base64.urlsafe_b64encode(json.dumps(value).encode()).rstrip(b"=")
    may = {"room": ROOM, "roomJoin": True, "canPublish": True, "canSubscribe": True}
    now = int(time.time())
    body = {"iss": key, "sub": who, "nbf": now - 5, "exp": now + 300, "video": may}
    signed = part({"alg": "HS256", "typ": "JWT"}) + b"." + part(body)
    tag = hmac.new(secret.encode(), signed, hashlib.sha256).digest()
    return (signed + b"." + base64.urlsafe_b64encode(tag).rstrip(b"=")).decode()


def through_the_relay(who):
    """As the server signs people in to the relay."""
    name = f"{int(time.time()) + 300}:{who}"
    password = hmac.new(relay_secret.encode(), name.encode(), hashlib.sha1).digest()
    server = rtc.IceServer(urls=[relay], username=name, password=base64.b64encode(password).decode())
    allowed = rtc.IceTransportType.TRANSPORT_ALL if anyhow else rtc.IceTransportType.TRANSPORT_RELAY
    ways = rtc.RtcConfiguration(ice_transport_type=allowed, ice_servers=[server])
    return rtc.RoomOptions(rtc_config=ways)


async def speak(source):
    size, at = RATE // 100, 0
    while True:
        wave = (int(12000 * math.sin(2 * math.pi * 440 * (at + i) / RATE)) for i in range(size))
        await source.capture_frame(rtc.AudioFrame(array.array("h", wave).tobytes(), RATE, 1, size))
        at += size


async def show(source):
    green = bytes([0, 200, 0, 255]) * (WIDTH * HEIGHT)
    while True:
        source.capture_frame(rtc.VideoFrame(WIDTH, HEIGHT, rtc.VideoBufferType.RGBA, green))
        await asyncio.sleep(1 / 15)


async def heard(track):
    async for event in rtc.AudioStream(track, sample_rate=RATE, num_channels=1):
        if max(event.frame.data, default=0) > 3000:
            return


async def seen(track):
    async for event in rtc.VideoStream(track, format=rtc.VideoBufferType.RGBA):
        frame = event.frame
        middle = (frame.height // 2 * frame.width + frame.width // 2) * 4
        red, green, blue = frame.data[middle : middle + 3]
        if green > 120 and red < 80 and blue < 80:
            return


# As stats.proto of the SDK numbers them.
PEER_REFLEXIVE, RELAYED = 2, 3


def past_the_relay(own):
    """Those of a side's own addresses that the relay didn't give out.

    LiveKit is behind Docker and answers with another address than the relay named. Then
    libwebrtc copies the relay's candidate, puts the new address in and calls it
    peer-reflexive (Connection::MaybeUpdateLocalCandidate). The copy still says how the
    relay is reached and what the relay had named. Only a port at a relay has the first."""
    given = {(one.address, one.port) for one in own if one.candidate_type == RELAYED}

    def relayed(one):
        copied = one.candidate_type == PEER_REFLEXIVE and one.HasField("relay_protocol")
        return one.candidate_type == RELAYED or copied and (one.related_address, one.related_port) in given
    return [f"type {one.candidate_type} at {one.address}:{one.port}" for one in own if not relayed(one)]


async def ways(room):
    """Whom this side reached, or what its statistics say if they don't tell yet."""
    found, listed = await room.get_rtc_stats(), {}
    for one in [*found.publisher_stats, *found.subscriber_stats]:
        kind = one.WhichOneof("stats")
        if kind in ("local_candidate", "remote_candidate", "candidate_pair", "transport"):
            stats = getattr(one, kind)
            listed.setdefault(kind, {})[stats.rtc.id] = stats
    own = {name: one.candidate for name, one in listed.get("local_candidate", {}).items()}
    direct = past_the_relay(own.values())
    assert not direct, f"it could go past the relay: {', '.join(direct)}"
    pairs = {name: one.candidate_pair for name, one in listed.get("candidate_pair", {}).items()}
    transports = {name: one.transport for name, one in listed.get("transport", {}).items()}
    used = [pairs[one.selected_candidate_pair_id] for one in transports.values()
            if one.selected_candidate_pair_id in pairs]
    used = [pair for pair in used if pair.bytes_sent + pair.bytes_received > 0]
    # Every one of its own addresses is of the relay, as was seen above.
    others = listed.get("remote_candidate", {})
    if used and all(p.local_candidate_id in own and p.remote_candidate_id in others for p in used):
        return {others[pair.remote_candidate_id].candidate.address for pair in used}, None
    said = [f"{len(own)} addresses of its own"]
    said += [f"{name} chose {one.selected_candidate_pair_id or 'nothing'}" for name, one in transports.items()]
    said += [f"{name}: state {one.state}, {one.bytes_sent} bytes out, {one.bytes_received} in"
             for name, one in pairs.items()]
    return None, "; ".join(said)


async def reached(room):
    """Where this side's pictures and sound went. It could take no way but the relay."""
    # They have only just arrived, and the statistics can be older than that.
    for _ in range(20):
        there, said = await ways(room)
        if there:
            return there
        await asyncio.sleep(0.5)
    raise AssertionError(f"nothing says which way was taken: {said}")


async def call(alice, bob):
    came = asyncio.Queue()

    @bob.on("track_subscribed")
    def arrived(track, publication, _):
        came.put_nowait((track, publication))

    await bob.connect(url, token("bob"), through_the_relay("bob"))
    await alice.connect(url, token("alice"), through_the_relay("alice"))
    sound, picture = rtc.AudioSource(RATE, 1), rtc.VideoSource(WIDTH, HEIGHT)
    sending = [asyncio.create_task(speak(sound)), asyncio.create_task(show(picture))]
    for track, options in (
        (rtc.LocalAudioTrack.create_audio_track("voice", sound),
         rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_MICROPHONE)),
        (rtc.LocalVideoTrack.create_video_track("camera", picture),
         rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_CAMERA, video_codec=rtc.VideoCodec.VP8)),
    ):
        await alice.local_participant.publish_track(track, options)
    print("both are in the call, and one sends", flush=True)
    for _ in range(2):
        track, publication = await came.get()
        if track.kind == rtc.TrackKind.KIND_AUDIO:
            await heard(track)
            print("the other hears the tone", flush=True)
        else:
            await seen(track)
            assert publication.mime_type.lower() == "video/vp8", publication.mime_type
            print("the other sees the picture", flush=True)
    for room in (alice, bob):
        print(f"relayed to {', '.join(sorted(await reached(room)))}", flush=True)
    for task in sending:
        task.cancel()


async def main():
    rooms, why = [rtc.Room(), rtc.Room()], None
    try:
        await asyncio.wait_for(call(*rooms), patience)
    except TimeoutError:
        why = f"nothing came through the relay in {patience:.0f} seconds"
    except Exception:
        why = traceback.format_exc()
    # Gives the relay its addresses back. Otherwise it keeps them for ten minutes.
    for room in rooms:
        try:
            await asyncio.wait_for(room.disconnect(), 5)
        except Exception as fault:
            print(f"it didn't hang up: {fault!r}", file=sys.stderr)
    return why


why = asyncio.run(main())
if why:
    print(why, file=sys.stderr)
sys.stdout.flush()
sys.stderr.flush()
# The SDK's threads would go on.
os._exit(1 if why else 0)
