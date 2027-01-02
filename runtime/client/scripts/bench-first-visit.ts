/**
 * Times what a new person waits for on their first visit: opening the site in an
 * empty browser, getting a Home, making a profile, and creating a first room in
 * FabriChat. The apps run in the published web page, on a new local server.
 */

import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import type { Browser, Page } from "playwright-core";
import { z } from "zod";

import { chrome, packagedAssets, run } from "../integration/browser.ts";
import { parseAddressStrict } from "../src/address/mod.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  connection,
  explained,
  serve,
  Tab,
  type Target,
  type Timed,
  urlOf,
  type Version,
} from "./bench-apps.ts";
import { arm, calibrate, network, transport } from "./bench-chrome.ts";
import { admit } from "./bench-pages-visitors.ts";
import type { Cf } from "./bench-pages.ts";
import { output } from "./bench-patterns.ts";
import { formatTable, summarize } from "./bench-stats.ts";
import { buildRelease } from "./bench-workloads.ts";

const usage = `deno task bench-first-visit [--iterations 7] [--assets DIR]
  [--output FILE]

Starts a new local server and visits it in Chrome as a new person, each time with
an empty browser, at a round trip of 28 ms and 15 Mbit/s. The person makes an
identity, a profile and a first FabriChat room in the web shell. One visit is
discarded first.
--assets reuses the shell's packaged files. CF_RELEASE_DIR reuses release builds.
--output writes the times as JSON.`;

/** Names the steps' data. Change it when a step does something else. */
export const visitData = "first-visit-2026-12-30";

/** The timed steps of a visit, in order. */
export const visitSteps = [
  "open",
  "home",
  "profile",
  "name",
  "room",
  "enter",
] as const;

/**
 * What each step of one or more visits took. The bytes of `open` are those of the
 * site's files, and the others are those of the page's socket.
 */
export type VisitTimes = Record<typeof visitSteps[number], Timed[]>;

/** A server directory that no visit has changed. */
export interface PreparedVisit {
  version: Version;

  /** The directory of the server. Each run uses a copy of it. */
  home: string;

  /** The path of the room whose pattern each new room is made from. */
  room: string;

  /** The numbers of the room's inputs that FabriChat's list of rooms fills in. */
  inputs: { titleInput: number; directInput: number };
}

const savedSchema = z.object({ lineage: z.string(), lock: z.string() });

/** Returns the `cf` of the person whose key is in `file`. */
const client = (binary: string, local: string, file: string): Cf => (...args) =>
  output(binary, [
    ...["--server", "ws://" + local, "--key", file],
    ...["--journal-dir", file + ".journal", ...args],
  ]);

/** Writes the key that a recovery phrase stands for to `file`. */
async function restoreKey(binary: string, file: string, phrase: string) {
  const child = new Deno.Command(binary, {
    args: ["keygen", file, "--from-recovery-phrase"],
    stdin: "piped",
    stdout: "null",
  }).spawn();
  const writer = child.stdin.getWriter();
  await writer.write(new TextEncoder().encode(phrase));
  await writer.close();
  if (!(await child.status).success) throw new Error("cf keygen failed");
}

/** Installs a FabriChat pattern in a new space of the person. */
async function installPattern(
  cf: Cf,
  patterns: string,
  entry: string,
  bindings: unknown,
) {
  const { address } = z.object({ address: z.string() })
    .parse(JSON.parse(await cf("create")));
  const root = join(patterns, "system");
  const { lineage, lock } = savedSchema.parse(JSON.parse(
    await cf(
      ...["save", address, join(root, "fabrichat", entry)],
      ...["--root", root, "--first"],
    ),
  ));
  const { instance } = z.object({ instance: z.string() }).parse(JSON.parse(
    await cf(
      ...["instantiate", address, lineage],
      ...["--bindings", JSON.stringify(bindings)],
    ),
  ));
  return { address, instance, lineage, lock };
}

/** Returns the number of an input of FabriChat, given the lock of its pattern. */
function inputNumber(lock: string, name: string): number {
  const { exports: { active } } = z.object({
    exports: z.object({ active: z.record(z.string(), z.number()) }),
  }).parse(JSON.parse(lock));
  const found = Object.entries(active).find(([key]) =>
    key.startsWith("input:entry#") && key.endsWith("." + name)
  );
  if (!found) throw new Error("FabriChat has no input " + name);
  return found[1];
}

