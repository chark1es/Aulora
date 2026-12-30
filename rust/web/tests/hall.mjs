// What the released client sees of a workspace, played by the fake server.

/** Bit 22 is `Administrator`. */
export const ALL = String(1 << 22);

/** The workspace of one owner, who is signed in. */
export class Hall {
  constructor(server) {
    this.server = server;
    this.log = [];
  }

  stream(stream, snapshot, kind, data) {
    return this.server("play", { stream, snapshot, kind, data });
  }

  answer(name, output) {
    return this.server("answer", { name, output });
  }

  /** Until there is an answer. */
  busy(name) {
    const failure = { code: "unavailable", message: "Not now." };
    return this.server("answer", { name, failure });
  }

  async opens({ sections = [], channels = [], permissions = ALL, ...more } = {}) {
    await this.server("sign-in");
    const me = {
      user: "eli",
      owner: true,
      nickname: null,
      roles: [],
      timeoutUntil: null,
      permissions,
      sections,
    };
    const workspace = {
      id: "w",
      name: "Ridgeline",
      description: "",
      iconSeed: "ridgeline",
      logo: null,
      owners: ["eli"],
      inviteOnly: false,
      voiceEnabled: false,
      videoEnabled: false,
      screenShareEnabled: false,
      maxCallParticipants: 10,
      addons: [],
      ...more,
    };
    this.workspace = workspace;
    await this.stream("user:eli", { member: true, directs: [], more: false, preferences: [] });
    await this.stream("workspace", {
      workspace,
      roles: [],
      categories: [],
      access: { me, channels, more: false },
    });
    await this.stream("people", null);
    await this.answer("people.by_id", []);
  }

  async read() {
    this.log.push(...(await this.server("log")).log);
    return this.log;
  }

  /** How often this was asked. */
  async questions(name) {
    return (await this.read()).filter(({ query }) => query === name).length;
  }

  /** What was sent, by the name of a command. */
  async sent(name) {
    const frames = (await this.read()).map(({ frame }) => frame);
    const own = frames.filter((frame) => frame?.type === "command" && frame.name === name);
    return own.map(({ args }) => args);
  }
}
