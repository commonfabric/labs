/**
 * Times what people wait for in FabriChat, Lunch Poll and Home: opening the app,
 * reloading it, and seeing a change that somebody makes. The apps run in the
 * published web page, on a new local server.
 */

import { delay } from "@std/async/delay";
import { parseArgs } from "@std/cli/parse-args";
import { fromFileUrl, join, resolve } from "@std/path";
import type { Browser, Page } from "playwright-core";
import { z } from "zod";

import {
  chrome,
  packagedAssets,
  run,
  withServer,
} from "../integration/browser.ts";
import { parseAddressStrict, rowPath } from "../src/address/mod.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import { arm, calibrate, network, transport } from "./bench-chrome.ts";
import { admit } from "./bench-pages-visitors.ts";
import { type Cf, instantiate } from "./bench-pages.ts";
import { output } from "./bench-patterns.ts";
import { formatTable, summarize } from "./bench-stats.ts";
import { buildRelease } from "./bench-workloads.ts";

const usage = `deno task bench-apps [--iterations 7] [--assets DIR]
  [--output FILE] [--quick]

Installs FabriChat, Lunch Poll and Home on a new local server, fills them with
generated data, and times them in Chrome through the web shell, at a round trip
of 28 ms and 15 Mbit/s. Two people have each app open. One of them makes the
change that is timed. In Home, which belongs to one person, the second page is
another device of the same person. One round is discarded first.
--assets reuses the shell's packaged files. CF_RELEASE_DIR reuses release builds.
--output writes the times as JSON. --quick checks that the benchmark works, with
40 messages and one round.`;

/** The connection of the live site, as in the Topics benchmark. */
export const connection = { rtt: 28, mbps: 15 };

/** How much data each app holds. */
export const sizes = {
  messages: 1000,
  voters: 10,
  options: 14,
  homeSpaces: 30,
};

/** Names the generated data. Change it with the data or a size. */
export const dataName = "apps-2026-12-28";

/** The timed steps of each app, in order. */
export const steps = ["open", "reload", "author", "other"] as const;

type Step = typeof steps[number];

/** What a page draws when a step is complete. */
export type Target = Parameters<typeof arm>[0];

/** What one step took, and the bytes that it moved over the page's socket. */
export interface Timed {
  ms: number;
  bytes: number;
}

/** The samples of each step, for each app. */
export type AppTimes = Record<AppName, Record<Step, Timed[]>>;

/** Words of the generated messages. */
const words =
  ("the a to we it is of for and on in lunch build page today after " +
    "team server release draft review notes meeting tomorrow question answer " +
    "change message screen button faster slower please thanks maybe later")
    .split(
      " ",
    );

/**
 * The text of a generated message. Most are short, and every twelfth has a few
 * sentences. The number makes each one distinct.
 */
export function messageText(n: number): string {
  const length = n % 12 === 0 ? 60 : 3 + n * 7 % 15;
  const picked = Array.from(
    { length },
    (_, i) => words[(n * 31 + i * i * 17 + i * 5) % words.length],
  );
  return `Message ${n}: ${picked.join(" ")}`;
}

/** Waits for a page, but not forever for one that never shows what it should. */
export async function within<T>(what: string, step: Promise<T>): Promise<T> {
  const failed = Promise.withResolvers<never>();
  const timer = setTimeout(
    () => failed.reject(new Error(`Nothing after a minute: ${what}`)),
    60_000,
  );
  try {
    return await Promise.race([step, failed.promise]);
  } finally {
    clearTimeout(timer);
  }
}

/** A person's or a device's page. */
export class Tab {
  readonly #page: Page;

  /** The bytes of each socket that the page has opened, in order. */
  readonly #sockets: { bytes: number }[] = [];

  /** When the last socket message was sent or received. */
  #last = 0;

  constructor(page: Page) {
    this.#page = page;
    page.on("websocket", (socket) => {
      const counted = { bytes: 0 };
      this.#sockets.push(counted);
      const count = ({ payload }: { payload: string | Uint8Array }) => {
        counted.bytes += payload.length;
        this.#last = performance.now();
      };
      socket.on("framesent", count);
      socket.on("framereceived", count);
    });
  }

