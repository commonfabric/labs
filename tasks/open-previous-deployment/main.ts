/**
 * Checks that a new `cf` can go on with a deployment that the previously
 * published one wrote. `docs/development/open-previous-deployment.md` says
 * what the deployment contains and how the result is judged.
 */

import { parseArgs } from "@std/cli/parse-args";
import { copy } from "@std/fs/copy";
import { fromFileUrl } from "@std/path/from-file-url";

import { binary, patterns } from "./binaries.ts";
import { type Binary, type Line, output } from "./cf.ts";
import {
  BetweenSpaces,
  type Check,
  Files,
  History,
  Home,
  type Part,
  Quiet,
  Releases,
  Repository,
  Requests,
} from "./parts.ts";
import {
  clock,
  compare,
  diagnosis,
  type Item,
  type Outcome,
  table,
  type Verdict,
} from "./report.ts";
import { Folder, PEOPLE, reason, Run } from "./run.ts";
import { Service } from "./service.ts";
import { queueState, SWEEP_MS } from "./stores.ts";

const REPOSITORY_ROOT = fromFileUrl(new URL("../../", import.meta.url));
const USAGE = `Usage: deno task open-previous-deployment \
[--previous BINARY] --next BINARY [--keep]

BINARY is the path of a cf, or a commit whose publication succeeded.
--previous defaults to the last successful publication. --keep leaves the
deployments in place and prints where they are.`;

/**
 * Returns a port of the loopback address that nothing listens on. Each server
 * of the check uses it after the one before has ended, so it is below the
 * ports that a system gives to outgoing connections (from 32,768 on Linux and
 * from 49,152 on macOS). Another program could get one of those in between.
 */
function freePort(): number {
  for (;;) {
    const port = 20_000 + Math.floor(Math.random() * 12_000);
    try {
      using _listener = Deno.listen({ hostname: "127.0.0.1", port });
      return port;
    } catch (error) {
      if (!(error instanceof Deno.errors.AddrInUse)) throw error;
    }
  }
}

/** Makes the people's keys and the files of an empty deployment. */
async function prepare(previous: Binary, folder: Folder): Promise<void> {
  const creators: string[] = [];
  for (const person of PEOPLE) {
    const home = folder.of(person);
    await Deno.mkdir(home, { recursive: true });
    await output(previous, ["keygen", `${home}/key`], { folder: home });
    creators.push("--creator-key", `${home}/key`);
  }
  await output(
    previous,
    [
      ...["init", folder.deployment, ...creators, "--creator-limit", "64"],
      ...["--listen", `127.0.0.1:${freePort()}`],
    ],
    { folder: folder.of("ada") },
  );
  const creation = `${folder.deployment}/data/creation.json`;
  const policy = JSON.parse(await Deno.readTextFile(creation));
  policy.max_file_bytes = policy.max_pending_file_bytes = 65_536;
  policy.upload_lifetime_ms = 3_600_000;
  await Deno.writeTextFile(creation, JSON.stringify(policy));
  // A space without a client is parked after a second instead of half a
  // minute, so the check does not wait long for it.
  const spaces = `${folder.deployment}/data/spaces`;
  await Deno.mkdir(spaces, { recursive: true });
  await Deno.writeTextFile(
    `${spaces}/parking.json`,
    JSON.stringify({ idle_ms: 1000, sweep_ms: SWEEP_MS }),
  );
}

/**
 * Starts `server` on `folder` for as long as `act` takes, and adds what the
 * server logs to `log`.
 */
async function serve(
  server: Binary,
  folder: Folder,
  name: string,
  log: Line[],
  act: (run: Run) => Promise<void>,
): Promise<void> {
  const run = await Run.start(server, folder, name);
  try {
    await act(run);
  } finally {
    await run[Symbol.asyncDispose]();
    for (const line of run.server.log) log.push(line);
  }
}

/** A part that the previous server did not write, and why. */
interface Missing extends Item {
  readonly part: Part;
}

/**
 * Lets the previous server write the content. Returns the parts that are
 * complete and adds the others to `missing`.
 */
async function write(
  previous: Binary,
  folder: Folder,
  parts: Part[],
  missing: Missing[],
  log: Line[],
): Promise<Part[]> {
  /** Runs `act` for each of `some` and returns those for which it worked. */
  const each = async (some: Part[], act: (part: Part) => Promise<void>) => {
    const done: Part[] = [];
    for (const part of some) {
      console.log(`  ${clock(Date.now())} ${part.name}`);
      try {
        await act(part);
        done.push(part);
      } catch (error) {
        const value = `${part.name}: ${reason(error)}`;
        const state = queueState(folder);
        missing.push({ part, value, expected: "written", state });
      }
    }
    return done;
  };
  let written: Part[] = [];
  await serve(previous, folder, "write", log, async (run) => {
    written = await each(parts, async (part) => {
      await part.write(run);
      for (const page of part.pages) {
        if (page.unfinished) continue;
        page.before = await run.page(page.person, page.instance);
      }
    });
  });
  const stopped = await each(written, (part) => part.stopped(folder));
  let resumed: Part[] = [];
  await serve(previous, folder, "resume", log, async (run) => {
    resumed = await each(stopped, (part) => part.resume(run));
  });
  // Also a part that did not resume puts back what it took from the folder.
  const finished = await each(stopped, (part) => part.finish(folder));
  return finished.filter((part) => resumed.includes(part));
}

