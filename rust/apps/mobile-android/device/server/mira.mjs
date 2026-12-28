// Mira, for the checks of calls. She is in a browser, with LiveKit's own client, so a fault of
// our engine can't hide behind the same fault on her side. checks/call.rs tells her over a line
// what to do, and asks what she sees and hears.
//
// It also puts TLS in front of LiveKit, with the certificate of the stage. A phone in the world
// only ever gets such an address, and has to find out itself whether to trust it.
//
// usage: mira.mjs <folder with cert.pem, key.pem and conversation.json>
// Needs NODE_EXTRA_CA_CERTS with the authority of the stage's certificate.
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import net from "node:net";
import { dirname, join } from "node:path";
import tls from "node:tls";
import { PASSWORD, post as send } from "./people.mjs";

const FRONT = 38444;
const LINE = 38445;
const PAGE = 38446;
/** What she plays, in hertz. */
const TONE = 440;
const RATE = 48_000;

const folder = process.argv[2];
const read = (name) => readFileSync(join(folder, name), "utf8");
const { channel } = JSON.parse(read("conversation.json"));
// Bun decides where they are.
const own = createRequire(join(import.meta.dirname, "../../../../../apps/web/package.json"));

tls
  .createServer({ cert: read("cert.pem"), key: read("key.pem") }, (phone) => {
    const livekit = net.connect(7880, "127.0.0.1");
    phone.pipe(livekit).pipe(phone);
    for (const [one, other] of [[phone, livekit], [livekit, phone]]) {
      one.on("error", () => other.destroy()).on("close", () => other.destroy());
    }
  })
  .on("tlsClientError", (error) => console.log(`a client gave up: ${error.message}`))
  .listen(FRONT, "127.0.0.1");

const client = join(dirname(own.resolve("livekit-client")), "livekit-client.esm.mjs");
http
  .createServer((request, reply) => {
    const isClient = request.url === "/livekit-client.mjs";
    reply.writeHead(200, { "content-type": isClient ? "text/javascript" : "text/html" });
    reply.end(isClient ? readFileSync(client) : "<!doctype html><title>Mira</title>");
  })
  .listen(PAGE, "127.0.0.1");

let token;
const post = (path, data) => send(path, data, token);
const ask = (name, args) => post(`/v2/query/${name}`, args);
const run = (name, args) => post("/v2/command", { op: randomUUID(), epoch: Date.now(), name, args });

const me = await post("/v2/auth/sign-in", { email: "owner@example.test", password: PASSWORD });
token = me.token;

const browser = await own("@playwright/test").chromium.launch({
  channel: "chromium",
  args: ["--autoplay-policy=no-user-gesture-required"],
});
const page = await browser.newPage({ ignoreHTTPSErrors: true });
page.on("console", (line) => console.log(`page: ${line.text()}`));
page.on("pageerror", (error) => console.log(`page: ${error}`));
await page.goto(`http://localhost:${PAGE}/`);

/** In the page. */
async function comes({ url, token, tone }) {
  const { Room, Track } = await import("/livekit-client.mjs");
  const audio = new AudioContext();
  await audio.resume();
  const room = new Room();
  // Chromium decodes only what something plays.
  room.on("trackSubscribed", (track) => track.attach());
  await room.connect(url, token);
  const oscillator = new OscillatorNode(audio, { frequency: tone });
  const volume = new GainNode(audio, { gain: 0.4 });
  const out = audio.createMediaStreamDestination();
  oscillator.connect(volume).connect(out);
  oscillator.start();
  await room.localParticipant.publishTrack(out.stream.getAudioTracks()[0], {
    source: Track.Source.Microphone,
    dtx: false,
  });
  window.seat = { room, audio };
}