  get page() {
    return this.#page;
  }

  /** The bytes of the socket messages so far, in both directions. */
  get bytes() {
    return this.#bytesFrom(0);
  }

  /** The bytes of the sockets that were opened after the first `count`. */
  #bytesFrom(count: number) {
    return this.#sockets.slice(count)
      .reduce((sum, { bytes }) => sum + bytes, 0);
  }

  /**
   * Waits until the page's sockets have been quiet for a second. A page goes on
   * loading in the background after it has drawn what a person waits for.
   *
   * The server sends a page's access policy again when it has changed, and the
   * policy contains the time in whole seconds. After this wait, the answer to the
   * next action always has a later time than the last message, so it always
   * contains the policy.
   */
  async quiet() {
    const from = performance.now();
    const left = () => Math.max(from, this.#last) + 1000 - performance.now();
    for (let ms = left(); ms > 0; ms = left()) {
      if (performance.now() - from > 60_000) {
        throw new Error("The page's sockets were not quiet for a minute");
      }
      await delay(ms);
    }
  }

  /** Signs in with a key file at the server's front page. */
  async signIn(origin: string, file: string) {
    await this.#page.goto(origin);
    const input = this.#page.getByLabel("Identity key file");
    await input.setInputFiles(file);
    await input.waitFor({ state: "detached" });
    // The page stores the device's identity before it draws the navigation.
    await this.#page.locator(".row-shell > nav").waitFor();
    await this.settled();
  }

  /** Waits until the page has shown everything that it received. */
  async settled() {
    await this.#page.waitForFunction(() => "commonfabric" in globalThis);
    await within(
      "settling",
      this.#page.evaluate(() =>
        (globalThis as typeof globalThis & {
          commonfabric: { viewSettled(): Promise<void> };
        }).commonfabric.viewSettled()
      ),
    );
  }

  /** Returns when the armed target was drawn, on the system's clock. */
  painted() {
    return within(
      "the expected change",
      this.#page.evaluate(() => document.rowBench.paint),
    );
  }

  /**
   * Navigates, and times it until the armed target is drawn. The bytes are those
   * of the new page's sockets until they are quiet.
   */
  async navigate(act: () => Promise<unknown>): Promise<Timed> {
    const before = this.#sockets.length;
    await act();
    const ms = await within(
      "the opened page",
      this.#page.evaluate(async () =>
        await document.rowBench.paint - performance.timeOrigin
      ),
    );
    await this.quiet();
    return { ms, bytes: this.#bytesFrom(before) };
  }

  /**
   * Clicks a control, and times the page until it draws `target`. The bytes are
   * those of all messages until the page's sockets are quiet.
   */
  async press(act: () => Promise<unknown>, target: Target): Promise<Timed> {
    await this.#page.evaluate(arm, { ...target, event: "click" });
    const before = this.bytes;
    await act();
    const ms = await this.painted() -
      await this.#page.evaluate(() => document.rowBench.start);
    await this.settled();
    await this.quiet();
    return { ms, bytes: this.bytes - before };
  }
}

/** A change that a person makes on a page. */
interface Write {
  /** What both pages show when the change has arrived. */
  target: Target;

  /** The event of the page that starts the clock. */
  event: string;

  act: () => Promise<unknown>;

  /** Takes the change back, so that each round starts from the same data. */
  undo?: () => Promise<unknown>;

  /** What both pages show once the change is taken back. */
  undone?: Target;
}

/** Who has an app open. */
interface Installed {
  /** The address of the app, without the host. */
  path: string;

  /** Whether the second page belongs to the same person. */
  personal: boolean;
}

/** The server of one version, and what the benchmark installs on it. */
interface Setup {
  /** The `cf` of the apps' owner, and then of everybody else. */
  cfs: Cf[];

  /** The DID of the owner. */
  me: string;

  /** The directory of the version's patterns. */
  patterns: string;

  /** Lets everybody else write to the space of an instance. */
  admitOthers: (instance: string) => Promise<void>;

  /** The addresses of each person's Home. */
  homes: string[];
}

