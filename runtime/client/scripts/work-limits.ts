/**
 * Measures the work of the main actions in four shipped apps, each at two data
 * sizes, and compares it with `runtime/client/bench/work-limits.json`.
 */

import { delay } from "@std/async/delay";
import { pooledMap } from "@std/async/pool";
import { parseArgs } from "@std/cli/parse-args";
import { dirname, fromFileUrl, join, resolve } from "@std/path";

import { generateTopics } from "../bench/bench-generated-topics.ts";
import { compile, install, type SeedRow } from "../bench/bench-install.ts";
import { seed, topicsEntry } from "../bench/bench-topics-snapshot.ts";
import {
  type Actions,
  check,
  databaseWork,
  parseLog,
} from "../bench/work-limits.ts";
import { connectDirectory } from "../demo/session.ts";
import { browserSupport } from "../src/boot/manifest.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  type EventMessage,
  type FirstMessage,
  type ResultValue,
  type ServerMessage,
  spaceArguments,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";
import { messages, reviewSend, roomRows } from "./bench-chat.ts";
import { seedPoll, vote } from "./bench-stress.ts";
import { topicRows } from "./bench-topics.ts";
import { buildFixture } from "./native-fixture.ts";

const usage = `deno task work-limits [--update] [--app NAME]
Fails when a measured action does more work than its recorded limit.
--update writes the measured work as the new limits.
--app measures one app: topics, fabrichat, lunch-poll or home.`;

/** How many servers run at the same time. */
const concurrency = 4;

const patterns = resolve(import.meta.dirname!, "../../../patterns");
const file = resolve(import.meta.dirname!, "../bench/work-limits.json");

const text = (value: string): ResultValue => ({ kind: "text", value });
const args = (...values: ResultValue[]) =>
  spaceArguments(new Map(values.map((value, i) => [i, value])));
const edit = (value: string) =>
  args({ kind: "record", fields: new Map([[0, text(value)]]) });

type Compiled = Awaited<ReturnType<typeof compile>>;
type Installed = Awaited<ReturnType<typeof install>>;
type Root = { instanceId: string; rootViewId: number; planHash: string };

/** A request that the server logs, and the action that owns its work. */
type Sent = { request: "subscribe" | "event"; action?: string };

/** One person's authenticated socket, with every message in arrival order. */
class Person {
  readonly #socket: WebSocket;
  readonly #inbox: Bytes[] = [];
  #wake = Promise.withResolvers<void>();
  #failure?: Error;
  #request = 1;

  constructor(socket: WebSocket) {
    this.#socket = socket;
    socket.onmessage = ({ data }) => {
      this.#inbox.push(new Uint8Array(data));
      this.#wake.resolve();
    };
    socket.onclose = () => {
      this.#failure = new Error("Server closed the socket");
      this.#wake.resolve();
    };
  }

  get socket() {
    return this.#socket;
  }

  nextRequest() {
    return ++this.#request;
  }

  /** Takes messages up to and including the first that `last` accepts. */
  async until(last: (message: ServerMessage) => boolean) {
    const taken: { bytes: Bytes; message: ServerMessage }[] = [];
    for (;;) {
      const bytes = this.#inbox.shift();
      if (!bytes) {
        if (this.#failure) throw this.#failure;
        this.#wake = Promise.withResolvers();
        await this.#wake.promise;
        continue;
      }
      const message = decodeServerMessage(bytes);
      taken.push({ bytes, message });
      if (last(message)) return taken;
    }
  }
}

/**
 * Waits for the clock to reach a new second. A delivery holds the time in
 * whole seconds, and the server leaves out the table with that time when it
 * equals the one before. People act more than a second apart, so each action
 * here gets the whole table.
 */
const nextSecond = () => delay(1000 - Date.now() % 1000);

/** Two people on one space, and the work each of their actions caused. */
class Visit {
  readonly #root: Root;
  readonly #space: string;
  readonly #installed: Installed;
  readonly #sent: Sent[] = [];
  readonly #traffic: Record<string, { messages: number; bytes: number }> = {};
  readonly #people: Person[] = [];

  constructor(installed: Installed, root: Root) {
    this.#installed = installed;
    this.#root = root;
    this.#space = installed.space;
  }

  /** Signs in and opens the app's page. */
  async open(url: string, viewer: number, action: string) {
    const { identity, keys } = this.#installed.signers;
    const socket = await sessionSocket(url, identity);
    await authenticateSocket(socket, {
      identity,
      key: keys[viewer],
      core: browserSupport,
    });
    const person = new Person(socket);
    this.#people.push(person);
    const request = this.#subscribe(person);
    const replies = await this.#act(
      action,
      person,
      { request: "subscribe", action },
      encodeMessage(request),
      (reply) =>
        reply.kind === "first" && reply.requestId === request.requestId,
    );
    const first = replies.find((reply) => reply.kind === "first");
    return { person, first: first as FirstMessage };
  }

