/**
 * Times what people wait for when several of them write at once: 100 votes in
 * Lunch Poll, eight messages in FabriChat, and steady edits of many shared
 * notes. The server is a copy of the filled one of `bench-apps.ts`.
 */

import { delay } from "@std/async/delay";
import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import type { Browser } from "playwright-core";
import { z } from "zod";

import { maxOf, minOf } from "@commonfabric/collections/math";

import { chrome, packagedAssets, run } from "../integration/browser.ts";
import { parseAddressStrict } from "../src/address/mod.ts";
import { browserSupport } from "../src/boot/manifest.ts";
import { RowDriver } from "../src/driver/mod.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  encodeMessage,
  type InterfaceExport,
  interfaceExport,
  type ResultValue,
  spaceArguments,
} from "../src/protocol/mod.ts";
import {
  compose,
  connection,
  explained,
  makeProfile,
  prepareApps,
  type Prepared,
  serve,
  Tab,
  type Timed,
  urlOf,
  within,
} from "./bench-apps.ts";
import { arm, calibrate, network, transport } from "./bench-chrome.ts";
import { admit } from "./bench-pages-visitors.ts";
import { type Cf, instantiate } from "./bench-pages.ts";
import { output } from "./bench-patterns.ts";
import { formatTable, summarize } from "./bench-stats.ts";
import { vote } from "./bench-stress.ts";
import { buildRelease } from "./bench-workloads.ts";

const usage = `deno task bench-writers [--iterations 7] [--assets DIR]
  [--output FILE] [--quick]

Installs and fills the apps as bench-apps does, and times several people who
write at once. Ten people cast 100 votes at once, and four people send eight
messages at once. A further person watches each burst in the web shell, at a
round trip of 28 ms and 15 Mbit/s. One burst of each is discarded first. Then
people edit 20 shared notes at a fixed rate, without a browser.
--assets reuses the shell's packaged files. CF_RELEASE_DIR reuses release builds.
--output writes the times as JSON. --quick checks that the benchmark works, with
40 messages in the room, one burst and a short steady load.`;

/** The people and writes of each burst. */
export const bursts = { voters: 10, options: 10, senders: 4, messagesEach: 2 };

/**
 * The steady load. Every person has each note open over a connection of its
 * own, and the edits go to one note after the other.
 */
export const steady = { notes: 20, editsPerSecond: 60, seconds: 20 };

/** Names the generated data. Change it with the data or a size. */
export const dataName = "writers-2026-12-30";

/**
 * The timed ends. The times of a burst start with its first write, and those of
 * the steady load with each edit.
 */
export const ends = {
  votes: ["saved", "seen"],
  messages: ["sent", "seen"],
  edits: ["saved", "seen"],
} as const;

type Load = keyof typeof ends;

/** The samples of each end. */
export type WriterTimes = {
  [L in Load]: Record<typeof ends[L][number], Timed[]>;
};

const colors = ["green", "yellow"] as const;

/** The number of each color in a vote. The names are in alphabetical order. */
const colorNumbers = { green: 0, yellow: 2 };

const optionName = (n: number) => `Place ${n}`;

/** The lines of the ranking once everybody gave each option the same color. */
export function ranking(color: typeof colors[number]): string[] {
  return Array.from({ length: bursts.options }, (_, i) => {
    const counts = [...colors, "red"].map((name) =>
      `${name === color ? bursts.voters : 0} ${name}`
    );
    return `${optionName(i + 1)}: ${counts.join(", ")}`;
  });
}

/** The messages of burst `n`. No text is part of another one. */
export function burstTexts(n: number): string[] {
  return Array.from(
    { length: bursts.senders * bursts.messagesEach },
    (_, i) => `Burst ${n}, message ${i + 1}: shall we go at noon?`,
  );
}

/** The time on the system's clock, in milliseconds. */
export const now = () => performance.timeOrigin + performance.now();

/** An app that was installed on a server. */
export interface Installed {
  /** The address of the instance, without the host. */
  path: string;