/** Makes a server with a public room, whose pattern new rooms are made from. */
export async function prepareVisit(
  version: Version,
  temp: string,
): Promise<PreparedVisit> {
  const { binary, patterns } = version;
  const dir = await Deno.makeTempDir({ dir: temp, prefix: "visit-" });
  const file = join(dir, "team.key");
  await output(binary, ["keygen", file]);
  const home = join(dir, "server");
  const { deployment } = z.object({ deployment: z.string() }).parse(JSON.parse(
    await output(binary, [
      ...["init", home, "--listen", "127.0.0.1:0", "--creator-key", file],
      // A visit makes a Home, a profile, a list of rooms and a room.
      ...["--any-creator-limit", "8"],
    ]),
  ));
  let room: PreparedVisit["room"] | undefined;
  let inputs: PreparedVisit["inputs"] | undefined;
  await serve(version, home, async (local) => {
    const cf = client(binary, local, file);
    const { address, instance, lineage, lock } = await installPattern(
      cf,
      patterns,
      "main.tsx",
      { attachments: [] },
    );
    await cf("publish", address, lineage, "--audience", "everyone");
    const { space, entity } = parseAddressStrict(instance);
    if (!space || entity?.kind !== "row") {
      throw new Error("Unexpected address " + instance);
    }
    // A new person can make a room only from one that they can open.
    await admit(
      {
        url: "http://" + local,
        identity: deployment,
        space: parseDid(space)!.toHex(),
        instance: entity.id.toHex(),
      },
      new SigningKey(await Deno.readFile(file)),
      ["everyone"],
    );
    room = new URL(instance).pathname;
    inputs = {
      titleInput: inputNumber(lock, "firstTitle"),
      directInput: inputNumber(lock, "direct"),
    };
  });
  return { version, home, room: room!, inputs: inputs! };
}

/** Runs in the page, and returns the bytes of all files that it downloaded. */
function downloaded() {
  return [
    ...performance.getEntriesByType("navigation"),
    ...performance.getEntriesByType("resource"),
  ].reduce(
    (sum, entry) => sum + (entry as PerformanceResourceTiming).transferSize,
    0,
  );
}

/** Adds up the waits of a step with several clicks. */
const total = (waits: Timed[]): Timed => ({
  ms: waits.reduce((sum, { ms }) => sum + ms, 0),
  bytes: waits.reduce((sum, { bytes }) => sum + bytes, 0),
});

const createSpace: Target = { selector: "dialog button", expected: "Confirm" };

/** Visits the server once as a new person. `n` names what the person makes. */
async function visit(
  { version: { binary, patterns }, room, inputs }: PreparedVisit,
  tab: Tab,
  local: string,
  key: string,
  n: number,
): Promise<Record<keyof VisitTimes, Timed>> {
  const { page } = tab;
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const confirm = () => button("Confirm").click();
  const propose = () => page.locator("cf-space-act button").click();

  await page.addInitScript(arm, {
    selector: "dialog button",
    expected: "Create New Identity",
  });
  const { ms } = await tab.navigate(() => page.goto("http://" + local));
  // Saving the recovery phrase takes a person longer than the rest of the
  // download.
  await page.waitForLoadState("networkidle");
  const open = { ms, bytes: await page.evaluate(downloaded) };
  await button("Create New Identity").click();
  const phrase = await page.locator("dialog .words").innerText();
  await page.getByLabel("I've saved my recovery phrase").check();
  const home = await tab.press(
    () => button("Create identity & sign in").click(),
    { selector: 'cf-tab[value="profile"]' },
  );

  const name = "Person " + n;
  await page.locator('cf-tab[value="profile"]').click();
  await tab.settled();
  await tab.quiet();
  const profile = total([
    await tab.press(propose, createSpace),
    await tab.press(confirm, {
      selector: 'cf-input[aria-label="Profile name"]',
    }),
  ]);
  await page.locator('cf-input[aria-label="Profile name"] input').fill(name);
  await tab.settled();
  await tab.quiet();
  const named = await tab.press(
    () => button("Save name").click(),
    { selector: "#home-profile-summary strong", expected: name },
  );

  // The page offers nobody a list of rooms, so `cf` installs the person's.
  await restoreKey(binary, key, phrase);
  const list = await installPattern(
    client(binary, local, key),
    patterns,
    "manager.tsx",
    { ...inputs, root: `cf://${local}${room}` },
  );
  await page.goto(urlOf(local, new URL(list.instance).pathname));
  const title = "Room " + n;
  await page.locator('cf-input[aria-label="New group"] input').fill(title);
  await tab.settled();
  await tab.quiet();
  const waits = [
    await tab.press(() => button("Prepare group").click(), {
      selector: "cf-space-act",
    }),
    // The link to the room, or the dialog of a version that asks first. The
    // person's list has no other link.
    await tab.press(propose, { selector: "dialog button, main section a" }),
  ];
  if (await button("Confirm").isVisible()) {
    waits.push(
      await tab.press(confirm, {
        selector: "a",
        expected: "Open conversation",
      }),
    );
  }
  const created = total(waits);
  await page.addInitScript(arm, { selector: "footer cf-textarea" });
  const link = page.getByRole("link", { name: "Open conversation" });
  const manager = page.url();
  const enter = await tab.navigate(async () => {
    await link.click();
    await page.waitForURL((url) => url.href !== manager, {
      waitUntil: "commit",
    });
  });
  await page.getByRole("heading", { name: title, exact: true }).waitFor();
  return { open, home, profile, name: named, room: created, enter };
}

