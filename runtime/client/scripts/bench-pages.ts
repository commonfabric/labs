/**
 * Times opening pattern pages in the web shell and pressing their controls.
 * Each pattern is installed from its source on a new local server.
 */

import { delay } from "@std/async/delay";
import { parseArgs } from "@std/cli/parse-args";
import { dirname, fromFileUrl, join, resolve } from "@std/path";
import { z } from "zod";

import { maxOf } from "@commonfabric/collections/math";

import {
  chrome,
  type ConsoleMessage,
  packagedAssets,
  type Page,
  withServer,
} from "../integration/browser.ts";
import { parseAddressStrict } from "../src/address/mod.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import { output } from "./bench-patterns.ts";
import {
  type Load,
  observe,
  observeArgument,
  type Observed,
  type Press,
  summarizeLoad,
  summarizePress,
} from "./bench-pages-probe.ts";
import { admit, Visitors } from "./bench-pages-visitors.ts";
import { formatTable, summarize } from "./bench-stats.ts";
import { buildRelease } from "./bench-workloads.ts";

const usage = `deno task bench-pages [--iterations 5] [--only NAME[,NAME]]
  [--pages FILE] [--assets DIR] [--output FILE] [--check | --accept]

Installs the patterns in runtime/client/bench/pages.json on a new local server,
opens each one in Chrome through the web shell, and presses the listed controls.
The first opening after a start of the server is reported on its own.
--pages reads another list, whose root may be outside this repository.
--assets reuses the shell's packaged files. CF_RELEASE_DIR reuses release builds.
--check compares the work with the accepted work in the file NAME.work.json
beside the list, and fails when a page or a press needs more. It does not check
times. --accept writes that file. A page that cannot be timed fails the run after
the others.`;

/** The time in which a page should show its content, and a press its effect. */
const targets = { loadMs: 300, pressMs: 50 };

const fillSchema = z.strictObject({ fill: z.string(), text: z.string() });

const stepSchema = z.union([z.strictObject({ press: z.string() }), fillSchema]);

const callSchema = z.strictObject({
  verb: z.string(),

  /**
   * Its arguments. In a string, `$n` stands for the number of the call, from 1.
   * The string `$row` stands for the row of `rows`.
   */
  arguments: z.record(z.string(), z.json()).default({}),

  /** How often each caller repeats the call. */
  times: z.int().positive().default(1),

  /**
   * The exported list for whose rows to repeat the call, instead of `times`.
   * `$sources` stands for the instances of the page's `sources`.
   */
  rows: z.string().optional(),

  /** Who calls it: the person who opens the page, or each visitor in turn. */
  by: z.enum(["person", "visitors"]).default("person"),
});

type Call = z.infer<typeof callSchema>;

/** An instance of an entry that the benchmark makes and fills. */
const instanceSchema = z.strictObject({
  entry: z.string(),

  /** The compiler's root for this entry, relative to the list's root. */
  root: z.string().optional(),

  /** The arguments of the instance. `$me` stands for the person's DID. */
  bindings: z.record(z.string(), z.json()).default({}),

  /** The exported verbs that fill the instance before the first opening. */
  calls: z.array(callSchema).default([]),
});

const pageSchema = instanceSchema.extend({
  name: z.string(),

  /**
   * An instance that is made in each of `spaces` other spaces. A call with the
   * rows `$sources` hands their addresses to the page.
   */
  sources: instanceSchema.extend({ spaces: z.int().positive() }).optional(),

  /** What is done on the page after its first opening. */
  setup: z.array(stepSchema).default([]),

  /**
   * The accessible names of the controls to press in one round, which must
   * lead back to where it began. A final `*` stands for any ending. A round
   * can also fill in fields, which is not timed.
   */
  presses: z.array(z.union([z.string(), fillSchema])),

  /**
   * How many other people have the page open in a second series of rounds.
   * They may write to the space.
   */
  visitors: z.int().min(0).default(0),
}).refine(
  ({ calls, sources }) => sources || calls.every((c) => c.rows !== "$sources"),
  { error: "A call names `$sources`, but the page has none" },
).refine(
  ({ sources }) =>
    !sources?.calls.some((c) => c.by === "visitors" || c.rows === "$sources"),
  { error: "A source has neither visitors nor sources" },
);

