// The trial of our own call engine against a real LiveKit. Every line of the
// table is a criterion: if one that has to pass doesn't, `livekit-client` takes
// the engine's place.
//
// usage: trial.mjs <built engine> <LiveKit> <results> <browser>[+<browser>]
// With two browsers, every second person is in the other one. ROUNDS says how
// often everything is done, and ONLY picks scenarios by a part of their name. HALF, 1 or 2, does
// every second one of them, for two jobs beside each other.
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Worker } from "node:worker_threads";
import { open } from "./browsers.mjs";
import { Stage, pause } from "./stage.mjs";

const [dist, binary, results, browsers] = process.argv.slice(2);
const rounds = Number(process.env.ROUNDS ?? 3);
/** Longer than the slowest scenario may take, and shorter than anyone waits. */
const SCENARIO = 90_000;
/** A page that doesn't answer for this long is broken. */
const ANSWER = 45_000;
/** After this no new scenario begins, so that the table is always written. */
const ALL = 22 * 60_000;
mkdirSync(results, { recursive: true });
const label = browsers.replaceAll("+", "-");
const log = join(results, `livekit-${label}.log`);
const stage = new Stage(dist, binary, log);

const TONES = { a: 420, b: 730, c: 1130, d: 1610 };
const COLORS = { a: "red", b: "green", c: "blue", d: "yellow" };

/** What the check that runs waits for, and what a page was asked last. */
const now = { waits: "", asked: "" };
const doing = () => [now.waits, now.asked].filter(Boolean).join("; ");

/** Asks again and again until the answer is right, and says what it was if it never is. */
async function until(what, ask, most = 15_000) {
  const end = Date.now() + most;
  let last;
  for (;;) {
    now.waits = `it waited until ${what}, and got ${JSON.stringify(last)}`;
    try {
      last = await ask();
      if (last === true) return;
    } catch (error) {
      last = String(error);
    }
    if (Date.now() > end) throw new Error(`${what}, but got ${JSON.stringify(last)}`);
    await pause(100);
  }
}

/** Holds for a while, and not only once. */
async function stays(what, ask, long = 1_500) {
  const end = Date.now() + long;
  while (Date.now() < end) {
    const answer = await ask();
    if (answer !== true) throw new Error(`${what}, but got ${JSON.stringify(answer)}`);
    await pause(100);
  }
}

/** Fails if something takes too long, whatever becomes of it. */
async function within(milliseconds, what, work) {
  let timer;
  const late = new Promise((_, fail) => {
    const error = () => new Error(`${what} took longer than ${milliseconds / 1000} s`);
    timer = setTimeout(() => fail(Object.assign(error(), { late: true })), milliseconds);
  });
  try {
    return await Promise.race([work, late]);
  } finally {
    clearTimeout(timer);
  }
}

let count = 0;

/** One room, and the people in it. */
class Room {
  constructor(tabs) {
    count += 1;
    this.tabs = tabs;
    this.name = `trial-${count}`;
    this.seats = new Map();
  }

  // Names are different in every room, so nothing of the last one gets in.
  id(name) {
    return `${name}-${this.name}`;
  }

  async enter(names, options = {}) {
    const ids = names.map((name) => this.id(name));
    for (const name of names) {
      this.seats.set(name, this.tabs[this.seats.size % this.tabs.length]);
      stage.expect(this.id(name), this.name);
    }
    await Promise.all(
      names.map((name) => this.do(name, "open", { allow: ids, ...options })),
    );
    for (const name of names) await this.state(name, "connected");
    for (const name of names) {
      await until(`${name} sees the others`, async () => {
        const { people } = await this.do(name, "look");
        return Object.keys(people).length === names.length - 1 || people;
      });
    }
  }

  do(name, method, ...args) {
    return this.seats.get(name).run(method, this.id(name), ...args);
  }

  call(name, method, ...args) {
    return this.do(name, "does", method, ...args);
  }

  state(name, state, most = 20_000) {
    return until(
      `${name} is ${state}`,
      async () => {
        const now = await this.do(name, "look");
        return now.state === state || now.state;
      },
      most,
    );
  }

  /** The states that somebody went through, without repeats. */
  async states(name) {
    return (await this.do(name, "log")).filter((line) => line[1] === "state").map((line) => line[2]);
  }

  async mine(name, source, state) {
    await until(`${name}'s ${source} is ${state}`, async () => {
      const { mine } = await this.do(name, "look");
      return mine[source] === state || mine;
    });
  }

  /** Whether a transcript may have somebody's voice: only while it goes into the call. */
  async voice(name, goes) {
    await until(`${name}'s voice ${goes ? "goes" : "doesn't go"} into the call`, async () => {
      const { voice } = await this.do(name, "look");
      return voice === goes || voice;
    });
  }

  async told(name, who, source, state) {
    await until(`${name} is told that ${who}'s ${source} is ${state}`, async () => {
      const { tracks } = await this.do(name, "look");
      return tracks[`${this.id(who)} ${source}`] === state || tracks;
    });
  }

  tone(name, source = "microphone") {
    return this.do(name, "plays", source, TONES[name]);
  }

  color(name, source = "camera", width = 640, height = 360) {
    return this.do(name, "paints", source, COLORS[name], width, height);
  }

  /** Hears exactly these people, by their tones. */
  hears(name, who, most) {
    const wanted = who.map((each) => TONES[each]);
    return until(
      `${name} hears ${who.join(" and ") || "nobody"}`,
      async () => {
        const heard = (await this.do(name, "hears")).filter((sound) => !sound.paused);
        const near = (tone) => heard.some((sound) => Math.abs(sound.hertz - tone) < 25);
        return (heard.length === wanted.length && wanted.every(near)) || heard;
      },
      most,
    );
  }

  show(name, who, source, width, height) {
    return this.call(name, "show", this.id(who), source, width, height);
  }

  /**
   * Sees moving pictures of the right person. Where a browser can't draw or read
   * them, only that they move.
   */
  sees(name, who, { source = "camera", color = COLORS[who], size = () => true, most } = {}) {
    return until(
      `${name} sees ${who}'s ${source}`,
      async () => {
        const seen = await this.do(name, "sees", this.id(who), source);
        const drawn = this.seats.get(who).about.paints;
        const known = color && drawn && !seen?.unread;
        const right = seen?.frames > 0 && (!known || seen.color === color) && size(seen.width);
        return right || seen;
      },
      most,
    );
  }

  /** Two people with sound and picture, both ways. */
  async pair(options) {
    await this.enter(["a", "b"], options);
    for (const name of ["a", "b"]) {
      await this.tone(name);
      await this.color(name);
    }
    await this.show("a", "b", "camera", 640, 360);
    await this.show("b", "a", "camera", 640, 360);
    await this.both();
  }

  async both(most) {
    await Promise.all([this.hears("a", ["b"], most), this.hears("b", ["a"], most)]);
    await Promise.all([this.sees("a", "b", { most }), this.sees("b", "a", { most })]);
  }

  /** Nobody was ever told that a person left who didn't. */
  async stayed(name, who) {
    const gone = (await this.do(name, "log")).filter(
      (line) => line[1] === "person" && line[2] === this.id(who) && line[3] === false,
    );
    if (gone.length) throw new Error(`${name} was told that ${who} left`);
  }
}

const equal = (what, one, two) => {
  if (JSON.stringify(one) !== JSON.stringify(two)) {
    throw new Error(`${what}: ${JSON.stringify(one)} instead of ${JSON.stringify(two)}`);
  }
};

