/**
 * Checks that a browser tab that is open during a deployment goes on working.
 *
 *   deno run -A open_tab.ts OLD NEW DIR [--break=KIND] [--strict-part]
 *
 * OLD and NEW are two `cf` programs with the page built in, as they are
 * published. Chrome is the program that `CHROME_PATH` names, or the installed
 * one. DIR is created and holds the deployment,
 * the logs of both programs and what each tab received. The patterns
 * lie beside this file.
 *
 * 1. OLD serves a new deployment. A tab opens the page. OLD stops, and NEW
 *    starts on the same folder and port. The tab stays open.
 * 2. NEW still runs, and another tab opens the page. NEW stops, and OLD starts
 *    on the same folder and port, as at a rollback. The tab stays open.
 *
 * Each button is pressed in the tab before and after the change of program.
 * After each press, the text of the tab has to be the one of a page opened just
 * then in another browser profile, and `cf read` has to return the same values.
 * One place of the page shows another instance, whose view fails at the change
 * of program and at times before and after it.
 *
 * A second tab shows a page with a sub-pattern that fails after the change.
 * Releases differ in what they do then. If a page opened with OLD and one opened
 * with NEW both lose only the place of the sub-pattern, the tab has to show the
 * same as a page opened just then. Otherwise a difference is information, unless
 * `--strict-part` is given.
 *
 * `--break=KIND` damages the tab on purpose, to show that the check notices it:
 * `frames` drops what the second program sends to the tab after it reconnected,
 * `text` changes one row on the page, and `reload` reloads the tab.
 *
 * Ends with 0 if there is no fault, and with 1 otherwise.
 */

/// <reference lib="dom" />

import {
  type BrowserContext,
  chromium,
  type Page,
} from "npm:playwright-core@1.66.1";

/** How long a condition may take, in milliseconds. A busy machine is slow. */
const DEADLINE = 60_000;

/** The same after the first fault, so that a broken tab ends the run soon. */
const DEADLINE_AFTER_FAULT = 10_000;

/** How long two texts may differ where a difference is only information. */
const DEADLINE_OF_INFORMATION = 5_000;

/** What the page shows in the place of something that it cannot draw. */
const FAILED_PLACE = "This item is not available.";

/** The whole run ends as a fault after this time. */
const LONGEST_RUN = 15 * 60_000;

const paths = Deno.args.filter((arg) => !arg.startsWith("--"));
const options = Deno.args.filter((arg) => arg.startsWith("--"));
const strict = options.includes("--strict-part");
const broken = options.find((option) => option.startsWith("--break="))
  ?.replace("--break=", "");
if (
  paths.length !== 3 ||
  options.length !== Number(strict) + Number(broken !== undefined) ||
  broken !== undefined && !["frames", "text", "reload"].includes(broken)
) {
  console.error(
    "open_tab.ts OLD NEW DIR [--break=frames|text|reload] [--strict-part]",
  );
  Deno.exit(2);
}
const [old, next] = await Promise.all(
  paths.slice(0, 2).map((path) => Deno.realPath(path)),
);
const chrome = Deno.env.get("CHROME_PATH") ?? [
  "/opt/google/chrome/chrome",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
].find((path) => {
  try {
    return Deno.statSync(path).isFile;
  } catch {
    return false;
  }
});
if (!chrome) {
  console.error("There is no Chrome. Set CHROME_PATH to the program.");
  Deno.exit(2);
}
await Deno.mkdir(paths[2]); // Fails if the folder exists.
const dir = await Deno.realPath(paths[2]);
for (const name of ["page", "counter", "card", "part", "lines"]) {
  await Deno.writeTextFile(
    `${dir}/${name}.tsx`,
    await Deno.readTextFile(new URL(`${name}.tsx`, import.meta.url)),
  );
}
await Deno.mkdir(`${dir}/home`);
// The person who owns the space. The key exists only for this run.
const seed = crypto.getRandomValues(new Uint8Array(32));
await Deno.writeFile(`${dir}/owner`, seed, { mode: 0o600 });

const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
const host = `127.0.0.1:${listener.addr.port}`;
listener.close();