interface App {
  title: string;

  /** What the timed change is called. */
  write: string;

  /** Installs the app, with the data that does not need a browser. */
  install: (setup: Setup) => Promise<Installed>;

  /** Adds the data that a person can only add in the page. */
  fill?: (tabs: Tab[], messages: number) => Promise<void>;

  /** What the page shows once it has opened. */
  shown: (messages: number) => Target;

  /** Gets the page ready for the change of round `n`. */
  change: (author: Tab, n: number) => Promise<Write>;
}

/** Types the label of a new space in Home, and returns its field. */
async function typeLabel(tab: Tab, label: string) {
  const input = tab.page.locator('cf-input[aria-label="Space label"] input');
  await input.fill(label);
  // Enter adds the label that the page holds, not the text of the field.
  await tab.settled();
  return input;
}

const row = (label: string): Target => ({
  selector: 'cf-tab-panel[value="spaces"] div > span',
  expected: label + " · Local label",
});

/** Types a message in FabriChat, and returns the button that sends it. */
export async function compose({ page }: Tab, text: string) {
  await page.locator("footer cf-textarea textarea").fill(text);
  return page.getByRole("button", { name: "Send", exact: true });
}

const firstOption = "Restaurant 1";

/** The apps that are timed. */
export const apps = {
  fabrichat: {
    title: "FabriChat",
    write: "message",
    async install({ cfs, me, patterns, admitOthers }) {
      const instance = await instantiate(cfs[0], me, patterns, {
        root: "system",
        entry: "system/fabrichat/main.tsx",
        bindings: { attachments: [] },
      });
      await admitOthers(instance);
      return { path: new URL(instance).pathname, personal: false };
    },
    async fill(tabs, messages) {
      for (let n = 1; n <= messages; n++) {
        const tab = tabs[n % tabs.length];
        const text = messageText(n);
        const send = await compose(tab, text);
        await tab.settled();
        await tab.page.evaluate(arm, { selector: "article", expected: text });
        await send.click();
        await tab.painted();
        await tab.settled();
      }
    },
    shown: (messages) => ({
      selector: "article",
      expected: messageText(messages),
    }),
    async change(author, n) {
      const text = `Measured ${n}: ${messageText(7)}`;
      const send = await compose(author, text);
      return {
        target: { selector: "article", expected: text },
        event: "click",
        act: () => send.click(),
      };
    },
  },
  lunchPoll: {
    title: "Lunch Poll",
    write: "vote",
    async install({ cfs, me, patterns, admitOthers }) {
      const instance = await instantiate(cfs[0], me, patterns, {
        entry: "apps/lunch-poll/main.tsx",
      });
      await admitOthers(instance);
      const voters = cfs.slice(0, sizes.voters);
      for (const [i, cf] of voters.entries()) {
        await cf(
          "call",
          instance + "/join",
          JSON.stringify({ name: "Voter " + (i + 1) }),
        );
      }
      for (let n = 1; n <= sizes.options; n++) {
        await cfs[0](
          "call",
          instance + "/addOption",
          JSON.stringify({ detail: { value: "Restaurant " + n } }),
        );
      }
      const { edits } = z.object({
        edits: z.array(z.object({
          fields: z.record(z.string(), z.json()).optional(),
        })),
      }).parse(
        JSON.parse(await cfs[0]("read", instance + "/options", "--named")),
      );
      const options = z.array(z.string()).parse(
        edits.find(({ fields }) => fields)?.fields?.options,
      );
      const colors = ["green", "yellow", "red"];
      await Promise.all(voters.map(async (cf, i) => {
        for (const [k, option] of options.entries()) {
          // The timed vote turns a yellow one of the first person green.
          const color = i + k === 0 ? "yellow" : colors[(i + k) % 3];
          await cf(
            "call",
            instance + "/cast",
            JSON.stringify({ option, color }),
          );
        }
      }));
      return { path: new URL(instance).pathname, personal: false };
    },
    shown: () => ({ selector: "ol li", expected: firstOption + ": 3 green" }),
    change({ page }) {
      const vote = (color: string) => () =>
        page.locator("article").filter({
          has: page.getByRole("heading", { name: firstOption, exact: true }),
        }).getByRole("button", { name: color, exact: true }).click();
      return Promise.resolve({
        target: { selector: "ol li", expected: firstOption + ": 4 green" },
        event: "click",
        act: vote("green"),
        undo: vote("yellow"),
        undone: { selector: "ol li", expected: firstOption + ": 3 green" },
      });
    },
  },
  home: {
    title: "Home",
    write: "new space label",
    install({ homes }) {
      return Promise.resolve({
        path: new URL(homes[0]).pathname,
        personal: true,
      });
    },
    async fill([tab]) {
      for (let n = 1; n <= sizes.homeSpaces; n++) {
        const input = await typeLabel(tab, "Garden " + n);
        await tab.page.evaluate(arm, row("Garden " + n));
        await input.press("Enter");
        await tab.painted();
        await tab.settled();
      }
    },
    shown: () => row("Garden " + sizes.homeSpaces),
    async change(author, n) {
      const label = "Measured " + n;
      const input = await typeLabel(author, label);
      return {
        target: row(label),
        event: "keydown",
        act: () => input.press("Enter"),
        undo: () =>
          author.page.getByRole("button", { name: "Remove space", exact: true })
            .last().click(),
      };
    },
  },
} satisfies Record<string, App>;