/** How far a colour may be off in an app, in steps of 255. A shared screen may be as much. */
const CLOSE = 8;

/** What is on in a tab, once the engine has done what it was told. */
const devices = (tab, wanted) =>
  until(
    `on are ${wanted.join(" and ") || "no devices"}`,
    async () => {
      const on = await tab.run("open_devices");
      return JSON.stringify(on) === JSON.stringify(wanted) || on;
    },
    5_000,
  );

/** What both ends say about a picture that stands still, and what helps. */
async function why(room, viewer, sender, source = "camera", nudges = true) {
  const lines = [];
  const look = async () => {
    const [sends, receives] = await Promise.all([
      room.do(sender, "examines", room.id(viewer), source),
      room.do(viewer, "examines", room.id(sender), source),
    ]);
    lines.push(`${JSON.stringify(sends)}\n  -> ${JSON.stringify(receives)}`);
  };
  await look();
  await pause(700);
  await look();
  const steps = [
    [
      "muting and unmuting",
      async () => {
        await room.call(sender, "mute", source, true);
        await pause(500);
        await room.call(sender, "mute", source, false);
      },
    ],
    [
      "off and on",
      async () => {
        await room.call(sender, "stop", source);
        await pause(500);
        await room.call(sender, "camera", true, 640, 360, 15);
      },
    ],
  ];
  for (const [what, work] of nudges ? steps : []) {
    await work();
    const helps = await room.sees(viewer, sender, { source, color: null, most: 4_000 }).then(
      () => true,
      () => false,
    );
    lines.push(`${what} helps: ${helps}`);
    if (helps) break;
  }
  return lines.join("\n");
}

/** Adds to a failure what is known about its picture. */
const explained = (room, viewer, sender, source, nudges) => async (error) => {
  throw new Error(`${error.message}\n${await why(room, viewer, sender, source, nudges)}`);
};

/**
 * Covers a camera. False where a browser has no graphics to do it with, and then nobody may
 * get a picture. With graphics, it has to work.
 */
async function covers(room, sender, viewer, what) {
  const tab = room.seats.get(sender);
  const draws = await tab.run("can_draw");
  await tab.run("threads_said");
  const done = await room.do(sender, "covers", what);
  if (draws) {
    if (done === true) return true;
    throw new Error(`the room isn't covered: ${done}, ${JSON.stringify(await tab.run("threads_said"))}`);
  }
  const stopped = async () =>
    done === "Uncovered" || (await room.do(sender, "log")).some((line) => line[1] === "uncovered");
  await until(`${sender} hears that the room can't be covered`, stopped);
  const nothing = async () => {
    const seen = await room.do(viewer, "room_of", room.id(sender));
    return seen === null || seen;
  };
  await stays(`${viewer} gets no picture`, nothing, 3_000);
  return false;
}

/** Adds to a failure what the thread that covers a room complained about. */
const with_threads = (tab) => async (error) => {
  throw new Error(`${error.message}. The thread said ${JSON.stringify(await tab.run("threads_said"))}`);
};

