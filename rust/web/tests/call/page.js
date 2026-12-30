// The page of the trial. It plays several people at once, each with an engine of
// their own, and answers what the driver asks. It only uses the interface that
// the real pages have, so another engine can take the same trial.
import init, { Call } from "/engine/call.js";

const people = new Map();
/** Those who use LiveKit's own client. */
const theirs = new Map();
const sounds = [];
const devices = [];
let audio;
/** How often a microphone or camera was asked for. */
let opened = 0;
/** What the next microphone gives, if not what the computer has. */
let speaks = null;
/** Whether that tone has the overtones of a voice, and how high one is. */
let hums = false;
const VOICE = 140;
/** How many of the next cameras give no pictures. */
let blind = 0;
const nevers = [];
/** Whether the next cameras show somebody in a room with a green wall. */
let sits = false;

// To find the elements that the engine plays sound with.
// `stuck` makes a browser that never begins to play, as one may do on a
// computer without a sound output.
let stuck = false;
window.Audio = class extends window.Audio {
  constructor() {
    super();
    sounds.push(this);
  }

  play() {
    return stuck ? new Promise(() => {}) : super.play();
  }
};

// To let somebody hear later what the server says, as on a slow line.
const lines = [];
window.WebSocket = class extends window.WebSocket {
  #hear = null;
  #kept = null;

  constructor(url, ...more) {
    super(url, ...more);
    const token = new URL(url, location.href).searchParams.get("access_token") ?? "";
    const claims = token.split(".")[1]?.replaceAll("-", "+").replaceAll("_", "/");
    this.who = claims ? JSON.parse(atob(claims)).sub : "";
    super.onmessage = (event) => (this.#kept ? this.#kept.push(event) : this.#hear?.(event));
    lines.push(this);
  }

  get onmessage() {
    return this.#hear;
  }

  set onmessage(hear) {
    this.#hear = hear;
  }

  hold(on) {
    const kept = this.#kept ?? [];
    this.#kept = on ? kept : null;
    if (!on) for (const event of kept) this.#hear?.(event);
  }
};

// The engine only says that a room can't be covered. Its thread says why.
const said = [];
window.Worker = class extends window.Worker {
  constructor(...args) {
    super(...args);
    this.addEventListener("message", ({ data }) => data?.failed && said.push(data.failed));
    this.addEventListener("error", (event) => said.push(`an error: ${event.message}`));
  }
};

/** Whether the browser never says that it has loaded what runs beside the page. */
let mute = false;
const load = window.Worklet?.prototype.addModule;
if (load) {
  window.Worklet.prototype.addModule = function (...args) {
    return mute ? new Promise(() => {}) : load.apply(this, args);
  };
}

const media = navigator.mediaDevices;
const camera = media?.getUserMedia?.bind(media);
if (media) {
  for (const name of ["getUserMedia", "getDisplayMedia"]) {
    const real = media[name]?.bind(media);
    if (!real) continue;
    media[name] = async (options) => {
      if (name === "getUserMedia") {
        opened += 1;
        if (options.audio && speaks) {
          const { track } = tone(speaks);
          speaks = null;
          devices.push(track);
          return new MediaStream([track]);
        }
        if (options.video && sits) {
          const { track } = somebody(640, 360);
          devices.push(track);
          return new MediaStream([track]);
        }
        // Live, and without a single picture, as a real camera can be too.
        if (options.video && blind > 0) {
          blind -= 1;
          // The track of a connection that never comes is live and has none. A
          // canvas that nobody draws on doesn't do: Chromium repeats its picture.
          const never = new RTCPeerConnection();
          nevers.push(never);
          const { track } = never.addTransceiver("video").receiver;
          devices.push(track);
          return new MediaStream([track]);
        }
      }
      const stream = await real(options);
      devices.push(...stream.getTracks());
      return stream;
    };
  }
}

/**
 * Takes away what the engine does for a shared screen, to see what each of it is
 * worth: `hint`, `keep`, `scale` and `steps`. With `film`, the browser hears that the
 * movement matters and not the letters.
 */
let without = [];
if (window.RTCPeerConnection) {
  const add = RTCPeerConnection.prototype.addTransceiver;
  RTCPeerConnection.prototype.addTransceiver = function (track, init) {
    const encodings = init?.sendEncodings ?? [];
    if (without.length && track.kind === "video" && encodings.length === 1) {
      if (without.includes("hint")) track.contentHint = "";
      if (without.includes("film")) track.contentHint = "motion";
      if (without.includes("scale")) delete encodings[0].scaleResolutionDownBy;
      if (without.includes("steps")) delete encodings[0].scalabilityMode;
    }
    return add.call(this, track, init);
  };
  const set = RTCRtpSender.prototype.setParameters;
  RTCRtpSender.prototype.setParameters = function (parameters, ...rest) {
    if (without.includes("keep")) delete parameters.degradationPreference;
    return set.call(this, parameters, ...rest);
  };
}

const later = (ms) => new Promise((done) => setTimeout(done, ms));

const clock = new Worker("/clock.js");
const beats = new Map();
let begun_beats = 0;
clock.onmessage = ({ data: beat }) => {
  try {
    beats.get(beat)?.();
  } finally {
    clock.postMessage({ beat, drawn: true });
  }
};

/** Draws again and again, also while nobody looks at this page. Gives what ends it. */
function repeat(draw, every) {
  begun_beats += 1;
  const beat = begun_beats;
  beats.set(beat, draw);
  clock.postMessage({ beat, every });
  return () => {
    beats.delete(beat);
    clock.postMessage({ beat });
  };
}

class Person {
  constructor(name, { identity = name, relayOnly = false }) {
    this.identity = identity;
    this.name = name;
    this.log = [];
    this.now = { state: "", people: {}, tracks: {}, mine: {}, speaking: {}, sound: "plays", voice: false };
    this.grants = 0;
    this.pictures = new Map();
    this.made = new Map();
    this.call = new Call(this, relayOnly);
  }

  note(...what) {
    this.log.push([Math.round(performance.now()), ...what]);
  }

  // What the engine tells a page.

  grant() {
    this.grants += 1;
    this.note("grant");
    fetch(`/test/grant?name=${encodeURIComponent(this.name)}`)
      .then(async (reply) => {
        if (reply.status === 403) return this.call.refuse();
        const { path, token, relays } = await reply.json();
        this.call.grant(`${location.origin.replace("http", "ws")}${path}`, token, relays);
      })
      // The engine asks again after a while.
      .catch(() => this.note("no answer about a grant"));
  }

  state(state) {
    this.note("state", state);
    this.now.state = state;
  }

  person(who, here) {
    this.note("person", who, here);
    if (here) this.now.people[who] = true;
    else delete this.now.people[who];
  }

  track(who, source, state) {
    this.note("track", who, source, state);
    this.now.tracks[`${who} ${source}`] = state;
  }

  picture(who, source, stream) {
    this.note("picture", who, source, Boolean(stream));
    const key = `${who} ${source}`;
    this.pictures.get(key)?.remove();
    this.pictures.delete(key);
    if (!stream) return;
    const video = document.createElement("video");
    Object.assign(video, { muted: true, autoplay: true, playsInline: true, srcObject: stream });
    video.width = 160;
    document.querySelector("#tiles").append(video);
    video.play().catch(() => {});
    this.pictures.set(key, video);
  }

  speaking(who, level) {
    this.now.speaking[who] = level;
  }

  connection() {}

  mine(source, state) {
    this.note("mine", source, state);
    this.now.mine[source] = state;
  }

  shaped(is) {
    this.note("shaped", is);
    this.now.shaped = is;
  }

  /** Our voice goes into the call, so a transcript may have it. */
  voice(goes) {
    this.note("voice", goes);
    this.now.voice = goes;
  }

  sound(sound) {
    this.note("sound", sound);
    this.now.sound = sound;
  }
}

const find = (name) => {
  const person = people.get(name);
  if (!person) throw new Error(`nobody is called ${name}`);
  return person;
};

const RATE = 15;
const COLORS = { red: [220, 30, 30], green: [30, 200, 30], blue: [40, 60, 230], yellow: [225, 215, 40] };

/** Whether pictures can be drawn here. Safari on a CI machine may not. */
let paints = true;

function paint(color, width, height) {
  const canvas = Object.assign(document.createElement("canvas"), { width, height });
  // In the page and read by the processor: Safari takes nothing from others when
  // the machine has no graphics hardware.
  canvas.style.width = "160px";
  document.querySelector("#tiles").append(canvas);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  let step = 0;
  const draw = () => {
    step += 1;
    context.fillStyle = `rgb(${COLORS[color].join(",")})`;
    context.fillRect(0, 0, width, height);
    // Something has to move, or a small layer looks like a large one that stands still.
    context.fillStyle = "white";
    for (let each = 0; each < 12; each += 1) {
      const x = (step * 9 + each * 97) % width;
      context.fillRect(x, height * 0.5 + ((each * 53) % (height * 0.4)), width / 20, height / 30);
    }
  };
  draw();
  const [track] = canvas.captureStream(RATE).getVideoTracks();
  const stop = repeat(draw, 1000 / RATE);
  return { track, drawn: () => step, end: () => (stop(), track.stop(), canvas.remove()) };
}

/** The same numbers in the same order, so that a picture can be drawn again. */
function dice(seed) {
  let state = seed + 1;
  return () => {
    state = (state * 48_271) % 2_147_483_647;
    return state / 2_147_483_647;
  };
}

const sheet = (width, height) =>
  Object.assign(document.createElement("canvas"), { width, height }).getContext("2d", {
    willReadFrequently: true,
  });
const grey = (light) => `rgb(${light}, ${light}, ${light})`;

/**
 * What is on a shared screen, drawn from the number of the picture alone. So whoever
 * sees it can draw what it should look like. In grey, because a call sends colours in
 * half the size, which would hide what the codec does.
 */
const scenes = {
  /** Small letters, which go on by a few lines every 30 pictures. */
  text(width, height) {
    const page = sheet(width, height);
    let drawn = -1;
    return (target, picture) => {
      const at = Math.floor(picture / 30) * 7;
      if (at !== drawn) {
        drawn = at;
        page.fillStyle = "white";
        page.fillRect(0, 0, width, height);
        page.fillStyle = grey(35);
        page.font = "15px sans-serif";
        for (let line = 0; line * 22 < height; line += 1) {
          const roll = dice(at + line);
          let words = "";
          while (words.length < 260) {
            const letter = () => String.fromCharCode(97 + Math.floor(roll() * 26));
            words += `${Array.from({ length: 2 + Math.floor(roll() * 8) }, letter).join("")} `;
          }
          page.fillText(words, 24, 70 + line * 22);
        }
      }
      target.drawImage(page.canvas, 0, 0);
    };
  },

  /** Everything moves, as in a film. */
  motion(width, height) {
    const side = 512;
    const tile = sheet(side, side);
    const roll = dice(1);
    tile.fillStyle = grey(128);
    tile.fillRect(0, 0, side, side);
    for (let each = 0; each < 500; each += 1) {
      tile.fillStyle = grey(Math.floor(roll() * 255));
      tile.globalAlpha = 0.5;
      tile.beginPath();
      tile.arc(roll() * side, roll() * side, 3 + roll() * 40, 0, Math.PI * 2);
      tile.fill();
    }
    return (target, picture) => {
      const [left, top] = [(picture * 11) % side, (picture * 5) % side];
      for (let y = -top; y < height; y += side) {
        for (let x = -left; x < width; x += side) target.drawImage(tile.canvas, x, y);
      }
    };
  },
};

/** The number of a picture, as black and white squares along its top, and its opposite. */
const SQUARE = 40;
const BITS = 16;
function number(target, picture) {
  for (let at = 0; at < BITS * 2; at += 1) {
    const bit = (picture >> (at % BITS)) & 1;
    target.fillStyle = (at < BITS) === Boolean(bit) ? "white" : "black";
    target.fillRect(at * SQUARE, 0, SQUARE, SQUARE);
  }
}

/** Reads it again, unless it can't be read. */
function numbered(pixels, width) {
  let picture = 0;
  for (let bit = 0; bit < BITS; bit += 1) {
    const light = (at) => pixels[((SQUARE / 2) * width + (at + 0.5) * SQUARE) * 4] > 127;
    if (light(bit) === light(bit + BITS)) return null;
    if (light(bit)) picture |= 1 << bit;
  }
  return picture;
}

/** A screen with one of the scenes on it. */
function screen(kind, width, height, rate) {
  const target = sheet(width, height);
  target.canvas.style.width = "160px";
  document.querySelector("#tiles").append(target.canvas);
  const scene = scenes[kind](width, height);
  let picture = 0;
  const draw = () => {
    picture += 1;
    scene(target, picture);
    number(target, picture);
  };
  draw();
  const [track] = target.canvas.captureStream(rate).getVideoTracks();
  const timer = setInterval(draw, 1000 / rate);
  return { track, end: () => (clearInterval(timer), track.stop(), target.canvas.remove()) };
}

/** Pictures of the browser's own false camera, where drawn ones don't work. */
async function film(width, height) {
  const wanted = { width: { ideal: width }, height: { ideal: height } };
  const stream = await camera({ video: wanted });
  const [track] = stream.getVideoTracks();
  return { track, end: () => track.stop() };
}

/** The colours of the Android app's check, with a dark and a light one near both ends. */
const KNOWN = ["000000", "ffffff", "00c800", "808080", "101010", "f0f0f0"];

/** They stand beside each other, each over the whole height. */
function known() {
  const canvas = Object.assign(document.createElement("canvas"), { width: 1280, height: 720 });
  // Read by the processor, as in `paint`. Safari gives "data:," for others there.
  const pen = canvas.getContext("2d", { willReadFrequently: true });
  KNOWN.forEach((color, at) => {
    pen.fillStyle = `#${color}`;
    pen.fillRect((at * 1280) / KNOWN.length, 0, 1280 / KNOWN.length + 1, 720);
  });
  return canvas;
}

/**
 * What our apps for desktop and phones see in such a picture. They read each one as BT.601
 * with light from 16 to 235, whatever it says of itself.
 */
async function as_apps_see(frame) {
  const { format, codedWidth, codedHeight } = frame;
  const written = `${format} ${JSON.stringify(frame.colorSpace)}`;
  if (!["I420", "NV12"].includes(format)) return { written, off: null, seen: "it isn't in planes" };
  const bytes = new Uint8Array(frame.allocationSize());
  const planes = await frame.copyTo(bytes);
  const at = (plane, x, y) => bytes[planes[plane].offset + y * planes[plane].stride + x];
  let off = 0;
  const seen = KNOWN.map((color, column) => {
    const x = Math.floor(((column + 0.5) * codedWidth) / KNOWN.length);
    // Above the head of whoever sits there.
    const y = Math.floor(codedHeight * 0.06);
    const [across, down] = [x >> 1, y >> 1];
    const light = 1.164383 * (at(0, x, y) - 16);
    const [blue, red] = (
      format === "I420"
        ? [at(1, across, down), at(2, across, down)]
        : [at(1, across * 2, down), at(1, across * 2 + 1, down)]
    ).map((value) => value - 128);
    const got = [
      light + 1.596027 * red,
      light - 0.391762 * blue - 0.812968 * red,
      light + 2.017232 * blue,
    ].map((value) => Math.max(0, Math.min(255, Math.round(value))));
    const wanted = color.match(/../g).map((part) => Number.parseInt(part, 16));
    const far = Math.max(...got.map((value, at) => Math.abs(value - wanted[at])));
    off = Math.max(off, far);
    return `${color} is ${got.map((value) => value.toString(16).padStart(2, "0")).join("")}, ${far} off`;
  });
  return { written, off, seen: seen.join("; ") };
}

/** The known colours as Chromium sends a canvas: BT.709 over the full range. */
function as_canvas_goes() {
  const [codedWidth, codedHeight] = [KNOWN.length * 16, 16];
  const [size, quarter] = [codedWidth * codedHeight, (codedWidth * codedHeight) / 4];
  const bytes = new Uint8Array(size + 2 * quarter);
  const values = KNOWN.map((color) => {
    const [red, green, blue] = color.match(/../g).map((part) => Number.parseInt(part, 16));
    const light = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    return [light, (blue - light) / 1.8556 + 128, (red - light) / 1.5748 + 128].map(Math.round);
  });
  for (let at = 0; at < size; at += 1) bytes[at] = values[(at % codedWidth) >> 4][0];
  for (let at = 0; at < quarter; at += 1) {
    const [, blue, red] = values[(at % (codedWidth / 2)) >> 3];
    bytes[size + at] = blue;
    bytes[size + quarter + at] = red;
  }
  const colorSpace = { primaries: "bt709", transfer: "bt709", matrix: "bt709", fullRange: true };
  return new VideoFrame(bytes, { format: "I420", codedWidth, codedHeight, timestamp: 0, colorSpace });
}

/** A drawn head with shoulders before a wall in green, which nobody may ever see. */
function somebody(width, height) {
  const canvas = Object.assign(document.createElement("canvas"), { width, height });
  canvas.style.width = "160px";
  document.querySelector("#tiles").append(canvas);
  const pen = canvas.getContext("2d", { willReadFrequently: true });
  let step = 0;
  const round = (color, x, y, wide, high) => {
    pen.fillStyle = color;
    pen.beginPath();
    pen.ellipse(width * x, height * y, width * wide, height * high, 0, 0, Math.PI * 2);
    pen.fill();
  };
  const draw = () => {
    step += 1;
    pen.fillStyle = `rgb(${COLORS.green.join(",")})`;
    pen.fillRect(0, 0, width, height);
    round("rgb(38, 51, 102)", 0.5, 1.04, 0.27, 0.4);
    round("rgb(199, 153, 128)", 0.5, 0.38, 0.1, 0.236);
    // Something has to move, or a browser sends fewer pictures.
    round("rgb(60, 80, 140)", 0.45 + (step % 10) / 100, 0.85, 0.02, 0.03);
  };
  draw();
  const [track] = canvas.captureStream(RATE).getVideoTracks();
  const stop = repeat(() => {
    if (track.readyState === "live") return draw();
    stop();
    canvas.remove();
  }, 1000 / RATE);
  return { track };
}

/** Pictures that a video element shows in some time. */
async function shown(track, milliseconds) {
  const video = document.createElement("video");
  Object.assign(video, { muted: true, playsInline: true, srcObject: new MediaStream([track]) });
  document.querySelector("#tiles").append(video);
  let count = 0;
  let last = -1;
  const look = setInterval(() => {
    if (video.currentTime !== last) count += 1;
    last = video.currentTime;
  }, 40);
  video.play().catch(() => {});
  await later(milliseconds);
  clearInterval(look);
  video.srcObject = null;
  video.remove();
  return Math.max(0, count - 2);
}

/** The colour in the upper left corner of a video, or why it can't be read. */
function corner(video) {
  let step = "canvas";
  try {
    const canvas = Object.assign(document.createElement("canvas"), { width: 16, height: 16 });
    const context = canvas.getContext("2d", { willReadFrequently: true });
    step = "drawImage";
    context.drawImage(video, 0, 0, 16, 16);
    step = "getImageData";
    const [red, green, blue] = context.getImageData(0, 0, 16, 16).data.slice((2 * 16 + 2) * 4);
    const far = ([r, g, b]) => (r - red) ** 2 + (g - green) ** 2 + (b - blue) ** 2;
    const [[color]] = Object.entries(COLORS).sort((one, two) => far(one[1]) - far(two[1]));
    return { color };
  } catch (error) {
    return { color: null, unread: `${step}: ${error.name}` };
  }
}

function tone(hertz) {
  const oscillator = new OscillatorNode(audio, { frequency: hertz });
  if (hums) {
    // The overtones of a voice, each quieter than the one below it.
    const parts = Float32Array.from({ length: 25 }, (_, at) => (at ? 1 / at : 0));
    oscillator.setPeriodicWave(audio.createPeriodicWave(new Float32Array(25), parts));
  }
  const volume = new GainNode(audio, { gain: 0.4 });
  const out = audio.createMediaStreamDestination();
  oscillator.connect(volume).connect(out);
  oscillator.start();
  const [track] = out.stream.getAudioTracks();
  return { track, end: () => (oscillator.stop(), track.stop()) };
}

/** The loudest frequency of a track, and how loud it is. */
async function listen(track) {
  const source = audio.createMediaStreamSource(new MediaStream([track]));
  const analyser = new AnalyserNode(audio, { fftSize: 8192, smoothingTimeConstant: 0 });
  source.connect(analyser);
  await later(450);
  const bins = new Float32Array(analyser.frequencyBinCount);
  analyser.getFloatFrequencyData(bins);
  source.disconnect();
  let peak = 0;
  for (let at = 1; at < bins.length; at += 1) if (bins[at] > bins[peak]) peak = at;
  return { hertz: Math.round((peak * audio.sampleRate) / 8192), level: Math.round(bins[peak]) };
}

const stats = async (from, type) =>
  [...(await from.getStats()).values()].filter((entry) => entry.type === type);

const kindOf = (source) => (source === "camera" || source === "share" ? "video" : "audio");

/** What brings a picture to somebody. */
function receiverOf(person, who, source) {
  const track = person.pictures.get(`${who} ${source}`)?.srcObject.getVideoTracks()[0];
  const [, receiving] = person.call.connections();
  return receiving?.getReceivers().find((each) => each.track === track);
}

/** The numbers about a picture at one end, with the name of its codec. */
async function measured(end, type) {
  if (!end) return {};
  const all = await end.getStats();
  const entry = [...all.values()].find((each) => each.type === type) ?? {};
  return { ...entry, codec: all.get(entry.codecId)?.mimeType?.toLowerCase() };
}

function senderOf(person, source) {
  const [sending] = person.call.connections();
  const made = person.made.get(source)?.track;
  return sending
    .getSenders()
    .find((sender) => (made ? sender.track === made : sender.track?.kind === kindOf(source)));
}

const trial = {
  /** After a click, so that the browser allows sound. */
  async ready() {
    const steps = [];
    /** One step, whose name is in the answer if it doesn't end. */
    const step = async (name, work, otherwise) => {
      const began = performance.now();
      let late = false;
      const limit = later(8_000).then(() => {
        late = true;
        return otherwise;
      });
      const result = await Promise.race([Promise.resolve().then(work), limit]);
      steps.push(`${name} ${late ? "NEVER ENDED" : `${Math.round(performance.now() - began)} ms`}`);
      return result;
    };
    await step("engine", () => init());
    audio = await step("audio context", () => new AudioContext());
    // Without a sound output this may never end, and only the tones need it.
    await step("sound output", () => audio.resume());
    paints = await step(
      "drawn pictures",
      async () => {
        const picture = paint("red", 320, 180);
        const count = await shown(picture.track, 1_500);
        picture.end();
        return count > 0;
      },
      false,
    );
    const list = (await step("devices", () => media?.enumerateDevices(), [])) ?? [];
    return {
      steps,
      paints,
      agent: navigator.userAgent,
      calls: typeof RTCPeerConnection === "function",
      // Only Chromium lets a page read a picture byte by byte.
      reads: "MediaStreamTrackProcessor" in window,
      streams: "MediaStreamTrackGenerator" in window,
      chromium: "userAgentData" in navigator,
      devices: Boolean(media?.getUserMedia),
      picker: Boolean(media?.getDisplayMedia),
      sound: audio.state,
      rate: audio.sampleRate,
      inputs: list.filter((device) => device.kind.endsWith("input")).length,
    };
  },

  async open(name, options) {
    const person = new Person(name, options);
    people.set(name, person);
    person.call.allow(options.allow);
    person.call.join();
  },

  async look(name) {
    const person = find(name);
    return { ...person.now, grants: person.grants };
  },

  async log(name) {
    return people.get(name)?.log ?? [];
  },

  async names() {
    return [...people.keys()];
  },

  /** Any method of the call by its name. */
  async does(name, method, ...options) {
    return find(name).call[method](...options);
  },

  async paints(name, source, color, width, height) {
    const { call, made } = find(name);
    const old = made.get(source);
    const picture = paints ? paint(color, width, height) : await film(width, height);
    made.set(source, picture);
    call.send(source, picture.track, width, height, RATE);
    if (old) setTimeout(old.end, 1000);
  },

  async plays(name, source, hertz) {
    const { call, made } = find(name);
    const old = made.get(source);
    const sound = tone(hertz);
    made.set(source, sound);
    call.send(source, sound.track, 0, 0, 0);
    if (old) setTimeout(old.end, 1000);
  },

  /** Speaks this tone into a microphone, with this level and a gate that opens there. */
  async speaks(name, hertz, gain, open) {
    speaks = hertz;
    return find(name).call.filtered(true, gain, open, false);
  },

  /** The same with the network that takes noise away, and a voice that it knows for one. */
  async hums(name) {
    speaks = VOICE;
    hums = true;
    try {
      return await find(name).call.filtered({}, 1, 0, true);
    } finally {
      hums = false;
    }
  },

  /** Without the network, as if it couldn't be loaded, or with a file that isn't one. */
  async breaks_network(file) {
    document.querySelector("meta[name=quiet]").content = file;
  },

  /** Sends what another call already sends. */
  async lends(name, to, source, width, height) {
    find(to).call.send(source, find(name).made.get(source).track, width, height, RATE);
  },

  /** What somebody sees: size, colour, and pictures decoded in half a second. */
  async sees(name, who, source) {
    const person = find(name);
    const video = person.pictures.get(`${who} ${source}`);
    if (!video) return null;
    const [track] = video.srcObject.getVideoTracks();
    const [, receiving] = person.call.connections();
    const receiver = receiving?.getReceivers().find((each) => each.track === track);
    if (!receiver) return null;
    const decoded = async () => (await stats(receiver, "inbound-rtp"))[0]?.framesDecoded ?? 0;
    const before = await decoded();
    await later(500);
    const frames = (await decoded()) - before;
    const size = { width: video.videoWidth, height: video.videoHeight };
    return { frames, ...size, ready: video.readyState, ...corner(video) };
  },

  /** Every sound that arrives and isn't silent, with the volume it has here. */
  async hears(name) {
    const [, receiving] = find(name).call.connections();
    if (!receiving) return [];
    const tracks = receiving
      .getReceivers()
      .map((receiver) => receiver.track)
      .filter((track) => track.kind === "audio" && track.readyState === "live");
    const heard = await Promise.all(
      tracks.map(async (track) => {
        const element = sounds.findLast((sound) => sound.srcObject?.getTracks().includes(track));
        if (!element) return null;
        const { hertz, level } = await listen(track);
        return { hertz, level, volume: element.muted ? 0 : element.volume, paused: element.paused };
      }),
    );
    return heard.filter((sound) => sound && sound.level > -65);
  },

  /** The codec in which a picture arrives. */
  async codec(name, who, source) {
    const { codec } = await measured(receiverOf(find(name), who, source), "inbound-rtp");
    return codec ?? null;
  },

  /** A picture over three seconds: where it is sent, or with `who`, where it arrives. */
  async flows(name, source, who = null) {
    const person = find(name);
    const end = who ? receiverOf(person, who, source) : senderOf(person, source);
    const type = who ? "inbound-rtp" : "outbound-rtp";
    const [done, work] = who ? ["framesDecoded", "totalDecodeTime"] : ["framesEncoded", "totalEncodeTime"];
    const before = await measured(end, type);
    await later(3_000);
    const after = await measured(end, type);
    const more = (key) => (after[key] ?? 0) - (before[key] ?? 0);
    const count = more(done);
    return { rate: count / 3, each: count ? (more(work) * 1000) / count : 0, came: more("framesReceived") / 3 };
  },

  async can_send(kind) {
    const { codecs } = RTCRtpSender.getCapabilities("video");
    return codecs.some((codec) => codec.mimeType.toLowerCase() === kind);
  },

  async can_show(kind) {
    const { codecs } = RTCRtpReceiver.getCapabilities("video");
    return codecs.some((codec) => codec.mimeType.toLowerCase() === kind);
  },

  /** The engine shares in VP9 only in Chromium. So another browser is measured with it too. */
  async passes_for_chromium() {
    if (!("userAgentData" in navigator)) {
      Object.defineProperty(navigator, "userAgentData", { value: {}, configurable: true });
    }
  },

  /** Shares a screen whose pictures can be compared with what arrives. */
  async screens(name, kind, width, height, rate) {
    const { call, made } = find(name);
    const picture = screen(kind, width, height, rate);
    made.set("share", picture);
    call.send("share", picture.track, width, height, rate);
  },

  /**
   * How well somebody sees such a screen, once its first seconds are over: compared
   * with what was drawn, in decibels, where more is better and 40 looks the same.
   */
  async judges(name, who, kind, width, height, milliseconds) {
    const [wide, high] = [SQUARE * BITS * 2, 400];
    const [got, right] = [sheet(wide, high), sheet(wide, high)];
    const scene = scenes[kind](width, height);
    const read = async () => {
      const share = senderOf(find(who), "share");
      const [sends, gets] = [
        await measured(share, "outbound-rtp"),
        await measured(receiverOf(find(name), who, "share"), "inbound-rtp"),
      ];
      return { at: performance.now(), sends, gets };
    };
    await later(5_000);
    const before = await read();
    const found = [];
    let unread = 0;
    while (performance.now() - before.at < milliseconds) {
      await later(350);
      const video = find(name).pictures.get(`${who} share`);
      if (!video?.videoWidth) continue;
      // One look for the number and the picture, or they could be of two pictures.
      const scale = video.videoWidth / width;
      got.drawImage(video, 0, 0, wide * scale, high * scale, 0, 0, wide, high);
      const seen = got.getImageData(0, 0, wide, high).data;
      const picture = numbered(seen, wide);
      if (picture === null) {
        unread += 1;
        continue;
      }
      scene(right, picture);
      const drawn = right.getImageData(0, 0, wide, high).data;
      let off = 0;
      const first = (SQUARE + 10) * wide * 4;
      for (let at = first; at < seen.length; at += 4) off += (seen[at] - drawn[at]) ** 2;
      const mean = off / ((seen.length - first) / 4);
      found.push(Math.min(60, 10 * Math.log10(255 ** 2 / Math.max(mean, 0.01))));
    }
    const after = await read();
    const seconds = (after.at - before.at) / 1000;
    const more = (end, key) => (after[end][key] ?? 0) - (before[end][key] ?? 0);
    const each = (end, time, pictures) =>
      ((more(end, time) * 1000) / Math.max(1, more(end, pictures))).toFixed(1);
    const { sends, gets } = after;
    return [
      `${gets.codec ?? "no codec"}, ${gets.frameWidth}x${gets.frameHeight}`,
      `${(more("gets", "framesDecoded") / seconds).toFixed(1)}/s`,
      `${Math.round((more("gets", "bytesReceived") * 8) / 1000 / seconds)} kbit/s`,
      found.length
        ? `${(found.reduce((all, one) => all + one, 0) / found.length).toFixed(1)} dB, at worst ${Math.min(...found).toFixed(1)}`
        : "nothing could be compared",
      `${each("sends", "totalEncodeTime", "framesEncoded")} ms to encode`,
      `${each("gets", "totalDecodeTime", "framesDecoded")} ms to decode`,
      `limited by ${sends.qualityLimitationReason ?? "not said"}`,
      `${found.length} looks, ${unread} not read`,
    ].join(", ");
  },

  /** Which sizes somebody sends: pictures in half a second for each. */
  async sends(name, source) {
    const sender = senderOf(find(name), source);
    if (!sender) return [];
    const read = async () =>
      new Map((await stats(sender, "outbound-rtp")).map((entry) => [entry.rid ?? "", entry]));
    const before = await read();
    await later(500);
    return [...(await read())].map(([rid, entry]) => ({
      rid,
      width: entry.frameWidth ?? 0,
      frames: (entry.framesSent ?? 0) - (before.get(rid)?.framesSent ?? 0),
      bytes: (entry.bytesSent ?? 0) - (before.get(rid)?.bytesSent ?? 0),
    }));
  },

  /** Everything that says why a picture stands still, at both ends. */
  async examines(name, who, source) {
    const person = find(name);
    const pick = (entry, keys) =>
      Object.fromEntries(keys.filter((key) => key in entry).map((key) => [key, entry[key]]));
    const video = person.pictures.get(`${who} ${source}`);
    if (video) {
      const [track] = video.srcObject.getVideoTracks();
      const [, receiving] = person.call.connections();
      const receiver = receiving.getReceivers().find((each) => each.track === track);
      const [inbound = {}] = receiver ? await stats(receiver, "inbound-rtp") : [];
      const keys = ["packetsReceived", "packetsLost", "packetsDiscarded", "framesReceived"];
      keys.push("framesDecoded", "keyFramesDecoded", "framesDropped", "framesAssembledFromMultiplePackets");
      keys.push("pliCount", "firCount", "nackCount", "freezeCount", "jitterBufferEmittedCount");
      keys.push("frameWidth", "frameHeight", "decoderImplementation", "timestamp");
      const element = { at: video.currentTime, ready: video.readyState, paused: video.paused };
      return { receives: pick(inbound, keys), element, muted: track.muted, track: track.readyState };
    }
    const sender = senderOf(person, source);
    if (!sender) return null;
    const keys = ["active", "framesEncoded", "keyFramesEncoded", "framesSent", "bytesSent"];
    keys.push("packetsSent", "frameWidth", "frameHeight", "framesPerSecond", "pliCount", "firCount");
    keys.push("nackCount", "qualityLimitationReason", "targetBitrate", "timestamp");
    // Whether this page is slowed down, before anything here wakes it.
    const page = { seen: document.visibilityState, focus: document.hasFocus() };
    page.drawn = person.made.get(source)?.drawn?.();
    const sizes = await stats(sender, "outbound-rtp");
    const { width, height, frameRate } = sender.track.getSettings();
    // Whether the device gives pictures at all, or only the connection gets none.
    const twin = sender.track.clone();
    const local = await shown(twin, 600);
    twin.stop();
    return {
      page,
      sends: Object.fromEntries(sizes.map((entry) => [entry.rid ?? "", pick(entry, keys)])),
      source: (await stats(sender, "media-source")).map((entry) => pick(entry, ["frames", "width", "height"])),
      track: { width, height, frameRate, state: sender.track.readyState, muted: sender.track.muted },
      local,
      encodings: sender.getParameters().encodings,
    };
  },

  /**
   * A shared screen from its first picture on, at both ends: a new entry whenever
   * the size or the reason for it changes, with the pictures and bits of that time.
   */
  async follows(name, who, milliseconds) {
    const began = performance.now();
    const spans = [];
    let sender;
    // Whoever sends several sizes is measured by the largest.
    const read = async (from, type) => {
      const all = from ? await stats(from, type) : [];
      return all.sort((one, two) => (two.frameWidth ?? 0) - (one.frameWidth ?? 0))[0] ?? {};
    };
    while (performance.now() - began < milliseconds) {
      const video = find(name).pictures.get(`${who} share`);
      const track = video?.srcObject.getVideoTracks()[0];
      const receiver = find(name)
        .call.connections()[1]
        ?.getReceivers()
        .find((each) => each.track === track);
      sender ??= theirs.get(who)?.sender() ?? (people.has(who) ? senderOf(find(who), "share") : null);
      const [sends, gets] = [await read(sender, "outbound-rtp"), await read(receiver, "inbound-rtp")];
      const now = {
        at: Math.round(performance.now() - began),
        sent: sends.frameWidth ? `${sends.frameWidth}x${sends.frameHeight}` : "nothing",
        shown: video?.videoWidth ? `${video.videoWidth}x${video.videoHeight}` : "nothing",
        why: sends.qualityLimitationReason ?? "not said",
        pictures: gets.framesDecoded ?? 0,
        bytes: sends.bytesSent ?? 0,
      };
      const last = spans.at(-1);
      if (last && last.sent === now.sent && last.shown === now.shown && last.why === now.why) {
        last.until = now;
      } else {
        spans.push({ ...now, until: now });
      }
      await later(100);
    }
    return spans.map(({ at, sent, shown, why, pictures, bytes, until }) => {
      const seconds = Math.max(0.1, (until.at - at) / 1000);
      const rate = ((until.pictures - pictures) / seconds).toFixed(1);
      const kilobits = Math.round(((until.bytes - bytes) * 8) / 1000 / seconds);
      return `${(at / 1000).toFixed(1)} s: sent ${sent}, shown ${shown}, ${rate}/s, ${kilobits} kbit/s, limited by ${why}`;
    });
  },

  async lacks(what) {
    without = what;
  },

  /** Shares a screen with LiveKit's own client, with nothing but its defaults. */
  async lets_them_share(name, width, height) {
    const { Room, Track } = await import("/livekit-client.mjs");
    const { path, token, relays } = await (
      await fetch(`/test/grant?name=${encodeURIComponent(name)}`)
    ).json();
    const room = new Room();
    await room.connect(`${location.origin.replace("http", "ws")}${path}`, token, {
      rtcConfig: { iceServers: relays },
    });
    const picture = paint("green", width, height);
    const seat = { room, picture, sender: () => null };
    theirs.set(name, seat);
    const source = Track.Source.ScreenShare;
    const { track } = await room.localParticipant.publishTrack(picture.track, { source });
    seat.sender = () => track.sender;
  },

  /** How the media goes: the kind of our end for each connection in use. */
  async routes(name) {
    const found = [];
    for (const connection of find(name).call.connections()) {
      const all = await connection.getStats();
      const pairs = [...all.values()].filter((entry) => entry.type === "candidate-pair");
      const transport = [...all.values()].find((entry) => entry.selectedCandidatePairId);
      const pair = transport
        ? all.get(transport.selectedCandidatePairId)
        : (pairs.find((each) => each.selected) ??
          pairs.find((each) => each.nominated && each.state === "succeeded"));
      if (pair) found.push(all.get(pair.localCandidateId)?.candidateType ?? "?");
    }
    return found;
  },

  /** As if the device was pulled out. */
  async unplugs(name, source) {
    senderOf(find(name), source).track.dispatchEvent(new Event("ended"));
  },

  /** Nothing can be done to a voice from now on, as in a browser that can't run it. */
  async breaks_filter(broken) {
    mute = broken === "mute";
    const file = broken === true ? "/missing.js" : "/voice.js";
    document.querySelector("meta[name=voice]").content = file;
  },

  /** Nothing that the server says to this person arrives until they aren't held any more. */
  async holds(name, on) {
    for (const line of lines) if (line.who === find(name).identity) line.hold(on);
  },

  /** Leaves while a microphone is still being opened. */
  async leaves_early(name, hertz) {
    const opening = trial.speaks(name, hertz, 0.5, 0);
    find(name).call.leave();
    return opening;
  },

  /** Leaves, and looks in the same breath at what would still go out. */
  async leaves_at_once(name) {
    const { call } = find(name);
    const [sending] = call.connections();
    const tracks = sending.getSenders().flatMap(({ track }) => track ?? []);
    call.leave();
    const live = tracks.filter((track) => track.readyState === "live");
    const kinds = (some) => some.map((track) => track.kind).sort();
    return { all: kinds(tracks), live: kinds(live) };
  },

  /** Devices that listen or look. One that is muted is on, and does neither. */
  async busy_devices() {
    const busy = devices.filter((track) => track.readyState === "live" && track.enabled);
    return busy.map((track) => track.kind);
  },

  /** Devices that are on, which is what the browser shows its mark for. */
  async open_devices() {
    return devices.filter((track) => track.readyState === "live").map((track) => track.kind);
  },

  async inputs(kind) {
    return (await media.enumerateDevices())
      .filter((device) => device.kind === kind)
      .map((device) => device.deviceId);
  },

  async shares(name, options, rate) {
    const before = devices.length;
    await find(name).call.share(options, rate);
    return devices.slice(before).map((track) => track.kind);
  },

  /** How long this browser takes to find a person in a picture. The numbers of a picture
   * make no difference to that. */
  async looks(file) {
    const reply = await fetch(`/engine/${file}.wasm`);
    if (!reply.ok) throw new Error(`${file} isn't there`);
    const { instance } = await WebAssembly.instantiate(await reply.arrayBuffer());
    const { cover_picture: picture, cover_look: look, memory } = instance.exports;
    const at = picture();
    const pixels = new Uint8Array(memory.buffer, at, 256 * 144 * 4);
    for (let byte = 0; byte < pixels.length; byte += 1) pixels[byte] = (byte * 31 + (byte >> 9)) % 256;
    // A browser makes the code faster while it runs.
    for (let warm = 0; warm < 15; warm += 1) look();
    let [count, all, longest] = [0, 0, 0];
    while (count < 60 && all < 4_000) {
      const began = performance.now();
      look();
      const took = performance.now() - began;
      [count, all, longest] = [count + 1, all + took, Math.max(longest, took)];
      if (count % 5 === 0) await later(0);
    }
    return { mean: all / count, longest, count };
  },

  /** A camera whose room is covered: with `true`, or why not. What stops later is noted. */
  async covers(name, what) {
    const person = find(name);
    sits = true;
    try {
      const told = (why) => person.note("uncovered", why);
      return await person.call.covered(true, what === "known" ? known().toDataURL("image/png") : what, told);
    } catch (error) {
      if (error?.message) said.push(`the page: ${error.message}`);
      return error?.name ?? String(error);
    } finally {
      sits = false;
    }
  },

  /**
   * Known colours behind nobody, through the thread itself: how each picture is written, what
   * an app sees in it, and how long one takes with everything around it.
   */
  async cover_writes() {
    const named = (name) => document.querySelector(`meta[name=${name}]`).content;
    const worker = new Worker(named("cover"));
    const picture = known().getContext("2d").getImageData(0, 0, 1280, 720);
    const wall = new OffscreenCanvas(1280, 720);
    const pen = wall.getContext("2d");
    pen.fillStyle = "rgb(190, 190, 190)";
    pen.fillRect(0, 0, 1280, 720);
    const COUNT = 60;
    let made = 0;
    const given = [];
    const readable = new ReadableStream(
      {
        pull(controller) {
          if (made === COUNT) return controller.close();
          const frame = new VideoFrame(wall, { timestamp: made * 33_333 });
          controller.enqueue(frame);
          made += 1;
          // The thread gets a copy of each, so these stay ours. The third last has gone there.
          given.push(frame);
          if (given.length > 3) given.shift().close();
        },
      },
      { highWaterMark: 1 },
    );
    const times = [];
    let last = null;
    const all = Promise.withResolvers();
    const writable = new WritableStream({
      write(frame) {
        last?.close();
        last = frame;
        times.push(performance.now());
        if (times.length === COUNT) all.resolve();
      },
    });
    worker.onmessage = ({ data }) => {
      if (data.failed) all.reject(new Error(data.failed));
      if (data.slow) all.reject(new Error(`it can't keep up, after ${times.length} pictures`));
    };
    worker.onerror = () => all.reject(new Error("the thread stopped"));
    const stream = { readable, writable };
    const message = { program: named("cover-program"), behind: { picture }, stream };
    worker.postMessage(message, [readable, writable]);
    try {
      await Promise.race([
        all.promise,
        later(30_000).then(() => Promise.reject(new Error(`${times.length} of ${COUNT} pictures came`))),
      ]);
      const seen = await as_apps_see(last);
      const each = (times.at(-1) - times[20]) / (COUNT - 21);
      return { ...seen, each };
    } finally {
      last?.close();
      for (const frame of given) frame.close();
      worker.terminate();
    }
  },

  /** What our apps saw before the cover wrote planes. */
  async colors_of_canvas() {
    const frame = as_canvas_goes();
    try {
      return await as_apps_see(frame);
    } finally {
      frame.close();
    }
  },

  /** The same colours as they arrive from somebody over LiveKit. */
  async colors_from(name, who) {
    const track = find(name).pictures.get(`${who} camera`)?.srcObject.getVideoTracks()[0];
    if (!track) return null;
    const own = track.clone();
    const reader = new MediaStreamTrackProcessor({ track: own }).readable.getReader();
    const reading = reader.read();
    try {
      const next = await Promise.race([reading, later(3_000)]);
      return next?.value ? await as_apps_see(next.value) : null;
    } finally {
      // Also one that came too late.
      reading.then(({ value }) => value?.close(), () => {});
      await reader.cancel().catch(() => {});
      own.stop();
    }
  },

  /** As a browser does by itself, after the computer has slept or has gone offline. */
  async closes_connections(name) {
    for (const connection of find(name).call.connections()) connection.close();
  },

  /** What the threads complained about since the last look. */
  async threads_said() {
    return said.splice(0);
  },

  /** Whether there are graphics at all: one colour, drawn and read again. */
  async can_draw() {
    const gl = new OffscreenCanvas(4, 4).getContext("webgl2");
    if (!gl) return false;
    gl.clearColor(0, 1, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    const pixel = new Uint8Array(4);
    gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    // Some are gone right after they came.
    await later(300);
    return pixel[1] === 255 && !gl.isContextLost();
  },

  /** Without the program that finds a person, as if it couldn't be loaded. */
  async breaks_cover(broken) {
    const file = broken ? "/engine/missing.wasm" : "/engine/cover.wasm";
    document.querySelector("meta[name=cover-program]").content = file;
  },

  /** What somebody sees of it: how green the room is, at its brightest, and the face. */
  async room_of(name, who) {
    const video = find(name).pictures.get(`${who} camera`);
    if (!video?.videoWidth) return null;
    const pen = Object.assign(document.createElement("canvas"), { width: 64, height: 36 })
      .getContext("2d", { willReadFrequently: true });
    pen.drawImage(video, 0, 0, 64, 36);
    const at = (x, y) => [...pen.getImageData(x, y, 1, 1).data.slice(0, 3)];
    const green = ([r, g, b]) => g - Math.max(r, b);
    const walls = [at(2, 2), at(61, 2), at(2, 25), at(61, 25), at(16, 8), at(48, 8)];
    return { green: Math.max(...walls.map(green)), face: at(32, 14), wide: video.videoWidth };
  },

  /** The next cameras are live and give no picture. */
  async blinds(count) {
    blind = count;
  },

  async opened() {
    return opened;
  },

  /** Every way that a browser found, and what became of each pair. */
  async ways(name) {
    const lines = [];
    for (const connection of find(name).call.connections()) {
      const all = await connection.getStats();
      const where = (id) => {
        const end = all.get(id);
        return end ? `${end.candidateType} ${end.protocol} ${end.address ?? "?"}:${end.port}` : id;
      };
      lines.push(`${connection.iceConnectionState}, ${connection.iceGatheringState}`);
      for (const entry of all.values()) {
        if (entry.type.endsWith("-candidate")) lines.push(`${entry.type}: ${where(entry.id)}`);
        if (entry.type !== "candidate-pair") continue;
        const { state, requestsSent, responsesReceived, requestsReceived, bytesSent } = entry;
        const counts = JSON.stringify({ requestsSent, responsesReceived, requestsReceived, bytesSent });
        lines.push(`${where(entry.localCandidateId)} -> ${where(entry.remoteCandidateId)}: ${state} ${counts}`);
      }
    }
    return lines;
  },

  async sticks(on) {
    stuck = on;
  },

  /** Whether pictures and sound arrive, without anything that needs an output. */
  async receives(name) {
    const [, receiving] = find(name).call.connections();
    const read = async () => {
      const entries = await stats(receiving, "inbound-rtp");
      const sum = (kind) =>
        entries.filter((each) => each.kind === kind).reduce((all, each) => all + each.packetsReceived, 0);
      return { audio: sum("audio"), video: sum("video") };
    };
    const before = await read();
    await later(500);
    const after = await read();
    return { audio: after.audio - before.audio, video: after.video - before.video };
  },

  async clear() {
    stuck = false;
    blind = 0;
    sits = false;
    without = [];
    for (const { room, picture } of theirs.values()) {
      await room.disconnect();
      picture.end();
    }
    theirs.clear();
    for (const person of people.values()) {
      person.call.leave();
      for (const made of person.made.values()) made.end();
    }
    await later(300);
    for (const person of people.values()) {
      for (const video of person.pictures.values()) video.remove();
    }
    people.clear();
    sounds.length = 0;
    const left = devices.filter((track) => track.readyState === "live").length;
    for (const track of devices) track.stop();
    devices.length = 0;
    for (const never of nevers.splice(0)) never.close();
    return left;
  },
};

window.trial = trial;
document.querySelector("#begin").addEventListener("click", () => {
  // Later clicks only show the browser that somebody is there.
  window.begun ??= trial.ready();
});
document.body.dataset.loaded = "yes";