export type AppName = keyof typeof apps;

const appList = Object.entries(apps) as [AppName, App][];

/** The programs and files of the version that is timed. */
export interface Version {
  /** Its `cf` program. */
  binary: string;

  /** The packaged files of its web shell. */
  assets: string;

  /** The directory of its patterns. */
  patterns: string;
}

/** A server directory with the filled apps. Each run uses a copy of it. */
export interface Prepared {
  version: Version;

  /** The directory of the server, which no run changes. */
  home: string;

  /** The DID of the deployment. */
  deployment: string;

  /** The key files of the voters. The first two people fill the apps. */
  files: string[];

  /** The key file of a person who can create a Home and is in no app yet. */
  watcher: string;

  installed: Record<AppName, Installed>;

  /** How many messages FabriChat holds. */
  messages: number;
}

/** Returns the URL of an address, given its path, on the server at `local`. */
export const urlOf = (local: string, path: string) =>
  `http://${local}` + rowPath("cf://" + local + path, false, local);

/**
 * Runs `step`. When it fails, prints what each open page showed. The server has
 * to run around this call: a page without its server shows a lost connection.
 */
export async function explained(browser: Browser, step: () => Promise<void>) {
  try {
    await step();
  } catch (error) {
    // The error of a wait does not say what the page showed instead.
    for (const page of browser.contexts().flatMap((c) => c.pages())) {
      const body = page.locator("body");
      console.error(
        page.url(),
        await body.ariaSnapshot({ timeout: 1000 }).catch(String),
      );
    }
    throw error;
  }
}

/** Makes a profile in the person's Home. FabriChat takes the name from it. */
export async function makeProfile(tab: Tab, home: string, name: string) {
  const { page } = tab;
  await page.goto(home);
  // The tab, not the shell's own button for the profile.
  await page.locator('cf-tab[value="profile"]').click();
  await page.locator("#profile-picker cf-space-act button").click();
  await page.getByRole("dialog").getByRole("button", {
    name: "Confirm",
    exact: true,
  }).click();
  await page.locator('cf-input[aria-label="Profile name"] input').fill(name);
  await tab.settled();
  await page.getByRole("button", { name: "Save name", exact: true }).click();
  await page.locator("#home-profile-summary").getByText(name, { exact: true })
    .first().waitFor();
  await page.locator('cf-tab[value="spaces"]').click();
  await tab.settled();
}

/** Starts a version's server on `home`. */
export const serve = (
  { binary, assets }: Version,
  home: string,
  visit: (local: string) => Promise<void>,
) =>
  withServer(binary, ["serve", home, "--assets", assets], visit, {
    // One person saves several patterns at once.
    CF_COMPILE_PER_MINUTE: "1000",
  });