  /** Calls a handler and requires it to commit and change the caller's page. */
  async call(
    action: string | undefined,
    person: Person,
    handler: string | EventMessage,
    values: Bytes = new Uint8Array(),
  ) {
    const event: EventMessage = typeof handler !== "string" ? handler : {
      kind: "event",
      clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      handler: this.#handler(handler),
      instance: this.#root.instanceId,
      planHash: this.#root.planHash,
      space: this.#space,
      createdAtMs: Date.now(),
      arguments: values,
      sessionValues: new Uint8Array(),
      dependencies: [],
    };
    const receipt = (reply: ServerMessage) =>
      reply.kind === "frame"
        ? reply.outcomes.find((o) => o.clientEventId === event.clientEventId)
        : undefined;
    const replies = await this.#act(
      action,
      person,
      { request: "event", action },
      await signSocketInvocation(person.socket, event),
      (reply) => receipt(reply) !== undefined,
    );
    const outcome = replies.map(receipt).find((o) => o !== undefined);
    if (outcome?.kind !== "committed") {
      throw new Error(`Failed ${action}: ${Deno.inspect(outcome)}`);
    }
    if (
      action &&
      !replies.some((reply) =>
        reply.kind === "frame" && reply.deltas.some((d) => d.delta.length)
      )
    ) throw new Error("The page did not change after " + action);
    return outcome;
  }

  /** Joins the server's log with the requests in the order they were sent. */
  result(log: string): Actions {
    const lines = parseLog(log);
    const kinds = (items: { request: string }[]) =>
      items.map(({ request }) => request).join(" ");
    if (kinds(lines) !== kinds(this.#sent)) {
      throw new Error(
        `Expected requests ${kinds(this.#sent)}, logged ${kinds(lines)}`,
      );
    }
    return Object.fromEntries(
      Object.entries(this.#traffic).map(([action, traffic]) => [action, {
        ...databaseWork(
          lines.filter((_, i) => this.#sent[i].action === action),
        ),
        ...traffic,
      }]),
    );
  }

  close() {
    for (const { socket } of this.#people) socket.close();
  }

  #handler(name: string) {
    const { handlers } = this.#installed;
    if (!Object.hasOwn(handlers, name)) {
      throw new Error("Missing handler " + name);
    }
    return handlers[name];
  }

  /** The published page asks for this many rows. */
  #subscribe(person: Person): SubscribeMessage {
    return {
      kind: "subscribe",
      space: this.#space,
      instance: this.#root.instanceId,
      view: this.#root.rootViewId,
      subId: 1,
      requestId: person.nextRequest(),
      parameters: new Uint8Array(),
      heldPlanHashes: [],
      window: { cursor: new Uint8Array(), count: 65536 },
      includeChanges: false,
    };
  }

  /**
   * Sends one request, then a single read on every socket. The server answers
   * a space's requests in order, so the replies to those reads mark the end of
   * the action's messages to each person.
   */
  async #act(
    action: string | undefined,
    person: Person,
    sent: Sent,
    bytes: Bytes,
    last: (reply: ServerMessage) => boolean,
  ) {
    await nextSecond();
    this.#sent.push(sent);
    person.socket.send(bytes);
    const own = await person.until(last);
    const received = [...own];
    for (const other of this.#people) {
      const marker = {
        ...this.#subscribe(other),
        subId: 2,
        once: true,
      };
      this.#sent.push({ request: "subscribe" });
      other.socket.send(encodeMessage(marker));
      const rest = await other.until((reply) =>
        "requestId" in reply && reply.requestId === marker.requestId
      );
      for (const item of rest.slice(0, -1)) received.push(item);
    }
    if (action) {
      this.#traffic[action] = {
        messages: received.length + 1,
        bytes: received.reduce(
          (n, item) => n + item.bytes.length,
          bytes.length,
        ),
      };
    }
    return received.map(({ message }) => message);
  }
}

/** The people, rows and gestures of one app at one data size. */
interface Scenario {
  people: number;

  /** Who opens the app, in order. The first of them performs the actions. */
  viewers: [number, number];

  rows?: SeedRow[];
  seed?(url: string, installed: Installed, app: Compiled, root: Root): Promise<
    string[]
  >;
  act(
    visit: Visit,
    pages: { person: Person; first: FirstMessage }[],
    context: {
      installed: Installed;
      app: Compiled;
      root: Root;
      ids: string[];
    },
  ): Promise<void>;
}

