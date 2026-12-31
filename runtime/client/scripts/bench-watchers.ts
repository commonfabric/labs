/**
 * Times one person's edit of a shared note that 10 or 60 other people have open.
 */

import { delay } from "@std/async/delay";
import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import { z } from "zod";

import { maxOf } from "@commonfabric/collections/math";

import { run, withServer } from "../integration/browser.ts";
import { SigningKey } from "../src/identity/mod.ts";
import {
  type Bytes,
  decodeServerMessage,
  type ResultValue,
  spaceArguments,
} from "../src/protocol/mod.ts";
import { within } from "./bench-apps.ts";
import { admit } from "./bench-pages-visitors.ts";
import type { Cf } from "./bench-pages.ts";
import { output } from "./bench-patterns.ts";
import { formatTable, summarize } from "./bench-stats.ts";
import { buildRelease } from "./bench-workloads.ts";
import {
  copyServer,
  describeTarget,
  idsOf,
  installApp,
  type Installed,
  now,
  pageRequest,
  signedIn,
  type Target,
  Writer,
} from "./bench-writers.ts";

const usage = `deno task bench-watchers [--iterations 30] [--output FILE]
  [--counts 10,60] [--binary FILE --patterns DIR] [--quick]

Installs a Shared Note for each number of watchers on a new local server. That
many people open the note over connections like those of web pages, without a
browser. One more person changes its title, again and again, each time after
everybody has received the change before. The first change is discarded.
--counts sets the numbers of watchers. A server lets 64 pages have a space open
at the same time, and the person who edits has one of them.
--binary and --patterns time another version's cf with its patterns. Without
them, this checkout is timed, and CF_RELEASE_DIR reuses its release builds.
--output writes the times as JSON. --quick checks that the benchmark works, with
3 and 10 people and three changes.`;

/** The numbers of people who have a note open while another person edits it. */
export const watcherCounts = [10, 60];

/** Names the generated data. Change it with the data. */
export const dataName = "watchers-2026-12-30";

/** Splits a list into parts of `size` elements. The last can be shorter. */
export function chunk<T>(list: T[], size: number): T[][] {
  return Array.from(
    { length: Math.ceil(list.length / size) },
    (_, i) => list.slice(i * size, (i + 1) * size),
  );
}

/** A person who has a page open and only receives its changes. */
export class Watcher implements Disposable {
  readonly #socket: WebSocket;
  readonly #opened = Promise.withResolvers<void>();
  #next = Promise.withResolvers<{ at: number; data: Bytes }>();

  /** Why no further message can be used. */
  #failure?: Error;

  /** Constructs an instance on a socket that is signed in. */
  constructor(socket: WebSocket) {
    this.#socket = socket;
    // Nobody awaits these when another step fails first.
    this.#opened.promise.catch(() => {});
    this.#next.promise.catch(() => {});
    socket.onmessage = ({ data }) => {
      const message = decodeServerMessage(new Uint8Array(data));
      if (message.kind !== "first") {
        return this.#fail("Unexpected message " + Deno.inspect(message));
      }
      // Reading a message takes time, in which the messages of the other
      // people would wait. So from now on only the time is taken at first.
      socket.onmessage = ({ data }) =>
        this.#next.resolve({ at: now(), data: new Uint8Array(data) });
      this.#opened.resolve();
    };
    socket.onclose = () => this.#fail("A watcher was disconnected");
  }

  /**
   * Returns the next message, which must arrive after this call. Throws when the
   * connection has failed, also when that was before the call.
   */
  receive() {
    this.#next = Promise.withResolvers();
    this.#next.promise.catch(() => {});
    if (this.#failure) this.#next.reject(this.#failure);
    return this.#next.promise;
  }

  [Symbol.dispose]() {
    this.#socket.onclose = null;
    this.#socket.close();
  }

  #fail(message: string) {
    this.#failure ??= new Error(message);
    this.#opened.reject(this.#failure);
    this.#next.reject(this.#failure);
  }

  //
  // Static members
  //