/**
 * Records what `act` returns, or why it failed, under a name. Where that is
 * not as expected, it records the queue at that moment, which a later item
 * changes.
 */
function recorder(items: Map<string, Item>, folder: Folder): Check {
  return async (name, act, expected) => {
    // Without the name, a check that runs into the time limit of its workflow
    // step would leave nothing in the log that says where.
    console.log(`  ${clock(Date.now())} ${name}`);
    const value = await act().then(
      (result) => JSON.stringify(result) ?? "nothing",
      (error) => `failed: ${reason(error)}`,
    );
    const wanted = JSON.stringify(expected);
    items.set(name, {
      value,
      expected: wanted,
      ...(value !== wanted && { state: queueState(folder) }),
    });
  };
}

type Pages = Map<Part["pages"][number], ReadonlyMap<string, string>>;

/** Reads every page and records each export that is not as in `wanted`. */
async function reread(
  run: Run,
  parts: Part[],
  wanted: Pages,
  when: string,
  check: Check,
): Promise<void> {
  for (const page of parts.flatMap((part) => part.pages)) {
    const pageBefore = wanted.get(page) ?? page.before;
    if (!pageBefore) continue;
    const before = Object.fromEntries(pageBefore);
    await check(
      `${page.name} ${when}`,
      async () => {
        const shown = await run.page(page.person, page.instance);
        // Only what differs, so that the report shows it.
        return Object.fromEntries(
          [...new Set([...shown.keys(), ...Object.keys(before)])]
            .filter((name) => shown.get(name) !== before[name])
            .map((name) => [name, shown.get(name) ?? "nothing"]),
        );
      },
      {},
    );
  }
}

/** Starts `checked` on `folder` twice and uses the content. */
async function use(
  checked: Binary,
  folder: Folder,
  parts: Part[],
  log: Line[],
): Promise<Outcome & { pages: Pages; complete: boolean }> {
  const items = new Map<string, Item>();
  const pages: Pages = new Map();
  const check = recorder(items, folder);
  let complete = true;
  /** Runs a stretch of the check and records whether it came to its end. */
  const whole = (name: string, act: () => Promise<void>) =>
    check(name, async () => {
      try {
        await act();
        return true;
      } catch (error) {
        complete = false;
        throw error;
      }
    }, true);
  const started = (name: string, act: (run: Run) => Promise<void>) =>
    whole(name, () => serve(checked, folder, name, log, act));
  await started("the server starts", async (run) => {
    for (const part of parts) await part.waiting(run, check);
    for (const part of parts) {
      if (!part.unopened) {
        await reread(run, [part], new Map(), "after the start", check);
      }
      await whole(
        `${part.name}: everything was tried`,
        () => part.use(run, check),
      );
    }
    for (const page of parts.flatMap((part) => part.pages)) {
      pages.set(page, await run.page(page.person, page.instance));
    }
  });
  if (pages.size) {
    await started(
      "the server starts again",
      (run) => reread(run, parts, pages, "after the second start", check),
    );
  }
  return { items, log, pages, complete };
}

/** Starts the previous server on what the checked one left. */
async function back(
  previous: Binary,
  folder: Folder,
  parts: Part[],
  pages: Pages,
  log: Line[],
): Promise<Omit<Verdict, "repairs"> & Pick<Outcome, "items">> {
  const failures: string[] = [];
  const notices: string[] = [];
  const items = new Map<string, Item>();
  const when = "with the previous server again";
  try {
    const check = recorder(items, folder);
    await serve(
      previous,
      folder,
      "back",
      log,
      (run) => reread(run, parts, pages, when, check),
    );
  } catch (error) {
    failures.push(`The previous server does not start again: ${reason(error)}`);
  }
  for (const page of pages.keys()) {
    const name = `${page.name} ${when}`;
    const item = items.get(name);
    if (!item || item.value === item.expected) continue;
    const list = page.savedAgain ? notices : failures;
    list.push(`${name}: other than the new server left it: ${item.value}`);
  }
  return { items, failures, notices };
}