// The programs get no setting and no token of the person who runs the check.
const env: Record<string, string> = Object.fromEntries(
  Object.entries(Deno.env.toObject()).filter(([name]) =>
    !name.startsWith("CF_") && !/TOKEN|SECRET/.test(name)
  ),
);
Object.assign(env, {
  HOME: `${dir}/home`,
  CF_KEY_FILE: `${dir}/owner`,
  CF_SERVER: `ws://${host}`,
  CF_JOURNAL: `${dir}/journal`,
});

const began = Date.now();
const faults: string[] = [];
const summary: string[] = [];
const seconds = () => `${((Date.now() - began) / 1000).toFixed(0)} s`;

function info(text: string) {
  console.log(`   info  ${text}`);
}

function expect(what: string, ok: boolean, seen: unknown = "") {
  if (ok) return console.log(`   ok    ${what}`);
  const text = typeof seen === "string" ? seen : JSON.stringify(seen);
  console.log(`   FAULT ${what}\n         ${text.slice(0, 1500)}`);
  faults.push(what);
}

/** Whether a condition of this direction was not met within `DEADLINE`. */
let late = false;

/** Calls `read` until `ok` accepts its result, and returns the last result. */
async function until<T>(
  read: () => Promise<T>,
  ok: (value: T) => boolean,
  limit?: number,
): Promise<T> {
  const end = Date.now() + (limit ?? (late ? DEADLINE_AFTER_FAULT : DEADLINE));
  while (true) {
    const value = await read();
    if (ok(value)) return value;
    if (Date.now() > end) {
      if (limit === undefined) late = true;
      return value;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

const same = (a: unknown, b: unknown) =>
  JSON.stringify(a) === JSON.stringify(b);

// ---- The programs ----

interface Server {
  binary: string;
  name: string;
  log: string;
  child: Deno.ChildProcess;
  ended: boolean;
}
let server: Server | undefined;

/** How many times a server was started. Each start has a log of its own. */
let starts = 0;

/** Runs a command of the program whose server runs, and returns its reply. */
// deno-lint-ignore no-explicit-any
async function cf(...args: string[]): Promise<any> {
  const { stdout, stderr } = await new Deno.Command(server?.binary ?? old, {
    args,
    env,
    clearEnv: true,
    cwd: dir,
    signal: AbortSignal.timeout(2 * DEADLINE),
  }).output();
  const out = new TextDecoder().decode(stdout).trim();
  try {
    return JSON.parse(out.split("\n").at(-1)!);
  } catch {
    const error = new TextDecoder().decode(stderr);
    return { status: "no reply", out: out.slice(-600), error };
  }
}

/** Runs a command whose failure ends the check. */
async function must(...args: string[]) {
  const reply = await cf(...args);
  if (reply.status === "committed") return reply;
  throw new Error(`cf ${args[0]}: ${JSON.stringify(reply).slice(0, 2000)}`);
}

async function start(binary: string, name: string) {
  const log = `${dir}/${++starts}-${name}.log`;
  const file = await Deno.open(log, { createNew: true, append: true });
  const child = new Deno.Command(binary, {
    args: ["serve", "deployment", "--listen", host].concat(
      ["--compile-mode", "in-process"],
    ),
    env,
    clearEnv: true,
    cwd: dir,
    stdin: "null",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  // Both streams go to one file, in the order in which they arrive.
  for (const stream of [child.stdout, child.stderr]) {
    stream.pipeTo(
      new WritableStream({
        async write(chunk) {
          await file.write(chunk);
        },
      }),
    ).catch(() => {});
  }
  const started: Server = { binary, name, log, child, ended: false };
  child.status.then(() => started.ended = true);
  server = started;
  await until(
    () => Deno.readTextFile(log),
    (text) => started.ended || text.includes("listening on"),
  );
  const text = await Deno.readTextFile(log);
  if (started.ended || !text.includes("listening on")) {
    if (started.ended) server = undefined;
    throw new Error(`${name} does not listen: ${text.slice(-2000)}`);
  }
}

/** Stops the server as an operator does, and shows what it wrote. */
async function stop() {
  if (!server) return;
  const { child, log, name } = server;
  const kill = setTimeout(() => child.kill("SIGKILL"), DEADLINE);
  if (!server.ended) child.kill("SIGINT");
  const { signal } = await child.status;
  clearTimeout(kill);
  server = undefined;
  const lines = (await Deno.readTextFile(log)).split("\n")
    .filter((line) => line && !line.includes("listening on"));
  for (const line of [...new Set(lines)].slice(0, 10)) {
    console.log(`   log:  ${line.slice(0, 400)}`);
  }
  expect(`${name} stops when it is asked to`, signal !== "SIGKILL", signal);
  const bad = lines.filter((line) => /fenced|panicked/.test(line));
  expect(`${name} closes no space and does not panic`, !bad.length, bad);
}

/** The folder of the browser files that the running program serves. */
async function servedBuild() {
  const response = await fetch(`http://${host}/`);
  const page = await response.text();
  const build = /\/assets\/([a-f0-9]{64})\/commonfabric_core_wasm\.wasm/
    .exec(page)?.[1];
  if (build) return build;
  throw new Error(
    `${server?.name} serves no page (${response.status}). Was it built without the page?`,
  );
}

// ---- The pages ----

interface Tab {
  page: Page;
  build: string;

  /** Connections of the tab that delivered something, oldest first. */
  connections: Set<unknown>;

  /** Builds whose files the tab asked for. */
  builds: Set<string>;

  /** Whether the page was loaded again since it was opened. */
  reloaded(): Promise<boolean>;
}

/**
 * Returns the visible lines of the pattern as a person sees them, also inside
 * shadow roots, and the message of the shell about the connection.
 */
function visibleLines(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const lines: string[] = [];
    const blocks = new Set(["MAIN", "P", "BUTTON", "UL", "LI", "SPAN"]);
    let line = "";
    function end() {
      const text = line.replace(/\s+/g, " ").trim();
      if (text) lines.push(text);
      line = "";
    }
    function visit(node: Node) {
      if (node instanceof Text) line += node.data;
      if (node instanceof Element) {
        if (["STYLE", "SCRIPT", "TEMPLATE"].includes(node.tagName)) return;
        const style = getComputedStyle(node);
        if (style.display === "none" || style.visibility === "hidden") return;
        const block = blocks.has(node.tagName) || style.display !== "inline";
        if (block) end();
        const slotted = node instanceof HTMLSlotElement
          ? node.assignedNodes()
          : [];
        const children = slotted.length
          ? slotted
          : (node.shadowRoot ?? node).childNodes;
        for (const child of children) visit(child);
        if (block) end();
      }
    }
    visit(document.body);
    return lines;
  });
}

const signedIn = new WeakSet<BrowserContext>();

/** Opens the page in a new tab. The first tab of a profile signs in. */
async function open(
  context: BrowserContext,
  path: string,
  ready: (lines: string[]) => boolean,
  log?: string,
): Promise<Tab> {
  const page = await context.newPage();
  const connections = new Set<unknown>();
  const builds = new Set<string>();
  function note(text: string) {
    if (!log) return;
    const time = new Date().toISOString();
    Deno.writeTextFileSync(`${dir}/${log}`, `${time} ${text}\n`, {
      append: true,
    });
  }
  page.on("pageerror", (error) => note(`error ${error.message}`));
  page.on("console", (message) => note(`${message.type()} ${message.text()}`));
  page.on("load", () => note(`loaded ${new URL(page.url()).pathname}`));
  page.on("request", (request) => {
    const build = /\/assets\/([a-f0-9]{64})\//.exec(request.url())?.[1];
    if (build) builds.add(build);
  });
  page.on("websocket", (socket) => {
    note("connects");
    socket.on("framereceived", ({ payload }) => {
      connections.add(socket);
      // The sixth byte of a message is its kind.
      const kind = typeof payload === "string" ? "text" : payload[5];
      note(`received kind ${kind}, ${payload.length} bytes`);
    });
    socket.on("framesent", ({ payload }) => {
      note(`sent ${payload.length} bytes`);
    });
    socket.on("close", () => note("connection closed"));
  });
  if (broken === "frames" && log) {
    let connected = 0;
    await page.routeWebSocket(/.*/, (socket) => {
      const mine = ++connected;
      const upstream = socket.connectToServer();
      upstream.onMessage((message) => {
        if (dropping && mine === connected) note("DROPPED the next message");
        else socket.send(message);
      });
    });
  }
  const key = seed.toBase64({ alphabet: "base64url", omitPadding: true });
  await page.goto(
    `http://${host}${path}${signedIn.has(context) ? "" : `#k=${key}`}`,
    { timeout: DEADLINE },
  );
  if (!signedIn.has(context)) {
    await page.getByRole("button", { name: "Sign in", exact: true })
      .click({ timeout: DEADLINE });
    signedIn.add(context);
  }
  const asks = (lines: string[]) => lines.includes("Sign in on this device");
  const lines = await until(
    () => visibleLines(page).catch(() => []),
    (lines) => ready(lines) || asks(lines),
  );
  if (asks(lines)) {
    // The program cannot use the device that the other one stored.
    info(`${server?.name} asks a profile that has signed in to sign in again`);
    await page.close();
    signedIn.delete(context);
    return open(context, path, ready, log);
  }
  await page.evaluate(() => {
    Object.assign(globalThis, { openTabCheck: true });
  });
  const tab: Tab = {
    page,
    connections,
    builds,
    build: await page.evaluate(() =>
      performance.getEntriesByType("resource").map(({ name }) =>
        /\/assets\/([a-f0-9]{64})\/commonfabric_core_wasm\.wasm/.exec(name)
          ?.[1]
      ).find(Boolean) ?? "unknown"
    ),
    reloaded: () => page.evaluate(() => !("openTabCheck" in globalThis)),
  };
  return tab;
}

/** Set by `--break=frames` once the tab has the second program. */
let dropping = false;

// ---- The steps ----

/** What the presses so far have to give. */
let model = { total: 0, made: 0, kept: 0, broken: false, rows: [] as string[] };

/** The lines of the pattern, without the one that belongs to the tab. */
const wantedLines = () => [
  "Press here",
  "Keep the value of this tab",
  `Kept: ${model.kept}`,
  `Other instance: ${model.total}`,
  "Add to the other instance",
  "Break the card",
  "Repair the card",
  model.broken ? FAILED_PLACE : "The card works",
  `Rows: ${model.rows.length}`,
  "Add a row",
  ...model.rows.flatMap((row) => [`Drawn ${row}`, `Remove ${row}`]),
];

/** Splits the lines of a page into those for everyone and the tab's own. */
function split(lines: string[]) {
  const own = lines.filter((line) => line.startsWith("In this tab:"));
  return { own, shared: lines.filter((line) => !own.includes(line)) };
}

const includesAll = (lines: string[], wanted: string[]) =>
  lines.join("\n").includes(wanted.join("\n"));

const interrupted = (lines: string[]) =>
  lines.some((line) => line.startsWith("Connection interrupted"));

/** Returns the only scalar in a record, whose fields have numbers as names. */
const leaf = (value: unknown): unknown =>
  value !== null && typeof value === "object"
    ? leaf(Object.values(value)[0])
    : value;

/** Reads the values of the rows of a view, or returns the refusal. */
async function values(address: string) {
  const reply = await cf("read", address, "--count", "50");
  const fields = new Map(
    // deno-lint-ignore no-explicit-any
    (reply.edits ?? []).filter((edit: any) => edit.fields)
      // deno-lint-ignore no-explicit-any
      .map((edit: any) => [edit.address, leaf(edit.fields)]),
  );
  return reply.rows?.map((row: string) => fields.get(row)) ??
    [JSON.stringify(reply)];
}

/** Addresses of the instances, and the profile of the pages for comparison. */
interface Instances {
  page: string;
  counter: string;
  card: string;
  part: string;

  /** Missing if OLD cannot save a handler that reads a list of the tab. */
  lines?: string;
  others: BrowserContext;
}

const pathOf = (instance: string) => instance.slice(`cf://${host}`.length);

/** Reads the values of all instances as a client without a page. */
async function stored({ page, counter, card }: Instances) {
  const [rows, [numbers], [total], [broken]] = await Promise.all([
    values(`${page}/titles`),
    values(`${page}/numbers`),
    values(`${counter}/total`),
    values(`${card}/broken`),
  ]);
  const [, made, kept] = /^made (\d+), kept (\d+)$/.exec(numbers) ??
    [numbers, NaN, NaN];
  return { total, made: Number(made), kept: Number(kept), broken, rows };
}

interface Subject {
  tab: Tab;
  presses: number;
  instances: Instances;
}

/** Presses one button in the tab and compares the three sources. */
async function press(subject: Subject, name: string, change: () => void) {
  const { tab, instances } = subject;
  const what = `"${name}":`;
  const before = faults.length;
  try {
    await tab.page.getByRole("button", { name, exact: true }).click({
      timeout: late ? DEADLINE_AFTER_FAULT : DEADLINE,
    });
  } catch (error) {
    late = true;
    const lines = await visibleLines(tab.page).catch(String);
    return expect(`${what} the tab has the button`, false, {
      error: String(error).split("\n")[0],
      lines,
    });
  }
  change();
  const wanted = wantedLines();
  const own = [`In this tab: ${subject.presses}`];
  let shown = split(
    await until(() => visibleLines(tab.page), (lines) => {
      const text = split(lines);
      return includesAll(text.shared, wanted) && same(text.own, own);
    }),
  );
  const [read, fresh] = await Promise.all([
    until(() => stored(instances), (value) => same(value, model)),
    open(
      instances.others,
      pathOf(instances.page),
      (lines) => includesAll(split(lines).shared, wanted),
    ),
  ]);
  // The parts of the page outside the pattern can arrive after it.
  const opened = split(
    await until(async () => {
      const lines = await visibleLines(fresh.page);
      shown = split(await visibleLines(tab.page));
      return lines;
    }, (lines) => same(split(lines).shared, shown.shared)),
  );
  await fresh.page.close();

  expect(`${what} cf read returns the new values`, same(read, model), {
    read,
    wanted: model,
  });
  expect(
    `${what} a page opened now shows them`,
    includesAll(opened.shared, wanted) && same(opened.own, ["In this tab: 0"]),
    { shown: opened, wanted },
  );
  expect(
    `${what} the open tab shows the same text`,
    includesAll(shown.shared, wanted) && same(shown.shared, opened.shared),
    { tab: shown.shared, opened: opened.shared },
  );
  expect(`${what} the open tab has its own value`, same(shown.own, own), {
    tab: shown.own,
    wanted: own,
  });
  const served = await servedBuild();
  if (fresh.build !== served) {
    expect(`${what} the page opened now has the served files`, false, {
      build: fresh.build,
      served,
    });
  }
  // A lost press is a fault of its own step and not of the next ones.
  if (faults.length > before && Number.isInteger(read.made)) model = read;
}

/** Presses every button once. The removed row is the oldest one. */
async function pressAll(subject: Subject) {
  await press(subject, "Press here", () => subject.presses++);
  await press(
    subject,
    "Keep the value of this tab",
    () => model.kept += subject.presses,
  );
  await press(subject, "Add to the other instance", () => model.total++);
  if (model.broken) {
    await press(subject, "Repair the card", () => model.broken = false);
  }
  const add = () => model.rows.push(`row ${++model.made}`);
  await press(subject, "Add a row", add);
  if (model.rows.length < 2) await press(subject, "Add a row", add);
  // The next steps and the change of program come while the card fails.
  await press(subject, "Break the card", () => model.broken = true);
  const [row] = model.rows;
  if (row) await press(subject, `Remove ${row}`, () => model.rows.shift());
}

// ---- The page with a sub-pattern that fails ----

/** Whether a page opened with a program loses only the place that fails. */
const losesOnlyThePlace = new Map<string, boolean>();

const breakPart = (instances: Instances, to: boolean) =>
  must("call", `${instances.part}/setBroken`, JSON.stringify({ to }));

/** Opens the page with the sub-pattern and returns what it shows. */
async function openPart({ others, part }: Instances, wanted: string) {
  const fresh = await open(
    others,
    pathOf(part),
    (lines) => lines.includes(wanted) || lines.some((l) => /refused/.test(l)),
  );
  const lines = await visibleLines(fresh.page);
  await fresh.page.close();
  return lines;
}

/** Compares the tab with a page opened now. */
async function comparePart(
  what: string,
  tab: Tab,
  instances: Instances,
  wanted: string,
  counts: boolean,
) {
  const opened = await openPart(instances, wanted);
  const shown = await until(
    () => visibleLines(tab.page),
    (lines) => same(lines, opened),
    counts ? undefined : DEADLINE_OF_INFORMATION,
  );
  const ok = same(shown, opened) && (!counts || opened.includes(wanted));
  const text = `sub-pattern, ${what}: the open tab shows the same text`;
  if (ok || counts) expect(text, ok, { tab: shown, opened, wanted });
  else {
    info(`sub-pattern, ${what}: the texts differ`);
    info(`  open tab:   ${shown.join(" | ")}`);
    info(`  opened now: ${opened.join(" | ")}`);
  }
}

const works = "The part works";

/** Records what a page opened with a program shows while the part fails. */
function note(name: string, lines: string[]) {
  const only = lines.includes(FAILED_PLACE);
  losesOnlyThePlace.set(name, only);
  info(
    only
      ? `with ${name}, a sub-pattern that fails loses only its place`
      : `with ${name}, a page with a sub-pattern that fails shows: ${
        lines.join(" | ")
      }`,
  );
}

/** Finds out what the running program does with a sub-pattern that fails. */
async function tryPart(name: string, instances: Instances) {
  if (losesOnlyThePlace.has(name)) return;
  await breakPart(instances, true);
  const lines = await openPart(instances, FAILED_PLACE);
  note(name, lines);
  await breakPart(instances, false);
}

/** Presses the button of the page with the sub-pattern. */
const count = (tab: Tab) =>
  tab.page.getByRole("button", { name: "Count", exact: true })
    .click({ timeout: DEADLINE_AFTER_FAULT }).catch(() => {});

/** Presses the button while the sub-pattern works. The count has to go up. */
async function countAndCompare(tab: Tab, instances: Instances) {
  const [before] = await values(`${instances.part}/count`);
  await count(tab);
  await comparePart(
    "a press",
    tab,
    instances,
    `Count: ${before + 1}`,
    true,
  );
}

/** Lets the sub-pattern fail and work again while the tab is open. */
async function checkPart(
  tab: Tab,
  instances: Instances,
  before: string,
  after: string,
) {
  const lines = await until(
    () => visibleLines(tab.page).catch((): string[] => []),
    (lines) => lines.includes(works) && !interrupted(lines),
  );
  expect(
    "the tab with the sub-pattern connects again",
    lines.includes(works) && !interrupted(lines),
    lines,
  );
  await countAndCompare(tab, instances);
  // On some releases a sub-pattern that fails ends the open tab, so a page
  // opened now tells first what the program does.
  await breakPart(instances, true);
  if (!losesOnlyThePlace.has(after)) {
    const lines = await openPart(instances, FAILED_PLACE);
    note(after, lines);
  }
  const both = losesOnlyThePlace.get(before) && losesOnlyThePlace.get(after);
  const counts = strict || Boolean(both);
  if (!counts) {
    info(
      "not both programs lose only the place of a sub-pattern that fails, so " +
        "a difference in the next three comparisons is no fault",
    );
  }
  const compare = (what: string, wanted: string) =>
    comparePart(what, tab, instances, wanted, counts);
  await compare("it fails", FAILED_PLACE);
  await count(tab);
  await compare("a press while it fails", FAILED_PLACE);
  await breakPart(instances, false);
  await compare("it works again", works);
}

// ---- The page with a list of the tab ----

/**
 * Whether a program keeps a line of the tab that depends on a stored value, if
 * the page and the server both come from it.
 */
const keepsCounted = new Map<string, boolean>();

/** A page with a list of its own, and the texts that the list has to have. */
interface Lines {
  tab: Tab;
  texts: string[];
}

const linesReady = (lines: string[]) => lines.includes("Store the lines");

/** Presses the three buttons, and returns what the tab had in its list. */
async function writeAndStore({ tab }: Lines) {
  const number = (lines: string[]) =>
    Number(lines.find((line) => line.startsWith("Written:"))?.slice(8));
  const before = number(await visibleLines(tab.page));
  const click = (name: string) =>
    tab.page.getByRole("button", { name, exact: true })
      .click({ timeout: DEADLINE_AFTER_FAULT }).catch(() => {});
  await click("Write a line");
  await click("Write a counted line");
  await until(() => visibleLines(tab.page), (l) => number(l) === before + 1);
  // The outcome and the new text of the page can arrive one after the other.
  await new Promise((resolve) => setTimeout(resolve, 500));
  await click("Store the lines");
  await new Promise((resolve) => setTimeout(resolve, 1500));
  const shown = await visibleLines(tab.page);
  const stored = shown.find((line) => line.startsWith("Stored:"))?.slice(8);
  return { counted: `line ${before + 1}`, stored: stored?.trim(), shown };
}

/** Checks both presses in a page whose files and server are of one program. */
async function tryLines(name: string, lines: Lines) {
  const { counted, stored, shown } = await writeAndStore(lines);
  const own = [...lines.texts, "own"];
  const kept = stored === `/${[...own, counted].join("/")}`;
  lines.texts = kept ? [...own, counted] : own;
  const known = keepsCounted.get(name);
  keepsCounted.set(name, kept);
  info(
    `with ${name}, a line of the tab that depends on a stored value ${
      kept ? "stays" : "is lost"
    }`,
  );
  expect(
    `the list of the tab with ${name} has the lines of its presses`,
    (kept || stored === `/${own.join("/")}`) && (known ?? kept) === kept,
    { stored, own, counted, shown },
  );
}

/** Checks both presses in the tab of `before` with the server of `after`. */
async function checkLines(lines: Lines, before: string, after: string) {
  const kept = keepsCounted.get(before) && keepsCounted.get(after);
  const { counted, stored, shown } = await writeAndStore(lines);
  lines.texts.push("own", ...kept ? [counted] : []);
  const wanted = `/${lines.texts.join("/")}`;
  expect(
    `the tab keeps its list and ${
      kept ? "gets every line" : "gets the lines that it can make itself"
    }`,
    stored === wanted && !shown.some((line) => /refused|again/i.test(line)),
    { stored, wanted, shown },
  );
}

// ---- The two directions ----

/**
 * Goes from `before`, which runs, to `after` with the tabs open. Returns whether
 * `after` started.
 */
async function change(
  label: string,
  before: string,
  after: string,
  binary: string,
  instances: Instances,
  people: BrowserContext,
) {
  late = false;
  console.log(`== ${label}: a tab opened with ${before} (${seconds()})`);
  const tab = await open(
    people,
    pathOf(instances.page),
    (lines) => includesAll(split(lines).shared, wantedLines()),
    `tab-of-${before}.log`,
  );
  const subject = { tab, instances, presses: 0 };
  const served = await servedBuild();
  expect(`the tab has the browser files of ${before}`, tab.build === served, {
    tab: tab.build,
    served,
  });
  await pressAll(subject);
  await tryPart(before, instances);
  const part = await open(
    people,
    pathOf(instances.part),
    (lines) => lines.includes(works),
    `part-of-${before}.log`,
  );
  await countAndCompare(part, instances);
  const { lines: address } = instances;
  const list: Lines | undefined = address === undefined ? undefined : {
    tab: await open(
      people,
      pathOf(address),
      linesReady,
      `lines-of-${before}.log`,
    ),
    texts: [],
  };
  if (list) await tryLines(before, list);
  const ready = faults.length;

  await stop();
  const earlier = tab.connections.size;
  const files = new Set(tab.builds);
  try {
    await start(binary, after);
  } catch (error) {
    // The open tab has no server then, so nothing more can be checked.
    expect(`${after} starts on what ${before} left`, false, String(error));
    summary.push(`${before} to ${after}: not checked, ${after} did not start`);
    return false;
  }
  console.log(`== ${label}: ${after} serves the open tab (${seconds()})`);
  const build = (await servedBuild()).slice(0, 12);
  info(
    tab.build.startsWith(build)
      ? `${before} and ${after} have the same browser files, ${build}`
      : `the tab has the files ${
        tab.build.slice(0, 12)
      }, and ${after} serves ${build}`,
  );
  if (broken === "reload") await tab.page.reload();
  const lines = await until(
    async () => {
      // A tab that loads again has no page to ask for a moment.
      const lines = await visibleLines(tab.page).catch(() => []);
      return tab.connections.size > earlier ? lines : [];
    },
    (lines) =>
      includesAll(split(lines).shared, wantedLines()) && !interrupted(lines),
  );
  expect(
    "the tab connects again and shows the page",
    includesAll(split(lines).shared, wantedLines()) && !interrupted(lines),
    {
      connected: tab.connections.size > earlier,
      lines: await visibleLines(tab.page).catch(String),
    },
  );
  dropping = broken === "frames";
  if (broken === "text") {
    const row = tab.page.getByText(`Drawn ${model.rows[0]}`, { exact: true });
    await row.evaluate((node) => node.append(" twice"));
  }
  // A reload starts the values of the tab again, as the documentation says.
  if (await tab.reloaded()) subject.presses = 0;
  await pressAll(subject);
  await checkPart(part, instances, before, after);
  if (list && address !== undefined) {
    if (!keepsCounted.has(after)) {
      const fresh = await open(instances.others, pathOf(address), linesReady);
      await tryLines(after, { tab: fresh, texts: [] });
      await fresh.page.close();
    }
    if (await list.tab.reloaded()) list.texts = [];
    await checkLines(list, before, after);
    await list.tab.page.close();
  }
  dropping = false;

  const reloaded = await tab.reloaded();
  const added = [...tab.builds].filter((build) => !files.has(build));
  const result = reloaded
    ? `the tab was RELOADED. After that it ran the files of ${after}, so ` +
      `nothing here shows how an open tab of ${before} works with ${after}`
    : added.length
    ? `the tab was kept, but it loaded files of ${after}`
    : `the tab was kept and ran the files of ${before} all the time`;
  info(result);
  if (await part.reloaded()) info("the tab with the sub-pattern was RELOADED");
  summary.push(
    `${before} to ${after}: ${result}. Faults after the change: ${
      faults.length - ready
    }`,
  );
  await tab.page.close();
  await part.page.close();
  return true;
}

// ---- The run ----

const browser = await chromium.launch({
  executablePath: chrome,
  headless: true,
  args: [
    "--use-mock-keychain",
    "--password-store=basic",
    "--disable-updater-scheduler",
  ],
});

/** Ends the programs that this run started. */
async function end() {
  await browser.close().catch(() => {});
  if (server && !server.ended) {
    const { child } = server;
    const kill = setTimeout(() => child.kill("SIGKILL"), 10_000);
    child.kill("SIGINT");
    await child.status;
    clearTimeout(kill);
  }
}
async function abort(why: string) {
  console.log(`   FAULT ${why}`);
  await end();
  console.log("== RESULT: 1 faults");
  Deno.exit(1);
}
const longest = setTimeout(
  () => abort(`the run takes longer than ${LONGEST_RUN / 60_000} minutes`),
  LONGEST_RUN,
);
for (const signal of ["SIGINT", "SIGTERM"] as const) {
  Deno.addSignalListener(signal, () => abort(`stopped by ${signal}`));
}

try {
  const deployment = await must(
    ...["init", "deployment", "--creator-key", "owner"],
    ...["--listen", "127.0.0.1:0"],
  );
  env.CF_DEPLOYMENT = deployment.deployment;
  await start(old, "OLD");
  await servedBuild();
  const space = (await must("create")).address;
  const make = async (name: string, ...bindings: string[]) => {
    const save = ["save", space, `${name}.tsx`, "--first", "--lock"];
    const { lineage } = await must(...save, `${name}.lock`);
    return (await must("instantiate", space, lineage, ...bindings)).instance;
  };
  const counter = await make("counter");
  const card = await make("card");
  const bindings = JSON.stringify({ counter, card });
  const lines = await make("lines").catch((error) => {
    info(`OLD cannot save the page with a list of the tab: ${error}`);
    return undefined;
  });
  const instances = {
    lines,
    page: await make("page", "--bindings", bindings),
    counter,
    card,
    part: await make("part"),
    // The pages for comparison have a profile of their own, so that they share
    // no stored file and no connection with the tab.
    others: await browser.newContext(),
  };
  const people = await browser.newContext();
  if (await change("deployment", "OLD", "NEW", next, instances, people)) {
    await change("rollback", "NEW", "OLD", old, instances, people);
  }
  await stop();
} catch (error) {
  // The address that signs the tab in has the key of this run.
  const text = String(error).replaceAll(/#k=[\w-]+/g, "#k=…");
  expect("the check runs to its end", false, text);
} finally {
  clearTimeout(longest);
  await end();
}
for (const line of summary) console.log(`== ${line}`);
console.log(`== ${seconds()}, logs in ${dir}`);
for (const fault of faults) console.log(`  - ${fault}`);
console.log(
  `== RESULT: ${faults.length ? `${faults.length} faults` : "no fault"}`,
);
Deno.exit(faults.length ? 1 : 0);
