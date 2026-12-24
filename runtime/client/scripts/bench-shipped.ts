/** Checks the published server and installed plans before timing the product shell on loopback. */

import { join, resolve } from "@std/path";

import { grantWriters } from "../bench/bench-install.ts";
import { chrome, type Page, run, withServer } from "../integration/browser.ts";
import { parseAddressStrict, rowPath } from "../src/address/mod.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import { checkEnvironment, installed } from "./bench-installed.ts";

const [binary, directory, count = "7"] = Deno.args;
const iterations = Number(count);
if (
  !binary || !directory || !Number.isSafeInteger(iterations) ||
  iterations < 1 || iterations >= 30
) {
  throw new Error(
    "Expected cf binary, input directory and optional iteration count from 1 to 29",
  );
}
checkEnvironment(Object.keys(Deno.env.toObject()));
const cf = await Deno.realPath(binary);
const input = resolve(directory);
const read = (name: string) => Deno.readTextFileSync(join(input, name)).trim();
const release = JSON.parse(read("release.json")).labs;
const manifest = JSON.parse(read("manifest.json"));
if ((await run("sha256sum", [cf])).split(" ")[0] !== release.binary_sha256) {
  throw new Error("Wrong Watershed binary");
}

const topics = installed({
  app: "topics",
  entry: "ui.tsx",
  addressHash:
    "647f9a48723f06a8ba4dffbb8b3e53babdb63c2436cc0617993c20a7ae016bf9",
}, read);
const chat = installed({
  app: "chat",
  entry: "fabrichat/main.tsx",
  addressHash:
    "abebb371714f4246db1c13256eca025f1b457a7d9ddcdb6211fbe3c67989ebc8",
}, read);
const topicsBinary = await Deno.realPath(Deno.env.get("TOPICS_CF") ?? cf);
const chatBinary = await Deno.realPath(Deno.env.get("CHAT_CF") ?? cf);

const dir = await Deno.makeTempDir();
const key = join(dir, "owner.key");
const viewer = join(dir, "writer.key");
const db = join(dir, "server");
function client(binary: string, local: string, signer = key) {
  return async (...args: string[]) =>
    JSON.parse(
      await run(binary, [
        "--server",
        "ws://" + local,
        "--key",
        signer,
        "--journal-dir",
        signer + ".journal",
        ...args,
      ]),
    );
}

/** A newer compiler can produce a different executable for the same source and lock. */
async function install(binary: string, source: ReturnType<typeof installed>) {
  let suffix = "";
  let admin = "";
  await withServer(binary, ["serve", db], async (local) => {
    const cli = client(binary, local);
    const root = join(dir, source.app);
    for (const [path, text] of Object.entries(source.modules)) {
      const file = join(root, path);
      await Deno.mkdir(join(file, ".."), { recursive: true });
      await Deno.writeTextFile(file, text);
    }
    const lock = join(root, "root.lock");
    await Deno.writeTextFile(lock, source.lock);
    const { address: space, space_instance } = await cli(
      "create",
      "--root",
      source.lineage,
    );
    admin = space_instance;
    await cli(
      "save",
      space,
      join(root, source.entry),
      "--first",
      "--root",
      root,
      "--lock",
      lock,
    );
    const { instance } = await cli(
      "instantiate",
      space,
      source.lineage,
      "--bindings",
      "{}",
      "--root",
    );
    const actual = (await cli("describe", instance)).plan_hash;
    if (actual !== source.plan) {
      throw new Error("Plan mismatch for " + source.app + ": " + actual);
    }

    suffix = new URL(instance).pathname;
    console.error("Verified " + source.app);
  });
  const { entity, space } = parseAddressStrict(admin);
  if (entity?.kind !== "row" || !space) {
    throw new Error("Missing space instance");
  }
  return {
    suffix,
    space: parseDid(space)!.toHex(),
    instance: entity.id.toHex(),
  };
}