interface App {
  entry: string;
  source?: string;
  sizes: [number, number];
  /** What a size counts. */
  unit: string;
  /** Whether the app reads each person's Home and Profile. */
  home: boolean;
  scenario(size: number): Scenario;
}

const apps: Record<string, App> = {
  topics: {
    entry: topicsEntry,
    sizes: [100, 500],
    unit: "topics",
    home: false,
    scenario(size) {
      const topics = generateTopics(size);
      const busiest = topics.reduce((a, b) =>
        b.comments.length > a.comments.length ? b : a
      );
      return {
        people: 2,
        viewers: [0, 1],
        seed: (url, { space, signers }, { dir }) =>
          seed(url + "/spaces/" + space, dir, topics, signers),
        async act(visit, [{ person }], { app, ids }) {
          await visit.call(
            "open a topic",
            person,
            "board.ts#selectTopic",
            args({ kind: "number", value: busiest.numericId }),
          );
          await visit.call(
            "comment",
            person,
            "board.ts#comment",
            topicRows("A new comment", {
              relation: app.relation("topics"),
              id: ids[busiest.numericId - 1],
            }),
          );
          await visit.call(
            "file a topic",
            person,
            "board.ts#file",
            topicRows("A new topic"),
          );
          await visit.call(
            undefined,
            person,
            "board.ts#setMode",
            args({ kind: "enum", value: 1 }),
          );
          await visit.call(
            "search",
            person,
            "board.ts#setQuery",
            edit("sqlite"),
          );
        },
      };
    },
  },
  fabrichat: {
    entry: join(patterns, "system/fabrichat/main.tsx"),
    source: join(patterns, "system"),
    sizes: [100, 1000],
    unit: "messages",
    home: true,
    scenario: (size) => ({
      people: 2,
      viewers: [0, 1],
      rows: [...roomRows(false), ...messages(size)],
      async act(visit, [{ person, first }], { installed, root }) {
        const send = reviewSend({ ...installed, root }, 0, first);
        await visit.call("send a message", person, send("A new message"));
      },
    }),
  },
  "lunch-poll": {
    entry: join(patterns, "apps/lunch-poll/main.tsx"),
    sizes: [14, 140],
    unit: "votes",
    home: true,
    scenario(size) {
      const options = 14;
      const voters = size / options;
      return {
        // The last person joins without voting, and casts the measured vote.
        people: voters + 1,
        viewers: [voters, 0],
        seed: (url, installed, app, root) =>
          seedPoll(
            { ...installed, root, optionRelation: app.relation("options") },
            url,
            voters + 1,
            options,
            size,
          ),
        async act(visit, pages, { app, ids }) {
          await visit.call(
            "vote",
            pages[0].person,
            "entry#cast",
            vote(app.relation("options"), ids[0], 1),
          );
        },
      };
    },
  },
  home: {
    entry: join(patterns, "system/home/main.tsx"),
    sizes: [10, 100],
    unit: "spaces",
    home: false,
    scenario: (size) => ({
      people: 2,
      // Home belongs to one person, who opens it twice.
      viewers: [0, 0],
      rows: [
        {
          relation: "/PerSpace",
          subject: 0,
          fields: { owner: { context: "principal" } },
        },
        ...Array.from({ length: size }, (_, i): SeedRow[] => [
          {
            relation: "spaces",
            id: "space" + i,
            singleton: false,
            fields: {
              name: "Garden " + i,
              did: "garden" + i,
              role: "owner",
              membershipId: "",
            },
          },
          {
            relation: "shared",
            id: "shared" + i,
            singleton: false,
            fields: {
              did: "studio" + i,
              title: "Studio " + i,
              host: "studio.example",
              kind: "chat",
              receipt: "",
              membership: "saved",
              revision: 1,
            },
          },
        ]).flat(),
      ],
      async act(visit, [{ person }]) {
        await visit.call(
          "rename a space",
          person,
          "model.ts#renameSpace",
          args(text("garden0"), text("Orchard")),
        );
        await visit.call(
          undefined,
          person,
          "model.ts#selectTab",
          args(text("social-spaces")),
        );
        await visit.call(
          "search",
          person,
          "model.ts#editQuery",
          edit("Studio 7"),
        );
      },
    }),
  },
};