/** Installs and fills the apps of a version in a new directory under `temp`. */
export async function prepareApps(
  version: Version,
  temp: string,
  messages = sizes.messages,
): Promise<Prepared> {
  const { binary, patterns } = version;
  const dir = await Deno.makeTempDir({ dir: temp, prefix: "apps-" });
  const files: string[] = [];
  for (let i = 0; i < sizes.voters; i++) {
    const file = join(dir, `person-${i}.key`);
    await output(binary, ["keygen", file]);
    files.push(file);
  }
  const keys = await Promise.all(
    files.map(async (file) => new SigningKey(await Deno.readFile(file))),
  );
  const watcher = join(dir, "watcher.key");
  await output(binary, ["keygen", watcher]);
  const home = join(dir, "server");
  const { deployment } = z.object({ deployment: z.string() }).parse(
    JSON.parse(
      await output(binary, [
        ...["init", home, "--listen", "127.0.0.1:0"],
        ...[...files, watcher].flatMap((file) => ["--creator-key", file]),
        ...["--creator-limit", "10"],
      ]),
    ),
  );
  const installed: Partial<Record<AppName, Installed>> = {};
  await serve(version, home, async (local) => {
    const cfs = files.map((file): Cf => (...args) =>
      output(binary, [
        ...["--server", "ws://" + local, "--key", file],
        ...["--journal-dir", file + ".journal", ...args],
      ])
    );
    const homes: string[] = [];
    for (const cf of cfs.slice(0, 2)) {
      const { instance } = z.object({ instance: z.string() })
        .parse(JSON.parse(await cf("home", "setup")));
      homes.push(instance);
    }
    const setup: Setup = {
      cfs,
      me: keys[0].did,
      patterns,
      homes,
      async admitOthers(instance) {
        const { space, entity } = parseAddressStrict(instance);
        if (!space || entity?.kind !== "row") {
          throw new Error("Unexpected address " + instance);
        }
        const target = {
          url: "http://" + local,
          identity: deployment,
          space: parseDid(space)!.toHex(),
          instance: entity.id.toHex(),
        };
        await admit(target, keys[0], keys.slice(1));
      },
    };
    for (const [name, app] of appList) {
      installed[name] = await app.install(setup);
      console.error("Installed " + app.title);
    }
    await chrome(async (page) => {
      const browser = page.context().browser()!;
      await explained(browser, async () => {
        const signedIn = async (i: number) => {
          const tab = new Tab(await browser.newPage());
          await tab.signIn("http://" + local, files[i]);
          return tab;
        };
        await Promise.all([0, 1].map(async (i) => {
          const tab = await signedIn(i);
          await makeProfile(
            tab,
            urlOf(local, new URL(homes[i]).pathname),
            "Person " + (i + 1),
          );
        }));
        // Each app has tabs of its own, so that all fill at the same time.
        await Promise.all(appList.map(async ([name, app]) => {
          if (!app.fill) return;
          const { path, personal } = installed[name]!;
          const tabs = await Promise.all(
            (personal ? [0] : [0, 1]).map(signedIn),
          );
          for (const { page } of tabs) await page.goto(urlOf(local, path));
          for (const tab of tabs) await tab.settled();
          const begun = performance.now();
          await app.fill(tabs, messages);
          const seconds = Math.round((performance.now() - begun) / 1000);
          console.error(`Filled ${app.title} in ${seconds} s`);
        }));
      });
    });
  });
  return {
    version,
    home,
    deployment,
    files,
    watcher,
    messages,
    installed: installed as Record<AppName, Installed>,
  };
}

/**
 * Times one round of an app: a first visit, a reload, and a change. `added` is
 * what the change leaves on the page when it is not taken back.
 */