try {
  await run(topicsBinary, ["keygen", key]);
  await run(cf, ["keygen", viewer]);
  await run(topicsBinary, [
    "init",
    db,
    "--listen",
    "127.0.0.1:0",
    "--creator-key",
    viewer,
    "--creator-key",
    key,
  ]);
  const boardPath = await install(topicsBinary, topics);
  const roomPath = await install(chatBinary, chat);
  await withServer(cf, ["serve", db], async (local) => {
    const origin = "http://" + local;
    const embedded = await (await fetch(origin + "/build-manifest.json"))
      .json();
    if (!manifest.identifier || embedded.identifier !== manifest.identifier) {
      throw new Error("Shell manifest mismatch");
    }

    const cli = client(cf, local);
    const identity =
      new SigningKey(await Deno.readFile(join(db, "deployment.seed"))).did;
    const owner = new SigningKey(await Deno.readFile(key));
    for (const { space, instance } of [boardPath, roomPath]) {
      await grantWriters(
        origin,
        identity,
        owner,
        ["everyone"],
        space,
        instance,
      );
    }
    const home = (await client(cf, local, viewer)("home", "setup")).instance;
    const board = "cf://" + local + boardPath.suffix;
    const room = "cf://" + local + roomPath.suffix;
    for (const [instance, source] of [[board, topics], [room, chat]] as const) {
      if ((await cli("describe", instance)).plan_hash !== source.plan) {
        throw new Error("Installed plan changed for " + source.app);
      }
    }
    console.error("Verified published shell and both installed plans");
    for (let start = 0; start < 4774; start += 100) {
      const rows = Array.from(
        { length: Math.min(100, 4774 - start) },
        (_, i) => ({
          0: "Reader",
          1: "Body " + (start + i + 1),
          2: [],
          3: "Discussion " + (start + i + 1),
        }),
      );
      await cli("call", board + "/file", JSON.stringify({ rows }));
    }
    await chrome(async (page) => {
      await measure(
        page,
        origin + rowPath(home, false, local),
        origin + rowPath(board, false, local),
        origin + rowPath(room, false, local),
      );
    });
  });
} finally {
  await Deno.remove(dir, { recursive: true });
}

async function measure(page: Page, home: string, board: string, room: string) {
  await page.goto(home);
  await page.getByLabel("Identity key file").setInputFiles(viewer);
  await page.getByRole("button", { name: "Profile", exact: true }).click();
  await page.locator("#profile-picker cf-space-act button").click();
  await page.getByRole("dialog").getByRole("button", {
    name: "Confirm",
    exact: true,
  }).click();
  const settled = () =>
    page.evaluate(() =>
      (globalThis as typeof globalThis & {
        commonfabric: { viewSettled(): Promise<void> };
      }).commonfabric.viewSettled()
    );
  await page.locator('cf-input[aria-label="Profile name"] input').fill(
    "Test Person",
  );
  await settled();
  await page.getByRole("button", { name: "Save name", exact: true }).click();
  await page.locator("#home-profile-summary").getByText("Test Person", {
    exact: true,
  }).first().waitFor();
  await page.goto(board);
  await page.getByText("4774 filed", { exact: true }).waitFor();
  const buttons = page.locator("aside li button");
  const discussions = [];
  for (const replies of [1, 12]) {
    const button = buttons.nth(discussions.length);
    const title = (await button.innerText()).split(" · ")[0];
    await button.click();
    await page.getByRole("heading", { name: title, exact: true }).waitFor();
    for (let i = 1; i <= replies; i++) {
      const text = title + " reply " + i;
      await page.locator('cf-input[aria-label="Comment"] input').fill(text);
      await settled();
      await page.getByRole("button", { name: "Post Comment", exact: true })
        .click();
      await page.getByText(text, { exact: true }).waitFor();
    }
    discussions.push({ title, replies });
  }
  console.error("Seeded discussions", discussions);
  // A press on a reviewed control counts when the page has stood for 500 ms.
  const look = () => page.waitForTimeout(500);
  await page.goto(room);
  const send = page.getByRole("button", { name: "Send", exact: true });
  const draft = page.locator("footer cf-textarea textarea");
  async function compose(text: string) {
    await draft.fill(text);
    await settled();
  }
  for (let i = 1; i <= 100; i++) {
    const text = "Baseline " + i;
    await compose(text);
    if (i === 1) await look();
    await send.click();
    await page.locator("article").getByText(text, { exact: true }).waitFor();
    await settled();
  }
  console.error("Seeded room");
  await page.addInitScript(probe, { board, room });
  async function reload(url: string) {
    await page.goto(url);
    await page.waitForFunction(() =>
      (window as ScreenProbe).ready !== undefined
    );
    await settled();
    const samples = [];
    for (let i = 0; i < iterations; i++) {
      await page.reload();
      await page.waitForFunction(() =>
        (window as ScreenProbe).ready !== undefined
      );
      samples.push(await page.evaluate(() => (window as ScreenProbe).ready));
      await settled();
    }
    return samples;
  }
  const boardReload = await reload(board);
  const switches = [];
  for (let i = 0; i <= iterations; i++) {
    const target = discussions[i % discussions.length];
    const button = buttons.filter({ hasText: target.title + " · " });
    if (
      await page.getByRole("heading", { name: target.title, exact: true })
        .count()
    ) throw new Error("Discussion already open");
    await button.evaluate(
      (node, target) => (window as ScreenProbe).arm(node, target),
      target,
    );
    await button.click();
    await page.waitForFunction(() => (window as ScreenProbe).result);
    switches.push({
      ...await page.evaluate(() => (window as ScreenProbe).result),
      replies: target.replies,
    });
    await settled();
  }
  const roomReload = await reload(room);
  const sends = [];
  for (let i = 0; i <= iterations; i++) {
    const text = "Measured " + i;
    await compose(text);
    if (!i) await look();
    await send.evaluate(
      (node, text) => (window as ScreenProbe).arm(node, { text }),
      text,
    );
    await send.click();
    await page.waitForFunction(() => (window as ScreenProbe).result);
    await settled();
    sends.push(
      await page.evaluate((text) => {
        const probe = window as ScreenProbe;
        return { ...probe.result, ...probe.confirmed(text) };
      }, text),
    );
  }
  // Keep every measured message inside the installed 30-row window.
  await page.reload();
  for (let i = 0; i <= iterations; i++) {
    await page.locator("article").getByText("Measured " + i, { exact: true })
      .waitFor();
  }
  const plans = await Promise.all(
    [topics, chat].map(async (
      { app, entry, plan, revision, everyone, addressHash },
    ) => ({
      app,
      entry,
      plan,
      revision,
      everyone,
      addressHash,
      installerSha256:
        (await run("sha256sum", [app === "topics" ? topicsBinary : chatBinary]))
          .split(" ")[0],
    })),
  );
  console.log(
    JSON.stringify({
      timestamp: new Date().toISOString(),
      workload: "published-shell-synthetic-data",
      topics: 4774,
      replies: discussions.map((d) => d.replies),
      messages: 100,
      verifiedAfterReload: iterations + 1,
      deno: Deno.version.deno,
      os: Deno.build.os,
      arch: Deno.build.arch,
      cpus: navigator.hardwareConcurrency,
      release,
      manifest: manifest.identifier,
      plans,
      chrome: page.context().browser()?.version(),
      viewport: page.viewportSize(),
      boardReload,
      roomReload,
      firstSwitch: switches.shift(),
      switches,
      firstSend: sends.shift(),
      sends,
    }),
  );
}