/** Seeds one app at one size, then measures a visit on a restarted server. */
async function measure(
  dir: string,
  build: Parameters<typeof install>[3],
  server: string,
  app: App,
  compiled: Compiled,
  size: number,
  home?: Compiled,
  profile?: Compiled,
) {
  const scenario = app.scenario(size);
  const installed = await install(
    dir,
    server,
    0,
    build,
    compiled,
    scenario.rows ?? [],
    scenario.people,
    home,
    profile,
  );
  let root!: Root;
  let ids: string[] = [];
  await installed.seed(async (url) => {
    const { socket, metadata } = await connectDirectory(
      url + "/spaces/" + installed.space,
      0,
      installed.signers,
    );
    socket.close();
    root = metadata.instances[0];
    if (root.planHash !== compiled.hash) {
      throw new Error("Unexpected installed root");
    }
    if (scenario.seed) {
      ids = await scenario.seed(url, installed, compiled, root);
    }
  });
  const log = join(dir, "work.jsonl");
  const visit = new Visit(installed, root);
  await installed.serve("work", false, async (url) => {
    try {
      const [first, second] = scenario.viewers;
      const pages = [
        await visit.open(url, first, "open after a restart"),
        await visit.open(url, second, "open"),
      ];
      await scenario.act(visit, pages, {
        installed,
        app: compiled,
        root,
        ids,
      });
    } finally {
      visit.close();
    }
  }, { CF_WORK_LOG: log });
  return visit.result(await Deno.readTextFile(log));
}

/** Builds the server and measures the selected apps one after another. */
async function measureAll(names: string[]) {
  const temp = await Deno.makeTempDir({ prefix: "work-limits-" });
  try {
    const { fixture, server } = await buildFixture(
      temp,
      fromFileUrl(new URL("../demo/fixtures.rs", import.meta.url)),
    );
    const assets = join(temp, "public");
    await Deno.mkdir(assets);
    const build = { assets, fixture, jsBytes: 0, wasmBytes: 0 };
    const compiler = (name: string, entry: string, source?: string) =>
      compile(join(temp, "plan-" + name), dirname(server), entry, source);
    const shared = names.some((name) => apps[name].home)
      ? [
        await compiler("shared-home", apps.home.entry),
        await compiler(
          "shared-profile",
          join(patterns, "system/profile/main.tsx"),
        ),
      ]
      : [];
    const apart = await Promise.all(names.map(async (name) => {
      const app = apps[name];
      const compiled = await compiler(name, app.entry, app.source);
      return app.sizes.map((size) => ({ name, app, compiled, size }));
    }));
    // Each case has its own server and directory. The counts do not depend on
    // how busy the machine is, so cases can overlap.
    const measured = pooledMap(
      concurrency,
      apart.flat(),
      async ({ name, app, compiled, size }) => {
        const start = performance.now();
        const label = `${name}, ${size} ${app.unit}`;
        const actions = await measure(
          join(temp, name + "-" + size),
          build,
          server,
          app,
          compiled,
          size,
          ...(app.home ? shared : []),
        );
        const seconds = (performance.now() - start) / 1000;
        console.error(`Measured ${label} in ${seconds.toFixed(1)} s`);
        return Object.entries(actions).map(([action, work]) =>
          [label + ": " + action, work] as const
        );
      },
    );
    const result = Object.fromEntries((await Array.fromAsync(measured)).flat());
    return result;
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** Measures, prints and either checks the limits or replaces them. */
async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["app"],
    boolean: ["update", "help"],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  if (flags.app !== undefined && !Object.hasOwn(apps, flags.app)) {
    throw new Error(usage);
  }
  // This setting repeats each read in full, which adds to the counts.
  if (Deno.env.has("CF_CHECK_LOADS")) throw new Error("Unset CF_CHECK_LOADS");
  const names = flags.app ? [flags.app] : Object.keys(apps);
  const measured = await measureAll(names);
  console.table(measured);
  const limits: Actions = JSON.parse(await Deno.readTextFile(file));
  const selected = (action: string) =>
    names.some((name) => action.startsWith(name + ","));
  if (flags.update) {
    // An action that is measured again keeps its place in the file.
    const kept = Object.entries(limits).filter(([name]) =>
      !selected(name) || Object.hasOwn(measured, name)
    );
    const next = Object.fromEntries([...kept, ...Object.entries(measured)]);
    await Deno.writeTextFile(file, JSON.stringify(next, null, 2) + "\n");
    return;
  }
  const { failures, lower } = check(
    measured,
    Object.fromEntries(
      Object.entries(limits).filter(([name]) => selected(name)),
    ),
  );
  if (lower.length) {
    console.log(
      "Below the limit. Run `deno task work-limits --update` to keep the gain:\n" +
        lower.join("\n"),
    );
  }
  if (failures.length) {
    console.error(
      "Work limits exceeded (limit -> measured):\n" + failures.join("\n") +
        "\nIf the change needs this work, run `deno task work-limits --update` " +
        "and state the increase in the pull request.",
    );
    Deno.exitCode = 1;
  }
}

if (import.meta.main) await main();