/** The file that names the pages, such as `runtime/client/bench/pages.json`. */
export const listSchema = z.strictObject({
  /** The directory of the entries, relative to the list. */
  root: z.string(),
  pages: z.array(pageSchema),
});

type Listed = z.infer<typeof pageSchema>;

/** What the server did for a request, as `CF_WORK_LOG` reports it. */
const workSchema = z.object({
  request: z.string(),
  micros: z.number(),
  rows_read: z.number(),
  read_steps: z.number(),
  pages_read: z.number(),
  writer: z.object({
    rows_read: z.number(),
    read_steps: z.number(),
    pages_read: z.number(),
    syncs: z.number(),
    transactions: z.number(),
  }),
});

/** The server's work for one step. Times apart, it does not depend on load. */
interface Work {
  serverMs: number;
  rows: number;
  readSteps: number;
  storePages: number;
  syncs: number;
  transactions: number;
}

/** Reads the server's work log from where the last read ended. */
class WorkLog {
  #path: string;
  #read = 0;

  constructor(path: string) {
    this.#path = path;
  }

  /**
   * Returns the sum of the work since the last call. The server writes the line
   * of an event after it has answered everybody. With `event`, this waits for
   * that line.
   */
  async take(event = false): Promise<Work> {
    for (let attempt = 0; attempt < 200; attempt++) {
      const text = await Deno.readTextFile(this.#path);
      const end = text.lastIndexOf("\n") + 1;
      const lines = text.slice(this.#read, end).split("\n").filter(Boolean);
      if (!event || lines.some((line) => line.includes('"request":"event"'))) {
        this.#read = end;
        return sumWork(lines);
      }
      await delay(50);
    }
    throw new Error("The server's work log has no line for the event");
  }
}

/** Adds up the lines of a work log. */
export function sumWork(lines: string[]): Work {
  const sum = {
    serverMs: 0,
    rows: 0,
    readSteps: 0,
    storePages: 0,
    syncs: 0,
    transactions: 0,
  };
  for (const line of lines) {
    const work = workSchema.parse(JSON.parse(line));
    sum.serverMs += work.micros / 1000;
    sum.rows += work.rows_read + work.writer.rows_read;
    sum.readSteps += work.read_steps + work.writer.read_steps;
    sum.storePages += work.pages_read + work.writer.pages_read;
    sum.syncs += work.writer.syncs;
    sum.transactions += work.writer.transactions;
  }
  return sum;
}

/**
 * Waits until the page and the server have been quiet for a while. A busy
 * machine makes longer pauses in the middle of the work, so the wait is twice the
 * longest pause so far, within limits. A page that never rests, such as one with a
 * clock, is taken as it is after some time. After an input, `answered` also waits
 * for the server's answer to it, and counts only the pause that follows the input.
 */
async function quiet(page: Page, answered = false) {
  const from = await page.evaluate(() => performance.now());
  const settled = await page.waitForFunction(
    ({ leastMs, mostMs, enoughMs, from, answered }) => {
      const { changes, messages } = document.pageBench;
      if (answered) {
        const sent = messages.find((m) => m.sent);
        if (sent && !messages.some((m) => !m.sent && m.at >= sent.at)) {
          return false;
        }
      }
      let last = document.pageBench.click ?? (answered ? from : 0);
      let longest = 0;
      const times = [...changes, ...messages].map(({ at }) => at)
        .filter((at) => at > last).sort((a, b) => a - b);
      for (const at of times) {
        longest = Math.max(longest, at - last);
        last = at;
      }
      const quietMs = Math.min(mostMs, Math.max(leastMs, 2 * longest));
      const now = performance.now();
      const painted = changes.every((change) => change.painted !== undefined);
      return painted && now - last > quietMs
        ? "quiet"
        : now - from > enoughMs
        ? "changing"
        : undefined;
    },
    { leastMs: 700, mostMs: 4000, enoughMs: 15_000, from, answered },
    { polling: 50 },
  );
  if (await settled.jsonValue() === "changing") {
    console.error("The page keeps changing, so its counts can vary");
  }
}

const observed = (page: Page): Promise<Observed> =>
  page.evaluate(() => {
    const { click, changes, messages } = document.pageBench;
    return { click, changes, messages };
  });

/** Finds a control by its accessible name. */
function control(page: Page, name: string) {
  const text = name.replace(/\*$/, "");
  const literal = text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const exact = new RegExp("^" + literal + (text === name ? "$" : ""));
  return page.getByRole("button", { name: exact })
    .or(page.getByRole("link", { name: exact }))
    .or(page.getByRole("checkbox", { name: exact }))
    // A `summary` has no role that a locator can name.
    .or(page.locator("summary", { hasText: exact })).first();
}

/** Types into the field with an accessible name, and waits for the answer. */
async function fill(page: Page, name: string, text: string) {
  const field = page.getByLabel(name, { exact: true }).first();
  await field.waitFor();
  // The `cf-` fields hold the native one in their shadow root.
  const native = field.locator("input, textarea");
  await page.evaluate(() => document.pageBench.reset());
  await (await native.count() ? native.first() : field).fill(text);
  await quiet(page, true);
}

/** Opens a page and returns when its parts appeared. */
async function open(page: Page, url: string): Promise<Load> {
  let redrawn = false;
  const listen = (message: ConsoleMessage) => {
    redrawn ||= message.text().includes("was drawn again");
  };
  page.on("console", listen);
  await page.goto("about:blank");
  await page.goto(url);
  // The shell can show a notice before the pattern's first view has arrived.
  await page.waitForFunction(() => document.querySelector("main *"));
  await quiet(page);
  page.off("console", listen);
  // Both come from one build here, so their first screens must be equal.
  if (redrawn) throw new Error("The browser core drew another first screen");
  return summarizeLoad(await observed(page));
}

/** A press, and when the last visitor received what it changed. */
interface Visited extends Press {
  /** In milliseconds after the click. */
  visitorsMs?: number;
}

/** Presses a control once and returns what the page showed. */
async function press(
  page: Page,
  name: string,
  visitors?: Visitors,
): Promise<Visited> {
  const button = control(page, name);
  await button.waitFor();
  await button.scrollIntoViewIfNeeded();
  await quiet(page);
  await page.evaluate(() => document.pageBench.reset());
  await button.click();
  await quiet(page, true);
  const state = await observed(page);
  const result = summarizePress(state);
  if (!result) throw new Error(`Pressing "${name}" changed nothing`);
  if (!visitors) return result;
  // Both clocks count from a time on the system's clock.
  const origin = await page.evaluate(() => performance.timeOrigin);
  const click = origin + state.click!;
  // The page can be quiet before the server has reached the last visitor.
  const received = await visitors.receivedAt(click);
  return { ...result, visitorsMs: received && received - click };
}

type Timed<T> = T & { work: Work };

/** The samples of one page. */
interface Samples {
  first: Timed<Load>;
  loads: Timed<Load>[];
  presses: Record<string, Timed<Visited>[]>;
}

const middle = (values: number[]) => summarize(values).medianMs;

/** The middle value of each figure of some samples. */
function medians<T extends object>(samples: T[]): Record<string, number> {
  const keys = Object.keys(samples[0]) as (keyof T & string)[];
  return Object.fromEntries(keys.flatMap((key) => {
    const values = samples.map((s) => s[key]);
    return values.every((v) => typeof v === "number")
      ? [[key, middle(values)]]
      : [];
  }));
}

/** What a page or a press costs, apart from time. */
const costSchema = z.strictObject({
  bytes: z.number(),
  rows: z.number(),
  readSteps: z.number().optional(),
  syncs: z.number(),
  transactions: z.number(),
});

const acceptedSchema = z.record(
  z.string(),
  z.strictObject({
    load: costSchema,
    presses: z.record(
      z.string(),
      costSchema.extend({
        /** Whether the page shows the effect before the server answers. */
        local: z.boolean(),
        /** Rows read on the first press, before later presses can reuse them. */
        firstRows: z.number().optional(),
      }),
    ),
  }),
);

/** The work of each page that `--check` compares with. */
export type Accepted = z.infer<typeof acceptedSchema>;

function cost(samples: Timed<{ bytes: number }>[]) {
  const { rows, readSteps, syncs, transactions } = medians(
    samples.map((s) => s.work),
  );
  return {
    bytes: medians(samples).bytes,
    rows,
    readSteps,
    syncs,
    transactions,
  };
}

/** Returns the work of the pages, without the times. */
export function workOf(pages: Record<string, Samples>): Accepted {
  return Object.fromEntries(
    Object.entries(pages).map(([name, { loads, presses }]) => [name, {
      load: cost(loads),
      presses: Object.fromEntries(
        Object.entries(presses).map(([key, samples]) => [key, {
          local: samples.every((s) => s.local),
          firstRows: samples[0].work.rows,
          ...cost(samples),
        }]),
      ),
    }]),
  );
}

/** Allowed percentage growth in bytes, rows and SQLite read steps. */
const limitPercent = 10;

/** Describes each page and press that needs more work than was accepted. */
export function regressions(accepted: Accepted, measured: Accepted): string[] {
  const found: string[] = [];
  const compare = (
    label: string,
    before: z.infer<typeof costSchema>,
    after: z.infer<typeof costSchema>,
  ) => {
    for (
      const key of [
        "bytes",
        "rows",
        "readSteps",
        "syncs",
        "transactions",
      ] as const
    ) {
      const previous = before[key];
      if (previous === undefined) continue;
      const current = after[key];
      const limit = key === "syncs" || key === "transactions"
        ? 0
        : limitPercent;
      if (current === undefined) {
        found.push(`${label}: missing ${key}`);
      } else if (current > previous * (1 + limit / 100)) {
        found.push(`${label}: ${key} grew from ${previous} to ${current}`);
      }
    }
  };
  for (const [name, { load, presses }] of Object.entries(measured)) {
    const before = accepted[name];
    if (!before) {
      // With the counts, a run on another machine is enough to accept the page.
      const work = JSON.stringify(measured[name]);
      found.push(`${name}: no accepted work, measured ${work}`);
      continue;
    }
    compare(name, before.load, load);
    for (const [key, press] of Object.entries(presses)) {
      const label = `${name}, "${key}"`;
      const old = before.presses[key];
      if (!old) {
        found.push(label + ": no accepted work");
        continue;
      }
      compare(label, old, press);
      if (old.firstRows !== undefined) {
        if (press.firstRows === undefined) {
          found.push(label + ": missing row count for the first press");
        } else if (press.firstRows > old.firstRows * (1 + limitPercent / 100)) {
          found.push(
            `${label}: first press grew from ${old.firstRows} to ${press.firstRows} rows`,
          );
        }
      }
      if (old.local && !press.local) {
        found.push(label + ": the page now waits for the server");
      }
    }
  }
  return found;
}

/** The points of a distribution that the dashboard charts. */
function timing(values: number[]) {
  const sorted = values.toSorted((a, b) => a - b);
  return {
    minMs: sorted[0],
    avgMs: sorted.reduce((sum, value) => sum + value, 0) / sorted.length,
    p75Ms: sorted[Math.ceil(sorted.length * 0.75) - 1],
    maxMs: sorted[sorted.length - 1],
  };
}

/** Returns the times of each page, as `--output` writes them. */
export function timesOf(pages: Record<string, Samples>) {
  return Object.fromEntries(
    Object.entries(pages).map(([name, { first, loads, presses }]) => [name, {
      first: timing([first.contentMs]),
      open: timing(loads.map((l) => l.contentMs)),
      presses: Object.fromEntries(
        Object.entries(presses).map(([key, samples]) => [key, {
          first: timing(samples.map((s) => s.firstMs)),
          last: timing(samples.map((s) => s.lastMs)),
        }]),
      ),
    }]),
  );
}

/** Lays the figures out as a table. A `!` marks what misses the target. */
export function table(pages: Record<string, Samples>): string {
  const ms = (value: number | undefined, target = Infinity) =>
    value === undefined ? "-" : Math.round(value) + (value > target ? "!" : "");
  const kb = (bytes: number) => Math.round(bytes / 1024) + " KB";
  const lines = [[
    "Page and press",
    "shell ms",
    "shown ms",
    "finished ms",
    "answer ms",
    "visitors ms",
    "server ms",
    "bytes",
    "syncs",
    "rows",
    "read steps",
  ]];
  for (const [name, { first, loads, presses }] of Object.entries(pages)) {
    const openings: [string, Timed<Load>[]][] = [
      ["first", [first]],
      ["open", loads],
    ];
    for (const [label, samples] of openings) {
      const l = medians(samples), w = medians(samples.map((s) => s.work));
      lines.push([
        `${name}: ${label}`,
        ms(l.shellMs),
        ms(l.contentMs, targets.loadMs),
        ms(l.lastMs),
        "-",
        "-",
        ms(w.serverMs),
        kb(l.bytes),
        String(w.syncs),
        String(w.rows),
        String(w.readSteps),
      ]);
    }
    for (const [key, samples] of Object.entries(presses)) {
      const p = medians(samples), w = medians(samples.map((s) => s.work));
      lines.push([
        "  " + key,
        "",
        ms(p.firstMs, targets.pressMs),
        ms(p.lastMs),
        ms(p.answerMs),
        ms(p.visitorsMs),
        ms(w.serverMs),
        kb(p.bytes),
        String(w.syncs),
        String(w.rows),
        String(w.readSteps),
      ]);
    }
  }
  return formatTable(lines);
}

const parsed = <T>(schema: z.ZodType<T>, text: string) =>
  schema.parse(JSON.parse(text));

/** Puts the number and the row of a call into its arguments. */
export function fillIn(value: z.core.util.JSONType, n: number, row?: string) {
  return JSON.parse(
    JSON.stringify(value),
    (_, part) =>
      part === "$row" && row !== undefined
        ? row
        : typeof part === "string"
        ? part.replaceAll("$n", () => String(n))
        : part,
  );
}

/** Runs `cf` and returns its output. */
export type Cf = (...args: string[]) => Promise<string>;

/**
 * Calls a verb of an instance as often as the list says. `sources` holds the
 * addresses that `$sources` stands for.
 */
export async function callVerb(
  call: Call,
  instance: string,
  callers: Cf[],
  sources: string[] = [],
) {
  let rows: (string | undefined)[] = Array(call.times).fill(undefined);
  if (call.rows === "$sources") {
    rows = sources;
  } else if (call.rows !== undefined) {
    const { edits } = parsed(
      z.object({
        edits: z.array(z.object({
          fields: z.record(z.string(), z.json()).optional(),
        })),
      }),
      await callers[0]("read", `${instance}/${call.rows}`, "--named"),
    );
    const list = edits.find(({ fields }) => fields)?.fields?.[call.rows];
    rows = z.array(z.string()).parse(list);
  }
  let n = 0;
  for (const cf of callers) {
    for (const row of rows) {
      const args = JSON.stringify(fillIn(call.arguments, ++n, row));
      await cf("call", `${instance}/${call.verb}`, args);
    }
  }
}

/** A person on the local server, with a key made for this run. */
interface Person {
  /** The file with the seed of the key. */
  file: string;
  key: SigningKey;
}

/** The local server and the people who use it. */
interface Deployment {
  /** Its address without the scheme. */
  local: string;

  /** Its DID. */
  identity: string;

  /** Who installs and opens the pages. */
  person: Person;

  /** Who else can have them open. */
  others: Person[];

  /** Returns a `cf` that acts as `person`. */
  cf: (person: Person) => Cf;
}

/** Where a page is on every start of the server. */
interface Installed {
  /** The address of the instance, without the host. */
  path: string;

  /** The IDs of the space and of the instance, in hex. */
  space: string;
  instance: string;
}

/**
 * Makes an instance of a pattern in a new space and returns its address. The
 * compiler's lock, which holds the ID of each declaration, goes to `lock`.
 */
export async function instantiate(
  cf: Cf,
  me: string,
  root: string,
  listed: z.input<typeof instanceSchema>,
  lock?: string,
): Promise<string> {
  const { address: space } = parsed(
    z.object({ address: z.string() }),
    await cf("create"),
  );
  const base = join(root, listed.root ?? ".");
  const { lineage } = parsed(
    z.object({ lineage: z.string() }),
    await cf(
      ...["save", space, join(root, listed.entry), "--root", base, "--first"],
      ...lock ? ["--lock", lock] : [],
    ),
  );
  const bindings = JSON.stringify(listed.bindings ?? {}).replaceAll(
    '"$me"',
    () => JSON.stringify(me),
  );
  const { instance } = parsed(
    z.object({ instance: z.string() }),
    await cf("instantiate", space, lineage, "--bindings", bindings),
  );
  return instance;
}

/** Installs a page and its sources, and fills them with data. */
async function install(
  { local, identity, person, others, cf }: Deployment,
  root: string,
  page: Listed,
): Promise<Installed> {
  const mine = cf(person);
  const sources: string[] = [];
  for (let i = 0; page.sources && i < page.sources.spaces; i++) {
    const { did } = person.key;
    const source = await instantiate(mine, did, root, page.sources);
    for (const call of page.sources.calls) await callVerb(call, source, [mine]);
    sources.push(source);
  }
  const instance = await instantiate(mine, person.key.did, root, page);
  const address = parseAddressStrict(instance);
  if (!address.space || address.entity?.kind !== "row") {
    throw new Error("Unexpected address " + instance);
  }
  const installed = {
    path: new URL(instance).pathname,
    space: parseDid(address.space)!.toHex(),
    instance: address.entity.id.toHex(),
  };
  const visitors = others.slice(0, page.visitors);
  if (visitors.length) {
    await admit(
      { url: "http://" + local, identity, ...installed },
      person.key,
      visitors.map(({ key }) => key),
    );
  }
  for (const call of page.calls) {
    const callers = call.by === "visitors" ? visitors : [person];
    if (!callers.length) throw new Error("The page has no visitors");
    await callVerb(call, instance, callers.map(cf), sources);
  }
  return installed;
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["iterations", "only", "pages", "assets", "output"],
    boolean: ["help", "check", "accept"],
    default: { iterations: "5" },
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const iterations = Number(flags.iterations);
  if (
    !Number.isInteger(iterations) || iterations < 1 ||
    flags.check && flags.accept
  ) {
    throw new Error(usage);
  }
  const listPath = flags.pages
    ? resolve(flags.pages)
    : fromFileUrl(new URL("../bench/pages.json", import.meta.url));
  const list = parsed(listSchema, await Deno.readTextFile(listPath));
  const root = resolve(dirname(listPath), list.root);
  const names = flags.only?.split(",");
  const pages = list.pages.filter(({ name }) => !names || names.includes(name));
  if (!pages.length) throw new Error("No page of the list is selected");

  const { binaries: { cf: binary } } = await buildRelease(
    false,
    false,
    true,
    false,
  );
  const temp = await Deno.makeTempDir({ prefix: "bench-pages-" });
  const results: Record<string, Samples> = {};
  // A page that fails does not stop the others.
  const failed: string[] = [];
  const attempt = async (name: string, step: () => Promise<void>) => {
    try {
      await step();
    } catch (error) {
      failed.push(name);
      console.error(name + " failed:", error);
    }
  };
  try {
    const assets = flags.assets
      ? resolve(flags.assets)
      : await packagedAssets(join(temp, "assets"));
    const people: Person[] = [];
    const visitors = maxOf(pages.map((page) => page.visitors));
    for (let i = 0; i <= visitors; i++) {
      const file = join(temp, `person-${i}.key`);
      await output(binary, ["keygen", file]);
      const key = new SigningKey(await Deno.readFile(file));
      people.push({ file, key });
    }
    const [person, ...others] = people;
    const home = join(temp, "server");
    const spaces = pages.reduce(
      (sum, { sources }) => sum + 1 + (sources?.spaces ?? 0),
      0,
    );
    const { deployment: identity } = parsed(
      z.object({ deployment: z.string() }),
      await output(binary, [
        ...["init", home, "--creator-key", person.file],
        ...["--listen", "127.0.0.1:0"],
        ...["--creator-limit", String(spaces + 10)],
      ]),
    );
    const logPath = join(temp, "work.jsonl");
    await Deno.writeTextFile(logPath, "");
    const log = new WorkLog(logPath);
    const serve = (visit: (local: string) => Promise<void>) =>
      withServer(binary, ["serve", home, "--assets", assets], visit, {
        CF_WORK_LOG: logPath,
        // One person saves a pattern in every space, which on a fast machine is
        // more than the 30 that a server compiles for a person in a minute.
        CF_COMPILE_PER_MINUTE: "1000",
      });
    const client = (local: string) => ({ file }: Person): Cf => (...args) =>
      output(binary, [
        ...["--server", "ws://" + local, "--key", file],
        ...["--journal-dir", join(temp, "journal"), ...args],
      ]);

    const installed: Record<string, Installed> = {};
    await serve(async (local) => {
      const cf = client(local);
      await cf(person)("home", "setup");
      const deployment = { local, identity, person, others, cf };
      for (const page of pages) {
        await attempt(page.name, async () => {
          installed[page.name] = await install(deployment, root, page);
          console.error("Installed " + page.name);
        });
      }
    });

    await chrome(async (page) => {
      await page.setViewportSize({ width: 1440, height: 1000 });
      await page.addInitScript(observe, observeArgument);
      const urlOf = (local: string, name: string) =>
        `http://${local}/` +
        encodeURIComponent("cf://" + local + installed[name].path);
      const devtools = await page.context().newCDPSession(page);
      const signIn = async (local: string) => {
        const origin = "http://" + local;
        // A server can get the port of an earlier one, for which Chrome still
        // holds a sign-in and files. The page of that server is closed first,
        // because it could store them again.
        await page.goto("about:blank");
        await devtools.send("Storage.clearDataForOrigin", {
          origin,
          storageTypes: "all",
        });
        await devtools.send("Network.clearBrowserCache");
        await page.goto(origin);
        const file = page.getByLabel("Identity key file");
        await file.setInputFiles(person.file);
        await file.waitFor({ state: "detached" });
        await quiet(page);
      };
      for (const listed of pages.filter(({ name }) => name in installed)) {
        // A server that has just started holds nothing of the space in memory.
        const visit = () =>
          serve(async (local) => {
            await signIn(local);
            const url = urlOf(local, listed.name);
            const timed = async <T extends Load | Press>(
              step: () => Promise<T>,
            ) => {
              await log.take();
              const value = await step();
              const event = "answerMs" in value && value.answerMs !== undefined;
              return { ...value, work: await log.take(event) };
            };
            const first = await timed(() => open(page, url));
            for (const step of listed.setup) {
              if ("press" in step) await press(page, step.press);
              else await fill(page, step.fill, step.text);
            }
            const samples: Samples = { first, loads: [], presses: {} };
            for (let i = 0; i < iterations; i++) {
              samples.loads.push(await timed(() => open(page, url)));
            }
            const rounds = async (label: string, visitors?: Visitors) => {
              for (let i = 0; i < iterations; i++) {
                for (const step of listed.presses) {
                  if (typeof step === "object") {
                    await fill(page, step.fill, step.text);
                    continue;
                  }
                  (samples.presses[step + label] ??= []).push(
                    await timed(() => press(page, step, visitors)),
                  );
                }
              }
            };
            await rounds("");
            if (listed.visitors) {
              const target = { url: "http://" + local, identity };
              await using visitors = await Visitors.open(
                { ...target, ...installed[listed.name] },
                others.slice(0, listed.visitors).map(({ key }) => key),
              );
              await rounds(`, ${listed.visitors} visitors`, visitors);
            }
            results[listed.name] = samples;
            // A median hides an opening that differs from the others.
            const bytes = samples.loads.map((load) => load.bytes).join(", ");
            console.error(`Timed ${listed.name}, bytes per opening: ${bytes}`);
          });
        await attempt(listed.name, async () => {
          try {
            await visit();
          } catch (error) {
            // The error of a wait does not say what the page showed instead.
            const body = page.locator("body");
            console.error(
              await body.ariaSnapshot({ timeout: 1000 }).catch(String),
            );
            throw error;
          }
        });
      }
    });
  } finally {
    await Deno.remove(temp, { recursive: true });
  }

  console.log(table(results));
  const work = workOf(results);
  if (flags.output) {
    await Deno.writeTextFile(
      flags.output,
      JSON.stringify({ iterations, times: timesOf(results), work }) + "\n",
    );
  }
  const workPath = listPath.replace(/(\.json)?$/, ".work.json");
  const readAccepted = async () =>
    parsed(acceptedSchema, await Deno.readTextFile(workPath));
  if (flags.accept && !failed.length) {
    // The pages that were not selected keep their accepted work.
    const others = names ? await readAccepted() : {};
    await Deno.writeTextFile(
      workPath,
      JSON.stringify({ ...others, ...work }, null, 2) + "\n",
    );
  }
  if (failed.length) console.error("Failed: " + failed.join(", "));
  const found = flags.check ? regressions(await readAccepted(), work) : [];
  for (const line of found) console.error(line);
  if (failed.length || found.length) Deno.exit(1);
}

if (import.meta.main) await main();