const scenarios = {
  async "join and leave"(room) {
    await room.enter(["a", "b"]);
    // The microphone is open, and the server hasn't taken it yet. So nobody hears it, and a
    // transcript must not have it either.
    await room.do("a", "holds", true);
    await room.tone("a");
    await room.mine("a", "microphone", "on");
    await pause(500);
    await room.voice("a", false);
    await room.do("a", "holds", false);
    await room.voice("a", true);
    await room.hears("b", ["a"]);
    const told = (await room.do("a", "log")).filter((line) => line[1] === "voice");
    equal("what was said about a's voice", told.map((line) => line[2]), [true]);
    await room.call("b", "leave");
    await room.state("b", "left");
    await until("a sees that b left", async () => {
      const { people } = await room.do("a", "look");
      return Object.keys(people).length === 0 || people;
    });
    equal("states of b", await room.states("b"), ["connecting", "connected", "left"]);
  },

  async "sound and camera from devices"(room) {
    await room.enter(["a", "b"]);
    for (const [name, who] of [["a", "b"], ["b", "a"]]) {
      await room.call(name, "microphone", true);
      await room.call(name, "camera", { width: 1280, height: 720 }, 1280, 720, 30);
      await room.show(name, who, "camera", 1280, 720);
    }
    for (const [name, who] of [["a", "b"], ["b", "a"]]) {
      await until(`${name} hears a device`, async () => {
        const heard = await room.do(name, "hears");
        return heard.length === 1 || heard;
      });
      await room.sees(name, who, { color: null });
    }
    // Nothing goes out for even a moment longer: somebody may just have been put out.
    for (const name of ["a", "b"]) {
      equal(`what ${name} still sends`, await room.do(name, "leaves_at_once"), {
        all: ["audio", "video"],
        live: [],
      });
    }
    for (const name of ["a", "b"]) {
      await room.state(name, "left");
      equal("devices still on", await room.seats.get(name).run("open_devices"), []);
    }
  },

  async "a voice with a level of its own, and a gate"(room) {
    await room.enter(["a", "b"]);
    const level = async () => (await room.do("b", "hears"))[0]?.level ?? null;
    /** The same tone, this many decibels below the first. */
    const quieter = (what, first, by) =>
      until(what, async () => {
        const now = await level();
        return (now !== null && Math.abs(first - by - now) <= 3) || { first, now };
      });
    equal("the microphone", await room.do("a", "speaks", TONES.a, 1, 0), true);
    await room.hears("b", ["a"]);
    await pause(500);
    const first = await level();
    await room.call("a", "filter", 0.25, 0);
    await quieter("a is quieter", first, 12);
    // The tone is lower than this gate, so nothing of it is sent.
    await room.call("a", "filter", 1, 0.9);
    await room.hears("b", []);
    await room.call("a", "filter", 1, 0.1);
    await room.hears("b", ["a"]);
    await quieter("a is as loud as at first", first, 0);
    await room.call("a", "mute", "microphone", true);
    await room.hears("b", []);
    const tab = room.seats.get("a");
    equal("what listens while muted", await tab.run("busy_devices"), []);
    await room.call("a", "mute", "microphone", false);
    await room.hears("b", ["a"]);
    await room.call("a", "leave");
    await room.state("a", "left");
    await devices(tab, []);
  },

  async "a filtered microphone is off once another takes its place, or it is turned off"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    const speak = (gain) => room.do("a", "speaks", TONES.a, gain, 0);
    await speak(0.5);
    await room.hears("b", ["a"]);
    await devices(tab, ["audio"]);
    // Another one with a filter, and then one without.
    await speak(1.5);
    await devices(tab, ["audio"]);
    await room.call("a", "microphone", true);
    await devices(tab, ["audio"]);
    await speak(0.5);
    await room.call("a", "stop", "microphone");
    await devices(tab, []);
    await speak(0.5);
    await devices(tab, ["audio"]);
    await stage.room("RemoveParticipant", { room: room.name, identity: room.id("a") });
    await room.state("a", "removed");
    await devices(tab, []);
  },

  async "a filtered microphone is off after a move, and on another device"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    await room.do("a", "speaks", TONES.a, 0.5, 0);
    await room.hears("b", ["a"]);
    // The next room is connected before the old one is left.
    const next = new Room(room.tabs);
    next.seats.set("a", tab);
    stage.expect(next.id("a"), next.name, room.id("a"));
    await next.do("a", "open", { allow: [room.id("b")], identity: room.id("a") });
    await next.state("a", "connected");
    await next.do("a", "speaks", TONES.a, 0.5, 0);
    await room.call("a", "leave");
    await room.state("a", "left");
    await devices(tab, ["audio"]);
    // The same person in the same room once more, as on another device.
    const other = new Room(room.tabs);
    other.seats.set("a", tab);
    stage.expect(other.id("a"), next.name, room.id("a"));
    await other.do("a", "open", { allow: [room.id("b")], identity: room.id("a") });
    await next.state("a", "displaced");
    await devices(tab, []);
    await other.call("a", "leave");
  },

  async "a microphone whose filter doesn't start is sent as it is, and goes off too"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    await tab.run("breaks_filter", true);
    try {
      await room.do("a", "speaks", TONES.a, 0.25, 0);
      await room.hears("b", ["a"]);
      await devices(tab, ["audio"]);
      await room.call("a", "leave");
      await room.state("a", "left");
      await devices(tab, []);
    } finally {
      await tab.run("breaks_filter", false);
    }
    // Whoever leaves while it starts isn't recorded afterwards.
    const leaver = room.seats.get("b");
    equal("what was opened too late", await room.do("b", "leaves_early", TONES.b), false);
    await room.state("b", "left");
    await devices(leaver, []);
  },

  async "four people, each heard and seen as themselves"(room) {
    const all = ["a", "b", "c", "d"];
    await room.enter(all);
    for (const name of all) {
      await room.tone(name);
      await room.color(name);
      for (const who of all) if (who !== name) await room.show(name, who, "camera", 320, 180);
    }
    for (const name of all) {
      const others = all.filter((who) => who !== name);
      await room.hears(name, others);
      for (const who of others) await room.sees(name, who);
    }
    // The volume of one person is that of nobody else.
    await room.call("a", "volume", room.id("c"), 0.25);
    await until("only c is quieter", async () => {
      const heard = await room.do("a", "hears");
      const quiet = heard.filter((sound) => sound.volume === 0.25);
      return (heard.length === 3 && quiet.length === 1 && Math.abs(quiet[0].hertz - TONES.c) < 25) || heard;
    });
  },

  async "nobody but the people of the call"(room) {
    await room.enter(["a", "b", "c"]);
    for (const name of ["b", "c"]) await room.tone(name);
    await room.hears("a", ["b", "c"]);
    await room.call("a", "allow", [room.id("b")]);
    await room.hears("a", ["b"]);
    await stays("a doesn't hear c", async () => {
      const heard = await room.do("a", "hears");
      return heard.length === 1 || heard;
    });
    await room.call("a", "allow", [room.id("b"), room.id("c")]);
    await room.hears("a", ["b", "c"]);
  },

  async "a poor connection leaves out the largest picture"(room) {
    await room.enter(["a", "b"]);
    await room.color("a", "camera", 1280, 720);
    await room.show("b", "a", "camera", 1280, 720);
    const whole = async (most) => {
      const began = Date.now();
      await room
        .sees("b", "a", { size: (width) => width >= 1280, most })
        .catch(explained(room, "b", "a", "camera", false));
      return Date.now() - began;
    };
    const smaller = { size: (width) => width > 0 && width <= 640, most: 25_000 };
    // Only the beginning, which takes Firefox and a slow machine longer. LiveKit moves up in steps.
    const first = await whole(45_000);
    await room.call("a", "lower", true);
    await room.sees("b", "a", smaller);
    // It also holds for a camera that is turned on again.
    await room.call("a", "stop", "camera");
    await room.told("b", "a", "camera", "off");
    await room.color("a", "camera", 1280, 720);
    await room.sees("b", "a", smaller);
    await room.call("a", "lower", false);
    const again = await whole(25_000);
    return `in its whole size after ${first} ms, and again after ${again} ms`;
  },

  async "the size of the tile chooses the quality"(room) {
    await room.enter(["a", "b"]);
    await room.color("a", "camera", 1280, 720);
    await room.show("b", "a", "camera", 160, 90);
    await room.sees("b", "a", { size: (width) => width <= 320 });
    await until("a stops sending what nobody sees", async () => {
      const sizes = await room.do("a", "sends", "camera");
      const whole = sizes.find((size) => size.rid === "f");
      // Firefox can't stop one, and sends next to nothing instead.
      return (whole && (whole.frames === 0 || whole.width <= 320)) || sizes;
    });
    await room.show("b", "a", "camera", 1280, 720);
    await room
      // CI's Mac draws one or two pictures a second at times, and LiveKit moves up in steps.
      .sees("b", "a", { size: (width) => width >= 1280, most: 45_000 })
      .catch(explained(room, "b", "a", "camera", false));
    await room.show("b", "a", "camera", 0, 0);
    await until("no pictures for a hidden tile", async () => {
      const seen = await room.do("b", "sees", room.id("a"), "camera");
      return seen?.frames === 0 || seen;
    });
    await room.show("b", "a", "camera", 640, 360);
    await room.sees("b", "a", { size: (width) => width >= 640 });
  },

  async "a shared screen with sound"(room) {
    await room.enter(["a", "b"]);
    await room.tone("b");
    await room.color("a");
    await room.color("b", "share", 1920, 1080);
    await room.do("b", "plays", "share-sound", TONES.d);
    await room.told("a", "b", "share", "on");
    await room.hears("a", ["b"]);
    await room.show("a", "b", "share", 1920, 1080);
    const began = Date.now();
    await room
      .sees("a", "b", { source: "share", size: (width) => width >= 1920, most: 25_000 })
      .catch(explained(room, "a", "b", "share", false));
    const took = Date.now() - began;
    // It is there to be read, and a small one can't be.
    if (took > 8_000) {
      throw new Error(`the screen was in its whole size only after ${took} ms`);
    }
    await room.hears("a", ["b", "d"]);
    // The sound goes on while the picture is out of sight.
    await room.show("a", "b", "share", 0, 0);
    await pause(500);
    await room.hears("a", ["b", "d"]);
    await room.call("b", "stop", "share");
    await room.told("a", "b", "share", "off");
    await room.hears("a", ["b"]);
    await room.color("b", "share", 1920, 1080);
    await room.show("a", "b", "share", 1920, 1080);
    await room.sees("a", "b", { source: "share" });
    return `in its whole size after ${took} ms`;
  },

  async "a share in the best codec that everyone can show"(room) {
    await room.enter(["a", "b"]);
    const seat = (name) => room.seats.get(name);
    // Only Chromium shares in VP9, so in a pair it is the one that shares, and the other
    // browser has to show it.
    const chromium = (name) => seat(name).about.chromium;
    const [sharer, viewer] = chromium("b") && !chromium("a") ? ["b", "a"] : ["a", "b"];
    // In a call, the server leaves out what somebody says that they can't show.
    const shows = await seat(viewer).run("can_show", "video/vp9");
    const all = shows ? ["vp8", "vp9", "av1"] : ["vp8", "av1"];
    const sharp = shows && chromium(sharer) && (await seat(sharer).run("can_send", "video/vp9"));
    await room.call(sharer, "codecs", all);
    await room.color(sharer, "share", 1280, 720);
    await room.show(viewer, sharer, "share", 1280, 720);
    const arrives = (kind) =>
      until(`the share arrives in ${kind}`, async () => {
        const codec = await room.do(viewer, "codec", room.id(sharer), "share");
        return codec === kind || codec;
      });
    await room
      .sees(viewer, sharer, { source: "share", size: (width) => width >= 1280, most: 25_000 })
      .catch(explained(room, viewer, sharer, "share", false));
    await arrives(sharp ? "video/vp9" : "video/vp8");
    const flow = async () => {
      const [gives, gets] = await Promise.all([
        room.do(sharer, "flows", "share"),
        room.do(viewer, "flows", "share", room.id(sharer)),
      ]);
      const words =
        `${gives.rate.toFixed(1)}/s sent at ${gives.each.toFixed(1)} ms, ${gets.came.toFixed(1)}/s arrive, ` +
        `${gets.rate.toFixed(1)}/s shown at ${gets.each.toFixed(1)} ms`;
      return { rate: gets.rate, came: gets.came, words };
    };
    const first = await flow();
    // Somebody comes who can't show it.
    const began = Date.now();
    await room.call(sharer, "codecs", ["vp8"]);
    await arrives("video/vp8");
    await room.sees(viewer, sharer, { source: "share" });
    const took = Date.now() - began;
    // Only to compare: how many pictures are drawn at all changes with whatever else runs.
    const second = await flow();
    const pace = `${sharp ? "VP9" : "VP8"}: ${first.words}; then VP8: ${second.words}`;
    // Whoever watches falls behind if they show fewer than arrive.
    if (sharp && first.rate < first.came * 0.7) {
      throw new Error(`VP9 is much slower to watch. ${pace}`);
    }
    // And leaves again. Another interruption isn't worth it.
    await room.call(sharer, "codecs", all);
    await pause(1_500);
    await arrives("video/vp8");
    await room.sees(viewer, sharer, { source: "share" });
    await until("the server has one share", async () => {
      const everybody = await stage.present(room.name);
      const { tracks } = everybody.find((each) => each.identity === room.id(sharer));
      const shares = tracks.filter((track) => track.source === "SCREEN_SHARE");
      return shares.length === 1 || shares;
    });
    await room.call(sharer, "stop", "share");
    await room.told(viewer, sharer, "share", "off");
    const how = sharp ? "in VP9" : `in VP8${shows ? "" : ", because the other browser can't show VP9"}`;
    return `${how}, and moved in ${took} ms. ${pace}`;
  },

  /** It goes out on the track of the one before, and nothing was shared when they came. */
  async "the next share in what everybody can show by then"(room) {
    await room.enter(["a", "b"]);
    const seat = (name) => room.seats.get(name);
    const chromium = (name) => seat(name).about.chromium;
    const [sharer, viewer] = chromium("b") && !chromium("a") ? ["b", "a"] : ["a", "b"];
    const shows = await seat(viewer).run("can_show", "video/vp9");
    const sharp = shows && chromium(sharer) && (await seat(sharer).run("can_send", "video/vp9"));
    const arrives = (kind) =>
      until(`the share arrives in ${kind}`, async () => {
        const codec = await room.do(viewer, "codec", room.id(sharer), "share");
        return codec === kind || codec;
      });
    await room.call(sharer, "codecs", shows ? ["vp8", "vp9"] : ["vp8"]);
    await room.color(sharer, "share", 1280, 720);
    await room.show(viewer, sharer, "share", 1280, 720);
    await room
      .sees(viewer, sharer, { source: "share", most: 25_000 })
      .catch(explained(room, viewer, sharer, "share", false));
    await arrives(sharp ? "video/vp9" : "video/vp8");
    await room.call(sharer, "stop", "share");
    await room.told(viewer, sharer, "share", "off");
    await room.call(sharer, "codecs", ["vp8"]);
    await room.color(sharer, "share", 1280, 720);
    await arrives("video/vp8");
    await room.sees(viewer, sharer, { source: "share" });
    return sharp ? "from VP9 to VP8" : "in VP8 both times";
  },

  /** Whoever chose it has to be heard, whatever becomes of the network. */
  async "a voice goes through the network that takes noise away"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    const heard = async () => {
      const all = await room.do("b", "hears");
      return (all.length === 1 && all[0].level > -55) || all;
    };
    const shaped = async (wanted) => {
      const { shaped } = await room.do("a", "look");
      return shaped === wanted || `shaped: ${shaped}`;
    };
    const notes = [];
    // The network knows only 48,000 samples a second. A browser whose sound has another rate
    // changes it on the way, Firefox too.
    if (tab.about.rate !== 48_000) notes.push(`the browser's own rate is ${tab.about.rate}`);
    for (const [file, wanted] of [
      ["/engine/quiet.wasm", true],
      ["/engine/missing.wasm", false],
      // Something that isn't a program, as after a broken download.
      ["/voice.js", false],
    ]) {
      await tab.run("breaks_network", file);
      equal(`the microphone with ${file}`, await room.do("a", "hums"), true);
      await until(`a hears whether the network runs, with ${file}`, () => shaped(wanted));
      await until(`b hears a, with ${file}`, heard);
      notes.push(`${file}: ${(await room.do("b", "hears"))[0]?.level} dB`);
      await room.call("a", "stop", "microphone");
      await devices(tab, []);
      await until("b hears nobody", async () => {
        const all = await room.do("b", "hears");
        return all.length === 0 || all;
      });
    }
    await tab.run("breaks_network", "/engine/quiet.wasm");
    return notes.join(", ");
  },

  /** A browser that never answers must not keep somebody silent. */
  async "a microphone comes on though what it goes through never arrives"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    try {
      await tab.run("breaks_filter", "mute");
      equal("a microphone whose filter never loads", await room.do("a", "speaks", TONES.a, 0.25, 0), true);
      await room.hears("b", ["a"]);
      await room.call("a", "stop", "microphone");
      await devices(tab, []);
      await tab.run("breaks_filter", false);
      // The server answers, and its file stops after four bytes.
      await tab.run("breaks_network", "/engine/stuck.wasm");
      equal("a microphone whose network never loads", await room.do("a", "hums"), true);
      await until("a hears that the network doesn't run", async () => {
        const { shaped } = await room.do("a", "look");
        return shaped === false || `shaped: ${shaped}`;
      });
      await until("b hears a", async () => {
        const all = await room.do("b", "hears");
        return (all.length === 1 && all[0].level > -55) || all;
      });
    } finally {
      await tab.run("breaks_filter", false);
      await tab.run("breaks_network", "/engine/quiet.wasm");
    }
  },

  /** The first offer has only the camera, and LiveKit has to know the share's codec all the same. */
  async "a share beside a camera that was there first"(room) {
    await room.enter(["a", "b"]);
    const about = (name) => room.seats.get(name).about;
    const [sharer, viewer] = about("b").chromium && !about("a").chromium ? ["b", "a"] : ["a", "b"];
    await room.color(sharer);
    await room.show(viewer, sharer, "camera", 640, 360);
    await room.sees(viewer, sharer);
    const shows = await room.seats.get(viewer).run("can_show", "video/vp9");
    await room.call(sharer, "codecs", shows ? ["vp8", "vp9"] : ["vp8"]);
    await room.color(sharer, "share", 1280, 720);
    await room.show(viewer, sharer, "share", 1280, 720);
    await room.sees(viewer, sharer, { source: "share", size: (width) => width >= 1280, most: 25_000 });
    const wanted = shows && about(sharer).chromium ? "video/vp9" : "video/vp8";
    // Firefox names a codec some time after the first pictures.
    for (const [source, kind] of [["share", wanted], ["camera", "video/vp8"]]) {
      await until(`the ${source} arrives in ${kind}`, async () => {
        const codec = await room.do(viewer, "codec", room.id(sharer), source);
        return codec === kind || codec;
      });
    }
    await room.sees(viewer, sharer);
    return `the share in ${wanted}`;
  },

  async "mute, and a camera that goes off and on"(room) {
    await room.pair();
    await room.call("a", "mute", "microphone", true);
    await room.told("b", "a", "microphone", "muted");
    await room.hears("b", []);
    // Another microphone is as quiet as the one before.
    await room.do("a", "plays", "microphone", TONES.c);
    await stays("b hears nothing of a's new microphone", async () => {
      const heard = await room.do("b", "hears");
      return heard.length === 0 || heard;
    });
    await room.call("a", "mute", "microphone", false);
    await room.told("b", "a", "microphone", "on");
    await room.hears("b", ["c"]);
    await room.call("a", "stop", "camera");
    await room.told("b", "a", "camera", "off");
    await room.color("a");
    await room.told("b", "a", "camera", "on");
    await room.sees("b", "a");
  },

  async "silenced by the host"(room) {
    await room.pair();
    const everybody = await stage.present(room.name);
    const { tracks } = everybody.find((each) => each.identity === room.id("a"));
    const microphone = tracks.find((track) => track.source === "MICROPHONE");
    await stage.room("MutePublishedTrack", {
      room: room.name,
      identity: room.id("a"),
      track_sid: microphone.sid,
      muted: true,
    });
    await room.mine("a", "microphone", "silenced");
    await room.hears("b", []);
    await room.call("a", "mute", "microphone", false);
    await room.hears("b", ["a"]);
  },

  async "other devices during the call"(room) {
    await room.enter(["a", "b"]);
    await room.show("b", "a", "camera", 640, 360);
    const tab = room.seats.get("a");
    const wants = (id) => (id ? { deviceId: { exact: id } } : true);
    const microphones = await tab.run("inputs", "audioinput");
    const cameras = await tab.run("inputs", "videoinput");
    const before = await tab.run("opened");
    // Firefox has one false device of each kind, which is opened again then.
    for (const at of [0, microphones.length - 1]) {
      await room.call("a", "microphone", wants(microphones[at]));
      await until("b hears the device", async () => {
        const heard = await room.do("b", "hears");
        return heard.length === 1 || heard;
      });
    }
    for (const at of [0, cameras.length - 1]) {
      await room.call("a", "camera", wants(cameras[at]), 640, 360, 15);
      // Until then, the last pictures of the camera before may still arrive.
      await pause(1_000);
      await room.sees("b", "a", { color: null }).catch(explained(room, "b", "a"));
    }
    equal("devices that are on", (await tab.run("open_devices")).sort(), ["audio", "video"]);
    const off = (await room.do("b", "log")).filter((line) => line[1] === "track" && line[4] === "off");
    equal("times that something of a was off", off.length, 0);
    // More than the four that were asked for: a camera gave no picture.
    const again = (await tab.run("opened")) - before - 4;
    return `${microphones.length} microphones, ${cameras.length} cameras, ${again} opened again`;
  },

  async "a camera that is on and gives no picture"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    await room.show("b", "a", "camera", 640, 360);
    // Opening it once more helps.
    await tab.run("blinds", 1);
    const before = await tab.run("opened");
    await room.call("a", "camera", true, 640, 360, 15);
    await room.sees("b", "a", { color: null });
    equal("times that it was opened", (await tab.run("opened")) - before, 2);
    // It doesn't, and its owner is told, and nobody tries for ever.
    await tab.run("blinds", 9);
    await room.call("a", "camera", true, 640, 360, 15);
    await room.mine("a", "camera", "still");
    const tries = (await tab.run("opened")) - before;
    equal("times that it was opened, with a camera that stays blind", tries, 4);
    await pause(6_000);
    equal("times that it was opened later", (await tab.run("opened")) - before, tries);
    // Another one works.
    await tab.run("blinds", 0);
    await room.call("a", "camera", true, 640, 360, 15);
    await room.mine("a", "camera", "on");
    await room.sees("b", "a", { color: null });
    equal("devices that are on", await tab.run("open_devices"), ["video"]);
  },

  async "a room that is covered is never seen"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    await room.show("b", "a", "camera", 640, 360);
    const seen = () => room.do("b", "room_of", room.id("a"));
    // What isn't there covers nothing, and then the camera is off too.
    await tab.run("breaks_cover", true);
    equal("a camera without the program", await room.do("a", "covers", "colors"), "Uncovered");
    await devices(tab, []);
    equal("what b sees then", await seen(), null);
    await tab.run("breaks_cover", false);
    if (!(await covers(room, "a", "b", "colors"))) {
      return "this browser has no graphics here, and b gets no picture";
    }
    const began = Date.now();
    // From the first picture on: the wall is green, and the colours that cover it aren't.
    const covered = async () => {
      const now = await seen();
      return now === null || now.green < 25 || now;
    };
    await until("b sees a's face", async () => {
      const [now, right] = [await seen(), await covered()];
      if (right !== true) throw new Error(`b saw the room: ${JSON.stringify(right)}`);
      const [r, g, b] = now?.face ?? [0, 0, 0];
      return (r > 150 && r > g && g > b) || now;
    }).catch(with_threads(tab));
    const took = Date.now() - began;
    await stays("the room stays covered", covered, 3_000);
    equal("what stopped", (await room.do("a", "log")).filter((line) => line[1] === "uncovered"), []);
    await room.call("a", "stop", "camera");
    await devices(tab, []);
    // Blurred, the wall is still green, and the face is still there.
    equal("a camera that is blurred", await room.do("a", "covers", "blur"), true);
    await room.sees("b", "a", { color: null });
    await devices(tab, ["video"]);
    await room.call("a", "leave");
    await room.state("a", "left");
    await devices(tab, []);
    return `seen after ${took} ms`;
  },

  /** Our apps read each picture in one way, and nobody tells them of another. */
  async "the colours of a covered camera are right in every app"(room) {
    await room.enter(["a", "b"]);
    const about = (name) => room.seats.get(name).about;
    const notes = [];
    for (const tab of new Set(room.seats.values())) {
      if (!tab.about.streams) continue;
      // Or the check would pass whatever a cover sends.
      const old = await tab.run("colors_of_canvas");
      if (!(old.off > CLOSE)) throw new Error(`the old colours pass: ${old.seen}`);
      const { written, seen, off, each } = await tab.run("cover_writes");
      const note = `the thread writes ${written}: ${seen}. ${each.toFixed(1)} ms for a picture of 1280 by 720`;
      if (off === null || off > CLOSE) throw new Error(note);
      notes.push(note);
    }
    // Whoever watches has to read bytes, so in a pair of browsers it is Chromium.
    const [viewer, sender] = about("a").reads ? ["a", "b"] : ["b", "a"];
    if (!about(viewer).reads) return "no browser here lets a page read what arrives";
    await room.show(viewer, sender, "camera", 640, 360);
    if (!(await covers(room, sender, viewer, "known"))) {
      notes.push(`${sender} has no graphics here, and ${viewer} gets no picture`);
      return notes.join(". ");
    }
    let last = null;
    await until(
      `${sender}'s colours are at most ${CLOSE} steps off`,
      async () => {
        last = await room.do(viewer, "colors_from", room.id(sender));
        return (last !== null && last.off !== null && last.off <= CLOSE) || last;
      },
      20_000,
    ).catch(with_threads(room.seats.get(sender)));
    notes.push(`what arrives is ${last.written}: ${last.seen}`);
    return notes.join(". ");
  },

  async "a device that is pulled out"(room) {
    await room.enter(["a", "b"]);
    await room.call("a", "microphone", true);
    await room.told("b", "a", "microphone", "on");
    await room.do("a", "unplugs", "microphone");
    await room.mine("a", "microphone", "lost");
    await room.told("b", "a", "microphone", "muted");
    await room.tone("a");
    await room.hears("b", ["a"]);
  },

  async "a lost connection goes on where it broke"(room) {
    await room.pair();
    const before = (await stage.present(room.name)).map((each) => each.sid).sort();
    stage.cut(room.id("a"));
    // Said while nobody listens.
    await room.call("a", "mute", "microphone", true);
    const began = Date.now();
    await until("a is back", async () => (await room.states("a")).at(-1) === "connected" && (await room.states("a")).length > 2);
    const took = Date.now() - began;
    await room.told("b", "a", "microphone", "muted");
    await room.hears("b", []);
    await room.call("a", "mute", "microphone", false);
    await room.both();
    equal("states of a", await room.states("a"), ["connecting", "connected", "resuming", "connected"]);
    equal("the seats", (await stage.present(room.name)).map((each) => each.sid).sort(), before);
    await room.stayed("b", "a");
    return `${took} ms`;
  },

  /** Firefox throws at whoever asks such a connection about itself. */
  async "connections that the browser has closed are made anew"(room) {
    await room.pair();
    await room.do("a", "closes_connections");
    stage.cut(room.id("a"));
    const back = async () => {
      const states = await room.states("a");
      return (states.length > 2 && states.at(-1) === "connected") || states;
    };
    await until("a is back", back, 30_000);
    await room.both();
  },

  async "a connection that is dead without saying so"(room) {
    await room.pair();
    stage.hold(room.id("a"));
    // Nobody says that it is dead. LiveKit asks for a sign of life every 5
    // seconds and allows 15 of silence, so the engine has to notice in 20. What
    // counts is what was told, because the repair takes less than a look.
    const began = Date.now();
    await until(
      "a notices",
      async () => (await room.states("a")).includes("resuming") || (await room.states("a")),
      20_000,
    );
    const noticed = Date.now() - began;
    await until(
      "a comes back",
      async () => {
        const states = await room.states("a");
        return (states.length === 4 && states.at(-1) === "connected") || states;
      },
      5_000,
    );
    equal("states of a", await room.states("a"), ["connecting", "connected", "resuming", "connected"]);
    await room.call("a", "mute", "microphone", true);
    await room.told("b", "a", "microphone", "muted");
    await room.call("a", "mute", "microphone", false);
    await room.both();
    await room.stayed("b", "a");
    return `noticed after ${noticed} ms`;
  },

  async "no network for eight seconds"(room) {
    await room.pair();
    const both = ["a", "b"];
    for (const name of both) stage.refuse(room.id(name), true);
    stage.media(false);
    for (const name of both) stage.cut(room.id(name));
    await pause(8_000);
    stage.media(true);
    for (const name of both) stage.refuse(room.id(name), false);
    const began = Date.now();
    for (const name of both) await room.state(name, "connected", 45_000);
    await room.both(45_000);
    return `${Date.now() - began} ms after it came back`;
  },

  async "sound and pictures blocked, then free"(room) {
    await room.pair();
    stage.media(false);
    await until(
      "a notices",
      async () => (await room.states("a")).length > 2 || (await room.states("a")),
      40_000,
    );
    await pause(3_000);
    stage.media(true);
    const began = Date.now();
    for (const name of ["a", "b"]) await room.state(name, "connected", 60_000);
    await room.both(60_000);
    return `${Date.now() - began} ms after it was free`;
  },

  async "LiveKit starts again"(room) {
    await room.pair();
    await stage.crash();
    await pause(1_000);
    await stage.livekit();
    const began = Date.now();
    for (const name of ["a", "b"]) {
      await until(
        `${name} is back`,
        async () => {
          const states = await room.states(name);
          return (states.includes("restarting") && states.at(-1) === "connected") || states;
        },
        60_000,
      );
    }
    await room.both(30_000);
    return `${Date.now() - began} ms after it was ready`;
  },

  async "removed by the host"(room) {
    await room.pair();
    const { grants } = await room.do("a", "look");
    await stage.room("RemoveParticipant", { room: room.name, identity: room.id("a") });
    await room.state("a", "removed");
    await stays("a stays out", async () => {
      const now = await room.do("a", "look");
      return (now.state === "removed" && now.grants === grants) || now;
    }, 3_000);
    await until("b sees it", async () => {
      const { people } = await room.do("b", "look");
      return Object.keys(people).length === 0 || people;
    });
  },

  async "the same person somewhere else"(room) {
    await room.pair();
    room.seats.set("e", room.seats.get("b"));
    stage.expect(room.id("e"), room.name, room.id("a"));
    await room.do("e", "open", { allow: [room.id("b")], identity: room.id("a") });
    await room.state("a", "displaced");
    await room.state("e", "connected");
    await room.do("e", "plays", "microphone", TONES.c);
    await room.hears("b", ["c"]);
    await room.hears("e", ["b"]);
  },

  async "a new grant for every connection"(room) {
    // LiveKit takes a token for another minute after its end, so this one is
    // good to join with and soon good for nothing.
    stage.expect(room.id("a"), room.name);
    stage.next(room.id("a"), -52);
    await room.pair();
    await pause(9_000);
    stage.cut(room.id("a"));
    await until("a is back", async () => {
      const now = await room.do("a", "look");
      return (now.state === "connected" && now.grants === 2) || now;
    });
    await room.both();
    stage.next(room.id("a"), "refused");
    stage.cut(room.id("a"));
    await room.state("a", "refused");
    stage.next(room.id("b"), "forged", "forged", "forged", "forged");
    stage.cut(room.id("b"));
    await room.state("b", "refused");
  },

  async "only through a relay"(room) {
    try {
      await room.pair({ relayOnly: true });
    } catch (error) {
      const ways = await room.do("a", "ways").catch(String);
      const said = stage.relayed_log();
      throw new Error(`${error.message}\n${[ways].flat().join("\n")}\nThe relay said:\n${said}`);
    }
    for (const name of ["a", "b"]) {
      equal(`the ways of ${name}`, await room.do(name, "routes"), ["relay", "relay"]);
    }
  },

  async "over to another room"(room) {
    await room.pair();
    const ids = ["a", "b"].map((name) => room.id(name));
    const another = () => {
      const next = new Room(room.tabs);
      for (const name of ["a", "b"]) {
        next.seats.set(name, room.seats.get(name));
        stage.expect(next.id(name), next.name, room.id(name));
      }
      return next;
    };
    // A track that the page made is lent to both, and only the page stops it.
    const next = another();
    for (const name of ["a", "b"]) {
      await next.do(name, "open", { allow: ids, identity: room.id(name) });
      await room.do(name, "lends", next.id(name), "microphone", 0, 0);
    }
    for (const name of ["a", "b"]) await next.state(name, "connected");
    for (const name of ["a", "b"]) await room.call(name, "leave");
    for (const [name, who] of [["a", "b"], ["b", "a"]]) await next.hears(name, [who]);

    // As the pages do it: each line opens the microphone for itself. The old one is left at
    // once, and only then the new one begins.
    // Another tone tells it from the track that was lent.
    for (const [name, tone] of [["a", "c"], ["b", "d"]]) {
      await next.do(name, "speaks", TONES[tone], 0.5, 0);
    }
    for (const [name, tone] of [["a", "d"], ["b", "c"]]) await next.hears(name, [tone]);
    const last = another();
    for (const name of ["a", "b"]) {
      const left = await next.do(name, "leaves_at_once");
      equal(`what ${name} still sends`, left, { all: ["audio"], live: [] });
      await last.do(name, "open", { allow: ids, identity: room.id(name) });
      await last.do(name, "speaks", TONES[name], 0.5, 0);
    }
    for (const name of ["a", "b"]) await last.state(name, "connected");
    for (const [name, who] of [["a", "b"], ["b", "a"]]) await last.hears(name, [who]);
    // One microphone for each person, who can be in the same tab.
    const seated = [...last.seats.values()];
    for (const tab of new Set(seated)) {
      await devices(tab, seated.filter((one) => one === tab).map(() => "audio"));
    }
  },

  async "a browser that never begins to play"(room) {
    const tab = room.tabs[0];
    await tab.run("sticks", true);
    await room.enter(["a", "b"]);
    await room.tone("b");
    const is = (sound) =>
      until(`a is told about the sound: ${sound}`, async () => {
        const now = await room.do("a", "look");
        return now.sound === sound || now.sound;
      });
    await is("nothing");
    await room.state("a", "connected");
    await tab.run("sticks", false);
    await room.call("a", "listen");
    await is("plays");
    await room.hears("a", ["b"]);
  },

  async "the right to speak, taken and given"(room) {
    await room.pair();
    const permit = (allowed) =>
      stage.room("UpdateParticipant", {
        room: room.name,
        identity: room.id("a"),
        permission: { can_subscribe: true, can_publish: allowed, can_publish_data: false },
      });
    await room.voice("a", true);
    await permit(false);
    await room.mine("a", "microphone", "refused");
    await room.voice("a", false);
    await room.hears("b", []);
    await room.hears("a", ["b"]);
    await permit(true);
    await pause(500);
    await room.tone("a");
    await room.color("a");
    await room.both();
    await room.voice("a", true);
  },
};

