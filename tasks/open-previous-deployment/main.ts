/**
 * Checks that a new `cf` can go on with a deployment that the previously
 * published one wrote. `docs/development/open-previous-deployment.md` says
 * what the deployment contains and how the result is judged.
 */

import { parseArgs } from "@std/cli/parse-args";
import { copy } from "@std/fs/copy";
import { fromFileUrl } from "@std/path/from-file-url";

import { binary, patterns } from "./binaries.ts";
import { type Binary, output } from "./cf.ts";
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
import { compare, type Item, type Outcome, type Verdict } from "./report.ts";
import { Folder, PEOPLE, reason, Run } from "./run.ts";
import { Service } from "./service.ts";
import { SWEEP_MS } from "./stores.ts";

const REPOSITORY_ROOT = fromFileUrl(new URL("../../", import.meta.url));
const USAGE = `Usage: deno task open-previous-deployment \
[--previous BINARY] --next BINARY [--keep]

BINARY is the path of a cf, or a commit whose publication succeeded.
--previous defaults to the last successful publication. --keep leaves the
deployments in place and prints where they are.`;

/** Returns a port of the loopback address that nothing listens on. */
function freePort(): number {
  using listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  return listener.addr.port;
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

/** A part that the previous server did not write, and why. */
interface Missing {
  readonly part: Part;
  readonly text: string;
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
): Promise<Part[]> {
  let complete = parts;
  const each = async (act: (part: Part) => Promise<void>) => {
    const done: Part[] = [];
    for (const part of complete) {
      try {
        await act(part);
        done.push(part);
      } catch (error) {
        missing.push({ part, text: `${part.name}: ${reason(error)}` });
      }
    }
    complete = done;
  };
  {
    await using run = await Run.start(previous, folder, "write");
    await each(async (part) => {
      await part.write(run);
      for (const page of part.pages) {
        if (page.unfinished) continue;
        page.before = await run.page(page.person, page.instance);
      }
    });
  }
  await each((part) => part.stopped(folder));
  {
    await using run = await Run.start(previous, folder, "resume");
    await each((part) => part.resume(run));
  }
  await each((part) => part.finish(folder));
  return complete;
}

/** Records what `act` returns, or why it failed, under a name. */
function recorder(items: Map<string, Item>): Check {
  return async (name, act, expected) => {
    // Without the name, a server that never replies would end the workflow
    // step with nothing in its log that says where.
    console.log(`  ${name}`);
    const value = await act().then(
      (result) => JSON.stringify(result) ?? "nothing",
      (error) => `failed: ${reason(error)}`,
    );
    const wanted = expected === undefined
      ? undefined
      : JSON.stringify(expected);
    items.set(name, { value, expected: wanted });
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
): Promise<Outcome & { pages: Pages; complete: boolean }> {
  const items = new Map<string, Item>();
  const log: string[] = [];
  const pages: Pages = new Map();
  const check = recorder(items);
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
    whole(name, async () => {
      const run = await Run.start(checked, folder, name);
      try {
        await act(run);
      } finally {
        await run[Symbol.asyncDispose]();
        for (const line of run.server.log) log.push(line);
      }
    });
  await started("the server starts", async (run) => {
    for (const part of parts) await part.waiting(run, check);
    for (const part of parts) {
      await reread(run, [part], new Map(), "after the start", check);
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
): Promise<Omit<Verdict, "repairs">> {
  const failures: string[] = [];
  const notices: string[] = [];
  const items = new Map<string, Item>();
  const when = "with the previous server again";
  try {
    await using run = await Run.start(previous, folder, "back");
    await reread(run, parts, pages, when, recorder(items));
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
  return { failures, notices };
}

/** Prints the result, also where a workflow run shows it. */
async function report(
  title: string,
  summary: string,
  lists: Record<string, string[]>,
) {
  const text = [`## ${title}`, "", summary];
  for (const [name, entries] of Object.entries(lists)) {
    if (!entries.length) continue;
    text.push("", `### ${name}`, "");
    for (const entry of entries) text.push(`- ${entry.replaceAll("\n", " ")}`);
  }
  console.log(text.join("\n"));
  const page = Deno.env.get("GITHUB_STEP_SUMMARY");
  if (page) {
    await Deno.writeTextFile(page, text.join("\n") + "\n", { append: true });
  }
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
    const control = new Folder(`${work}/control`);

    progress(`${previous.commit} writes the deployment`);
    await prepare(previous, checked);
    const parts = await write(previous, checked, [
      new BetweenSpaces(),
      new Requests(service),
      new Releases(),
      new History(),
      new Files(),
      new Home("ada", true),
      new Home("bob", false),
      ...Repository.all(sources),
      new Quiet(),
    ], missing);
    await copy(checked.path, control.path, { preserveTimestamps: true });
    service.holding = false;

    progress(`${previous.commit} goes on with a copy, as the control`);
    const before = await use(previous, control, parts);
    progress(`${next.commit} goes on with the deployment`);
    const after = await use(next, checked, parts);
    progress(`${previous.commit} opens it again`);
    const again = await back(previous, checked, parts, after.pages);
    progress("done");

    const { failures, notices, repairs } = compare(before, after);
    for (const failure of again.failures) failures.push(failure);
    // A check that leaves out content of its own has not passed, and neither
    // has one whose control broke off: it cannot tell what worked before.
    const incomplete = !before.complete ||
      missing.some(({ part }) => !part.borrowed);
    const verdict = failures.length ? "cannot" : "can";
    await report(
      `${
        incomplete ? "Checked only in part: " : ""
      }${next.commit} ${verdict} ` +
        `go on with a deployment of ${previous.commit}`,
      `The new server was asked for ${after.items.size} things.`,
      {
        "What no longer works": failures,
        "Not checked, because the previous server did not write it": missing
          .map(({ text }) => text),
        "What does not work with the previous server either": notices,
        "What works with the new server only": repairs,
        "Saved again, and different with the previous server": again.notices,
      },
    );
    if (failures.length) {
      console.log(`\nThe log of the new server:\n${after.log.join("\n")}`);
      return 1;
    }
    return incomplete ? 2 : 0;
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