/** Prints the lines of the report, also where a workflow run shows them. */
async function report(lines: readonly string[]): Promise<void> {
  const text = lines.join("\n");
  console.log(text);
  const summary = Deno.env.get("GITHUB_STEP_SUMMARY");
  if (summary) await Deno.writeTextFile(summary, `${text}\n`, { append: true });
}

/** Returns a list under a heading, or nothing for an empty list. */
function section(heading: string, entries: readonly string[]): string[] {
  const items = entries.map((entry) => `- ${entry.replaceAll("\n", " ")}`);
  return items.length ? [`### ${heading}`, "", ...items, ""] : [];
}

async function main(args: string[]): Promise<number> {
  const options = parseArgs(args, {
    string: ["previous", "next"],
    boolean: ["keep"],
    default: { previous: "published" },
    unknown: (name) => {
      throw new Error(`Unknown argument ${name}\n${USAGE}`);
    },
  });
  if (!options.next) throw new Error(USAGE);
  const start = Date.now();
  const work = await Deno.makeTempDir({ prefix: "open-previous-deployment-" });
  const progress = (step: string) =>
    console.log(`${((Date.now() - start) / 1000).toFixed(0)} s: ${step}`);
  const logs = new Map<string, Line[]>();
  /** Starts the part of the diagnosis that has the log of `server`. */
  const logOf = (server: string) => {
    const log: Line[] = [];
    logs.set(server, log);
    return log;
  };
  try {
    const previous = await binary(
      options.previous,
      `${work}/previous`,
      REPOSITORY_ROOT,
    );
    const next = await binary(options.next, `${work}/next`, REPOSITORY_ROOT);
    const sources = await patterns(
      previous.commit,
      `${work}/sources`,
      REPOSITORY_ROOT,
    );
    await using service = new Service();
    const missing: Missing[] = [];
    const checked = new Folder(`${work}/checked`);
    const control = new Folder(`${work}/control`, checked.names);

    progress(`${previous.commit} writes the deployment`);
    await prepare(previous, checked);
    const parts = await write(
      previous,
      checked,
      [
        new BetweenSpaces(),
        new Requests(service),
        new Releases(),
        new History(),
        new Files(),
        new Home("ada", true),
        new Home("bob", false),
        ...Repository.all(sources),
        new Quiet(),
      ],
      missing,
      logOf("The previous server, writing"),
    );
    await copy(checked.path, control.path, { preserveTimestamps: true });
    service.holding = false;

    progress(`${previous.commit} goes on with a copy, as the control`);
    const controlLog = logOf("The previous server, as the control");
    const before = await use(previous, control, parts, controlLog);
    progress(`${next.commit} goes on with the deployment`);
    const after = await use(next, checked, parts, logOf("The new server"));
    progress(`${previous.commit} opens it again`);
    const lastLog = logOf("The previous server, on what the new one left");
    const again = await back(previous, checked, parts, after.pages, lastLog);
    progress("done");

    const { failures, notices, repairs } = compare(before, after);
    for (const failure of again.failures) failures.push(failure);
    // A check that leaves out content of its own has not passed, and neither
    // has one whose control broke off: it cannot tell what worked before.
    const incomplete = !before.complete ||
      missing.some(({ part }) => !part.borrowed);
    const verdict = failures.length ? "cannot" : "can";
    const unwritten = new Map(missing.map((item) => [item.part.name, item]));
    await report([
      `## ${incomplete ? "Checked only in part: " : ""}${next.commit} ` +
      `${verdict} go on with a deployment of ${previous.commit}`,
      "",
      ...section("What no longer works", failures),
      ...section(
        "Not checked, because the previous server did not write it",
        missing.map(({ value }) => value),
      ),
      ...section("What does not work with the previous server either", notices),
      ...section("What works with the new server only", repairs),
      ...section(
        "Saved again, and different with the previous server",
        again.notices,
      ),
      "### Every item",
      "",
      ...table(before, after, again.items),
      "",
      ...(failures.length || incomplete
        ? [
          "### Logs and the queue of calls between spaces",
          "",
          ...diagnosis(
            new Map([
              ["The previous server, writing", unwritten],
              ["The previous server, as the control", before.items],
              ["The new server", after.items],
              ["The previous server, on what the new one left", again.items],
            ]),
            logs,
          ),
        ]
        : []),
    ]);
    if (failures.length) return 1;
    return incomplete ? 2 : 0;
  } catch (error) {
    await report([
      "## The check on a deployment of the previous cf could not run",
      "",
      reason(error),
      "",
      ...diagnosis(new Map(), logs),
    ]);
    return 2;
  } finally {
    if (options.keep) console.log(`The deployments are in ${work}`);
    else await Deno.remove(work, { recursive: true });
  }
}

if (import.meta.main) {
  try {
    Deno.exitCode = await main(Deno.args);
  } catch (error) {
    console.error(reason(error));
    Deno.exitCode = 2;
  }
}