/**
 * On a computer without a sound output. The page's own tones need one, so
 * these use the browser's false devices and count what arrives.
 */
const silent = {
  async "a call without a sound output"(room) {
    const began = Date.now();
    await room.enter(["a", "b"]);
    const took = Date.now() - began;
    if (took > 10_000) throw new Error(`joining took ${took} ms`);
    for (const [name, who] of [["a", "b"], ["b", "a"]]) {
      await room.call(name, "microphone", true);
      await room.call(name, "camera", true, 640, 360, 15);
      await room.show(name, who, "camera", 640, 360);
    }
    for (const [name, who] of [["a", "b"], ["b", "a"]]) {
      await until(`${name} gets sound and pictures`, async () => {
        const got = await room.do(name, "receives");
        return (got.audio > 0 && got.video > 0) || got;
      });
      await room.sees(name, who, { color: null });
    }
    // The browser either plays into nothing, or the reader is told.
    await pause(7_000);
    const { sound } = await room.do("a", "look");
    if (!["plays", "nothing"].includes(sound)) throw new Error(`the sound is ${sound}`);
    await room.call("a", "leave");
    await room.state("a", "left");
    return `joined in ${took} ms, and the page was told: ${sound}`;
  },
};

/**
 * What each thing that the engine does for a shared screen is worth, and what
 * LiveKit's own client does. It decides nothing.
 */