async function round(
  app: App,
  author: Tab,
  other: Tab,
  url: string,
  n: number,
): Promise<{ samples: Record<Step, Timed>; added?: Target }> {
  const open = await author.navigate(() => author.page.goto(url));
  await author.settled();
  const reload = await author.navigate(() => author.page.reload());
  await author.settled();
  const { target, event, act, undo, undone } = await app.change(author, n);
  await Promise.all([author.settled(), other.settled()]);
  await Promise.all([author.quiet(), other.quiet()]);
  await author.page.evaluate(arm, { ...target, event });
  await other.page.evaluate(arm, target);
  const before = [author.bytes, other.bytes];
  await act();
  const [start, ...shown] = await Promise.all([
    author.painted().then(() =>
      author.page.evaluate(() => document.rowBench.start)
    ),
    author.painted(),
    other.painted(),
  ]);
  await Promise.all([author.settled(), other.settled()]);
  await Promise.all([author.quiet(), other.quiet()]);
  const [mine, theirs] = shown.map((at, i) => ({
    ms: at - start,
    bytes: [author, other][i].bytes - before[i],
  }));
  if (undo) {
    if (undone) {
      for (const tab of [author, other]) {
        await tab.page.evaluate(arm, undone);
      }
    }
    await undo();
    if (undone) await Promise.all([author.painted(), other.painted()]);
    await Promise.all([author.settled(), other.settled()]);
  }
  return {
    samples: { open, reload, author: mine, other: theirs },
    ...(!undo && { added: target }),
  };
}

/** Times the apps on a copy of a prepared server. One round is discarded. */
export async function timeApps(
  { version, home, files, installed, messages }: Prepared,
  iterations: number,
): Promise<AppTimes> {
  const times = Object.fromEntries(
    appList.map(([name]) => [
      name,
      Object.fromEntries(steps.map((step) => [step, [] as Timed[]])),
    ]),
  ) as AppTimes;
  const temp = await Deno.makeTempDir({ prefix: "bench-apps-" });
  const copy = join(temp, "server");
  try {
    await run("cp", [Deno.build.os === "darwin" ? "-cR" : "-R", home, copy]);
    await chrome(async (page) => {
      const browser: Browser = page.context().browser()!;
      const net = await calibrate(
        browser,
        0,
        connection.rtt,
        connection.mbps,
      );
      const visit = async (local: string, file: string, shown: Target) => {
        const tab = new Tab(await browser.newPage());
        await network(tab.page, net.rtt);
        await tab.page.addInitScript(transport, {
          rtt: net.delay,
          mbps: net.mbps,
        });
        await tab.signIn("http://" + local, file);
        await tab.page.addInitScript(arm, shown);
        return tab;
      };
      await serve(version, copy, (local) =>
        explained(browser, async () => {
          for (const [name, app] of appList) {
            const { path, personal } = installed[name];
            const url = urlOf(local, path);
            let shown = app.shown(messages);
            const other = await visit(local, files[personal ? 0 : 1], shown);
            await other.navigate(() => other.page.goto(url));
            for (let n = 0; n <= iterations; n++) {
              // Each round is the first visit of a signed-in device to the app.
              const author = await visit(local, files[0], shown);
              const { samples, added } = await round(
                app,
                author,
                other,
                url,
                n,
              );
              // The next visit is complete when it shows the newest data.
              shown = added ?? shown;
              await author.page.context().close();
              if (!n) continue;
              for (const step of steps) times[name][step].push(samples[step]);
            }
            await other.page.context().close();
            console.error("Timed " + app.title);
          }
        }));
    }, ["--disable-features=AlignWakeUps"]);
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
  return times;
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
  const temp = await Deno.makeTempDir({ prefix: "bench-apps-" });
  try {
    const prepared = await prepareApps(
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
    const times = await timeApps(prepared, iterations);
    const lines = [["App and step", "median ms", "lowest", "highest", "bytes"]];
    for (const [name, { title }] of appList) {
      for (const step of steps) {
        const samples = times[name][step];
        const ms = samples.map((s) => s.ms).toSorted((a, b) => a - b);
        lines.push([
          `${title}: ${step}`,
          ...[summarize(ms).medianMs, ms[0], ms[ms.length - 1]]
            .map((value) => value.toFixed(1)),
          String(summarize(samples.map((s) => s.bytes)).medianMs),
        ]);
      }
    }
    console.log(formatTable(lines));
    if (flags.output) {
      await Deno.writeTextFile(
        flags.output,
        JSON.stringify({ data: dataName, connection, iterations, times }) +
          "\n",
      );
    }
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

if (import.meta.main) await main();