/** Times visits to a copy of a prepared server. One visit is discarded. */
export async function timeVisits(
  prepared: PreparedVisit,
  iterations: number,
): Promise<VisitTimes> {
  const times = Object.fromEntries(
    visitSteps.map((step) => [step, [] as Timed[]]),
  ) as VisitTimes;
  const temp = await Deno.makeTempDir({ prefix: "bench-first-visit-" });
  const copy = join(temp, "server");
  try {
    await run("cp", [
      Deno.build.os === "darwin" ? "-cR" : "-R",
      prepared.home,
      copy,
    ]);
    await chrome(async (first: Page) => {
      const browser: Browser = first.context().browser()!;
      const net = await calibrate(
        browser,
        0,
        connection.rtt,
        connection.mbps,
        true,
      );
      await serve(
        prepared.version,
        copy,
        (local) =>
          explained(browser, async () => {
            for (let n = 0; n <= iterations; n++) {
              // A new context has no stored data and no cached files.
              const page = await browser.newPage();
              await network(page, net.rtt, net.mbps);
              await page.addInitScript(transport, {
                rtt: net.delay,
                mbps: net.mbps,
              });
              const samples = await visit(
                prepared,
                new Tab(page),
                local,
                join(temp, `person-${n}.key`),
                n,
              );
              await page.context().close();
              if (!n) continue;
              for (const step of visitSteps) times[step].push(samples[step]);
            }
            console.error("Timed the first visits");
          }),
      );
    }, ["--disable-features=AlignWakeUps"]);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
  return times;
}

async function main() {
  const flags = parseArgs(Deno.args, {
    string: ["iterations", "assets", "output"],
    boolean: ["help"],
    default: { iterations: "7" },
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) return console.log(usage);
  const iterations = Number(flags.iterations);
  if (!Number.isSafeInteger(iterations) || iterations < 1) {
    throw new Error(usage);
  }
  const { binaries: { cf: binary } } = await buildRelease(
    false,
    false,
    true,
    false,
  );
  const temp = await Deno.makeTempDir({ prefix: "bench-first-visit-" });
  try {
    const prepared = await prepareVisit({
      binary,
      assets: flags.assets
        ? resolve(flags.assets)
        : await packagedAssets(join(temp, "assets")),
      patterns: fromFileUrl(new URL("../../../patterns", import.meta.url)),
    }, temp);
    const times = await timeVisits(prepared, iterations);
    console.log(formatTable([
      ["Step", "median ms", "lowest", "highest", "bytes"],
      ...visitSteps.map((step) => {
        const ms = times[step].map((s) => s.ms).toSorted((a, b) => a - b);
        return [
          step,
          ...[summarize(ms).medianMs, ms[0], ms[ms.length - 1]]
            .map((value) => value.toFixed(1)),
          String(summarize(times[step].map((s) => s.bytes)).medianMs),
        ];
      }),
    ]));
    if (flags.output) {
      await Deno.writeTextFile(
        flags.output,
        JSON.stringify({ data: visitData, connection, iterations, times }) +
          "\n",
      );
    }
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