const SHARE = 16_000;
const shares = {
  async "a screen from LiveKit's own client"(room) {
    const who = [room.id("a"), room.id("b")];
    await room.enter(["a"], { allow: who });
    stage.expect(who[1], room.name);
    await room.show("a", "b", "share", 1920, 1080);
    // Together, so that a failure of one doesn't leave the other without anybody.
    const [seen] = await Promise.all([
      room.do("a", "follows", who[1], SHARE),
      room.seats.get("a").run("lets_them_share", who[1], 1920, 1080),
    ]);
    return seen.join("\n");
  },
};
for (const [what, lacks] of [
  ["from ours", []],
  ["that may lose its size", ["keep"]],
  ["without a hint", ["hint"]],
  ["without a hint, and that may lose its size", ["hint", "keep"]],
  ["without a scale", ["scale"]],
  ["without pictures that can be left out", ["steps"]],
  ["with nothing of it", ["hint", "keep", "scale", "steps"]],
]) {
  shares[`a screen ${what}`] = async (room) => {
    await room.enter(["a", "b"]);
    await room.seats.get("b").run("lacks", lacks);
    await room.show("a", "b", "share", 1920, 1080);
    const [seen] = await Promise.all([
      room.do("a", "follows", room.id("b"), SHARE),
      room.color("b", "share", 1920, 1080),
    ]);
    return seen.join("\n");
  };
}

