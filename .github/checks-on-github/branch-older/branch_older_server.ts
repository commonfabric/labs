/**
 * branch_older_server.ts OLD NEW DIR
 *
 * What the release before (OLD) does with a branch that NEW wrote, whose rows
 * have a field that only its author may write. The pattern is in `page.tsx`.
 *
 * NEW makes the space and two branches, and on each branch the button of the
 * page is pressed once in Chrome and once with `cf call`. Then OLD opens the
 * space: the main line has to be as before, and the button is pressed again in
 * both ways on each branch. OLD merges the first branch. Then NEW opens the
 * space again and merges the second one.
 *
 * Always a fault: a program does not start or closes a space, a press is not in
 * the log of the branch, NEW shows its own branch wrongly, or the main line
 * differs from the presses that it had and that a merge reports as committed.
 * With `--report` the rest is printed as `DIFF` and is no fault: what a branch
 * shows with OLD, or with NEW after OLD wrote to it, and refused events of a
 * merge.
 *
 * DIR is made by the script. Needs Chrome, or CHROME_PATH.
 */

/// <reference lib="dom" />

import { chromium, type Page } from "npm:playwright-core@1.66.1";

const report = Deno.args.includes("--report");
const paths = Deno.args.filter((arg) => !arg.startsWith("--"));
if (paths.length !== 3) {
  console.error("branch_older_server.ts OLD NEW DIR [--report]");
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
await Deno.mkdir(paths[2]);
const dir = await Deno.realPath(paths[2]);
await Deno.copyFile(new URL("page.tsx", import.meta.url), `${dir}/page.tsx`);
await Deno.mkdir(`${dir}/home`);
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
const DEADLINE = 60_000;
const faults: string[] = [];
let failed = false;

function check(what: string, seen: unknown, wanted: unknown, fault = true) {
  const ok = JSON.stringify(seen) === JSON.stringify(wanted);
  const word = ok ? "ok   " : fault ? "FAULT" : "DIFF ";
  const detail = ok ? "" : `, wanted ${JSON.stringify(wanted)}`;
  console.log(`   ${word} ${what}: ${JSON.stringify(seen)}${detail}`);
  if (!ok && fault) faults.push(what);
}

let binary = old;
let child: Deno.ChildProcess | undefined;

// deno-lint-ignore no-explicit-any
async function cf(...args: string[]): Promise<any> {
  const { stdout, stderr } = await new Deno.Command(binary, {
    args,
    env,
    clearEnv: true,
    cwd: dir,
    signal: AbortSignal.timeout(DEADLINE),
  }).output();
  const out = new TextDecoder().decode(stdout).trim();
  try {
    return JSON.parse(out.split("\n").at(-1)!);
  } catch {
    return { out, error: new TextDecoder().decode(stderr).slice(-600) };
  }
}

async function must(...args: string[]) {
  const reply = await cf(...args);
  if (reply.status === "committed") return reply;
  throw new Error(`cf ${args[0]}: ${JSON.stringify(reply).slice(0, 1500)}`);
}

async function start(name: string, program: string) {
  console.log(`== ${name}`);
  binary = program;
  const log = `${dir}/${name.replaceAll(/\W+/g, "-")}.log`;
  child = new Deno.Command("/bin/sh", {
    args: [
      "-c",
      'exec "$0" serve deployment --listen "$1" --compile-mode in-process >"$2" 2>&1',
      program,
      host,
      log,
    ],
    env,
    clearEnv: true,
    cwd: dir,
    stdin: "null",
  }).spawn();
  const end = Date.now() + DEADLINE;
  while (
    !(await Deno.readTextFile(log).catch(() => "")).includes("listening")
  ) {
    if (Date.now() > end) throw new Error(`${name} does not start`);
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  return async () => {
    child?.kill("SIGINT");
    await child?.status;
    child = undefined;
    const lines = (await Deno.readTextFile(log)).split("\n")
      .filter((line) => line && !line.includes("listening on"));
    for (const line of new Set(lines)) {
      console.log(`   | ${line.slice(0, 300)}`);
    }
    if (lines.some((line) => /fenced|panicked/.test(line))) {
      faults.push(`${name} closed a space`);
    }
  };
}

const wanted = (n: number) =>
  `presses ${n}, owned o${"+".repeat(n)}, rows ${n}`;

let instance = "";
const on = (branch?: string) => branch ? ["--branch", branch] : [];

/** What a client without a page reads. */
async function read(branch?: string) {
  const reply = await cf("read", `${instance}/text`, ...on(branch));
  const text = /presses \d+, owned [^"]*, rows \d+/.exec(JSON.stringify(reply));
  return text?.[0] ?? JSON.stringify(reply).slice(0, 400);
}

const browser = await chromium.launch({
  executablePath: chrome,
  headless: true,
  args: ["--use-mock-keychain", "--password-store=basic"],
});

/** What the page shows. */
const shown = (page: Page) =>
  page.locator("main p", { hasText: "presses" }).last().innerText({
    timeout: 10_000,
  }).then((text) => text.replaceAll(/\s+/g, " ").trim())
    .catch(async () => (await page.locator("body").innerText()).slice(0, 400));

async function settled(page: Page, text: string) {
  const end = Date.now() + 5_000;
  let seen = await shown(page);
  while (seen !== text && Date.now() < end) {
    await new Promise((resolve) => setTimeout(resolve, 200));
    seen = await shown(page);
  }
  return seen;
}

/** Opens the page in a new profile, and the branch from its history. */
async function open(branch?: string) {
  const context = await browser.newContext();
  const page = await context.newPage();
  const key = seed.toBase64({ alphabet: "base64url", omitPadding: true });
  const path = instance.slice(`cf://${host}`.length);
  await page.goto(
    `http://${host}${path}${branch ? "?panel=history" : ""}#k=${key}`,
    { timeout: DEADLINE },
  );
  await page.getByRole("button", { name: "Sign in", exact: true })
    .click({ timeout: DEADLINE });
  if (branch) {
    await page.getByLabel("Saved branches").selectOption(branch, {
      timeout: DEADLINE,
    });
    await page.getByRole("status").filter({ hasText: "Branched from" })
      .waitFor({ timeout: DEADLINE });
  }
  await page.getByRole("button", { name: "Add here" })
    .waitFor({ timeout: DEADLINE });
  return page;
}

/** How many events the log of the branch has. */
async function events(branch: string): Promise<number> {
  const reply = await cf("branches", space);
  const id = new DataView(new ArrayBuffer(8));
  id.setBigUint64(0, BigInt(branch), true);
  const name = new Uint8Array(id.buffer).toHex();
  // deno-lint-ignore no-explicit-any
  const row = reply.edits?.find((edit: any) => edit.fields?.[1] === name);
  if (!row) throw new Error(`no branch ${branch}: ${JSON.stringify(reply)}`);
  return Number(row.fields[4]);
}

/** The presses of the main line when the branches were made. */
const BASE = 2;

/**
 * Presses the button on the branch in the page and then with `cf call`. What
 * the branch shows has to be the presses in its log, if `strict`.
 */
async function press(name: string, branch: string, strict: boolean) {
  const count = async () => wanted(BASE + await events(branch));
  let now = await count();
  const before = await events(branch);
  check(`${name}: cf read`, await read(branch), now, strict);
  const page = await open(branch);
  check(`${name}: the page shows`, await settled(page, now), now, strict);
  await page.getByRole("button", { name: "Add here" }).click();
  const next = wanted(BASE + before + 1);
  check(
    `${name}: after a press the page shows`,
    await settled(page, next),
    next,
    strict,
  );
  await page.context().close();
  now = await count();
  check(`${name}: the log of the branch has the press`, now, next);
  check(`${name}: cf read`, await read(branch), now, strict);
  const reply = await cf("call", `${instance}/add`, ...on(branch));
  const { status, class: reason } = reply;
  check(`${name}: cf call`, reason ?? status, "committed", strict);
  now = await count();
  check(`${name}: cf read after cf call`, await read(branch), now, strict);
}

/** The main line, for a client and in a page. */
async function main(n: number) {
  check("main line: cf read", await read(), wanted(n));
  const page = await open();
  check("main line: the page shows", await settled(page, wanted(n)), wanted(n));
  await page.context().close();
}

/**
 * Merges the branch and returns how many of its events the merge ran. Without
 * labs#11367 a merge refuses each write of the field `owned` with `policy` (5).
 */
async function merge(branch: string) {
  const all = await events(branch);
  const { result } = await must("merge", space, branch);
  // deno-lint-ignore no-explicit-any
  const committed = result.filter((event: any) => event[2] === "committed");
  check("the merge ran", committed.length, all, !report);
  if (committed.length !== all) console.log(`   ${JSON.stringify(result)}`);
  return committed.length;
}

let space = "";
try {
  const args = ["--creator-key", "owner", "--listen", "127.0.0.1:0"];
  env.CF_DEPLOYMENT = (await must("init", "deployment", ...args)).deployment;
  let stop = await start("1 NEW writes", next);
  space = (await must("create")).address;
  const saved = await must(
    "save",
    space,
    "page.tsx",
    "--first",
    "--lock",
    "page.lock",
  );
  instance = (await must("instantiate", space, saved.lineage)).instance;
  for (let n = 0; n < BASE; n++) await must("call", `${instance}/add`);
  const history = await cf("history", space);
  // deno-lint-ignore no-explicit-any
  const ticks = history.edits.map((edit: any) => Number(edit.fields?.[1] ?? 0));
  const position = String(Math.max(...ticks));
  const branches: string[] = [];
  for (const _ of [1, 2]) {
    branches.push(String((await must("branch", space, position)).branch));
  }
  for (const [i, branch] of branches.entries()) {
    await press(`branch ${i + 1}`, branch, true);
  }
  await main(2);
  await stop();

  stop = await start("2 OLD opens the space", old);
  await main(2);
  for (const [i, branch] of branches.entries()) {
    await press(`branch ${i + 1}`, branch, !report);
  }
  await main(2);
  console.log("== 2b OLD merges branch 1");
  const first = BASE + await merge(branches[0]);
  await main(first);
  await stop();

  stop = await start("3 NEW opens it again", next);
  await main(first);
  const branch = branches[1];
  await press("branch 2", branch, !report);
  await main(first);
  console.log("== 3b NEW merges branch 2");
  await main(first + await merge(branch));
  await stop();
} catch (error) {
  failed = true;
  console.log(
    `   FAULT ${String(error).replaceAll(/#k=[\w-]+/g, "#k=…").slice(0, 1500)}`,
  );
} finally {
  await browser.close();
  child?.kill("SIGINT");
  await child?.status;
}
const bad = failed || faults.length;
console.log(
  bad ? `== RESULT: FAULT ${faults.join("; ")}` : "== RESULT: no fault",
);
Deno.exit(bad ? 1 : 0);