  /** Signs in and opens the page. */
  static async open(target: Target, key: SigningKey): Promise<Watcher> {
    const socket = await signedIn(target, key);
    const watcher = new Watcher(socket);
    socket.send(pageRequest(target));
    try {
      await within("the page of a watcher", watcher.#opened.promise);
    } catch (error) {
      watcher[Symbol.dispose]();
      throw error;
    }
    return watcher;
  }
}

/** Throws unless a message changes the page to show `title`. */
function checkChange(data: Bytes, title: string) {
  const message = decodeServerMessage(data);
  if (
    message.kind !== "frame" ||
    // A change can hold text as UTF-8, or as UTF-16 with a 0 in every second
    // byte of the title.
    !message.deltas.some(({ delta }) =>
      new TextDecoder().decode(delta).replaceAll("\0", "").includes(title)
    )
  ) throw new Error(`Expected a change to "${title}", not ${message.kind}`);
}

/** The programs and patterns that are timed. */
export interface WatchedVersion {
  binary: string;

  /** The directory of the patterns. */
  patterns: string;
}

/** A server with a note for each number of watchers. */
export interface PreparedWatchers {
  version: WatchedVersion;

  /** The directory of the server, which no run changes. */
  home: string;

  deployment: string;

  /** The key file of the person who edits. */
  files: [string];

  /** The people who only watch. A note is open for the first of them. */
  people: SigningKey[];