  /** The IDs of the page's handlers. Each installation has its own. */
  handlers: Record<string, number>;
}

const lockSchema = z.object({
  handlers: z.object({ active: z.record(z.string(), z.number()) }),
});

/** Installs the app at `entry` in a new space. */
export async function installApp(
  cf: Cf,
  me: string,
  patterns: string,
  entry: string,
): Promise<Installed> {
  const dir = await Deno.makeTempDir({ prefix: "bench-lock-" });
  try {
    const lock = join(dir, "root.lock");
    const instance = await instantiate(cf, me, patterns, { entry }, lock);
    const { handlers } = lockSchema.parse(
      JSON.parse(await Deno.readTextFile(lock)),
    );
    return { path: new URL(instance).pathname, handlers: handlers.active };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** An installed app as a writer's connection addresses it. */
export interface Target {
  url: string;
  identity: string;
  space: string;
  instance: string;
  planHash: string;

  /** The view of the app's page. */
  view: number;

  exports: readonly InterfaceExport[];
  handlers: Installed["handlers"];
}

/** Reads what a writer needs to know about an installed app. */
export async function describeTarget(
  local: string,
  { deployment, files }: Pick<Prepared, "deployment" | "files">,
  { path, handlers }: Installed,
): Promise<Target> {
  const { space, instance } = idsOf(local, path);
  const url = "http://" + local;
  const driver = await RowDriver.connectDirectory(
    url,
    new SigningKey(await Deno.readFile(files[0])),
    deployment,
    space,
  );
  try {
    const description = await driver.describe(instance);
    const ui = interfaceExport({ kind: "row", instance }, description);
    if (!ui) throw new Error("The app has no page: " + path);
    return {
      url,
      identity: deployment,
      space,
      instance,
      planHash: description.planHash,
      view: ui.id,
      exports: description.exports,
      handlers,
    };
  } finally {
    await driver.close();
  }
}

/** The relation that holds the options of a poll. */
function optionRelation({ exports }: Target): number {
  const options = exports.find(({ name, kind }) =>
    name === "options" && kind !== "verb"
  );
  const relations = options?.work.relationsScanned ?? [];
  if (relations.length !== 1) {
    throw new Error("Expected the options in one relation");
  }
  return relations[0];
}

/** The IDs of the space and the instance at `path`, in hex. */
export function idsOf(local: string, path: string) {
  const { space, entity } = parseAddressStrict("cf://" + local + path);
  if (!space || entity?.kind !== "row") {
    throw new Error("Unexpected address " + path);
  }
  return {
    space: parseDid(space)!.toHex(),
    instance: entity.id.toHex(),
  };
}

/** Connects a person as a web page does. */
export async function signedIn(
  { url, identity }: Target,
  key: SigningKey,
): Promise<WebSocket> {
  // The server's first message can arrive right after the socket is made, so
  // nothing may wait between these two calls.
  const socket = await sessionSocket(url, identity);
  try {
    await authenticateSocket(socket, { identity, key, core: browserSupport });
  } catch (error) {
    socket.close();
    throw error;
  }
  return socket;
}

/** The message with which a connection opens the app's page. */
export function pageRequest({ space, instance, view }: Target): Bytes {
  return encodeMessage({
    kind: "subscribe",
    requestId: 1,
    subId: 1,
    space,
    instance,
    view,
    parameters: new Uint8Array(),
    // The window that the web shell asks for.
    window: { cursor: new Uint8Array(), count: 65536 },
    heldPlanHashes: [],
    includeChanges: false,
  });
}

/** A signed event that is ready to be sent. */
interface Signed {
  id: string;
  bytes: Bytes;
}

/** When a call was saved, and what it made. */
interface Receipt {
  at: number;

  /** The bytes of the call and its answers, each time that it was sent. */
  bytes: number;

  minted: string[];
}

/**
 * A person who has an app open and writes without a browser. The server treats
 * this connection as that of a web page, so it computes the page for it and
 * sends it a person's change without waiting for the next delivery tick.
 */
export class Writer implements Disposable {
  readonly #socket: WebSocket;
  readonly #target: Target;
  readonly #waiting = new Map<
    string,
    PromiseWithResolvers<Receipt> & { call: Bytes; moved: number }
  >();
  readonly #opened = Promise.withResolvers<void>();

  /** The number of changes that `received()` waits for. */
  #awaited?: PromiseWithResolvers<void> & { count: number };

  #bytes = 0;

  readonly #changes: Timed[] = [];

  private constructor(socket: WebSocket, target: Target) {
    this.#socket = socket;
    this.#target = target;
    // Nobody awaits this when a later step fails first.
    this.#opened.promise.catch(() => {});
    socket.onmessage = ({ data }) => this.#receive(new Uint8Array(data));
    socket.onclose = () => this.#fail(new Error("A writer was disconnected"));
  }

  /** When each change of the page arrived, and the size of its message. */
  get changes(): readonly Timed[] {
    return this.#changes;
  }

  /** The bytes of the messages so far, in both directions. */
  get bytes() {
    return this.#bytes;
  }

  /**
   * Signs a use of the page's handler `name` now, so that its signature takes
   * no time in a burst. The server sends the change at once. It holds the
   * change of a program's call until its next delivery, up to 16 ms later.
   */
  async sign(name: string, values: Bytes): Promise<Signed> {
    const id = crypto.getRandomValues(new Uint8Array(32)).toHex();
    const { handlers, space, instance, planHash } = this.#target;
    const handler = handlers["entry#" + name];
    if (handler === undefined) throw new Error("Missing handler " + name);
    const bytes = await signSocketInvocation(this.#socket, {
      kind: "event",
      handler,
      arguments: values,
      space,
      instance,
      planHash,
      createdAtMs: Date.now(),
      clientEventId: id,
      sessionValues: new Uint8Array(),
      dependencies: [],
    });
    return { id, bytes };
  }

  /**
   * Sends a call. Returns when its receipt arrived, and the rows it made. When
   * the server is busy, sends the call again after the delay that it asks for,
   * as the web page does.
   */
  send({ id, bytes }: Signed) {
    const receipt = Promise.withResolvers<Receipt>();
    this.#waiting.set(id, { ...receipt, call: bytes, moved: bytes.length });
    this.#transmit(bytes);
    return within("the receipt of a call", receipt.promise);
  }

  /** Waits until `count` changes of the page have arrived. */
  received(count: number): Promise<void> {
    if (this.#changes.length >= count) return Promise.resolve();
    this.#awaited = { ...Promise.withResolvers<void>(), count };
    return within(`${count} changes of a page`, this.#awaited.promise);
  }

  [Symbol.dispose]() {
    this.#waiting.clear();
    this.#socket.onclose = null;
    this.#socket.close();
  }

  #transmit(bytes: Bytes) {
    this.#bytes += bytes.length;
    this.#socket.send(bytes);
  }

  #receive(data: Bytes) {
    const at = now();
    this.#bytes += data.length;
    const message = decodeServerMessage(data);
    if (message.kind === "first") return this.#opened.resolve();
    if (message.kind !== "frame") {
      return this.#fail(new Error("Unexpected message " + message.kind));
    }
    if (message.deltas.some(({ delta }) => delta.length)) {
      this.#changes.push({ ms: at, bytes: data.length });
      if (this.#changes.length === this.#awaited?.count) {
        this.#awaited.resolve();
      }
    }
    for (const outcome of message.outcomes) {
      const id = outcome.clientEventId;
      const receipt = this.#waiting.get(id);
      if (receipt) receipt.moved += data.length;
      if (outcome.kind === "busy") {
        setTimeout(() => {
          if (!receipt || !this.#waiting.has(id)) return;
          receipt.moved += receipt.call.length;
          this.#transmit(receipt.call);
        }, outcome.retryAfterMs);
        continue;
      }
      this.#waiting.delete(id);
      if (outcome.kind === "committed") {
        receipt?.resolve({
          at,
          bytes: receipt.moved,
          minted: outcome.minted.map(({ id }) => id),
        });
      } else {
        receipt?.reject(new Error("A call failed: " + Deno.inspect(outcome)));
      }
    }
  }

  #fail(error: Error) {
    this.#opened.reject(error);
    this.#awaited?.reject(error);
    for (const receipt of this.#waiting.values()) receipt.reject(error);
    this.#waiting.clear();
  }

  //
  // Static members
  //

  /** Signs in with a key file and opens the app's page. */
  static async open(target: Target, file: string): Promise<Writer> {
    const key = new SigningKey(await Deno.readFile(file));
    const socket = await signedIn(target, key);
    const writer = new Writer(socket, target);
    socket.send(pageRequest(target));
    try {
      await within("the page of a writer", writer.#opened.promise);
    } catch (error) {
      writer[Symbol.dispose]();
      throw error;
    }
    return writer;
  }
}

/** A filled server with a second poll and the notes. */
export interface PreparedWriters {
  apps: Prepared;

  /** The directory of the server, which no run changes. */
  home: string;

  poll: Installed;

  /** The IDs of the poll's options, in hex. */
  options: string[];

  notes: Installed[];
}

/** Copies a server's directory, sharing its blocks where the system can. */
export const copyServer = (from: string, to: string) =>
  run("cp", [Deno.build.os === "darwin" ? "-cR" : "-R", from, to]);

/** The vote of each person for each option, in the order they are sent. */
async function castAll(
  voters: Writer[],
  relation: number,
  options: string[],
  color: number,
) {
  return await Promise.all(
    options.flatMap((_, n) =>
      voters.map(async (voter, i) => {
        // Each person starts at another option.
        const option = options[(i + n) % options.length];
        const values = vote(relation, option, color);
        return { voter, signed: await voter.sign("cast", values) };
      })
    ),
  );
}

/**
 * Adds a poll, the notes and the profiles of the senders to a copy of a filled
 * server.
 */
export async function prepareWriters(
  apps: Prepared,
  temp: string,
): Promise<PreparedWriters> {
  const { version, files, watcher, deployment } = apps;
  const dir = await Deno.makeTempDir({ dir: temp, prefix: "writers-" });
  const home = join(dir, "server");
  await copyServer(apps.home, home);
  const keys = await Promise.all(
    files.map(async (file) => new SigningKey(await Deno.readFile(file))),
  );
  let poll!: Installed;
  const options: string[] = [];
  const notes: Installed[] = [];
  await serve(version, home, async (local) => {
    const [watch, ...cfs] = [watcher, ...files].map((file): Cf => (...args) =>
      output(version.binary, [
        ...["--server", "ws://" + local, "--key", file],
        ...["--journal-dir", file + ".journal", ...args],
      ])
    );
    /** Installs an app in a space of person `i`, where everybody can write. */
    const installFor = async (
      i: number,
      entry: string,
      others: SigningKey[] = [],
    ) => {
      const app = await installApp(
        cfs[i],
        keys[i].did,
        version.patterns,
        entry,
      );
      const target = {
        url: "http://" + local,
        identity: deployment,
        ...idsOf(local, app.path),
      };
      await admit(target, keys[i], [...keys.toSpliced(i, 1), ...others]);
      return app;
    };
    // One person can create only a few spaces.
    await Promise.all(keys.map(async (_, i) => {
      for (let n = i; n < steady.notes; n += keys.length) {
        notes[n] = await installFor(i, "apps/shared-note/main.tsx");
      }
    }));
    poll = await installFor(0, "apps/lunch-poll/main.tsx", [
      new SigningKey(await Deno.readFile(watcher)),
    ]);
    const described = await describeTarget(local, apps, poll);
    const text = (value: string): ResultValue => ({ kind: "text", value });
    using resources = new DisposableStack();
    const voters: Writer[] = [];
    for (const [i, file] of files.slice(0, bursts.voters).entries()) {
      const voter = resources.use(await Writer.open(described, file));
      voters.push(voter);
      await voter.send(
        await voter.sign(
          "join",
          spaceArguments(new Map([[0, text("Voter " + (i + 1))]])),
        ),
      );
    }
    for (let n = 1; n <= bursts.options; n++) {
      const detail: ResultValue = {
        kind: "record",
        fields: new Map([[0, text(optionName(n))]]),
      };
      const { minted } = await voters[0].send(
        await voters[0].sign(
          "addOption",
          spaceArguments(new Map([[0, detail]])),
        ),
      );
      if (minted.length !== 1) throw new Error("Expected one new option");
      options.push(minted[0]);
    }
    // The person who watches the votes signs in to a Home.
    await watch("home", "setup");
    // The first two people have a Home and a profile.
    const homes: string[] = [];
    for (const cf of cfs.slice(2, bursts.senders + 1)) {
      const { instance } = z.object({ instance: z.string() })
        .parse(JSON.parse(await cf("home", "setup")));
      homes.push(instance);
    }
    await chrome(async (page) => {
      const browser = page.context().browser()!;
      await explained(browser, async () => {
        await Promise.all(homes.map(async (instance, i) => {
          const tab = new Tab(await browser.newPage());
          await tab.signIn("http://" + local, files[i + 2]);
          await makeProfile(
            tab,
            urlOf(local, new URL(instance).pathname),
            "Person " + (i + 3),
          );
        }));
      });
    });
  });
  return { apps, home, poll, options, notes };
}

/** Times `iterations` bursts of votes. One burst is discarded. */
async function timeVotes(
  prepared: PreparedWriters,
  local: string,
  watch: (file: string) => Promise<Tab>,
  iterations: number,
): Promise<WriterTimes["votes"]> {
  const { apps, options } = prepared;
  const poll = await describeTarget(local, apps, prepared.poll);
  const times: WriterTimes["votes"] = { saved: [], seen: [] };
  using resources = new DisposableStack();
  const voters: Writer[] = [];
  for (const file of apps.files.slice(0, bursts.voters)) {
    voters.push(resources.use(await Writer.open(poll, file)));
  }
  const watcher = await watch(apps.watcher);
  await watcher.page.goto(urlOf(local, prepared.poll.path));
  await watcher.settled();
  await watcher.quiet();
  for (let n = 0; n <= iterations; n++) {
    // A color that a person chose already would take the vote back.
    const color = colors[n % colors.length];
    const votes = await castAll(
      voters,
      optionRelation(poll),
      options,
      colorNumbers[color],
    );
    await watcher.settled();
    await watcher.page.evaluate(arm, {
      selector: "ol li",
      exact: ranking(color),
    });
    const sum = () => voters.reduce((bytes, voter) => bytes + voter.bytes, 0);
    const before = { voters: sum(), watcher: watcher.bytes };
    const start = now();
    const receipts = votes.map(({ voter, signed }) => voter.send(signed));
    const [seen, saved] = await Promise.all([
      watcher.painted(),
      Promise.all(receipts),
    ]);
    await watcher.settled();
    await watcher.quiet();
    if (!n) continue;
    times.saved.push({
      ms: maxOf(saved.map(({ at }) => at)) - start,
      bytes: sum() - before.voters,
    });
    times.seen.push({
      ms: seen - start,
      bytes: watcher.bytes - before.watcher,
    });
  }
  await watcher.page.context().close();
  return times;
}

/**
 * Times `iterations` bursts of messages. One burst is discarded. FabriChat only
 * takes a message from its page, so each person has a page for each message.
 */
async function timeMessages(
  { apps }: PreparedWriters,
  local: string,
  watch: (file: string) => Promise<Tab>,
  iterations: number,
): Promise<WriterTimes["messages"]> {
  const url = urlOf(local, apps.installed.fabrichat.path);
  const times: WriterTimes["messages"] = { sent: [], seen: [] };
  const senders: Tab[] = [];
  for (let i = 0; i < bursts.senders * bursts.messagesEach; i++) {
    senders.push(await watch(apps.files[i % bursts.senders]));
  }
  const watcher = await watch(apps.files[bursts.senders]);
  const tabs = [...senders, watcher];
  await Promise.all(tabs.map(async (tab) => {
    await tab.page.goto(url);
    await tab.settled();
  }));
  for (let n = 0; n <= iterations; n++) {
    const texts = burstTexts(n);
    const buttons = await Promise.all(
      senders.map((tab, i) => compose(tab, texts[i])),
    );
    await Promise.all(tabs.map((tab) => tab.settled()));
    await Promise.all(tabs.map((tab) => tab.quiet()));
    await Promise.all(senders.map((tab, i) =>
      tab.page.evaluate(arm, {
        selector: "article",
        expected: texts[i],
        event: "click",
      })
    ));
    await watcher.page.evaluate(arm, { selector: "article", every: texts });
    const sum = () => senders.reduce((bytes, tab) => bytes + tab.bytes, 0);
    const before = { senders: sum(), watcher: watcher.bytes };
    await Promise.all(buttons.map((button) => button.click()));
    const [seen, ...sent] = await Promise.all(
      [watcher, ...senders].map((tab) => tab.painted()),
    );
    const clicks = await Promise.all(
      senders.map((tab) => tab.page.evaluate(() => document.rowBench.start)),
    );
    await Promise.all(tabs.map((tab) => tab.settled()));
    await Promise.all(tabs.map((tab) => tab.quiet()));
    if (!n) continue;
    const start = minOf(clicks);
    times.sent.push({ ms: maxOf(sent) - start, bytes: sum() - before.senders });
    times.seen.push({
      ms: seen - start,
      bytes: watcher.bytes - before.watcher,
    });
  }
  for (const { page } of tabs) await page.context().close();
  return times;
}

/** The time of each edit after the start of the load, in milliseconds. */
export function dueTimes(seconds: number): number[] {
  return Array.from(
    { length: steady.editsPerSecond * seconds },
    (_, k) => k * 1000 / steady.editsPerSecond,
  );
}

/**
 * Pairs the edits of one note with the changes that another person received.
 * Each edit changes the page once, and the server keeps their order.
 */
export function deliveries(
  sent: number[],
  changes: readonly Timed[],
): Timed[] {
  if (sent.length !== changes.length) {
    throw new Error(
      `The server did not keep up with the steady load: ${changes.length} ` +
        `changes for ${sent.length} edits of a note`,
    );
  }
  return changes.map(({ ms, bytes }, i) => ({ ms: ms - sent[i], bytes }));
}

/** Times edits at a fixed rate, each until it is saved and until it is seen. */
async function timeEdits(
  { apps, notes }: PreparedWriters,
  local: string,
  seconds: number,
): Promise<WriterTimes["edits"]> {
  using resources = new DisposableStack();
  const rooms = await Promise.all(notes.map(async (note) => {
    const target = await describeTarget(local, apps, note);
    const verb = target.exports.find(({ name }) => name === "setTitle");
    if (verb?.kind !== "verb" || verb.event.kind !== "record") {
      throw new Error("Unexpected interface of Shared Note");
    }
    const field = verb.event.fields[0].id;
    const writers = await Promise.all(
      apps.files.map(async (file) =>
        resources.use(await Writer.open(target, file))
      ),
    );
    return { field, writers, sent: [] as number[] };
  }));
  const edits = [];
  for (const [k, due] of dueTimes(seconds).entries()) {
    const room = rooms[k % rooms.length];
    const { field, writers } = room;
    // The people of a note take turns.
    const writer = writers[Math.floor(k / rooms.length) % writers.length];
    const title: ResultValue = { kind: "text", value: "Meeting " + k };
    const signed = await writer.sign(
      "setTitle",
      spaceArguments(new Map([[field, title]])),
    );
    edits.push({ due, room, writer, signed });
  }
  const start = now();
  const saved = await Promise.all(
    edits.map(async ({ due, room, writer, signed }) => {
      await delay(start + due - now());
      const at = now();
      room.sent.push(at);
      const receipt = await writer.send(signed);
      return { ms: receipt.at - at, bytes: receipt.bytes };
    }),
  );
  // The last changes can reach the others after the writer has its receipt.
  await Promise.all(
    rooms.flatMap(({ writers, sent }) =>
      writers.map((writer) => writer.received(sent.length))
    ),
  );
  return {
    saved,
    seen: rooms.flatMap(({ writers, sent }) =>
      writers.flatMap((writer, i) =>
        // A person's own change arrives with the receipt.
        deliveries(sent, writer.changes)
          .filter((_, n) => n % writers.length !== i)
      )
    ),
  };
}

/**
 * Times one load on a server of its own, a copy of the prepared one. Two
 * versions that are compared can then start each load together. The steady load
 * lasts `seconds`.
 */
export async function timeWriters<L extends Load>(
  load: L,
  prepared: PreparedWriters,
  iterations: number,
  seconds = steady.seconds,
): Promise<WriterTimes[L]> {
  const temp = await Deno.makeTempDir({ prefix: "bench-writers-" });
  const copy = join(temp, "server");
  let samples: WriterTimes[L] | undefined;
  try {
    await copyServer(prepared.home, copy);
    await chrome(async (page) => {
      const browser: Browser = page.context().browser()!;
      const net = await calibrate(
        browser,
        0,
        connection.rtt,
        connection.mbps,
      );
      await serve(
        prepared.apps.version,
        copy,
        (local) =>
          explained(browser, async () => {
            const watch = async (file: string) => {
              const tab = new Tab(await browser.newPage());
              await network(tab.page, net.rtt);
              await tab.page.addInitScript(transport, {
                rtt: net.delay,
                mbps: net.mbps,
              });
              await tab.signIn("http://" + local, file);
              return tab;
            };
            const time: { [K in Load]: () => Promise<WriterTimes[K]> } = {
              votes: () => timeVotes(prepared, local, watch, iterations),
              messages: () => timeMessages(prepared, local, watch, iterations),
              edits: () => timeEdits(prepared, local, seconds),
            };
            samples = await time[load]();
          }),
      );
    }, ["--disable-features=AlignWakeUps"]);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
  return samples!;
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["iterations", "assets", "output"],
    boolean: ["help", "quick"],
    default: { iterations: "7" },
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const iterations = flags.quick ? 1 : Number(flags.iterations);
  if (!Number.isSafeInteger(iterations) || iterations < 1) {
    throw new Error(usage);
  }
  const { binaries: { cf: binary } } = await buildRelease(
    false,
    false,
    true,
    false,
  );
  const temp = await Deno.makeTempDir({ prefix: "bench-writers-" });
  try {
    const apps = await prepareApps(
      {
        binary,
        assets: flags.assets
          ? resolve(flags.assets)
          : await packagedAssets(join(temp, "assets")),
        patterns: fromFileUrl(new URL("../../../patterns", import.meta.url)),
      },
      temp,
      flags.quick ? 40 : undefined,
    );
    const prepared = await prepareWriters(apps, temp);
    const time = <L extends Load>(load: L) =>
      timeWriters(load, prepared, iterations, flags.quick ? 3 : undefined);
    const times: WriterTimes = {
      votes: await time("votes"),
      messages: await time("messages"),
      edits: await time("edits"),
    };
    const lines = [[
      "Writes and end",
      "median ms",
      "lowest",
      "highest",
      "bytes",
    ]];
    for (const [load, samples] of Object.entries(times)) {
      for (const [end, timed] of Object.entries(samples)) {
        const ms = timed.map((s) => s.ms).toSorted((a, b) => a - b);
        lines.push([
          `${load}: ${end}`,
          ...[summarize(ms).medianMs, ms[0], ms[ms.length - 1]]
            .map((value) => value.toFixed(1)),
          String(summarize(timed.map((s) => s.bytes)).medianMs),
        ]);
      }
    }
    console.log(formatTable(lines));
    if (flags.output) {
      await Deno.writeTextFile(
        flags.output,
        JSON.stringify({
          data: dataName,
          connection,
          steady,
          iterations,
          times,
        }) +
          "\n",
      );
    }
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