// The codecs, with letters to read and with a film.
const EVERY = ["vp8", "vp9", "av1"];
for (const [kind, rate] of [["text", 15], ["motion", 30]]) {
  for (const [what, codecs, lacks] of [
    ["in VP8", ["vp8"], []],
    ["in VP9", EVERY, []],
    ["in VP9, without pictures that can be left out", EVERY, ["steps"]],
    ["in VP9, sent as a film", EVERY, ["film"]],
  ]) {
    shares[`${kind} ${what}`] = async (room) => {
      await room.enter(["a", "b"]);
      await room.seats.get("b").run("lacks", lacks);
      await room.seats.get("b").run("passes_for_chromium");
      await room.call("b", "codecs", codecs);
      await room.show("a", "b", "share", 1920, 1080);
      const [seen] = await Promise.all([
        room.do("a", "judges", room.id("b"), kind, 1920, 1080, 12_000),
        room.do("b", "screens", kind, 1920, 1080, rate),
      ]);
      return seen;
    };
  }
}

/** Not every browser has a picker that a test can use, so these are told apart. */
const extras = {
  async "the browser's own picker"(room) {
    await room.enter(["a", "b"]);
    const tab = room.seats.get("a");
    await room.tone("b");
    await room.hears("a", ["b"]);
    await tab.click();
    const kinds = await room.do("a", "shares", { video: true, audio: true }, 15);
    await room.show("b", "a", "share", 1280, 720);
    await room.sees("b", "a", { source: "share", color: null });
    if (kinds.includes("audio")) await room.told("b", "a", "share-sound", "on");
    return `gives ${kinds.join(" and ")}`;
  },
};