/** In the page: what comes from the phone within a second. */
async function listens() {
  const [other] = window.seat?.room.remoteParticipants.values() ?? [];
  const publication = other?.getTrackPublication("microphone");
  const track = publication?.track;
  if (!track?.receiver) return { packets: 0, mutedThere: publication?.isMuted ?? null };
  const packets = async () => {
    const all = [...(await track.receiver.getStats()).values()];
    return all.find((entry) => entry.type === "inbound-rtp")?.packetsReceived ?? 0;
  };
  const { audio } = window.seat;
  const source = audio.createMediaStreamSource(new MediaStream([track.mediaStreamTrack]));
  const analyser = new AnalyserNode(audio, { fftSize: 8192, smoothingTimeConstant: 0 });
  source.connect(analyser);
  const before = await packets();
  await new Promise((done) => setTimeout(done, 1000));
  const bins = new Float32Array(analyser.frequencyBinCount);
  analyser.getFloatFrequencyData(bins);
  source.disconnect();
  // It can end within that second, and then nothing comes any more.
  if (!track.receiver) return { packets: 0, mutedThere: null };
  let peak = 1;
  for (let at = 1; at < bins.length; at += 1) if (bins[at] > bins[peak]) peak = at;
  return {
    packets: (await packets()) - before,
    mutedThere: publication.isMuted,
    hertz: Math.round((peak * audio.sampleRate) / 8192),
    // Silence has no level, and JSON no infinity.
    decibels: Number.isFinite(bins[peak]) ? Math.round(bins[peak]) : null,
  };
}

/** In the page: how many pictures come from the phone's camera or screen within a second, and their
 * size the right way up. */
async function watches(source) {
  const [other] = window.seat?.room.remoteParticipants.values() ?? [];
  const track = other?.getTrackPublication(source)?.track;
  const nothing = { frames: 0, width: 0, height: 0 };
  if (!track?.receiver) return nothing;
  const frames = async () => {
    const all = [...(await track.receiver.getStats()).values()];
    return all.find((entry) => entry.type === "inbound-rtp")?.framesDecoded ?? 0;
  };
  const before = await frames();
  await new Promise((done) => setTimeout(done, 1000));
  // It can end within that second, such as when the phone takes its other camera.
  if (!track.receiver) return nothing;
  const [video] = track.attachedElements;
  return {
    frames: (await frames()) - before,
    width: video?.videoWidth ?? 0,
    height: video?.videoHeight ?? 0,
  };
}

/** In the page: a camera that sees nothing but green, which is 00c800. It comes in the light and
 * color that calls have unless they say otherwise, BT.601 from 16 to 235, or it is painted, and then
 * the browser chooses. */
async function shows(isPainted) {
  const { Track } = await import("/livekit-client.mjs");
  const [width, height] = [640, 360];
  let at = 0;
  let [track, paint, ends] = [null, null, () => {}];
  if (isPainted) {
    const canvas = document.createElement("canvas");
    Object.assign(canvas, { width, height });
    const pen = canvas.getContext("2d");
    paint = () => {
      // A canvas only gives a picture when something in it has changed.
      pen.fillStyle = `rgb(0 ${200 + (at++ % 2)} 0)`;
      pen.fillRect(0, 0, width, height);
    };
    [track] = canvas.captureStream(15).getVideoTracks();
  } else {
    track = new MediaStreamTrackGenerator({ kind: "video" });
    const writer = track.writable.getWriter();
    const light = width * height;
    const data = new Uint8Array(light * 1.5);
    data.fill(117, 0, light).fill(70, light, light * 1.25).fill(54, light * 1.25);
    const colorSpace = {
      primaries: "smpte170m", transfer: "smpte170m", matrix: "smpte170m", fullRange: false,
    };
    paint = () => {
      const timestamp = Math.round(performance.now() * 1000);
      const form = { format: "I420", codedWidth: width, codedHeight: height, timestamp, colorSpace };
      writer.write(new VideoFrame(data, form)).catch(() => {});
    };
    ends = () => writer.close().catch(() => {});
  }
  paint();
  const painting = setInterval(paint, 66);
  const source = Track.Source.Camera;
  await window.seat.room.localParticipant.publishTrack(track, { source });
  window.seat.hides = async () => {
    clearInterval(painting);
    await window.seat.room.localParticipant.unpublishTrack(track);
    await ends();
  };
}