  notes: { watchers: number; app: Installed }[];
}

const samplesSchema = z.array(
  z.object({ ms: z.number().positive(), bytes: z.number() }),
).min(1);

const timesSchema = z.array(z.object({
  watchers: z.number(),

  /** From the edit until its author has the receipt. */
  saved: samplesSchema,

  /** From the edit until the last watcher has the change. */
  seen: samplesSchema,
})).min(1);

/** The samples for each number of watchers. */
export type WatcherTimes = z.infer<typeof timesSchema>;

/** The file that `--output` writes. */
export const recordSchema = z.object({
  data: z.string(),
  iterations: z.number(),
  times: timesSchema,
});

const serve = (
  { binary }: WatchedVersion,
  home: string,
  visit: (local: string) => Promise<void>,
) => withServer(binary, ["serve", home], visit);

/** Installs the notes on a new server under `temp`. */
export async function prepareWatchers(
  version: WatchedVersion,
  temp: string,
  counts: number[],
): Promise<PreparedWatchers> {
  const { binary, patterns } = version;
  const dir = await Deno.makeTempDir({ dir: temp, prefix: "watchers-" });
  const file = join(dir, "author.key");
  await output(binary, ["keygen", file]);
  const author = new SigningKey(await Deno.readFile(file));
  const people = Array.from({ length: maxOf(counts) }, () => new SigningKey());
  const home = join(dir, "server");
  const { deployment } = z.object({ deployment: z.string() }).parse(
    JSON.parse(
      await output(binary, [
        ...["init", home, "--listen", "127.0.0.1:0"],
        ...["--creator-key", file],
      ]),
    ),
  );
  let notes: PreparedWatchers["notes"] = [];
  await serve(version, home, async (local) => {
    const cf: Cf = (...args) =>
      output(binary, [
        ...["--server", "ws://" + local, "--key", file],
        ...["--journal-dir", file + ".journal", ...args],
      ]);
    notes = await Promise.all(counts.map(async (watchers) => {
      const app = await installApp(
        cf,
        author.did,
        patterns,
        "apps/shared-note/main.tsx",
      );
      const target = {
        url: "http://" + local,
        identity: deployment,
        ...idsOf(local, app.path),
      };
      await Promise.all(
        chunk(people.slice(0, watchers), Math.ceil(watchers / 8))
          .map((some) => admit(target, author, some)),
      );
      return { watchers, app };
    }));
  });
  return { version, home, deployment, files: [file], people, notes };
}

/** Times `iterations` edits of one note. One more edit is discarded. */
async function timeNote(
  prepared: PreparedWatchers,
  local: string,
  { watchers, app }: PreparedWatchers["notes"][number],
  iterations: number,
): Promise<WatcherTimes[number]> {
  const target = await describeTarget(local, prepared, app);
  const verb = target.exports.find(({ name }) => name === "setTitle");
  if (verb?.kind !== "verb" || verb.event.kind !== "record") {
    throw new Error("Unexpected interface of Shared Note");
  }
  const field = verb.event.fields[0].id;
  using resources = new DisposableStack();
  const author = resources.use(await Writer.open(target, prepared.files[0]));
  const open: Watcher[] = [];
  for (const keys of chunk(prepared.people.slice(0, watchers), 20)) {
    const opened = await Promise.allSettled(
      keys.map((key) => Watcher.open(target, key)),
    );
    for (const result of opened) {
      if (result.status === "fulfilled") {
        open.push(resources.use(result.value));
      }
    }
    for (const result of opened) {
      if (result.status === "rejected") throw result.reason;
    }
  }
  const times: WatcherTimes[number] = { watchers, saved: [], seen: [] };
  for (let n = 0; n <= iterations; n++) {
    const title = "Meeting " + String(n).padStart(4, "0");
    const value: ResultValue = { kind: "text", value: title };
    const signed = await author.sign(
      "setTitle",
      spaceArguments(new Map([[field, value]])),
    );
    // The pause makes it rare that work which the server does after a change
    // adds to the time of the next one. The server does not say when it is done.
    await delay(50);
    const changes = open.map((watcher) => watcher.receive());
    const start = now();
    const receipt = await author.send(signed);
    const received = await within(
      "the change of each watcher",
      Promise.all(changes),
    );
    for (const { data } of received) checkChange(data, title);
    if (!n) continue;
    times.saved.push({ ms: receipt.at - start, bytes: receipt.bytes });
    times.seen.push({
      ms: maxOf(received.map(({ at }) => at)) - start,
      bytes: received.reduce((sum, { data }) => sum + data.length, 0),
    });
  }
  return times;
}

/** Times the edits of each note on a copy of a prepared server. */
export async function timeWatchers(
  prepared: PreparedWatchers,
  iterations: number,
): Promise<WatcherTimes> {
  const temp = await Deno.makeTempDir({ prefix: "bench-watchers-" });
  const copy = join(temp, "server");
  const times: WatcherTimes = [];
  try {
    await copyServer(prepared.home, copy);
    await serve(prepared.version, copy, async (local) => {
      for (const note of prepared.notes) {
        times.push(await timeNote(prepared, local, note, iterations));
      }
    });
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
  return times;
}

/**
 * Times a version in a process of its own, so that two versions that are timed
 * at the same moment do not share a thread that receives the changes.
 */
export async function timeWatchersApart(
  { binary, patterns }: WatchedVersion,
  iterations: number,
): Promise<WatcherTimes> {
  const file = await Deno.makeTempFile({ prefix: "bench-watchers-" });
  try {
    await run(Deno.execPath(), [
      ...["run", "-A", "--frozen", fromFileUrl(import.meta.url)],
      ...["--binary", binary, "--patterns", patterns],
      ...["--iterations", String(iterations), "--output", file],
    ]);
    return recordSchema.parse(JSON.parse(await Deno.readTextFile(file))).times;
  } finally {
    await Deno.remove(file);
  }
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["iterations", "output", "counts", "binary", "patterns"],
    boolean: ["help", "quick"],
    default: { iterations: "30", counts: watcherCounts.join() },
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const iterations = flags.quick ? 3 : Number(flags.iterations);
  const counts = flags.quick ? [3, 10] : flags.counts.split(",").map(Number);
  if (
    ![iterations, ...counts].every((n) => Number.isSafeInteger(n) && n > 0) ||
    !flags.binary !== !flags.patterns
  ) throw new Error(usage);
  const version = flags.binary && flags.patterns
    ? { binary: resolve(flags.binary), patterns: resolve(flags.patterns) }
    : {
      binary: (await buildRelease(false, false, true, false)).binaries.cf,
      patterns: fromFileUrl(new URL("../../../patterns", import.meta.url)),
    };
  const temp = await Deno.makeTempDir({ prefix: "bench-watchers-" });
  try {
    const prepared = await prepareWatchers(version, temp, counts);
    const times = await timeWatchers(prepared, iterations);
    const lines = [[
      "Watchers",
      "end",
      "median ms",
      "lowest",
      "highest",
      "bytes",
    ]];
    for (const { watchers, saved, seen } of times) {
      for (const [end, timed] of Object.entries({ saved, seen })) {
        const ms = timed.map((s) => s.ms).toSorted((a, b) => a - b);
        lines.push([
          String(watchers),
          end,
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
        JSON.stringify({ data: dataName, iterations, times }) + "\n",
      );
    }
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