// The run.

await stage.start();
const names = browsers.split("+");
const tabs = [];
const table = [];
const failures = [];
/** Such a job only measures, so nothing in it is a failure of the engine. */
const measures = names[0].endsWith("-share");
let failed = false;
/** How long each browser takes to find a person, which decides nothing. */
const looks = [];

const cell = (text) => text.replaceAll("|", "\\|").replaceAll("\n", " ").slice(0, 900);

/** A browser with the page open, whose every answer has a limit. */
async function start(name) {
  const tab = await within(90_000, `starting ${name}`, open[name]());
  const { run } = tab;
  return {
    ...tab,
    run: (method, ...args) => {
      now.asked = `the last question was ${method}, to ${name}`;
      return within(ANSWER, `${name}'s answer to ${method}`, run(method, ...args));
    },
  };
}

async function attempt(name, scenario, round) {
  const room = new Room(tabs);
  const began = Date.now();
  let hung = false;
  Object.assign(now, { waits: "", asked: "" });
  watch.postMessage({ check: `${browsers}, round ${round}, ${name}` });
  try {
    const note = await within(SCENARIO, `"${name}"`, scenario(room));
    const noise = tabs.flatMap((tab) => tab.noise()).filter((line) => /panic|unreachable|RuntimeError/.test(line));
    if (noise.length) throw new Error(noise.join("; "));
    return { ok: true, ms: Date.now() - began, note };
  } catch (error) {
    hung = error.late === true;
    if (hung) error.message += `: ${doing()}`;
    // A page that hangs doesn't get long to say why.
    const ask = (tab, ...what) => within(hung ? 5_000 : ANSWER, "it", tab.run(...what));
    const logs = {};
    for (const [index, tab] of tabs.entries()) {
      for (const who of await ask(tab, "names").catch(() => [])) {
        logs[`${index} ${who}`] = await ask(tab, "log", who).catch((why) => [[0, String(why)]]);
      }
    }
    const noise = tabs.flatMap((tab) => tab.noise());
    failures.push({ scenario: name, round, error: error.message, logs, noise });
    console.log(`${browsers}, round ${round}, ${name}:\n  ${error.message}`);
    for (const [who, lines] of Object.entries(logs)) {
      console.log(`  ${who}: ${lines.slice(-25).map((line) => line.slice(1).join(" ")).join(" | ")}`);
    }
    for (const line of noise) console.log(`  page: ${line}`);
    return { ok: false, hung, ms: Date.now() - began, note: error.message };
  } finally {
    try {
      stage.media(true);
      if (stage.process.exitCode !== null || stage.process.signalCode !== null) {
        await within(30_000, "starting LiveKit", stage.livekit());
      }
    } catch (error) {
      console.log(String(error));
    }
    for (const [at, tab] of tabs.entries()) {
      await within(hung ? 10_000 : ANSWER, "clearing", tab.run("clear")).catch(async () => {
        // It hangs, and the next scenario needs one that doesn't.
        console.log(`${names[at]} is started again`);
        await within(10_000, "closing", tab.close()).catch(() => {});
        tabs[at] = await start(names[at]);
      });
    }
    watch.postMessage({ check: null });
  }
}