/** How much of what the emulator's speaker plays is her tone, in thousandths, over a second. */
async function speaker() {
  const recorder = spawn("parec", [
    "--device=phone_out.monitor", "--raw", "--format=s16le", `--rate=${RATE}`, "--channels=1",
  ]);
  const parts = [];
  recorder.stdout.on("data", (part) => parts.push(part));
  const failed = new Promise((_, fail) => recorder.once("error", fail));
  await Promise.race([new Promise((done) => setTimeout(done, 1500)), failed]);
  recorder.kill();
  const bytes = Buffer.concat(parts);
  const count = Math.min(RATE, bytes.length >> 1);
  let [real, imaginary, power] = [0, 0, 0];
  for (let at = 0; at < count; at += 1) {
    const sample = bytes.readInt16LE(2 * at);
    const angle = (2 * Math.PI * TONE * at) / RATE;
    real += sample * Math.cos(angle);
    imaginary += sample * Math.sin(angle);
    power += sample * sample;
  }
  const share = power ? (2 * (real ** 2 + imaginary ** 2)) / (count * power) : 0;
  return { samples: count, tone: Math.round(1000 * share) };
}

let seat = null;
async function films(isPainted) {
  await page.evaluate(shows, isPainted);
  await run("calls.set_media", { ...seat, camera: true });
  return {};
}
const start = () => run("calls.start", { channel, kind: "voice", client: "mira-in-a-browser" });
const does = {
  /** Starts the call of the conversation with Theo, or comes into the one that there is. */
  async enter() {
    const entry = await start();
    if (entry.type !== "joined") throw new Error(`she can't come in: ${entry.type}`);
    seat = { call: entry.call.id, generation: entry.generation };
    const granted = await ask("calls.grant", seat);
    if (granted.type !== "grant") throw new Error(`she gets no way in: ${granted.type}`);
    const { url, token } = granted.grant;
    await page.evaluate(comes, { url, token, tone: TONE });
    await run("calls.set_media", { ...seat, muted: false });
    return { created: entry.created };
  },
  /** What the server says about the phone, and what arrives from it. */
  async look() {
    const { participants } = await ask("calls.get", { call: seat.call });
    const others = participants.filter(({ user }) => user !== me.user);
    const muted = others[0]?.media.muted ?? null;
    return { people: others.length, muted, ...(await page.evaluate(listens)) };
  },
  /** The same about the phone's camera. */
  async watch() {
    const { participants } = await ask("calls.get", { call: seat.call });
    const other = participants.find(({ user }) => user !== me.user);
    return { camera: other?.media.camera ?? null, ...(await page.evaluate(watches, "camera")) };
  },
  /** And about its screen. */
  async screen() {
    const { participants, sharer } = await ask("calls.get", { call: seat.call });
    const other = participants.find(({ user }) => user !== me.user);
    const shares = Boolean(other) && sharer === other.user;
    return { shares, ...(await page.evaluate(watches, "screen_share")) };
  },
  speaker,
  camera: () => films(false),
  /** The same green, but painted. */
  canvas: () => films(true),
  async dark() {
    await run("calls.set_media", { ...seat, camera: false });
    await page.evaluate(() => window.seat.hides());
    return {};
  },
  async leave() {
    if (!seat) return {};
    const old = seat;
    seat = null;
    await page.evaluate(async () => {
      await window.seat?.room.disconnect();
      await window.seat?.audio.close();
      window.seat = null;
    });
    await run("calls.leave", old);
    return {};
  },
  /** Ends the conversation's call for everyone. Nothing says whether there is one, so she
   * goes in, or starts it, which rings on the phone for a moment. */
  async end() {
    await does.leave();
    const entry = await start();
    if (entry.type !== "joined") throw new Error(`she can't come in: ${entry.type}`);
    await run("calls.end", { call: entry.call.id });
    return { left: !entry.created };
  },
};

net
  .createServer((line) => {
    let text = "";
    line.on("error", () => {});
    line.on("data", async (part) => {
      text += part;
      if (!text.endsWith("\n")) return;
      const wish = text.trim();
      const answer = await Promise.resolve()
        .then(() => does[wish]())
        .catch((error) => ({ error: String(error) }));
      console.log(`${wish}: ${JSON.stringify(answer)}`);
      line.end(JSON.stringify(answer));
    });
  })
  .listen(LINE, "127.0.0.1", () => console.log("Mira is there"));
