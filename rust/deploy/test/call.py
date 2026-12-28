"""A call between two people whose networks let nothing through but the call relay.

    call.py <LiveKit> <relay> <seconds>       with LIVEKIT_KEY, LIVEKIT_SECRET and TURN_SECRET

One sends a tone and a green picture, and the other has to hear and see them. Both use
LiveKit's own SDK, told to take relayed ways only. It fails if nothing came in time."""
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


def only_the_relay(who):
    """As the server signs people in to the relay."""
    name = f"{int(time.time()) + 300}:{who}"
    password = hmac.new(relay_secret.encode(), name.encode(), hashlib.sha1).digest()
    server = rtc.IceServer(urls=[relay], username=name, password=base64.b64encode(password).decode())
    ways = rtc.RtcConfiguration(ice_transport_type=rtc.IceTransportType.TRANSPORT_RELAY, ice_servers=[server])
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


async def ways(room):
    """Which kinds of addresses of its own this side has, and whom it reaches."""
    found = await room.get_rtc_stats()
    own, other = set(), set()
    for one in [*found.publisher_stats, *found.subscriber_stats]:
        kind = one.WhichOneof("stats")
        if kind == "local_candidate":
            own.add(one.local_candidate.candidate.candidate_type)
        elif kind == "remote_candidate":
            other.add(one.remote_candidate.candidate.address)
    return own, other


async def call():
    alice, bob, came = rtc.Room(), rtc.Room(), asyncio.Queue()

    @bob.on("track_subscribed")
    def arrived(track, publication, _):
        came.put_nowait((track, publication))

    await bob.connect(url, token("bob"), only_the_relay("bob"))
    await alice.connect(url, token("alice"), only_the_relay("alice"))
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
        own, other = await ways(room)
        # 3 is a relayed one. Any other would mean that this proves nothing.
        assert own == {3}, f"it had other ways than the relay: {own}"
        print(f"relayed to {', '.join(sorted(other))}", flush=True)
    for task in sending:
        task.cancel()


async def main():
    try:
        await asyncio.wait_for(call(), patience)
    except TimeoutError:
        return f"nothing came through the relay in {patience:.0f} seconds"
    except Exception:
        return traceback.format_exc()
    return None


why = asyncio.run(main())
if why:
    print(why, file=sys.stderr)
sys.stdout.flush()
sys.stderr.flush()
# The SDK's threads would go on.
os._exit(1 if why else 0)