const watch = new Worker(new URL("watch.mjs", import.meta.url), { workerData: { results, browsers } });
watch.on("error", (error) => console.log(`nobody watches: ${error}`));
setInterval(() => watch.postMessage({ doing: doing() }), 1_000);

try {
  for (const name of names) {
    const tab = await start(name);
    tabs.push(tab);
    console.log(`${name}: ${JSON.stringify(tab.about)}`);
    if (!tab.about.calls) throw new Error(`${name} has no calls at all`);
  }
  // Before anything else runs, and once for each browser.
  if (["chromium", "firefox", "safari"].includes(browsers)) {
    for (const [file, what] of [["cover", "with SIMD"], ["cover_plain", "without"]]) {
      const said = await tabs[0].run("looks", file).then(
        ({ mean, longest, count }) =>
          `${mean.toFixed(1)} ms on average, ${longest.toFixed(1)} ms at most, in ${count} pictures`,
        (error) => `not measured: ${error.message}`,
      );
      looks.push(`| ${what} | ${cell(said)} |`);
      console.log(`Finding a person ${what}: ${said}`);
    }
  }
  const wanted = process.env.ONLY ?? "";
  const half = Number(process.env.HALF || 0);
  if (![0, 1, 2].includes(half)) throw new Error(`HALF is 1 or 2, and not ${process.env.HALF}`);
  const all = names.includes("chromium-picker")
    ? Object.entries(extras)
    : names.includes("firefox-silent")
    ? Object.entries(silent)
    : measures
    ? Object.entries(shares)
    : [...Object.entries(scenarios), ...(names.length === 1 && !names.includes("safari") ? Object.entries(extras) : [])];
  const list = all
    .filter(([name]) => name.includes(wanted))
    .filter((_, at) => half === 0 || at % 2 === half - 1);
  const began = Date.now();
  /** Why the last scenarios failed, without who and how much. */
  let streak = { reasons: [], length: 0 };
  for (const [name, scenario] of list) {
    if (streak.length >= 5) {
      table.push({ name, good: 0, runs: 0, slowest: 0, notes: `not tried: ${streak.reasons[0]}` });
      continue;
    }
    if (Date.now() - began > ALL) {
      failed = true;
      table.push({ name, good: 0, runs: 0, slowest: 0, notes: "no time was left for it" });
      continue;
    }
    // Only a browser that was started for it promises a picker.
    const optional = (name in extras && !names.includes("chromium-picker")) || name in shares;
    const runs = [];
    for (let round = 1; round <= (optional ? 1 : rounds); round += 1) {
      runs.push(await attempt(name, scenario, round));
      // The next one would only take as long.
      if (runs.at(-1).hung) break;
    }
    const good = runs.filter((run) => run.ok);
    const reasons = good.length
      ? []
      : runs.map((run) =>
          run.note
            .split("\n")[0]
            .replace(/-trial-\d+/g, "")
            .replace(/\b[a-e]\b/g, "x")
            .replace(/\d+/g, "0"),
        );
    const same = reasons.filter((reason) => streak.reasons.includes(reason));
    streak = same.length
      ? { reasons: same, length: streak.length + 1 }
      : { reasons, length: reasons.length ? 1 : 0 };
    if (good.length < runs.length && !optional) failed = true;
    const slowest = Math.max(...runs.map((run) => run.ms));
    const notes = [...new Set(runs.map((run) => run.note).filter(Boolean))].join("; ");
    table.push({ name, good: good.length, runs: runs.length, optional, slowest, notes });
    console.log(`${good.length}/${runs.length}  ${name}  ${(slowest / 1000).toFixed(1)} s  ${notes}`);
  }
} catch (error) {
  failed = true;
  failures.push({ scenario: "the browser", error: String(error) });
  console.log(String(error?.stack ?? error));
} finally {
  for (const tab of tabs) await within(10_000, "closing", tab.close()).catch(() => {});
  await stage.stop();
}

/** What a job that measures should have and doesn't. */
const missing = () =>
  Object.keys(shares).filter((name) => !table.some((row) => row.name === name && row.good));
const lines = [
  `### ${browsers}${process.env.HALF ? `, half ${process.env.HALF}` : ""}`,
  "",
  ...names
    .filter((_, at) => tabs[at] && !tabs[at].about.paints)
    .map((name) => `${name} can't draw pictures here. It sends those of its camera, which aren't told apart.\n`),
  ...(looks.length ? ["| Finding a person in a picture | |", "| --- | --- |", ...looks, ""] : []),
  "| Criterion | Passed | Slowest | |",
  "| --- | --- | --- | --- |",
  ...table.map(
    (row) =>
      `| ${row.name}${row.optional ? " (if the browser can)" : ""} | ${row.good}/${row.runs} | ${(row.slowest / 1000).toFixed(1)} s | ${cell(row.notes)} |`,
  ),
  "",
  ...failures.filter((each) => each.scenario === "the browser").map((each) => cell(each.error)),
  // Whole, because the numbers are what such a job is for.
  ...(measures ? table.filter((row) => row.good).flatMap((row) => [`**${row.name}**`, "", "```", row.notes, "```", ""]) : []),
  ...(measures ? missing().map((name) => `Not measured: ${name}\n`) : []),
  "",
];
if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, lines.join("\n"));
writeFileSync(join(results, `${label}.json`), JSON.stringify({ browsers, table, failures }, null, 2));
if (measures) for (const name of missing()) console.log(`Not measured: ${name}`);
if (failed) {
  console.log(`\nThe end of LiveKit's log:\n${readFileSync(log, "utf8").slice(-6000)}`);
}
process.exit(failed && !measures ? 1 : 0);