type Target = { title: string; replies: number } | { text: string };
type ScreenProbe = Window & typeof globalThis & {
  ready?: number;
  arm: (button: Element, target: Target) => void;
  confirmed: (text: string) => { visibleAfterSettle: boolean; rowTop: number };
  result?: { frameMs: number | null; rowMs?: number; pending?: boolean };
};

/** Runs in the page. Time the first frame with the requested content, including clipping at each shadow boundary. */
function probe({ board, room }: { board: string; room: string }) {
  const state = window as ScreenProbe;
  function hit(element?: Element | null) {
    if (
      !element?.checkVisibility({
        opacityProperty: true,
        visibilityProperty: true,
      })
    ) return false;
    const r = element.getBoundingClientRect();
    const x = r.x + r.width / 2, y = r.y + r.height / 2;
    if (!r.width || !r.height) return false;
    let current = element;
    for (;;) {
      const root = current.getRootNode() as Document | ShadowRoot;
      if (!current.contains(root.elementFromPoint(x, y))) return false;
      if (!(root instanceof ShadowRoot)) return true;
      current = root.host;
    }
  }
  function messages() {
    return Array.from(
      document.querySelectorAll("article cf-markdown"),
      (m) => m.shadowRoot?.querySelector(".markdown-content p"),
    );
  }
  function message(text: string) {
    return messages().find((p) => p?.textContent?.trim() === text);
  }
  state.confirmed = (text) => {
    const row = message(text);
    if (!row) throw new Error("Message disappeared before settlement");
    return {
      visibleAfterSettle: hit(row),
      rowTop: row.getBoundingClientRect().top,
    };
  };
  function ready() {
    const loaded = location.href === board
      ? document.querySelector("header strong")?.textContent?.trim() ===
          "4774 filed" && hit(document.querySelector("aside li button"))
      : location.href === room &&
        hit(document.querySelector("footer cf-textarea")) &&
        !!message("Baseline 100") && messages().some(hit);
    if (loaded) state.ready = performance.now();
    else requestAnimationFrame(ready);
  }
  requestAnimationFrame(ready);
  state.arm = (button, target) => {
    delete state.result;
    button.addEventListener("click", (event) => {
      let frameMs: number | null = null;
      let pending = false;
      function sample() {
        if ("title" in target) {
          const title = document.querySelector("section article h2");
          const replies = document.querySelectorAll("section article ol li p");
          if (
            title?.textContent?.trim() === target.title && hit(title) &&
            replies.length === target.replies &&
            Array.from(replies).every((p, i) =>
              p.textContent?.trim() === target.title + " reply " + (i + 1)
            )
          ) {
            state.result = { frameMs: performance.now() - event.timeStamp };
            return;
          }
        } else {
          const preview = document.querySelector("footer span[aria-busy=true]");
          const row = message(target.text);
          if (frameMs === null) {
            pending = preview?.textContent?.trim() === target.text &&
              hit(preview);
            if (pending || hit(row)) {
              frameMs = performance.now() - event.timeStamp;
            }
          }
          if (row) {
            state.result = {
              frameMs,
              pending,
              rowMs: performance.now() - event.timeStamp,
            };
            return;
          }
        }
        requestAnimationFrame(sample);
      }
      requestAnimationFrame(sample);
    }, { once: true, capture: true });
  };
}
