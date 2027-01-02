/** Exercises the packaged shell on the native directory without an HTTP relay. */

import { expect } from "@std/expect";
import { copy } from "@std/fs/copy";
import { fromFileUrl, join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { spaceDigest, verifiedBuild } from "@commonfabric/lib-shell/row";
import { type BuildManifest, decodeServerMessage } from "@commonfabric/client";
import {
  decodeClientMessage,
  decodeControl,
  decodeResolution,
  encodeControl,
  readSpaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import { browserFrame } from "../../client/scripts/browser-transfers.ts";
import {
  chrome,
  packagedAssets,
  root,
  run,
  type WebSocketRoute,
  withServer,
} from "../../client/integration/browser.ts";
import { compileRust } from "../../client/scripts/rust-compiler.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import {
  decodeDetachedDelegation,
  didFromPublicKey,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { rowLocation } from "../src/row/location.ts";
import { publishFiles } from "./row-shell-directory.ts";

const entry = fromFileUrl(new URL("patterns/system/home/main.tsx", root));
const chatRoom = "patterns/system/fabrichat/main.tsx";
const chatManager = "patterns/system/fabrichat/manager.tsx";
const sharedTexts = fromFileUrl(
  new URL("./shared-texts.fixture.tsx", import.meta.url),
);
const plainFields = fromFileUrl(
  new URL("./plain-text-fields.fixture.tsx", import.meta.url),
);
const systemPatterns = fromFileUrl(new URL("patterns/system", root));

type MountedRowPage = typeof globalThis & {
  commonfabric: { viewSettled(): Promise<void> };
};

/** Checks both the decoded entity and the encoding selected by the listener. */
async function checkAssets(origin: string, manifest: BuildManifest) {
  const listing = await fetch(origin + "/build-manifest.json", {
    headers: { "accept-encoding": "gzip" },
  });
  expect(listing.headers.get("content-encoding")).toBe("gzip");
  expect(listing.headers.get("cache-control")).toBe("no-cache");
  expect(await listing.json()).toEqual(manifest);
  for (const file of manifest.files) {
    for (const path of [file.path, "/" + file.name]) {
      const response = await fetch(origin + path, {
        headers: { "accept-encoding": "gzip" },
      });
      expect(response.headers.get("content-encoding")).toBe("gzip");
      expect(response.headers.get("content-type")).toBe(file.contentType);
      expect(response.headers.get("cache-control")).toContain(
        path === file.path ? "immutable" : "no-cache",
      );
      expect(sha256(await response.bytes()).toHex()).toBe(file.sha256);
    }
  }
  const index = manifest.files.find((f) => f.name === "index.html")!;
  for (
    const path of [
      "/",
      "/join",
      "/.embed/test",
      "/spaces/test",
      "/another",
    ]
  ) {
    const response = await fetch(origin + path, {
      headers: { accept: "text/html", "accept-encoding": "gzip;q=0, *;q=1" },
    });
    expect(response.headers.get("content-encoding")).toBeNull();
    expect(sha256(await response.bytes()).toHex()).toBe(index.sha256);
  }
  for (
    const path of [
      "/dev/sign",
      "/auth/dev/1",
      "/api/missing",
      "/spaces/test/api/no",
      "/assets/retained.json",
      "/operator/unknown",
    ]
  ) {
    const response = await fetch(origin + path, {
      headers: { accept: "text/html" },
    });
    await response.body?.cancel();
    expect(response.status).toBe(404);
    const post = await fetch(origin + path, { method: "POST" });
    await post.body?.cancel();
    expect(post.status).toBe(path.startsWith("/assets/") ? 405 : 404);
  }
}

/** Pins a disposable build of the shell and its native executables. */
async function build(dir: string) {
  const assets = join(dir, "public");
  const bin = Deno.env.get("CF_TEST_BIN_DIR");
  if (bin) {
    await copy(join(bin, "row-assets"), assets);
    return {
      assets,
      binary: (name: string) => join(bin, name),
      release: undefined,
    };
  }
  await packagedAssets(assets);
  const core = new URL("runtime/core/", root);
  const release = Deno.env.get("CF_RELEASE");
  await run("cargo", [
    "build",
    "--locked",
    ...(release ? [] : ["--bin", "cf"]),
    "--bin",
    "commonfabric-row-server",
    "--bin",
    "commonfabric-compiler",
  ], core);
  const binary = (name: string) =>
    name === "cf" && release ? release : join(
      Deno.env.get("CARGO_TARGET_DIR") ??
        fromFileUrl(new URL("target/", core)),
      "debug",
      name,
    );
  return { assets, binary, release };
}

type Page = Parameters<Parameters<typeof chrome>[0]>[0];
type Locator = ReturnType<Page["locator"]>;

function connectCli(binary: string, host: string, dir: string, key: string) {
  return async (...args: string[]) =>
    JSON.parse(
      await run(binary, [
        "--server",
        "ws://" + host,
        "--key",
        key,
        "--journal-dir",
        join(dir, "journal"),
        ...args,
      ]),
    );
}

interface Deployment {
  secondDevice(address: string): Promise<Page>;
  writer(space: string, read?: string): Promise<() => Promise<void>>;
  input(name: string): number;
  recipient(): Promise<{
    did: string;
    checkRole(root: string, role?: number): Promise<void>;
    login(): Promise<Page>;
    denied(address: string, args: object): Promise<void>;
  }>;
  page: Page;
  cli: ReturnType<typeof connectCli>;
  install(
    source: string,
    mode: "root" | "designate" | "rootless",
    bindings?: string,
    publish?: boolean,
  ): Promise<string>;
  open(address: string): Promise<void>;
}

/**
 * Starts a fresh directory before the owner has a Home or a device, with
 * Chrome started with `chromeArgs`.
 */
async function withPatterns(
  visit: (deployment: Deployment) => Promise<void>,
  enableSenders = false,
  reviewedSources: string[] = [],
  chromeArgs: string[] = [],
) {
  const dir = await Deno.makeTempDir();
  try {
    const { assets, binary, release } = await build(dir);
    const cli = binary("cf");
    const key = join(dir, "owner.key");
    await run(cli, ["keygen", key]);
    await run(cli, [
      "init",
      dir,
      "--listen",
      "127.0.0.1:0",
      "--creator-key",
      key,
      // A new writer registers a personal space and a profile space.
      "--any-creator-limit",
      "2",
    ]);
    const reviewed = new Map<string, { lock: string; hash: string }>();
    if (enableSenders || reviewedSources.length) {
      const settings = join(dir, "data", "creation.json");
      for (const source of reviewedSources) {
        const out = await Deno.makeTempDir({ dir });
        const artifact = await compileRust(
          fromFileUrl(new URL(source, root)),
          out,
          source === chatRoom ? systemPatterns : undefined,
        );
        reviewed.set(source, {
          lock: join(out, "instance.lock"),
          hash: artifact.plans[0].hash,
        });
      }
      await Deno.writeTextFile(
        settings,
        JSON.stringify({
          ...JSON.parse(await Deno.readTextFile(settings)),
          sender_role: enableSenders,
          max_file_bytes: 1024,
          max_pending_file_bytes: 4096,
          upload_lifetime_ms: 60000,
          file_retention_ms: 60000,
        }),
      );
    }
    await withServer(
      cli,
      release ? ["serve", dir] : ["serve", dir, "--assets", assets],
      (host) =>
        chrome(async (page) => {
          const base = new URL("http://" + host);
          let linked = false;
          const command = connectCli(cli, host, dir, key);
          let deviceKey = key;
          let inputs: Record<string, number> = {};
          async function grant(
            key: string,
            address: string,
            subject: string,
            role: string,
          ) {
            const child = new Deno.Command("python3", {
              args: [
                fromFileUrl(
                  new URL("runtime/core/tests/terminal_input.py", root),
                ),
                cli,
                "--server",
                "ws://" + host,
                "--key",
                key,
                "--journal-dir",
                key + ".journal",
                "grant",
                address,
                subject,
                role,
                "--confirm-stdin",
              ],
              stdin: "piped",
              stdout: "piped",
              stderr: "piped",
            }).spawn();
            const w = child.stdin.getWriter();
            await w.write(new TextEncoder().encode("yes\n"));
            await w.close();
            const result = await child.output();
            expect(
              result.success,
              new TextDecoder().decode(result.stdout) +
                new TextDecoder().decode(result.stderr),
            ).toBe(true);
          }
          await visit({
            page,
            cli: command,
            async secondDevice(address) {
              const second = await page.context().browser()!.newPage();
              await second.goto(
                rowLocation(base, { address, embed: false }).href,
              );
              await second.getByLabel("Identity key file").setInputFiles(
                deviceKey,
              );
              return second;
            },
            async writer(space, read) {
              deviceKey = join(dir, "writer.key");
              const { did } = JSON.parse(await run(cli, ["keygen", deviceKey]));
              if (enableSenders) {
                await connectCli(cli, host, dir, deviceKey)(
                  "home",
                  "setup",
                  entry,
                );
              }
              const address = space.split("/~root")[0];
              await grant(key, address, did, "writer");
              if (read) {
                await grant(key, read.split("/~root")[0], did, "reader");
              }
              return () => grant(key, address, did, "owner");
            },
            input(name) {
              const field = Object.keys(inputs).find((k) =>
                k.startsWith("input:entry#") && k.endsWith("." + name)
              );
              if (!field) throw new Error("Unknown input " + name);
              return inputs[field];
            },
            async recipient() {
              const { did: sender } = await command("identity");
              const folder = await Deno.makeTempDir({ dir });
              const key = join(folder, "recipient.key");
              const { did } = JSON.parse(await run(cli, ["keygen", key]));
              const recipient = connectCli(cli, host, folder, key);
              const { address, instance } = await recipient(
                "home",
                "setup",
                entry,
              );
              await grant(key, address, sender, "sender");
              return {
                did,
                async checkRole(root, role) {
                  const result = await new Deno.Command(cli, {
                    args: [
                      "--server",
                      "ws://" + host,
                      "--key",
                      key,
                      "--journal-dir",
                      join(folder, "journal"),
                      "read",
                      root.replace(/~root$/, "~space/me"),
                    ],
                  }).output();
                  const reply = JSON.parse(
                    new TextDecoder().decode(result.stdout),
                  );
                  if (role === undefined) {
                    expect(reply.status).toBe("not-found");
                    expect(result.code).toBe(11);
                  } else {
                    expect(result.code).toBe(0);
                    expect(reply.edits).toContainEqual(expect.objectContaining({
                      op: "update",
                      fields: expect.objectContaining({ 1: role, 2: false }),
                    }));
                  }
                },
                async login() {
                  const second = await page.context().browser()!.newPage();
                  await second.goto(
                    rowLocation(base, { address: instance, embed: false }).href,
                  );
                  await second.getByLabel("Identity key file").setInputFiles(
                    key,
                  );
                  return second;
                },
                async denied(address, args) {
                  const result = await new Deno.Command(cli, {
                    args: [
                      "--server",
                      "ws://" + host,
                      "--key",
                      key,
                      "--journal-dir",
                      join(folder, "journal"),
                      "call",
                      address,
                      JSON.stringify(args),
                    ],
                  }).output();
                  expect(result.code).toBe(4);
                  expect(JSON.parse(new TextDecoder().decode(result.stdout)))
                    .toMatchObject({
                      status: "rejected",
                      class: "role",
                    });
                },
              };
            },
            async install(source, mode, bindings = "{}", publish = false) {
              const paths = source === chatRoom
                ? ["--root", systemPatterns]
                : [];
              const endorsed = reviewed.get(source);
              let lock = endorsed?.lock;
              if (!lock) {
                const lockDir = await Deno.makeTempDir({ dir });
                await run(binary("commonfabric-compiler"), [
                  "--compile",
                  source,
                  "--out-dir",
                  lockDir,
                  ...paths,
                ]);
                lock = join(lockDir, "root.lock");
              }
              const { lineage } = JSON.parse(await Deno.readTextFile(lock));
              inputs = JSON.parse(await Deno.readTextFile(lock)).exports.active;
              const { address } = mode === "rootless"
                ? await command("create")
                : await command("create", "--root", lineage);
              const saved = await command(
                "save",
                address,
                source,
                "--first",
                "--lock",
                lock,
                ...paths,
              );
              if (endorsed) expect(saved.plan_hash).toBe(endorsed.hash);
              if (publish) {
                await command(
                  "publish",
                  address,
                  lineage,
                  "--audience",
                  "everyone",
                );
              }
              const args = mode === "root" ? ["--root"] : [];
              const { instance } = await command(
                "instantiate",
                address,
                lineage,
                "--bindings",
                bindings,
                ...args,
              );
              if (mode === "designate") {
                await command("set-root", address, instance);
              }
              return mode === "rootless" ? instance : address + "/~root";
            },
            async open(address) {
              await page.goto(
                rowLocation(base, { address, embed: false }).href,
              );
              if (!linked) {
                await page.getByLabel("Identity key file").setInputFiles(
                  deviceKey,
                );
                linked = true;
              }
            },
          });
        }, chromeArgs),
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

function settled(page: Page) {
  return withStuckNet(
    page.evaluate(() =>
      (globalThis as MountedRowPage).commonfabric.viewSettled()
    ),
    "pattern action receipt and render",
  );
}

function input(page: Page, name: string) {
  return page.locator(`cf-input[aria-label="${name}"] input`);
}

const title = "First topic on watershed";

async function typeTitle(page: Page, label: string, method: "press" | "type") {
  const field = input(page, label);
  await field.click();
  if (method === "press") {
    // A separate round trip per key lets earlier frames arrive mid-word.
    for (const key of title) await page.keyboard.press(key, { delay: 0 });
  } else {
    await page.keyboard.type(title, { delay: 0 });
  }
  expect(await field.inputValue()).toBe(title);
  await settled(page);
  expect(await field.inputValue()).toBe(title);
}

it("T-CLIENT-27 reviews the proposed grant in Chrome and delivers one owner event", () =>
  withPatterns(async ({ page, cli, install, open }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    const recipient = new SigningKey().did;
    const decoy = new SigningKey().did;
    try {
      await Deno.writeTextFile(
        file,
        `
          import { handler, myRole, pattern, UI, type Default, type PatternState, type Principal, type RequiresOwner } from "@commonfabric/pattern-language";
          interface Room { subject: Principal; changes: Default<number, 0> }
          const record = handler<RequiresOwner<{ role: string; subject: Principal }>, Room>((event, state) => {
            if (event.subject === state.subject && event.role === "writer") state.changes = state.changes + 1;
          });
          export default pattern((s: PatternState<Room>) => ({
            record: record(s),
            [UI]: <div><span>{myRole()}</span><p>${decoy}</p>
              <cf-space-act act="grant" subject={s.subject} role="writer" verb="record"/>
              <cf-space-act act="revoke" subject={s.subject} verb="record"/>
              <strong>{s.changes}</strong>
            </div>
          }));
        `,
      );
      await cli("home", "setup", entry);
      const room = await install(
        file,
        "root",
        JSON.stringify({ subject: recipient }),
      );
      await open(room);
      await page.getByRole("main").getByText("owner", { exact: true })
        .waitFor();
      await page.locator("cf-space-act button").first().click({
        timeout: 6500,
      });
      const dialog = page.getByRole("dialog");
      const text = await dialog.innerText();
      expect(text).toContain(recipient);
      expect(text).toContain("writer");
      expect(text).not.toContain(decoy);
      await dialog.getByRole("button", { name: "Confirm", exact: true })
        .click();
      await page.getByText("1", { exact: true }).waitFor({ timeout: 6000 })
        .catch(async (e) => {
          console.log(await page.locator("body").innerText());
          throw e;
        });
      await page.reload();
      await page.getByText("1", { exact: true }).waitFor();
      await page.getByRole("link", { name: "Members", exact: true }).click();
      await page.getByText(recipient + " · writer", { exact: false }).waitFor();
      expect(await page.locator("main").innerText()).not.toContain(decoy);
      await open(room);
      await page.locator("cf-space-act button").nth(1).click();
      await dialog.waitFor({ timeout: 6500 });
      expect(await dialog.innerText()).toContain(recipient);
      await dialog.getByRole("button", { name: "Confirm", exact: true })
        .click();
      await page.getByText("2", { exact: true }).waitFor({ timeout: 6500 });
      await page.getByRole("link", { name: "Members", exact: true }).click();
      await page.getByText(" · owner", { exact: false }).first().waitFor({
        timeout: 6500,
      });
      expect(await page.locator("main").innerText()).not.toContain(recipient);
    } finally {
      await Deno.remove(file);
    }
  }));

/** Home records the visit in the background. Count every write after it finishes. */
async function waitForVisit(page: Page, address: string) {
  const did = address.split("/")[3];
  await page.locator(".row-shell > aside").getByTitle(did, { exact: true })
    .waitFor({
      state: "attached",
    });
}

it("previews an output from before the pattern had an interface", () =>
  withPatterns(async ({ page, cli, open }) => {
    const dir = await Deno.makeTempDir();
    try {
      await cli("home", "setup", entry);
      const file = join(dir, "shelf.tsx");
      const lock = join(dir, "root.lock");
      const source = (ui: string) => `
        import {pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
        interface Shelf { title: Default<string,"First edition"> }
        export default pattern((s:PatternState<Shelf>)=>({
          edition: s.title,
          ${ui}
        }));
      `;
      const { address } = await cli("create");
      await Deno.writeTextFile(file, source(""));
      const saved = await cli("save", address, file, "--first");
      await Deno.writeTextFile(lock, saved.lock);
      const { instance } = await cli(
        "instantiate",
        address,
        saved.lineage,
      );
      // A branch retains the plan installed when it was created.
      const history = await cli("history", address);
      const latest = history.edits.findLast((edit: { op: string }) =>
        edit.op === "update"
      );
      const { branch } = await cli("branch", address, String(latest.fields[1]));
      await Deno.writeTextFile(file, source("[UI]: <div>Live shelf</div>"));
      await cli(
        "save",
        address,
        file,
        "--lock",
        lock,
        "--update-lock",
        "--revision",
        "1",
      );
      await open(instance);
      const live = page.getByText("Live shelf");
      await live.waitFor();
      await page.getByRole("link", { name: "History" }).click();
      await page.getByLabel("Saved branches").selectOption(String(branch));
      const output = page.locator(".history-output");
      await output.getByText("First edition").waitFor();
      expect(await output.getByRole("button").count()).toBe(0);
      await page.getByRole("button", { name: "Return to Live" }).click();
      await live.waitFor();
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  }));

it("previews a recorded pattern under History and reads its source in Chrome", () =>
  withPatterns(async ({ page, cli, install, open }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await cli("home", "setup", entry);
      await Deno.writeTextFile(
        file,
        `
        import {handler,pattern,TITLE,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
        interface Shelf { title: Default<string,"First edition"> }
        const revise = handler<void, Shelf>((_,s)=>{s.title="Second edition";});
        const annotate = handler<void, Shelf>((_,s)=>{s.title="Private edition";});
        export default pattern((s:PatternState<Shelf>)=>({
          [TITLE]: s.title,
          books: [{title: s.title}],
          [UI]: <div>
            <button onClick={revise(s)}>{s.title}</button>
            <button onClick={annotate(s)}>Annotate</button>
          </div>
        }));
      `,
      );
      const room = await install(file, "root");
      await open(room);
      await waitForVisit(page, room);
      const button = (name: string) =>
        page.getByRole("button", { name, exact: true });
      await button("First edition").click();
      await button("Second edition").waitFor();
      await settled(page);
      const live = await button("Second edition").elementHandle();
      const history = page.getByRole("link", { name: "History" });
      await history.click();
      await button("Step back").waitFor();
      expect(await live?.evaluate((node) => node.isConnected)).toBe(true);
      const overlay = page.locator(".row-shell > header");
      expect(await overlay.evaluate((node) => getComputedStyle(node).position))
        .toBe("fixed");
      const main = page.locator("main");
      await button("Step back").click();
      await button("First edition").waitFor();
      await button("Annotate").click();
      await button("Private edition").waitFor();
      await overlay.getByText(/1 local change/).waitFor();
      await page.locator("nav bdi").filter({ hasText: "Private edition" })
        .waitFor();
      expect(
        await page.locator(".row-shell > aside").getByTitle(room.split("/")[3])
          .textContent(),
      )
        .toBe("Second edition");
      await button("Return to Live").click();
      await button("Second edition").waitFor();
      const returned = await button("Second edition").elementHandle();
      await button("Close history").click();
      await overlay.waitFor({ state: "hidden" });
      expect(await returned?.evaluate((node) => node.isConnected)).toBe(true);
      await history.click();
      await overlay.getByLabel("Saved branches").selectOption({ index: 1 });
      await button("Private edition").waitFor();
      await page.keyboard.press("Escape");
      await overlay.waitFor({ state: "hidden" });
      await button("Second edition").waitFor();
      await page.getByRole("link", { name: "Inspector" }).click();
      await main.getByText("output · books", { exact: true }).click();
      await main.locator("details[open] pre").waitFor();
      await button("Show source history").click();
      await main.locator(":scope > pre").filter({ hasText: "interface Shelf" })
        .waitFor();
    } finally {
      await Deno.remove(file);
    }
  }));

it("T-CLIENT-27 discloses and changes access for everyone in Chrome", () =>
  withPatterns(async ({ page, cli, install, open, recipient }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await cli("home", "setup", entry);
      const peer = await recipient();
      await Deno.writeTextFile(
        file,
        `
        import { handler, pattern, UI, type Default, type PatternState, type Principal, type RequiresOwner } from "@commonfabric/pattern-language";
        interface Room { changes: Default<number,0>; last: Default<string,""> }
        const record = handler<RequiresOwner<{ role:string; subject:string }>,Room>((event,state) => {
          state.changes = state.changes + 1;
          state.last = event.subject + " " + event.role;
        });
        const person = handler<{role:string;subject:Principal},Room>((event,state) => {
          state.changes = state.changes + 1;
        });
        export default pattern((s:PatternState<Room>) => ({
          record:record(s), person:person(s),
          [UI]:<div>
            <cf-space-act act="grant" subject="everyone" role="owner" verb="record"/>
            <cf-space-act act="grant" subject="everyone" role="reader" verb="person"/>
            <cf-space-act act="grant" subject="everyone" role="sender" verb="record"/>
            <cf-space-act act="grant" subject="everyone" role="reader" verb="record"/>
            <cf-space-act act="grant" subject="everyone" role="writer" verb="record"/>
            <cf-space-act act="revoke" subject="everyone" verb="record"/>
            <strong>{s.changes}</strong><span>{s.last}</span>
          </div>
        }));
      `,
      );
      const room = await install(file, "root");
      const writes: number[] = [];
      const signed = new Map<string, ReturnType<typeof readSpaceArguments>>();
      page.on("websocket", (socket) => {
        socket.on("framesent", ({ payload }) => {
          if (
            typeof payload !== "string" && [3, 26, 28, 41].includes(payload[5])
          ) {
            writes.push(payload[5]);
            if (payload[5] !== 41) return;
            const event = decodeSigned(new Uint8Array(payload));
            if (
              event.kind === "event" && event.authority.kind === "space"
            ) {
              signed.set(
                event.clientEventId.toHex(),
                readSpaceArguments(event.arguments),
              );
            }
          }
        });
      });
      await open(room);
      const buttons = page.locator("cf-space-act button");
      await buttons.first().waitFor();
      await waitForVisit(page, room);
      writes.length = 0;
      await buttons.nth(0).click();
      await page.getByText("Only an individual principal can be an owner.", {
        exact: true,
      })
        .waitFor();
      await buttons.nth(1).click();
      await page.getByText(/must accept a string subject/).waitFor();
      expect(writes).toEqual([]);
      expect(await page.getByRole("dialog").count()).toBe(0);
      await peer.checkRole(room);
      const audience = "any authenticated user on this deployment";
      const everyone = { kind: "bytes", value: new Uint8Array() };
      for (const [index, role] of ["sender", "reader", "writer"].entries()) {
        await buttons.nth(index + 2).click();
        await approve(
          page,
          audience,
          role + " access to this space",
          role === "sender"
            ? "without granting read access"
            : "including existing data",
        );
        await page.getByText("everyone " + role, { exact: true }).waitFor();
        expect([...signed.values()][index]).toEqual(
          new Map<number, unknown>([
            [1, everyone],
            [2, { kind: "enum", value: index }],
          ]),
        );
        await peer.checkRole(room, index);
      }
      await buttons.nth(5).click();
      await approve(
        page,
        "Revoke writer access for everyone",
        audience,
        "Current role: writer",
        "Individual grants remain",
      );
      await page.locator("strong").filter({ hasText: "4" }).waitFor();
      expect(await page.getByText("everyone writer", { exact: true }).count())
        .toBe(1);
      expect([...signed.values()][3]).toEqual(new Map([[1, everyone]]));
      await peer.checkRole(room);
    } catch (error) {
      console.log(await page.locator("body").innerText());
      throw error;
    } finally {
      await Deno.remove(file);
    }
  }, true));

it("SPACE-4 New room lists the root and delivers its invitation in one press", () =>
  withPatterns(async ({ page, install, open }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await Deno.writeTextFile(
        file,
        `
        import { createSpace, handler, pattern, type Default, type InstanceRef, type PatternState, type Verb, UI } from "@commonfabric/pattern-language";
        type RoomState = { invitations: Default<{ guest: string }[], []> };
        const invite = handler<{ name: string }, RoomState>(({ name }, s) => {
          s.invitations.push({ guest: name });
        });
        export const Room = pattern((s: PatternState<RoomState>) => ({
          invite: invite(s), count: s.invitations.length, [UI]: <p>{s.invitations.length}</p>
        }));
        type RoomRef = InstanceRef<{ invite: Verb<{ name: string }>; count: number }>;
        type List = { rooms: Default<{ room: RoomRef }[], []> };
        const add = handler<void, List>((_, s) => {
          const room: RoomRef = createSpace(Room);
          room.invite({ name: "Ben" });
          s.rooms.push({ room });
        });
        export default pattern((s: PatternState<List>) => ({
          add: add(s),
          [UI]: <div>
            <button onClick={add(s)}>New room</button>
            {s.rooms.map((entry) => <strong>Invitations {entry.room.count}</strong>)}
          </div>
        }));`,
      );
      await open(await install(file, "root"));
      await page.getByRole("button", { name: "New room" }).click();
      const rooms = page.locator("strong").filter({ hasText: "Invitations 1" });
      await rooms.waitFor({ timeout: 15000 });
      expect(await page.getByRole("dialog").count()).toBe(0);
      await page.reload();
      await rooms.waitFor({ timeout: 15000 });
      expect(await rooms.count()).toBe(1);
    } finally {
      await Deno.remove(file);
    }
  }));

it("T-CLIENT-27 creates a room with everyone and a named principal in Chrome", () =>
  withPatterns(async ({ page, cli, install, open, recipient }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await cli("home", "setup", entry);
      const named = await recipient();
      const peer = await recipient();
      await Deno.writeTextFile(
        file,
        `
        import { pattern, UI, type Default, type PatternState } from "@commonfabric/pattern-language";
        interface Room { title: Default<string,"Design club"> }
        export default pattern((s:PatternState<Room>)=>({[UI]: <div>{s.title}</div>}));
      `,
      );
      const source = await install(file, "root");
      await Deno.writeTextFile(
        file,
        `
        import { handler, pattern, UI, type Default, type PatternState, type Principal } from "@commonfabric/pattern-language";
        interface List { person:Principal; address:Default<string,""> }
        const created = handler<{root:string;subjects:{role:string;subject:string}[]},List>((event,s)=>{
          if (event.subjects.some((g) => g.subject === "everyone" && g.role === "reader")) {
            s.address = event.root;
          }
        });
        export default pattern((s:PatternState<List>)=>({
          created:created(s),
          [UI]:<div>
            <cf-space-act act="create" root="${source}" verb="created" subjects={[{role:"reader",subject:"everyone"},{role:"writer",subject:s.person}]}/>
            <strong>{s.address}</strong>
          </div>
        }));
      `,
      );
      const list = await install(
        file,
        "root",
        JSON.stringify({ person: named.did }),
      );
      await open(list);
      await page.locator("cf-space-act button").click();
      await approve(
        page,
        "any authenticated user on this deployment",
        "reader access to this space",
        "including existing data",
        named.did,
      );
      const room = await page.locator("strong").filter({ hasText: "cf://" })
        .innerText({ timeout: 10000 });
      await peer.checkRole(room, 1);
      await open(room);
      await page.getByRole("link", { name: "Members", exact: true }).click();
      await page.getByText("Everyone · reader").waitFor();
      await page.getByText(named.did + " · writer").waitFor();
    } catch (error) {
      console.log(await page.locator("body").innerText());
      throw error;
    } finally {
      await Deno.remove(file);
    }
  }, true));

for (const restart of [false, true]) {
  it(
    restart
      ? "T-SHARE-14 resumes a created room in a second Chrome profile"
      : "T-CLIENT-27 creates a room from readable source in Chrome",
    () =>
      withPatterns(
        async (
          { page, cli, install, open, recipient, input, secondDevice },
        ) => {
          const file = await Deno.makeTempFile({ suffix: ".tsx" });
          try {
            await cli("home", "setup", entry);
            await Deno.writeTextFile(
              file,
              `
        import { pattern, UI, type Default, type PatternState } from "@commonfabric/pattern-language";
        interface Room { title: Default<string, "New room"> }
        export default pattern((s: PatternState<Room>) => ({ [UI]: <div>{s.title}</div> }));
      `,
            );
            const source = await install(file, "root", "{}", restart);
            const title = input("title");
            const [a, b, c] =
              (await Promise.all([recipient(), recipient(), recipient()])).map((
                person,
              ) => person.did);
            await Deno.writeTextFile(
              file,
              `
        import { handler, myRole, pattern, UI, type Default, type Principal, type PatternState } from "@commonfabric/pattern-language";
        interface List { a: Principal; b: Principal; c: Principal; address: Default<string, "">; given: Default<string, ""> }
        const created = handler<{root:string;subjects:{role:string;subject:Principal}[];texts?:{id:number;value:string}[]}, List>((event, state) => {
          state.address = event.root;
          state.given = (event.texts ?? []).map((b) => \`\${b.id}=\${b.value}\`).join();
        });
        export default pattern((s: PatternState<List>) => ({
          created: created(s),
          [UI]: <div>
            <cf-space-act act="create" root="${source}" verb="created" bindings={[{id:${title},value:"Design club"}]} subjects={[{role:"writer",subject:s.a},{role:"reader",subject:s.b},{role:"writer",subject:s.c}]}/>
            <span>{myRole()}</span><strong>{s.address}</strong><em>{s.given}</em>
          </div>
        }));
      `,
            );
            const list = await install(
              file,
              "root",
              JSON.stringify({ a, b, c }),
            );
            const created = Promise.withResolvers<void>();
            let preflights = 0;
            await page.routeWebSocket("**/*", (socket) => {
              const server = socket.connectToServer();
              server.onMessage((bytes) => {
                if (typeof bytes !== "string") {
                  if (bytes[5] === 29) preflights++;
                  if (restart && bytes[5] === 27) {
                    created.resolve();
                    return;
                  }
                }
                socket.send(bytes);
              });
            });
            await open(list);
            await page.locator("cf-space-act button").click({ timeout: 6500 });
            const dialog = page.getByRole("dialog");
            await dialog.waitFor({ timeout: 6000 });
            expect(await dialog.innerText()).toContain(source);
            if (restart) {
              expect(await dialog.innerText()).toContain("publisher");
            }
            for (const did of [a, b, c]) {
              expect(await dialog.innerText()).toContain(did);
            }
            await dialog.getByRole("button", { name: "Confirm", exact: true })
              .click();
            expect(preflights).toBe(0);
            if (restart) {
              await withStuckNet(
                created.promise,
                "Room created before the disconnect",
              );
              await page.goto("about:blank");
              page = await secondDevice(list);
              await page.getByRole("button", { name: "Resume space action" })
                .click({ timeout: 10000 });
              const review = page.getByRole("dialog");
              await review.getByRole("button", { name: "Confirm", exact: true })
                .click();
              await page.getByText("Confirm remaining grants", { exact: true })
                .waitFor({ timeout: 10000 });
              for (const did of [a, b, c]) {
                expect(await review.innerText()).toContain(did);
              }
              // Resume space action reloads the page after finishing the run;
              // wait for that reload before navigating to the new room.
              await Promise.all([
                page.waitForEvent("load", { timeout: 15000 }),
                review.getByRole("button", { name: "Confirm", exact: true })
                  .click(),
              ]);
            }
            const result = page.locator("strong").filter({ hasText: "cf://" });
            await result.waitFor({ timeout: 10000 });
            const room = await result.innerText();
            await page.getByText(`${title}=Design club`, {
              exact: true,
            }).waitFor();
            expect(preflights).toBe(0);
            expect(room).not.toBe(source);
            if (restart) {
              await page.goto(
                rowLocation(new URL(page.url()), {
                  address: room,
                  embed: false,
                }).href,
              );
            } else await open(room);
            await page.getByText("Design club", { exact: true }).waitFor({
              timeout: 6000,
            });
            await page.getByRole("link", { name: "Members", exact: true })
              .click();
            for (
              const [subject, role] of [[a, "writer"], [b, "reader"], [
                c,
                "writer",
              ]]
            ) {
              await page.getByText(subject + " · " + role, { exact: false })
                .waitFor();
            }
          } catch (error) {
            console.log(await page.locator("body").innerText());
            throw error;
          } finally {
            await Deno.remove(file);
          }
        },
        true,
      ),
  );
}

it("T-LANG-26 lets a writer use role-dependent buttons and guest inputs", () =>
  withPatterns(async ({ page, install, open, writer }) => {
    const room = await install(
      "runtime/core/cf/tests/fixtures/my-role/main.tsx",
      "root",
    );
    await writer(room);
    await open(room);
    const guest = page.frameLocator("cf-iframe iframe").frameLocator("iframe");
    await guest.getByText("true", { exact: true }).waitFor();
    const press = async (name: string) => {
      await page.getByRole("button", { name, exact: true }).click();
      await settled(page);
    };
    await press("Add");
    await press("Choose");
    await page.getByText("Draft pear", { exact: true }).waitFor();
    await press("Remove");
    await page.reload();
    await page.getByText("Selected pear", { exact: true }).waitFor();
    await page.getByText("Items 0", { exact: true }).waitFor();
  }));

it("T-LANG-26 and T-CLIENT-27 promote a writer on an open Chrome connection", () =>
  withPatterns(async ({ page, install, open, writer }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await Deno.writeTextFile(
        file,
        `
        import {handler,myRole,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
        interface Room { name:Default<string, "Test"> }
        const record = handler<void, Room>((_,s)=>{s.name="Deleted";});
        export default pattern((s:PatternState<Room>)=>({
          record:record(s),
          [UI]:<div><span>{myRole() === "owner" ? "Owner controls" : "Writer"}</span>
            <cf-space-act act="delete" verb="record"/>
          </div>
        }));
      `,
      );
      const room = await install(file, "root");
      const promote = await writer(room);
      await open(room);
      await page.getByText("Writer", { exact: true }).waitFor({
        timeout: 9000,
      });
      await page.locator("cf-space-act button").click();
      // The proposal reads membership asynchronously. Keep the caller a
      // writer until its proposal has actually finished without a dialog.
      await page.locator('cf-space-act[aria-busy="false"]').waitFor();
      expect(await page.getByRole("dialog").count()).toBe(0);
      await promote();
      await page.getByText("Owner controls", { exact: true }).waitFor({
        timeout: 9000,
      });
      expect(await page.getByRole("dialog").count()).toBe(0);
    } finally {
      await Deno.remove(file);
    }
  }));

it("T-SHARE-14 starts no run without a release or readable source", () =>
  withPatterns(async ({ page, cli, install, writer, open }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await Deno.writeTextFile(
        file,
        `
        import {pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
        interface Room { title: Default<string,"Room"> }
        export default pattern((s:PatternState<Room>)=>({[UI]:<div>{s.title}</div>}));
      `,
      );
      // The reader can see the root. Its space installed only the executable
      // from another space and has no publication of its own.
      const { address: publisher } = await cli("create");
      const { lineage } = await cli("save", publisher, file, "--first");
      await cli("publish", publisher, lineage, "--audience", "everyone");
      const { address } = await cli("create", "--root", lineage);
      const { did } = await cli("identity");
      await cli(
        "follow",
        address,
        lineage,
        "--source",
        publisher,
        "--publisher",
        did,
        "--mode",
        "review",
        "--hold-ms",
        "0",
      );
      await cli("apply", address, lineage, "1");
      await cli("instantiate", address, lineage, "--root");
      const source = address + "/~root";
      await Deno.writeTextFile(
        file,
        `
        import {handler,pattern,UI,type Default,type PatternState,type Principal} from "@commonfabric/pattern-language";
        interface List { room:Default<string,""> }
        const created = handler<{root:string;subjects:{role:string;subject:Principal}[]},List>((event,s)=>{s.room=event.root;});
        export default pattern((s:PatternState<List>)=>({
          created: created(s),
          [UI]:<div><cf-space-act act="create" root="${source}" verb="created"/></div>
        }));
      `,
      );
      const list = await install(file, "root");
      await writer(list, source);
      const writes: number[] = [];
      page.on("websocket", (socket) => {
        socket.on("framesent", ({ payload }) => {
          if (typeof payload !== "string" && [3, 26, 41].includes(payload[5])) {
            writes.push(payload[5]);
          }
        });
      });
      await open(list);
      await page.locator("cf-space-act button").waitFor({ timeout: 6500 });
      await waitForVisit(page, list);
      writes.length = 0;
      await page.locator("cf-space-act button").click({ timeout: 6500 });
      await page.getByText(/requires a published release/).waitFor({
        timeout: 6000,
      }).catch(async (e) => {
        console.log(await page.locator("body").innerText());
        throw e;
      });
      expect(await page.getByRole("dialog").count()).toBe(0);
      expect(writes).toEqual([]);
    } finally {
      await Deno.remove(file);
    }
  }, true));

it("T-CLIENT-27 sends the record event before leaving the pattern's own space", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await Deno.writeTextFile(
        file,
        `
        import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
        interface Room { name:Default<string, "Test"> }
        const record = handler<void, Room>((_,s)=>{s.name="Recorded";});
        export default pattern((s:PatternState<Room>)=>({
          record:record(s),
          [UI]:<div><span>{s.name}</span><cf-space-act act="leave" verb="record"/></div>
        }));
      `,
      );
      const room = await install(file, "root");
      await writer(room);
      const digest = spaceDigest(room.split("/")[3]);
      const events: string[] = [];
      const leaving = Promise.withResolvers<void>();
      await page.routeWebSocket("**/*", (socket) => {
        const server = socket.connectToServer();
        socket.onMessage((bytes) => {
          if (typeof bytes !== "string" && bytes[5] === 41) {
            const event = decodeSigned(new Uint8Array(bytes));
            if (
              event.kind === "event" &&
              spaceDigest(didFromPublicKey(event.spaceId)) === digest
            ) {
              if (event.target.handler !== spaceVerbs.leave) {
                events.push("callback");
              } else {
                events.push("leave");
                leaving.resolve();
              }
            }
          }
          server.send(bytes);
        });
      });
      await open(room);
      await page.locator("cf-space-act button").click({ timeout: 6500 });
      await page.getByRole("dialog").getByRole("button", {
        name: "Confirm",
        exact: true,
      }).click({ timeout: 6500 });
      await withStuckNet(leaving.promise, "Leave delivery", 6000).catch(
        async (e) => {
          console.log(events, await page.locator("body").innerText());
          throw e;
        },
      );
      expect(events).toEqual(["callback", "leave"]);
    } finally {
      await Deno.remove(file);
    }
  }, true));

/** Creates a public profile and edits it in Home. */
async function createHomeProfile(page: Page, name: string) {
  await page.getByRole("button", { name: "Profile", exact: true }).click();
  await page.locator("#profile-picker cf-space-act button").click();
  await approve(
    page,
    "any authenticated user on this deployment",
    "reader access to this space",
  );
  await page.locator('cf-part cf-input[aria-label="Profile name"] input')
    .waitFor();
  await input(page, "Profile name").fill(name);
  await settled(page);
  await page.getByRole("button", { name: "Save name", exact: true }).click();
  await page.locator("#home-profile-summary").getByText(name, { exact: true })
    .first()
    .waitFor();
}

/** Holds the signed gesture and everything behind it in socket order. */
async function holdGestures(page: Page) {
  let gate:
    | { sent: PromiseWithResolvers<void>; queue: (() => void)[] }
    | undefined;
  await page.routeWebSocket("**/*", (socket) => {
    const server = socket.connectToServer();
    socket.onMessage((payload) => {
      if (
        gate &&
        (gate.queue.length ||
          (typeof payload !== "string" && payload[5] === 41))
      ) {
        gate.queue.push(() => server.send(payload));
        gate.sent.resolve();
      } else {
        server.send(payload);
      }
    });
  });
  return async (submit: () => Promise<void>, check: () => Promise<void>) => {
    const sent = Promise.withResolvers<void>();
    const queue: (() => void)[] = [];
    gate = { sent, queue };
    try {
      await submit();
      await withStuckNet(sent.promise, "Signed gesture");
      await withStuckNet(check(), "Local prediction");
    } finally {
      gate = undefined;
      for (const send of queue) send();
    }
    await settled(page);
  };
}

/** Checks what the shell discloses before approving a reviewed action. */
async function approve(page: Page, ...values: string[]) {
  const dialog = page.getByRole("dialog");
  await dialog.waitFor({ timeout: 10000 });
  const review = await dialog.innerText();
  for (const value of values) expect(review).toContain(value);
  await dialog.getByRole("button", { name: "Confirm", exact: true }).click();
}

/** Waits for a signed space mutation, which outlives the room's subscription. */
function spaceReceipt(
  page: Page,
  verb: number,
  authority: "space" | "export" | "review" = "space",
) {
  const committed = Promise.withResolvers<string>();
  page.on("websocket", (socket) => {
    let target: { id: string; space: string } | undefined;
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string" || payload[5] !== 41) return;
      const event = decodeSigned(new Uint8Array(payload));
      if (
        event.kind === "event" && event.authority.kind === authority &&
        (event.authority.kind === "review"
          ? event.authority.acts.some((act) => act.verb === verb)
          : event.target.handler === verb)
      ) {
        target = {
          id: event.clientEventId.toHex(),
          space: spaceDigest(didFromPublicKey(event.spaceId)),
        };
      }
    });
    socket.on("framereceived", ({ payload }) => {
      if (!target || typeof payload === "string") return;
      const reply = decodeServerMessage(browserFrame(payload));
      if (reply.kind !== "frame") return;
      const outcome = reply.outcomes.find((o) =>
        o.clientEventId === target?.id
      );
      if (outcome?.kind === "committed") committed.resolve(target.space);
    });
  });
  return committed.promise;
}

it("FabriChat creates a space, shares a file and thread, and enforces ownership in Chrome", () =>
  withPatterns(
    async ({ page: ada, cli, install, open, recipient, input: inputId }) => {
      const home = await cli("home", "setup", entry);
      const { did } = await cli("identity");
      const peer = await recipient();
      const bea = await peer.login();
      await open(home.instance);
      const group = "Street gardens";
      const message = "Our first plan";
      const reply = "Let's plant basil.";
      const button = (page: Page, name: string) =>
        page.getByRole("button", { name, exact: true });
      try {
        await createHomeProfile(ada, "Ada");
        await createHomeProfile(bea, "Bea");
        const source = await install(chatRoom, "root");
        const manager = await install(
          chatManager,
          "root",
          JSON.stringify({
            root: source,
            titleInput: inputId("firstTitle"),
            directInput: inputId("direct"),
          }),
        );
        const granted = spaceReceipt(ada, spaceVerbs.grant, "review");
        const revoked = spaceReceipt(ada, spaceVerbs.revoke, "review");
        const deleted = spaceReceipt(ada, spaceVerbs.delete, "review");
        await open(manager);
        await ada.locator("cf-principal").filter({ hasText: did }).first()
          .waitFor();
        await input(ada, "New group").fill(group);
        await settled(ada);
        const invitee = ada.getByLabel("Principal DID").first();
        await invitee.fill(peer.did);
        await invitee.blur();
        await settled(ada);
        await button(ada, "Prepare direct chat").click();
        await settled(ada);
        await button(ada, "Discard proposal").click();
        await settled(ada);
        await button(ada, "Prepare group").click();
        expect(await ada.getByRole("dialog").count()).toBe(0);
        await settled(ada);
        await ada.locator("cf-space-act button").click();
        const address = ada.locator("main").getByText(/^cf:\/\/.*\/~root$/);
        const room = (await address.innerText({ timeout: 45000 })).trim();
        expect(await ada.getByRole("dialog").count()).toBe(0);
        expect(room).not.toBe(source);
        expect(room).not.toBe(manager);
        const space = spaceDigest(room.split("/")[3]);
        await ada.getByRole("link", { name: "Open conversation" }).click();
        await ada.getByRole("heading", { name: group, exact: true }).waitFor();
        await ada.locator("cf-principal").filter({ hasText: did }).first()
          .waitFor();
        await ada.getByText("Invite a writer", { exact: true }).click();
        await ada.locator("cf-person-input input").fill(peer.did);
        await ada.locator("cf-person-input [role=option]").click();
        await settled(ada);
        await ada.locator("details button:has(cf-access article[data-shown])")
          .click();
        expect(await ada.getByRole("dialog").count()).toBe(0);
        expect(await withStuckNet(granted, "Room grant")).toBe(space);
        await open(room);
        await ada.getByRole("heading", { name: group, exact: true }).waitFor();
        await bea.goto(
          rowLocation(new URL(bea.url()), { address: room, embed: false }).href,
        );
        await bea.getByRole("heading", { name: group, exact: true }).waitFor();
        await bea.locator("cf-principal").filter({ hasText: peer.did }).first()
          .waitFor();
        const file = await Deno.makeTempFile({ suffix: ".svg" });
        const picture =
          '<svg xmlns="http://www.w3.org/2000/svg" width="13" height="11"><rect width="13" height="11" fill="green"/></svg>';
        try {
          await Deno.writeTextFile(file, picture);
          await ada.locator("cf-file input[type=file]").setInputFiles(file);
          await ada.getByRole("button", { name: /Download .*\.svg/ }).waitFor();
        } finally {
          await Deno.remove(file);
        }
        await ada.locator("footer cf-textarea textarea").fill(message);
        await settled(ada);
        await button(ada, "Send").click();
        await settled(ada);
        expect(await ada.getByRole("dialog").count()).toBe(0);
        const posted = bea.locator("article").filter({ hasText: message });
        await posted.waitFor();
        expect(await posted.innerText()).toContain("Ada");
        await bea.getByText("Participants · 0", { exact: true }).waitFor();
        await button(ada, "Join participants").click();
        await bea.locator("cf-principal").filter({ hasText: did }).waitFor();
        expect(await ada.locator("footer cf-textarea textarea").inputValue())
          .toBe("");
        const preview = bea.locator("main img[src^='blob:']");
        await preview.waitFor();
        expect(
          await preview.evaluate(async (img: HTMLImageElement) => {
            await img.decode();
            return [img.naturalWidth, img.naturalHeight];
          }),
        ).toEqual([13, 11]);
        const download = bea.waitForEvent("download");
        await bea.getByRole("button", { name: /Download .*\.svg/ }).click();
        expect(await Deno.readTextFile(await (await download).path())).toBe(
          picture,
        );
        expect(await button(bea, "Obliterate").count()).toBe(0);
        await peer.denied(room + "/obliterate", { confirm: true });
        await button(bea, "👍 0").click();
        expect(await bea.getByRole("dialog").count()).toBe(0);
        await button(ada, "👍 1").waitFor();
        const draft = bea.locator("footer cf-textarea textarea");
        await draft.fill("Still drafting");
        await settled(bea);
        await button(bea, "0 replies").click();
        await bea.locator("main aside cf-textarea textarea").fill(reply);
        await settled(bea);
        await button(bea, "Reply in thread").click();
        await settled(bea);
        expect(await bea.getByRole("dialog").count()).toBe(0);
        expect(
          await bea.locator("main aside cf-textarea textarea").inputValue(),
        ).toBe("");
        expect(await draft.inputValue()).toBe("Still drafting");
        await button(ada, "1 reply").click();
        const response = ada.locator("main aside article").filter({
          hasText: reply,
        });
        await response.waitFor();
        expect(await response.innerText()).toContain("Bea");
        await button(bea, "Join participants").click();
        await ada.locator("cf-principal").filter({ hasText: peer.did })
          .waitFor();
        expect(await ada.getByText("Invite people", { exact: true }).count())
          .toBe(0);
        await ada.locator("p").filter({ hasText: peer.did }).locator(
          "button:has(cf-access article[data-shown])",
        ).click();
        expect(await ada.getByRole("dialog").count()).toBe(0);
        expect(await withStuckNet(revoked, "Room revocation")).toBe(space);
        await bea.reload();
        await bea.getByText(
          "This page does not exist, or you cannot open it.",
          { exact: true },
        ).waitFor();
        expect(await bea.locator("article").count()).toBe(0);
        await open(room);
        await ada.getByRole("heading", { name: group, exact: true }).waitFor();
        await ada.locator("button:has(cf-access article[data-shown])").filter({
          hasText: "Delete ",
        }).click();
        expect(await ada.getByRole("dialog").count()).toBe(0);
        expect(await withStuckNet(deleted, "Room deletion")).toBe(space);
        await ada.reload();
        await ada.getByText(
          "This page does not exist, or you cannot open it.",
          { exact: true },
        ).waitFor();
      } catch (error) {
        console.log("Ada", await ada.locator("body").innerText());
        console.log("Bea", await bea.locator("body").innerText());
        throw error;
      }
    },
    true,
    [chatManager, chatRoom],
  ));

/** Holds subscriptions to Home until the test releases them. */
async function holdHome(page: Page, did: string) {
  const digest = spaceDigest(did);
  const reading = Promise.withResolvers<void>();
  const resume = Promise.withResolvers<void>();
  await page.routeWebSocket("**/*", (socket) => {
    const server = socket.connectToServer();
    socket.onMessage(async (bytes) => {
      if (typeof bytes !== "string" && bytes[5] === 0) {
        const request = decodeClientMessage(new Uint8Array(bytes));
        if (request.kind === "subscribe" && request.space !== digest) {
          reading.resolve();
          await resume.promise;
        }
      }
      server.send(bytes);
    });
  });
  return { reading: reading.promise, release: resume.resolve };
}

function spacesPicker(page: Page) {
  return page.getByRole("navigation", { name: "Space navigation" })
    .getByRole("button", { name: "My Spaces" });
}

it("shares the saved appearance with native controls and follows the system again", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const room = await install("patterns/examples/counter/main.tsx", "root");
    await writer(room);
    await page.emulateMedia({ colorScheme: "light" });
    await open(room);
    const increment = page.getByRole("button", { name: "+ Increment" });
    const colors = () =>
      increment.evaluate((button) => {
        const control = getComputedStyle(button);
        const header = getComputedStyle(
          document.querySelector(".row-shell > nav")!,
        );
        return [
          header.backgroundColor,
          control.color,
          control.colorScheme,
        ];
      });
    const appearance = page.getByRole("combobox", { name: "Appearance" });
    await increment.waitFor();
    expect(
      await increment.evaluate((button) =>
        getComputedStyle(button).borderRadius
      ),
    ).toBe("8px");
    const light = await colors();
    expect(light[2]).toBe("light");
    await spacesPicker(page).click();
    await appearance.selectOption("dark");
    await page.keyboard.press("Escape");
    const dark = await colors();
    expect(dark[2]).toBe("dark");
    expect(dark[0]).not.toBe(light[0]);
    expect(dark[1]).not.toBe(light[1]);
    await increment.click();
    await page.getByText("Counter is the 1st number").waitFor();
    await settled(page);
    // A response without the module isolates the first paint from shell startup.
    await page.route(
      "**/main.js",
      (route) => route.fulfill({ contentType: "text/javascript", body: "" }),
      { times: 1 },
    );
    await page.reload();
    expect(await increment.count()).toBe(0);
    expect(
      await page.evaluate(() =>
        getComputedStyle(document.documentElement).colorScheme
      ),
    ).toBe("dark");
    await page.reload();
    await increment.waitFor();
    expect(await colors()).toEqual(dark);
    await spacesPicker(page).click();
    await appearance.selectOption("auto");
    await page.keyboard.press("Escape");
    expect(await colors()).toEqual(light);
    await page.emulateMedia({ colorScheme: "dark" });
    await page.locator('main > cf-theme[style*="color-scheme: dark"]').waitFor({
      state: "attached",
    });
    expect(await colors()).toEqual(dark);
    expect(
      await page.evaluate(() => localStorage.getItem("cf-theme-preference")),
    ).toBeNull();
  }, true));

it("shows the mounted root title and reads other titles on the same socket", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const room = await install(
      "patterns/examples/presence-status/main.tsx",
      "root",
    );
    await writer(room);
    await open(room);
    const picker = spacesPicker(page);
    const menu = page.locator(".row-shell > aside");
    const listing = menu.getByRole("link", {
      name: "Availability",
      exact: true,
    });
    await picker.click();
    await listing.waitFor();
    expect(await listing.getAttribute("aria-current")).toBe("location");
    expect(await listing.getAttribute("title")).toBe(room.split("/")[3]);
    await menu.getByRole("link", { name: "Personal space" }).click();
    await page.locator("main").getByRole("heading", { name: "My Spaces" })
      .waitFor();
    const sockets: string[] = [];
    page.on("websocket", (socket) => sockets.push(socket.url()));
    await picker.click();
    await listing.waitFor({ timeout: 10000 });
    expect(await listing.getAttribute("aria-current")).toBeNull();
    expect(sockets).toEqual([]);
    await listing.click();
    await page.getByRole("button", { name: "Available", exact: true })
      .waitFor();
  }, true));

it("sizes full-bleed and embedded guest iframes without 300x150 collapse", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    await page.setViewportSize({ width: 1280, height: 840 });
    const full = await install(
      "patterns/showcase/iframe-firebreak-commons/main.tsx",
      "root",
    );
    const hybrid = await install(
      "patterns/examples/guest-list/main.tsx",
      "root",
    );
    await writer(full, hybrid);
    await open(full);
    await page.locator("cf-iframe").locator("iframe").waitFor();
    const fullBox = await page.evaluate(() => {
      const nav = document.querySelector(".row-shell > nav")!
        .getBoundingClientRect();
      const host = document.querySelector("cf-iframe")!;
      const frame = host.shadowRoot!.querySelector("iframe")!;
      const style = getComputedStyle(frame);
      return {
        viewportWidth: globalThis.innerWidth,
        viewportHeight: globalThis.innerHeight,
        navHeight: nav.height,
        host: host.getBoundingClientRect().toJSON(),
        frame: frame.getBoundingClientRect().toJSON(),
        borderTopWidth: style.borderTopWidth,
      };
    });
    expect(fullBox.borderTopWidth).toBe("0px");
    expect(Math.abs(fullBox.frame.width - fullBox.viewportWidth))
      .toBeLessThanOrEqual(2);
    expect(Math.abs(fullBox.frame.width - fullBox.host.width))
      .toBeLessThanOrEqual(2);
    expect(
      Math.abs(
        fullBox.frame.height - (fullBox.viewportHeight - fullBox.navHeight),
      ),
    ).toBeLessThanOrEqual(2);

    // Tall shell notices must not collapse or un-bleed a sole guest.
    const underStress = await page.evaluate(() => {
      const notices = document.querySelector(".row-shell > section")!;
      const filler = document.createElement("div");
      filler.style.height = "900px";
      notices.append(filler);
      const frame = document.querySelector("cf-iframe")!.shadowRoot!
        .querySelector("iframe")!.getBoundingClientRect();
      filler.remove();
      return {
        width: frame.width,
        height: frame.height,
        viewportWidth: globalThis.innerWidth,
      };
    });
    expect(Math.abs(underStress.width - underStress.viewportWidth))
      .toBeLessThanOrEqual(2);
    expect(underStress.height).toBeGreaterThanOrEqual(450);

    await page.setViewportSize({ width: 390, height: 844 });
    const mobileBox = await page.evaluate(() => {
      const nav = document.querySelector(".row-shell > nav")!
        .getBoundingClientRect();
      const frame = document.querySelector("cf-iframe")!.shadowRoot!
        .querySelector("iframe")!.getBoundingClientRect();
      return {
        viewportWidth: globalThis.innerWidth,
        viewportHeight: globalThis.innerHeight,
        navHeight: nav.height,
        width: frame.width,
        height: frame.height,
      };
    });
    expect(Math.abs(mobileBox.width - mobileBox.viewportWidth))
      .toBeLessThanOrEqual(2);
    expect(
      Math.abs(
        mobileBox.height - (mobileBox.viewportHeight - mobileBox.navHeight),
      ),
    ).toBeLessThanOrEqual(2);

    await page.getByRole("link", { name: "History" }).click();
    const overlay = page.locator(".row-shell > header");
    await overlay.getByText(
      "What this action needs does not exist, or you cannot open it.",
    ).waitFor();
    expect(await overlay.getByRole("slider").count()).toBe(0);
    const clearance = await overlay.evaluate((header) => {
      globalThis.scrollTo(0, document.documentElement.scrollHeight);
      const frame = document.querySelector("cf-iframe")!
        .getBoundingClientRect();
      return header.getBoundingClientRect().top - frame.bottom;
    });
    expect(clearance).toBeGreaterThanOrEqual(0);
    await overlay.getByRole("button", { name: "Close history" }).click();
    await overlay.waitFor({ state: "hidden" });

    await page.setViewportSize({ width: 1280, height: 840 });
    await open(hybrid);
    await page.locator("cf-iframe").locator("iframe").waitFor();
    const hybridBox = await page.evaluate(() => {
      const main = document.querySelector(".row-shell > main")!
        .getBoundingClientRect();
      const host = document.querySelector("cf-iframe")!;
      const frame = host.shadowRoot!.querySelector("iframe")!;
      const style = getComputedStyle(frame);
      return {
        mainWidth: main.width,
        host: host.getBoundingClientRect().toJSON(),
        frame: frame.getBoundingClientRect().toJSON(),
        borderTopWidth: style.borderTopWidth,
      };
    });
    expect(hybridBox.borderTopWidth).toBe("0px");
    expect(hybridBox.mainWidth).toBeLessThanOrEqual(1024);
    expect(hybridBox.frame.width).toBeGreaterThan(500);
    expect(Math.abs(hybridBox.frame.width - hybridBox.host.width))
      .toBeLessThanOrEqual(2);
    expect(hybridBox.frame.height).toBeGreaterThanOrEqual(400);
    expect(Math.abs(hybridBox.frame.height - hybridBox.host.height))
      .toBeLessThanOrEqual(2);

    await page.setViewportSize({ width: 1280, height: 1040 });
    const tallHybrid = await page.evaluate(() => {
      const frame = document.querySelector("cf-iframe")!.shadowRoot!
        .querySelector("iframe")!.getBoundingClientRect();
      return { height: frame.height, bottom: frame.bottom };
    });
    expect(tallHybrid.height).toBeGreaterThan(hybridBox.frame.height + 150);
    expect(tallHybrid.bottom).toBeGreaterThanOrEqual(1000);

    // A sole themed wrapper marked with data-cf-sized keeps its explicit height
    // instead of absorbing remaining viewport height, while unmarked wrappers keep fallback sizing.
    const sizedBoxes = await page.evaluate(() => {
      const theme = document.querySelector(".row-shell > main > cf-theme")!;
      const frame = document.querySelector("cf-iframe")!;
      const originalParent = frame.parentElement!;
      const originalNext = frame.nextSibling;

      const wrap = document.createElement("div");
      wrap.setAttribute("style", "height: 96px");
      wrap.setAttribute("data-cf-sized", "");
      wrap.append(frame);
      const savedChildren = [...theme.childNodes];
      theme.replaceChildren(wrap);
      const soleShortHost = Math.round(frame.getBoundingClientRect().height);
      const soleShortInner = Math.round(
        frame.shadowRoot!.querySelector("iframe")!.getBoundingClientRect()
          .height,
      );

      wrap.setAttribute("style", "height: 560px");
      const button = document.createElement("button");
      button.textContent = "Reset";
      button.style.height = "40px";
      wrap.prepend(button);
      const tallWithSiblingWrap = Math.round(
        wrap.getBoundingClientRect().height,
      );
      const tallWithSiblingInner = Math.round(
        frame.shadowRoot!.querySelector("iframe")!.getBoundingClientRect()
          .height,
      );
      button.remove();

      wrap.setAttribute("style", "width: 400px; aspect-ratio: 2 / 1");
      const aspectInner = Math.round(
        frame.shadowRoot!.querySelector("iframe")!.getBoundingClientRect()
          .height,
      );

      wrap.setAttribute("style", "height: auto");
      wrap.removeAttribute("data-cf-sized");
      const autoFallback = Math.round(
        frame.shadowRoot!.querySelector("iframe")!.getBoundingClientRect()
          .height,
      );

      wrap.setAttribute("style", "height: 100%");
      const percentFallback = Math.round(
        frame.shadowRoot!.querySelector("iframe")!.getBoundingClientRect()
          .height,
      );

      wrap.setAttribute("style", "min-height: 200px");
      const unsizedFallback = Math.round(
        frame.shadowRoot!.querySelector("iframe")!.getBoundingClientRect()
          .height,
      );

      theme.replaceChildren(...savedChildren);
      originalParent.insertBefore(frame, originalNext);
      return {
        soleShortHost,
        soleShortInner,
        tallWithSiblingWrap,
        tallWithSiblingInner,
        aspectInner,
        autoFallback,
        percentFallback,
        unsizedFallback,
      };
    });
    expect(sizedBoxes.soleShortHost).toBe(96);
    expect(sizedBoxes.soleShortInner).toBe(96);
    expect(sizedBoxes.tallWithSiblingWrap).toBe(560);
    expect(sizedBoxes.tallWithSiblingInner).toBe(520);
    expect(sizedBoxes.aspectInner).toBe(200);
    expect(sizedBoxes.autoFallback).toBeGreaterThanOrEqual(400);
    expect(sizedBoxes.percentFallback).toBeGreaterThanOrEqual(400);
    expect(sizedBoxes.unsizedFallback).toBeGreaterThanOrEqual(400);
  }, true));

it("discards an untouched preview on exit after opening History from a live view", () =>
  withPatterns(
    async ({ page, install, open }) => {
      const room = await install("patterns/examples/counter/main.tsx", "root");
      const roomDigest = spaceDigest(room.split("/")[3]);
      const discard = Promise.withResolvers<void>();
      let exiting = false;
      page.on("websocket", (socket) => {
        socket.on("framesent", ({ payload }) => {
          if (!exiting || typeof payload === "string" || payload[5] !== 41) {
            return;
          }
          const event = decodeSigned(new Uint8Array(payload));
          if (
            event.kind === "event" &&
            event.target.handler === spaceVerbs.discard &&
            spaceDigest(didFromPublicKey(event.spaceId)) === roomDigest
          ) discard.resolve();
        });
      });
      await open(room);
      const button = (name: string) =>
        page.getByRole("button", { name, exact: true });
      await button("+ Increment").click();
      await page.getByText("Counter is the 1st number").waitFor();
      await settled(page);
      await page.getByRole("link", { name: "History" }).click();
      await button("Step back").click();
      await page.locator('fieldset[aria-busy="false"]').getByText(/Preview #/)
        .waitFor();
      exiting = true;
      await page.goto("about:blank");
      await withStuckNet(
        discard.promise,
        "History preview discard on page exit",
      );
    },
    false,
    [],
    [
      // Where each document gets a frame host of its own, as Chrome does by
      // default, neither Playwright nor DevTools reports what the document
      // being left sends once the navigation commits, though a server still
      // receives it. That also holds for a document that Chrome keeps for a
      // person who goes back. This test watches the page's frames, so it keeps
      // the document in the host it was loaded in, and lets it end.
      "--disable-features=RenderDocument,BackForwardCache",
    ],
  ));

it("starts the worker before the first screen and waits to run the pattern", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const room = await install("patterns/examples/counter/main.tsx", "root");
    await writer(room);
    const held = Promise.withResolvers<void>();
    const queued: Array<() => void> = [];
    let released = false;
    await page.routeWebSocket("**/*", (socket) => {
      socket.connectToServer().onMessage((payload) => {
        if (
          !released &&
          (queued.length ||
            typeof payload !== "string" && browserFrame(payload)[5] === 4)
        ) {
          queued.push(() => socket.send(payload));
          held.resolve();
        } else socket.send(payload);
      });
    });
    const started = page.waitForEvent("worker");
    await open(room);
    const worker = await withStuckNet(started, "Pattern worker startup");
    const entries = () =>
      worker.evaluate(() =>
        performance.getEntriesByName("row-first-entry").length
      );
    const increment = page.getByRole("button", { name: "+ Increment" });
    try {
      await withStuckNet(held.promise, "Opening screen");
      expect(await entries()).toBe(0);
      expect(await increment.isVisible()).toBe(false);
    } finally {
      released = true;
      for (const send of queued) send();
    }
    await increment.click();
    await page.getByText("Counter is the 1st number").waitFor();
    expect(await entries()).toBe(1);
  }, true));

/** Its two buttons act on the first bill that nobody deferred. */
const QUEUE = `
import {
  handler, pattern, UI, type Default, type PatternState,
} from "@commonfabric/pattern-language";

interface Bill { title: string; deferred: Default<boolean, false> }
interface Queue {
  bills: Default<Bill[], []>;
  approved: Default<string, "">;
  written: Default<string, "">;
}

const add = handler<{ titles: string[] }, Queue>(({ titles }, s) => {
  for (const title of titles) s.bills.push({ title });
});
const defer = handler<void, Queue>((_, s) => {
  const first = s.bills.find((bill) => !bill.deferred);
  if (first !== undefined) first.deferred = true;
});
const approve = handler<{ bill: Bill }, Queue>(({ bill }, s) => {
  s.approved = s.approved + " " + bill.title + ".";
});
const write = handler<{ title: string }, Queue>(({ title }, s) => {
  s.written = s.written + " " + title + ".";
});

export default pattern((s: PatternState<Queue>) => {
  const next = s.bills.find((bill) => !bill.deferred);
  const yes = approve(s);
  const note = write(s);
  return {
    add: add(s),
    defer: defer(s),
    [UI]: next === undefined ? <div>No bills</div> : (
      <div>
        <button type="button" onClick={() => yes({ bill: next })}>
          Approve {next.title}
        </button>
        <button type="button" onClick={() => note({ title: next.title })}>
          Write down {next.title}
        </button>
        <p>Approved:{s.approved}</p>
        <p>Written down:{s.written}</p>
      </div>
    ),
  };
});
`;

type HeldPage = typeof globalThis & {
  heldPaint: Promise<void>;
  holdPaint(text: string): void;
  releasePaint(): void;
};

/**
 * Lets a test hold back the replies of the core's worker, starting with the
 * first one that contains a text. The page then shows an earlier paint than
 * the core, as it does for some milliseconds after each update.
 */
function holdPaints() {
  const window = globalThis as HeldPage;
  const held: (() => void)[] = [];
  let wanted: string | undefined;
  let holding = false;
  let arrived = () => {};
  window.holdPaint = (text) => {
    wanted = text;
    window.heldPaint = new Promise((resolve) => arrived = resolve);
  };
  window.releasePaint = () => {
    wanted = undefined;
    holding = false;
    for (const deliver of held.splice(0)) deliver();
  };
  // Texts are UTF-16 at any offset, so the zero bytes are left out.
  const paints = (reply: Record<string, unknown>) =>
    Object.values(reply).some((bytes) =>
      bytes instanceof Uint8Array &&
      new TextDecoder().decode(bytes.filter((byte) => byte !== 0))
        .includes(wanted!)
    );
  const own = Object.getOwnPropertyDescriptor(Worker.prototype, "onmessage")!;
  Object.defineProperty(Worker.prototype, "onmessage", {
    configurable: true,
    get() {
      return own.get!.call(this);
    },
    set(receive: ((event: MessageEvent) => void) | null) {
      own.set!.call(
        this,
        receive && ((event: MessageEvent) => {
          if (!holding && wanted !== undefined && paints(event.data ?? {})) {
            holding = true;
            arrived();
          }
          if (holding) held.push(() => receive.call(this, event));
          else receive.call(this, event);
        }),
      );
    },
  });
}

it("sends what a button showed when an update is on its way to the page", () =>
  withPatterns(async ({ page, install, writer, open, cli }) => {
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    let room: string;
    try {
      await Deno.writeTextFile(file, QUEUE);
      room = await install(file, "root");
    } finally {
      await Deno.remove(file);
    }
    const titles = ["Bill 1", "Bill 2", "Bill 3"];
    await cli("call", room + "/add", JSON.stringify({ titles }));
    await writer(room);
    await page.addInitScript(holdPaints);
    await open(room);
    const button = (name: string) =>
      page.getByRole("button", { name, exact: true });
    await button("Approve Bill 1").waitFor();
    await settled(page);

    // The core has painted the next bill, and the page still shows the first.
    await page.evaluate(() => (globalThis as HeldPage).holdPaint("Bill 2"));
    await cli("call", room + "/defer", "{}");
    await withStuckNet(
      page.evaluate(() => (globalThis as HeldPage).heldPaint),
      "paint of the next bill",
    );
    await button("Approve Bill 1").click();
    await button("Write down Bill 1").click();
    await page.evaluate(() => (globalThis as HeldPage).releasePaint());

    await button("Approve Bill 2").waitFor();
    await settled(page);
    const lines = page.locator("main p");
    expect(await lines.allTextContents()).toEqual([
      "Approved: Bill 1.",
      "Written down: Bill 1.",
    ]);
    expect(await page.getByRole("alert").count()).toBe(0);

    await button("Approve Bill 2").click();
    await page.getByText("Approved: Bill 1. Bill 2.").waitFor();
  }));

describe("row-assets", () => {
  it("shares one engine session and recovers once when it restarts", () =>
    withPatterns(async ({ page, install, writer, open }) => {
      const room = await install("patterns/examples/counter/main.tsx", "root");
      await writer(room);
      const increment = page.getByRole("button", { name: "+ Increment" });
      let discoveries = 0;
      let sockets = 0;
      page.on("request", (request) => {
        if (new URL(request.url()).pathname === "/.well-known/cf-server") {
          discoveries++;
        }
      });
      page.on("websocket", () => sockets++);
      await open(room);
      await increment.waitFor();
      await settled(page);
      expect([discoveries, sockets]).toEqual([1, 1]);

      // Home, directory lookups and the counter share the same lease.
      const recovered = Promise.withResolvers<void>();
      let connections = 0;
      const sessions: number[] = [];
      /** Types of the messages on the last connection, sent (>) or received (<). */
      const messages: string[] = [];
      let restart: (() => void) | undefined;
      await page.routeWebSocket("**/*", (socket) => {
        if (++connections === 2) {
          // Lose the first replacement before its welcome.
          return socket.close();
        }
        const peer = socket.connectToServer();
        if (connections === 1) {
          peer.onMessage((bytes) => {
            if (typeof bytes !== "string" && bytes[5] === 15) {
              sessions.push(decodeControl(new Uint8Array(bytes)).session ?? 0);
            }
            socket.send(bytes);
          });
          restart = () => {
            for (const session of sessions) {
              socket.send(Buffer.from(encodeControl({
                kind: "closing",
                reason: "restart",
                session,
              })));
            }
          };
        } else {
          socket.onMessage((bytes) => {
            if (typeof bytes !== "string") messages.push(">" + bytes[5]);
            peer.send(bytes);
          });
          peer.onMessage((bytes) => {
            if (typeof bytes !== "string") {
              messages.push("<" + browserFrame(bytes)[5]);
            }
            socket.send(bytes);
          });
          recovered.resolve();
        }
      });
      await page.reload();
      await increment.waitFor();
      await settled(page);
      expect(sessions).toEqual([0]);
      if (!restart) throw new Error("Missing directory connection");
      // A transient outage can outlast the socket and the first discovery.
      await page.route(
        "**/.well-known/cf-server",
        (route) => route.fulfill({ status: 503 }),
        { times: 1 },
      );
      restart();
      await withStuckNet(recovered.promise, "Directory reconnect");
      await increment.click();
      await page.getByText("Counter is the 1st number").waitFor().catch(
        (error) => {
          console.error("Messages:", messages.join(" "));
          throw error;
        },
      );
      await settled(page);
      expect([discoveries, connections]).toEqual([5, 3]);
    }, true));

  it("renders an exported view while Home is still loading", () =>
    withPatterns(async ({ page, install, writer, open }) => {
      const room = await install("patterns/examples/counter/main.tsx", "root");
      await writer(room);
      const home = await holdHome(page, room.split("/")[3]);
      try {
        await open(room + "/value");
        await withStuckNet(home.reading, "Home directory read");
        await page.locator("main ol li").getByText("0", { exact: true })
          .waitFor({ timeout: 9000 });
      } finally {
        home.release();
      }
    }, true));

  it("renders and commits a click while Home is still loading", () =>
    withPatterns(async ({ page, install, writer, open }) => {
      const room = await install("patterns/examples/counter/main.tsx", "root");
      await writer(room);
      const did = room.split("/")[3];
      const home = await holdHome(page, did);
      const increment = page.getByRole("button", { name: "+ Increment" });
      await open(room);
      let top: number;
      try {
        await withStuckNet(home.reading, "Home directory read");
        await increment.click();
        await page.getByText("Counter is the 1st number").waitFor();
        await settled(page);
        top = await increment.evaluate((button) =>
          button.getBoundingClientRect().top
        );
      } finally {
        home.release();
      }
      await spacesPicker(page).click();
      await page.locator("aside").getByRole("link", {
        name: "Counter: 1",
        exact: true,
      }).waitFor();
      expect(
        await increment.evaluate((button) =>
          button.getBoundingClientRect().top
        ),
      ).toBe(top);
    }, true));

  it("lists a direct grant in Home once without sending a room event", () =>
    withPatterns(async ({ page, install, writer, open }) => {
      const room = await install("patterns/examples/counter/main.tsx", "root");
      await writer(room);
      const did = room.split("/")[3];
      const events: string[] = [];
      const clients: string[] = [];
      let homeDid = "";
      const lookups = new Map<string, number>();
      const requested: (string | undefined)[] = [];
      const beforeFirst: number[][] = [];
      page.on("websocket", (socket) => {
        let pending = true;
        const tags: number[] = [];
        socket.on("framereceived", ({ payload }) => {
          if (
            pending && typeof payload !== "string" &&
            browserFrame(payload)[5] === 4
          ) {
            beforeFirst.push(tags);
            pending = false;
          }
        });
        socket.on("framesent", ({ payload }) => {
          if (typeof payload === "string") return;
          if (pending) tags.push(payload[5]);
          if (payload[5] === 14) {
            const proof = decodeControl(new Uint8Array(payload));
            if (proof.kind === "open") {
              clients.push(proof.clientKind);
              requested.push(proof.firstView);
              // The delegation travels without its issuer's key, which the
              // `open` holds in `keys`.
              homeDid = decodeDetachedDelegation(
                proof.chain[0],
                (issuer) =>
                  proof.keys?.find((key) => didFromPublicKey(key) === issuer),
              ).issuer;
            }
          }
          if (payload[5] === 20) {
            const read = decodeResolution(new Uint8Array(payload));
            if (read.kind === "resolve") {
              lookups.set(read.address.split("/")[3], read.session ?? 0);
            }
          }
          if (payload[5] === 41) {
            const event = decodeSigned(new Uint8Array(payload));
            if (event.kind === "event") {
              events.push(spaceDigest(didFromPublicKey(event.spaceId)));
            }
          }
        });
      });
      await open(room);
      const counter = page.getByRole("heading", { name: "Simple Counter" });
      await counter.waitFor();
      const picker = spacesPicker(page);
      await picker.focus();
      await page.keyboard.press("Enter");
      const listing = page.locator("aside").getByRole("link", {
        name: "Counter: 0",
        exact: true,
      });
      await listing.waitFor();
      expect(await listing.getAttribute("title")).toBe(did);
      expect(await listing.count()).toBe(1);
      expect(await page.locator("aside").innerText()).toContain("writer");
      expect(await listing.getAttribute("aria-current")).toBe("location");
      await page.keyboard.press("Escape");
      await listing.waitFor({ state: "hidden" });
      expect(await picker.evaluate((el) => el === document.activeElement)).toBe(
        true,
      );
      expect(events.length).toBeGreaterThan(0);
      expect(events).not.toContain(spaceDigest(did));
      expect(clients).toEqual(["engine"]);
      clients.length = 0;
      lookups.clear();
      events.length = 0;
      await page.setViewportSize({ width: 375, height: 740 });
      await page.reload();
      await counter.waitFor();
      await picker.click();
      await listing.waitFor();
      expect(clients).toEqual(["engine"]);
      expect(requested).toEqual([room, room]);
      // Both enrollment and reload receive the pattern before any Home request.
      expect(beforeFirst).toEqual([[14], [14]]);
      expect(homeDid).not.toBe(did);
      expect(lookups.has(homeDid)).toBe(true);
      expect(new Set(lookups.values())).toEqual(new Set([0]));
      expect(await listing.count()).toBe(1);
      expect(events).toEqual([]);
      await page.getByRole("link", { name: "Personal space" }).click();
      await page.locator("main").getByRole("heading", { name: "My Spaces" })
        .waitFor();
      expect(
        await page.locator("main").getByRole("button", {
          name: did,
          exact: true,
        }).count(),
      ).toBe(1);
    }, true));

  it("keeps a budget visible across reload and its notes private to their author", () =>
    withPatterns(async ({ page, cli, install, open, writer, secondDevice }) => {
      await cli("home", "setup", entry);
      const address = await install(
        "patterns/apps/budget-tracker/confidential.tsx",
        "root",
      );
      await open(address);
      await input(page, "Description").fill("Market");
      await input(page, "Amount").fill("42.5");
      await input(page, "Category").fill("Food");
      await settled(page);
      await page.getByRole("button", { name: "Add Expense" }).click();
      await settled(page);
      await page.getByText("Total Spent: $42.50").waitFor();
      await input(page, "Budget category").fill("Food");
      await input(page, "Monthly limit").fill("25");
      await settled(page);
      await page.getByRole("button", { name: "Set Budget", exact: true })
        .click();
      await settled(page);
      const status = "Food: $42.50 / $25 (170%)";
      await page.getByText(status).waitFor();
      await page.reload();
      await page.getByText(status).waitFor();
      expect(await page.locator("main").innerText()).toContain("Market");
      await writer(address);
      const other = await secondDevice(address);
      await other.getByText(status).waitFor();
      expect(await other.locator("main").innerText()).not.toContain("Market");
      await page.getByRole("button", { name: "Remove expense 1" }).click();
      await settled(page);
      await other.getByText("Total Spent: $0.00").waitFor();
      await page.getByRole("button", { name: "Remove budget Food" }).click();
      await settled(page);
      await page.getByText("Budgets (0)").waitFor();
    }));

  it("opens a rootless space after losing the Home registration receipt", () =>
    withPatterns(async ({ page, cli, open }) => {
      const { address } = await cli("create");
      const held = Promise.withResolvers<void>();
      let submissions = 0;
      await page.routeWebSocket("**/*", (socket) => {
        const server = socket.connectToServer();
        let record: string | undefined;
        socket.onMessage((payload) => {
          if (typeof payload !== "string" && payload[5] === 41) {
            const event = decodeSigned(new Uint8Array(payload));
            if (
              event.kind === "event" && event.authority.kind === "export" &&
              event.target.handler === spaceVerbs.recordDelegation
            ) {
              record = event.clientEventId.toHex();
              submissions++;
            }
          }
          server.send(payload);
        });
        server.onMessage((payload) => {
          if (
            record && submissions === 1 && typeof payload !== "string"
          ) {
            const frame = decodeServerMessage(browserFrame(payload));
            if (
              frame.kind === "frame" &&
              frame.outcomes.some((reply) =>
                reply.clientEventId === record && reply.kind === "committed"
              )
            ) {
              held.resolve();
              return;
            }
          }
          socket.send(payload);
        });
      });
      await open(address + "/~root");
      await held.promise;
      await page.reload();
      const heading = page.getByRole("heading", { name: /no root instance/i });
      await heading.or(page.getByText(/Device registration failed/)).waitFor();
      expect(await heading.isVisible()).toBe(true);
      // Home holds the delegation already, so no page sends it again.
      expect(submissions).toBe(1);
      await page.reload();
      await heading.waitFor();
      expect(submissions).toBe(1);
    }));

  it("files the full title at zero key delay in a rootless Topics instance", () =>
    withPatterns(async ({ page, cli, open }) => {
      const { address } = await cli("create");
      const { lineage } = await cli(
        "save",
        address,
        "patterns/apps/topics/ui.tsx",
        "--first",
      );
      const { instance } = await cli("instantiate", address, lineage);
      await open(instance);
      await page.getByText("New Topic", { exact: true }).click();
      await typeTitle(page, "Title", "press");
      await page.getByRole("button", { name: "File Topic" }).click();
      await settled(page);
      await page.reload();
      await page.getByRole("button", {
        name: "#1 " + title + " · 0 comments",
        exact: true,
      }).waitFor();
      await open(address + "/~root");
      await page.getByRole("heading", { name: /no root instance/i }).waitFor();
    }));

  it("searches a large Topics board as the viewer types without including sibling boards", () =>
    withPatterns(async ({ page, cli, open }) => {
      const { address } = await cli("create");
      const { lineage } = await cli(
        "save",
        address,
        "patterns/apps/topics/ui.tsx",
        "--first",
      );
      const { instance: board } = await cli("instantiate", address, lineage);
      const { instance: sibling } = await cli("instantiate", address, lineage);
      await cli(
        "call",
        sibling + "/file",
        JSON.stringify({ rows: [{ 0: "Cal", 1: "Salad", 2: [], 3: "Lunch" }] }),
      );
      await cli(
        "call",
        board + "/file",
        JSON.stringify({
          rows: [
            { 0: "Ada", 1: "Soup", 2: [], 3: "Lunch" },
            { 0: "Ben", 1: "Salad", 2: [], 3: "Dinner" },
          ],
        }),
      );
      // Push both matches beyond the activity page and the 4,096-element
      // array limit. The search must rank the whole collection.
      const batch = JSON.stringify({
        rows: Array(512).fill({ 0: "Ada", 1: "", 2: [], 3: "Other" }),
      });
      for (let i = 0; i < 8; i++) await cli("call", board + "/file", batch);
      await open(board);
      const search = input(page, "Search");
      const topics = page.locator("aside li button");
      await topics.nth(49).waitFor();
      const activity = await topics.allTextContents();
      await search.pressSequentially("lun");
      await settled(page);
      expect(await search.inputValue()).toBe("lun");
      expect(await topics.allTextContents()).toEqual(["#1 Lunch · 0 comments"]);
      await search.fill("  SAL  ");
      await settled(page);
      expect(await topics.allTextContents()).toEqual([
        "#2 Dinner · 0 comments",
      ]);
      await page.getByRole("button", { name: "Activity" }).click();
      await settled(page);
      expect(await topics.allTextContents()).toEqual(activity);
      await page.getByRole("button", { name: "Words" }).click();
      await settled(page);
      expect(await topics.allTextContents()).toEqual([
        "#2 Dinner · 0 comments",
      ]);
      // Entering the text that was left with Activity searches for it again,
      // whether the viewer types it or composes it with an input method.
      const composition = (type: string) =>
        search.evaluate((node, type) => {
          node.dispatchEvent(
            new CompositionEvent(type, { bubbles: true, composed: true }),
          );
        }, type);
      const compose = async (text: string) => {
        await composition("compositionstart");
        await search.fill(text);
        await composition("compositionend");
      };
      for (
        const enter of [
          (text: string) => search.pressSequentially(text),
          compose,
        ]
      ) {
        await page.getByRole("button", { name: "Activity" }).click();
        await settled(page);
        expect(await topics.allTextContents()).toEqual(activity);
        await search.selectText();
        await enter("din");
        await settled(page);
        await search.selectText();
        await enter("  SAL  ");
        await settled(page);
        expect(await search.inputValue()).toBe("  SAL  ");
        expect(await topics.allTextContents()).toEqual([
          "#2 Dinner · 0 comments",
        ]);
      }
      await search.fill("missing");
      await settled(page);
      expect(await topics.count()).toBe(0);
      await search.clear();
      await settled(page);
      expect(await topics.allTextContents()).toEqual(activity);
      expect(
        await page.getByRole("button", {
          name: "Activity",
          pressed: true,
        }).isVisible(),
      ).toBe(true);
    }));

  it("opens the designated root and renders both Battleship boards without renderer issues", () =>
    withPatterns(async ({ page, install, open }) => {
      const game = await install(
        "patterns/showcase/battleship/pass-and-play/main.tsx",
        "designate",
      );
      const diagnostics: string[] = [];
      page.on("console", (message) => {
        if (/Pattern rendering issues|sink-violation/.test(message.text())) {
          diagnostics.push(message.text());
        }
      });
      await open(game);
      await page.getByRole("button", { name: "I'm Player 1 - Ready!" }).click();
      await settled(page);
      await page.getByRole("heading", { name: "Enemy Waters" }).waitFor();
      expect(
        await page.getByRole("heading", { name: "Your Fleet" }).isVisible(),
      ).toBe(true);
      expect(await page.locator("body").innerText()).not.toMatch(
        /sink-violation|\[\{"kind":/,
      );
      expect(diagnostics).toEqual([]);
    }));

  for (const mode of ["root", "rootless"] as const) {
    it(`uses the Home profile for FabriChat and Lunch Poll and clears a submitted draft (${mode})`, () =>
      withPatterns(async ({ page, cli, install, open, secondDevice }) => {
        const chat = await install(
          chatRoom,
          mode,
          mode === "rootless" ? '{"attachments":[]}' : "{}",
        );
        const poll = await install(
          "patterns/apps/lunch-poll/main.tsx",
          mode,
        );
        const prompt = page.getByText(
          "Set a display name in your home profile to send messages.",
        );
        // A direct link can render while the browser is installing Home.
        // Let it finish before the CLI tries to install the same root.
        const recorded = spaceReceipt(
          page,
          spaceVerbs.recordDelegation,
          "export",
        );
        await open(chat);
        await prompt.waitFor();
        await withStuckNet(recorded, "Record the device in Home");
        const home = await cli("home", "setup", entry);
        await open(chat);
        await prompt.waitFor();
        await open(poll);
        const joinPoll = page.getByRole("button", { name: "Join poll" });
        await joinPoll.click();
        await settled(page);
        const alert = page.getByRole("alert");
        expect(await alert.isVisible()).toBe(true);
        expect(await alert.innerText()).toBe(
          "The pattern says: Set a display name in Home to join.",
        );
        expect(await joinPoll.isVisible()).toBe(true);
        await open(home.instance);
        const name = "Sam";
        await createHomeProfile(page, name);
        await page.getByText("default", { exact: true }).waitFor();
        await open(chat);
        await page.getByText(name, { exact: true }).waitFor();
        await open(poll);
        await joinPoll.click();
        await settled(page);
        await page.getByRole("listitem").filter({ hasText: name }).waitFor();
        expect(await alert.count()).toBe(0);
        await typeTitle(page, "Option title", "type");
        await input(page, "Option title").press("Enter");
        await settled(page);
        expect(await input(page, "Option title").inputValue()).toBe("");
        // A refused duplicate must leave the editor available for correction.
        await input(page, "Option title").fill(title);
        await input(page, "Option title").press("Enter");
        await settled(page);
        expect(await alert.innerText()).toBe(
          "The pattern says: Option already listed.",
        );
        expect(await input(page, "Option title").inputValue()).toBe(title);
        const beforeReceipt = await holdGestures(page);
        await page.reload();
        await page.getByRole("heading", { name: title, exact: true }).waitFor();

        const green = page.getByRole("button", { name: "green", exact: true });
        const tally = page.getByRole("listitem").filter({
          hasText: title + ": 1 green, 0 yellow, 0 red",
        });
        await beforeReceipt(() => green.click(), async () => {
          await tally.waitFor();
          expect(await green.getAttribute("aria-pressed")).toBe("true");
        });
        expect(await tally.count()).toBe(1);
        expect(await green.getAttribute("aria-pressed")).toBe("true");
        const red = page.getByRole("button", { name: "red", exact: true });
        const switched = page.getByRole("listitem").filter({
          hasText: title + ": 0 green, 0 yellow, 1 red",
        });
        await beforeReceipt(() => red.click(), async () => {
          await switched.waitFor();
          expect(await green.getAttribute("aria-pressed")).toBe("false");
          expect(await red.getAttribute("aria-pressed")).toBe("true");
        });
        expect(await switched.count()).toBe(1);
        await beforeReceipt(() => red.click(), async () => {
          await page.getByRole("listitem").filter({
            hasText: title + ": 0 green, 0 yellow, 0 red",
          }).waitFor();
          expect(await red.getAttribute("aria-pressed")).toBe("false");
        });
        expect(await switched.count()).toBe(0);

        await open(chat);
        const composer = page.locator("footer cf-textarea textarea");
        const message = "See you at lunch";
        const pending = page.locator('footer span[aria-busy="true"]').filter({
          hasText: message,
        });
        const posted = page.locator("article cf-markdown").filter({
          hasText: message,
        });
        // Hold the edit too. Sending must not require a draft round trip.
        await beforeReceipt(async () => {
          await composer.fill(message);
          await page.getByRole("button", { name: "Send", exact: true }).click();
          expect(await page.getByRole("dialog").count()).toBe(0);
        }, async () => {
          await pending.waitFor();
          expect(await posted.count()).toBe(0);
          await composer.fill("Next draft");
          expect(await pending.isVisible()).toBe(true);
        });
        expect(await pending.count()).toBe(0);
        expect(await posted.count()).toBe(1);
        expect(await composer.inputValue()).toBe("Next draft");

        // The open room follows a name that the person changes in Home.
        const other = await secondDevice(home.instance);
        await other.getByRole("button", { name: "Profile", exact: true })
          .click();
        await input(other, "Profile name").fill("Samira");
        await settled(other);
        await other.getByRole("button", { name: "Save name", exact: true })
          .click();
        await page.getByText("Samira", { exact: true }).first().waitFor();
      }));
  }

  it("runs the compiled Home in Chrome and retains its build across a live publication", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const { assets, binary } = await build(dir);
      const manifest: BuildManifest = JSON.parse(
        await Deno.readTextFile(join(assets, "build-manifest.json")),
      );
      const compiled = await compileRust(entry, dir);
      const key = join(dir, "owner.key");
      const { did } = JSON.parse(await run(binary("cf"), ["keygen", key]));
      const config = join(dir, "server.json");
      const signing = join(dir, "deployment.seed");
      await Deno.writeFile(
        signing,
        crypto.getRandomValues(new Uint8Array(32)),
        { mode: 0o600 },
      );
      await Deno.writeTextFile(
        join(dir, "creation.json"),
        JSON.stringify({
          creators: { [did]: 1 },
          invitation_lifetime_ms: 120000,
        }),
      );
      await Deno.writeTextFile(
        config,
        JSON.stringify({
          listen: "127.0.0.1:0",
          static_dir: assets,
          data_dir: dir,
        }),
      );
      const serve = (dev: boolean, visit: (host: string) => Promise<void>) =>
        withServer(binary("commonfabric-row-server"), [config], visit, {
          CF_SIGNING_SEED_FILE: signing,
          CF_DEV_RELOAD: String(dev),
        });
      const publish = async () =>
        publishFiles(assets, {
          "main.js": await Deno.readFile(join(assets, "main.js")),
          "worker.js": await Deno.readFile(join(assets, "worker.js")),
          "commonfabric_core_wasm.wasm": await Deno.readFile(
            join(assets, "commonfabric_core_wasm.wasm"),
          ),
          "index.html": new TextEncoder().encode("<main>Updated</main>"),
        });
      await serve(false, async (host) => {
        const cli = connectCli(binary("cf"), host, dir, key);
        const { lineage } = compiled.lock;
        const { address } = await cli("create", "--home", "--root", lineage);
        const saved = await cli("save", address, entry, "--first");
        expect(saved.status).toBe("committed");
        expect(saved.plan_hash).toBe(compiled.plans[0].hash);
        expect((await cli("instantiate", address, lineage, "--root")).status)
          .toBe("committed");
        const path = join(assets, "build-manifest.json");
        const bytes = await Deno.readFile(path);
        await publish();
        expect(
          await (await fetch("http://" + host + "/build-manifest.json")).json(),
        ).toEqual(manifest);
        await Deno.writeFile(path, bytes);
      });
      await serve(true, async (host) => {
        const base = new URL("http://" + host);
        const origin = base.origin;
        const describeServer = async () =>
          await (await fetch(origin + "/.well-known/cf-server")).json();
        const before = await describeServer();
        expect(before.builds[0].identifier).toBe(manifest.identifier);
        expect(before.plans).toEqual({
          formats: manifest.formats,
          profiles: manifest.profiles,
        });
        const path = join(assets, "build-manifest.json");
        const bytes = await Deno.readFile(path);
        await Deno.writeTextFile(path, "{}");
        expect(await describeServer()).toMatchObject({ builds: before.builds });
        await Deno.writeFile(path, bytes);
        await checkAssets(origin, manifest);
        await chrome(async (page) => {
          const route = rowLocation(base, {
            address: "cf://" + host + "/" + did + "/~root",
            embed: false,
          });
          const requests = new Set<string>();
          const errors: string[] = [];
          page.on("pageerror", (error) => errors.push(error.message));
          page.on("request", (request) => requests.add(request.url()));
          const receipt = Promise.withResolvers<void>();
          const release = Promise.withResolvers<void>();
          let hold = false;
          await page.routeWebSocket("**/*", (socket) => {
            const server = socket.connectToServer();
            server.onMessage(async (bytes) => {
              if (hold && typeof bytes !== "string") {
                const message = decodeServerMessage(browserFrame(bytes));
                if (message.kind === "frame" && message.outcomes.length) {
                  receipt.resolve();
                  await release.promise;
                }
              }
              socket.send(bytes);
            });
          });
          await page.goto(route.href);
          await page.getByLabel("Identity key file").setInputFiles(key);
          const app = page.locator("main");
          await app.getByRole("heading", { name: "My Spaces" }).waitFor();
          await page.evaluate(() =>
            (globalThis as MountedRowPage).commonfabric.viewSettled()
          );
          hold = true;
          await app.getByRole("button", { name: "Profile", exact: true })
            .click();
          await withStuckNet(receipt.promise, "Profile action receipt");
          const check = await page.evaluateHandle(() => {
            const api = (globalThis as MountedRowPage).commonfabric;
            performance.clearMarks("row-tick");
            const settled: Promise<void> = api.viewSettled();
            return {
              result: settled.then(() => ({
                text: document.querySelector("#home-profile-summary")
                  ?.textContent,
                ticks: performance.getEntriesByName("row-tick").length,
              })),
            };
          });
          try {
            expect(
              await check.evaluate(({ result }) =>
                Promise.race([
                  result.then(() => "early"),
                  new Promise((resolve) =>
                    requestAnimationFrame(() =>
                      requestAnimationFrame(() => resolve("waiting"))
                    )
                  ),
                ])
              ),
            ).toBe("waiting");
          } finally {
            hold = false;
            release.resolve();
          }
          const settled = await withStuckNet(
            check.evaluate(({ result }) => result),
            "Profile render",
          );
          await check.dispose();
          expect(settled.ticks).toBeGreaterThan(0);
          expect(settled.text).toContain("No profiles yet.");
          await app.getByText("No profiles yet.", { exact: true }).waitFor();
          expect(await page.getByRole("link", { name: "Inspector" }).count())
            .toBe(1);
          for (const file of manifest.files) {
            if (file.name === "map.js") {
              expect(requests.has(origin + file.path)).toBe(false);
            } else if (file.name !== "index.html") {
              expect(requests.has(origin + file.path)).toBe(true);
            }
          }
          await page.goto(origin);
          await app.getByRole("heading", { name: "My Spaces" }).waitFor();
          expect(page.url()).toBe(route.href);
          expect(errors).toEqual([]);
        });
        const next = await publish();
        const after = await describeServer();
        expect(after.builds[0].identifier).toBe(next.identifier);
        expect(after.builds).toContainEqual(before.builds[0]);
        expect(
          (await verifiedBuild({ base, identity: before.identity })).manifest,
        ).toEqual(next);
        expect(await (await fetch(origin + "/join")).text()).toBe(
          "<main>Updated</main>",
        );
        const old = manifest.files.find((f) => f.name === "index.html")!;
        expect(sha256(await (await fetch(origin + old.path)).bytes()).toHex())
          .toBe(old.sha256);
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});

it("shares one session with two counters and retires only the removed part", () =>
  withPatterns(async ({ page, install, open }) => {
    const left = await install(
      "patterns/examples/counter/main.tsx",
      "rootless",
    );
    const right = await install(
      "patterns/examples/counter/main.tsx",
      "rootless",
    );
    const address = await install(
      "runtime/shell/test/parts.fixture.tsx",
      "root",
      JSON.stringify({ left, right }),
    );
    const spaces = [left, right].map((address) =>
      spaceDigest(address.split("/")[3])
    );
    const clients: string[] = [];
    const events = new Map<string, string>();
    const committed = new Set<string>();
    const held = Promise.withResolvers<() => void>();
    const removed = Promise.withResolvers<void>();
    let sockets = 0;
    let leftSub: number | undefined;
    let holdLeft = false;
    await page.routeWebSocket("**/*", (socket) => {
      sockets++;
      const server = socket.connectToServer();
      const queued: Array<() => void> = [];
      socket.onMessage((payload) => {
        server.send(payload);
        if (typeof payload === "string") return;
        const bytes = new Uint8Array(payload);
        if (bytes[5] === 14) {
          const proof = decodeControl(bytes);
          if (proof.kind === "open") clients.push(proof.clientKind);
        }
        if (bytes[5] === 0 || bytes[5] === 2) {
          const request = decodeClientMessage(bytes);
          if (request.kind === "subscribe" && request.space === spaces[0]) {
            leftSub = request.subId;
          }
          if (request.kind === "unsubscribe" && request.subId === leftSub) {
            removed.resolve();
          }
        }
        if (bytes[5] !== 41) return;
        const signed = decodeSigned(bytes);
        if (signed.kind !== "event") return;
        const space = spaceDigest(didFromPublicKey(signed.spaceId));
        if (spaces.includes(space)) {
          events.set(signed.clientEventId.toHex(), space);
        }
      });
      server.onMessage((payload) => {
        if (holdLeft) queued.push(() => socket.send(payload));
        else socket.send(payload);
        if (typeof payload === "string") return;
        const frame = decodeServerMessage(browserFrame(payload));
        if (frame.kind !== "frame") return;
        for (const reply of frame.outcomes) {
          const space = events.get(reply.clientEventId);
          if (reply.kind !== "committed" || !space) continue;
          committed.add(reply.clientEventId);
          if (holdLeft && space === spaces[0]) {
            held.resolve(() => {
              holdLeft = false;
              for (const send of queued.splice(0)) send();
            });
          }
        }
      });
    });
    await open(address);
    const heading = page.getByRole("heading", {
      name: "Counters",
      exact: true,
    });
    const first = page.locator("#left cf-part");
    const second = page.locator("#right cf-part");
    const increment = { name: "+ Increment" };
    await Promise.all([
      first.getByRole("button", increment).waitFor(),
      second.getByRole("button", increment).waitFor(),
    ]);
    await first.getByRole("button", increment).click();
    await second.getByRole("button", increment).click();
    await first.getByText("Counter is the 1st number").waitFor();
    await second.getByText("Counter is the 1st number").waitFor();
    await settled(page);
    expect([...events.values()].sort()).toEqual([...spaces].sort());
    expect(committed).toEqual(new Set(events.keys()));

    // Keep the reply in wire order while the page removes its target.
    expect(leftSub).toBeDefined();
    holdLeft = true;
    await first.getByRole("button", increment).click();
    const release = await withStuckNet(held.promise, "Counter receipt");
    await page.getByRole("button", { name: "Hide first" }).click();
    await first.waitFor({ state: "detached" });
    await withStuckNet(removed.promise, "Unsubscribe removed counter");
    release();
    await settled(page);
    await second.getByRole("button", increment).click();
    await second.getByText("Counter is the 2nd number").waitFor();
    await settled(page);
    expect([...events.values()].sort()).toEqual([...spaces, ...spaces].sort());
    expect(committed).toEqual(new Set(events.keys()));
    expect(await heading.isVisible()).toBe(true);
    expect(sockets).toBe(1);
    expect(clients).toEqual(["engine"]);
  }));

/**
 * Whether the whole of `message` is in the window with nothing over it, and
 * the contrast of its text with the surface behind it.
 */
function visibility(message: Locator) {
  return message.evaluate((element) => {
    const box = element.getBoundingClientRect();
    const hit = document.elementFromPoint(
      box.x + box.width / 2,
      box.y + box.height / 2,
    );
    const channels = (color: string) =>
      color.match(/[\d.]+/g)!.map(Number) as [number, number, number, number?];
    const luminance = (color: string) => {
      const [r, g, b] = channels(color).slice(0, 3).map((value) => {
        const part = value! / 255;
        return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    let surface = element;
    while (
      surface.parentElement &&
      channels(getComputedStyle(surface).backgroundColor)[3] === 0
    ) surface = surface.parentElement;
    const [dark, light] = [
      getComputedStyle(element).color,
      getComputedStyle(surface).backgroundColor,
    ].map(luminance).sort((a, b) => a - b);
    return {
      inWindow: box.height > 0 && box.top >= 0 && box.left >= 0 &&
        box.bottom <= innerHeight && box.right <= innerWidth,
      uncovered: hit !== null && element.contains(hit),
      contrast: (light + 0.05) / (dark + 0.05),
    };
  });
}

it("shows a refusal in the window from the end of a long page, an embedded page and a part", () =>
  withPatterns(async ({ page, install, open }) => {
    const source = "runtime/shell/test/refusal.fixture.tsx";
    const other = await install(source, "rootless");
    const address = await install(source, "root", JSON.stringify({ other }));
    const text = "The pattern says: Only one loaf is left.";
    const alerts = page.getByRole("alert");
    const buy = (view: Page | Locator, count: "one" | "two") =>
      view.getByRole("button", { name: "Buy " + count }).click();
    const shown = async () => {
      await alerts.waitFor({ state: "attached" });
      expect(await page.evaluate(() => scrollY)).toBeGreaterThan(1000);
      expect(await alerts.count()).toBe(1);
      expect(await alerts.textContent()).toBe(text);
      const { contrast, ...place } = await visibility(alerts);
      expect(place).toEqual({ inWindow: true, uncovered: true });
      expect(contrast).toBeGreaterThan(4.5);
    };

    await open(address);
    const counter = page.locator("cf-theme section").first();
    await buy(counter, "two");
    await shown();
    await page.emulateMedia({ colorScheme: "dark" });
    await shown();
    await page.emulateMedia({ colorScheme: "light" });
    await page.getByRole("button", { name: "Dismiss" }).click();
    expect(await alerts.count()).toBe(0);
    await buy(counter, "two");
    await shown();
    await buy(counter, "one");
    await alerts.waitFor({ state: "detached" });
    await page.getByText("Sold 1", { exact: true }).waitFor();

    await page.goto(
      rowLocation(new URL(page.url()), { address, embed: true }).href,
    );
    await buy(counter, "two");
    await shown();

    await open(address);
    const main = page.locator("main");
    await counter.waitFor();
    const part = main.locator("cf-part");
    await part.scrollIntoViewIfNeeded();
    await buy(part, "two");
    await shown();

    // The page and its part share a notice. Either can start the next press.
    await buy(counter, "one");
    await counter.getByText("Sold 2", { exact: true }).waitFor();
    await alerts.waitFor({ state: "detached" });
    await buy(counter, "two");
    await shown();
    await buy(part, "one");
    await part.getByText("Sold 1", { exact: true }).waitFor();
    await alerts.waitFor({ state: "detached" });
    await buy(part, "two");
    await shown();
    await buy(part, "one");
    await part.getByText("Sold 2", { exact: true }).waitFor();
    await alerts.waitFor({ state: "detached" });
  }));

/** Lets a test decide when the messages of the server reach a page. */
async function holdAnswers(page: Page) {
  let held: (() => void)[] | undefined;
  await page.routeWebSocket("**/*", (socket) => {
    const peer = socket.connectToServer();
    socket.onMessage((bytes) => peer.send(bytes));
    peer.onMessage((bytes) => {
      const deliver = () => socket.send(bytes);
      if (held) held.push(deliver);
      else deliver();
    });
  });
  return {
    hold: () => held = [],
    release() {
      const late = held ?? [];
      held = undefined;
      for (const deliver of late) deliver();
    },
  };
}

it("keeps the text that a plain field has not reported yet", () =>
  withPatterns(async ({ page, install, open, writer, secondDevice }) => {
    const address = await install(plainFields, "root");
    await writer(address);
    const answers = await holdAnswers(page);
    await open(address);
    const item = page.getByLabel("Item");
    const add = page.getByRole("button", { name: "Add" });
    const items = page.locator("main li");
    await item.fill("Bread");
    answers.hold();
    await add.click();
    // The person types on while the answer is on its way.
    await item.click();
    await item.selectText();
    await page.keyboard.type("Butter");
    answers.release();
    await items.getByText("Bread").waitFor();
    await settled(page);
    expect(await item.inputValue()).toBe("Butter");
    await add.click();
    await items.getByText("Butter").waitFor();
    await settled(page);
    expect(await items.allTextContents()).toEqual(["Bread", "Butter"]);
    // Nobody typed since the last press.
    expect(await item.inputValue()).toBe("");

    // Another page changes the field while the person types.
    const field = page.getByLabel("Title");
    await field.click();
    await page.keyboard.type("Mine");
    const other = await secondDevice(address);
    await other.getByLabel("Title").fill("Theirs");
    await other.keyboard.press("Tab");
    await page.locator('h1:text-is("Theirs")').waitFor();
    expect(await field.inputValue()).toBe("Mine");
    await page.keyboard.press("Tab");
    await other.locator('h1:text-is("Mine")').waitFor();
    await page.locator('h1:text-is("Mine")').waitFor();
    await settled(page);
    expect(await field.inputValue()).toBe("Mine");

    // The browser sends no event for the text that a composition leaves.
    const search = page.getByLabel("Search");
    await search.click();
    const keys = await page.context().newCDPSession(page);
    await keys.send("Input.imeSetComposition", {
      text: "に",
      selectionStart: 1,
      selectionEnd: 1,
    });
    await keys.send("Input.insertText", { text: "日本" });
    await page.locator('main p:text-is("日本")').waitFor();
    expect(await search.inputValue()).toBe("日本");
  }));

it("does not report the text of another person when the field is left", () =>
  withPatterns(async ({ page, install, open, writer, secondDevice }) => {
    const address = await install(plainFields, "root");
    await writer(address);
    const answers = await holdAnswers(page);
    await open(address);
    const place = page.locator('cf-input[aria-label="Place"] input');
    await place.click();
    await page.keyboard.type("Mine");
    const other = await secondDevice(address);
    await other.locator('h2:text-is("Mine")').waitFor();
    const theirs = other.locator('cf-input[aria-label="Place"] input');
    await theirs.fill("Theirs");
    await page.locator('h2:text-is("Theirs")').waitFor();
    expect(await place.inputValue()).toBe("Theirs");

    // The page has yet to receive the next text when the person leaves.
    answers.hold();
    await theirs.fill("Newest");
    await other.locator('h2:text-is("Newest")').waitFor();
    await settled(other);
    await page.keyboard.press("Tab");
    await settled(other);
    answers.release();
    await page.locator('h2:text-is("Newest")').waitFor();
    await settled(page);
    await settled(other);
    for (const each of [page, other]) {
      expect(await each.locator('h2:text-is("Newest")').count()).toBe(1);
    }
  }));

/** Types at the end of the shared editor with this number. */
async function typeInEditor(page: Page, index: number, text: string) {
  const editor = page.locator("cf-code-editor textarea:not([readonly])");
  await editor.nth(index).evaluate((area: HTMLTextAreaElement) => {
    area.focus();
    area.setSelectionRange(area.value.length, area.value.length);
  });
  await page.keyboard.type(text);
}

it("keeps two people in one shared text when one of them reconnects", () =>
  withPatterns(async ({ page, install, open, writer, secondDevice }) => {
    const address = await install(sharedTexts, "root");
    await writer(address);
    const sockets: WebSocketRoute[] = [];
    let online = Promise.resolve();
    await page.routeWebSocket("**/*", async (route) => {
      await online;
      route.connectToServer();
      sockets.push(route);
    });
    await open(address);
    await page.getByRole("button", { name: "Notes" }).click();
    const other = await secondDevice(address);
    const people = [page, other];
    for (const each of people) {
      const editors = each.locator("cf-code-editor textarea:not([readonly])");
      await editors.nth(1).waitFor();
    }
    /** Waits until both pages show this text in the editor. */
    const shows = async (index: number, text: string) => {
      for (const each of people) {
        await each.waitForFunction(
          ([index, text]) => {
            const areas = document.querySelectorAll("cf-code-editor");
            const editor = areas[index as number];
            const area = editor?.querySelector("textarea") ??
              editor?.shadowRoot?.querySelector("textarea");
            return area?.value === text;
          },
          [index, text] as const,
        );
      }
    };
    await typeInEditor(page, 0, "Milk");
    await shows(0, "Milk");
    await typeInEditor(other, 0, " and tea");
    await shows(0, "Milk and tea");
    await typeInEditor(other, 1, "Bring");
    await shows(1, "Bring");

    const back = Promise.withResolvers<void>();
    online = back.promise;
    const lost = sockets.splice(0);
    expect(lost.length).toBeGreaterThan(0);
    await Promise.all(lost.map((socket) => socket.close()));
    const interruption = page.getByText("Connection interrupted.");
    await interruption.first().waitFor();
    // The other person goes on without the first one.
    await typeInEditor(other, 0, " for two");
    await typeInEditor(other, 1, " cups");
    await settled(other);
    back.resolve();
    await shows(0, "Milk and tea for two");
    await shows(1, "Bring cups");
    await interruption.first().waitFor({ state: "detached" });

    await typeInEditor(page, 0, ".");
    await shows(0, "Milk and tea for two.");
    await typeInEditor(other, 1, "!");
    await shows(1, "Bring cups!");
    await page.reload();
    await shows(0, "Milk and tea for two.");
    await shows(1, "Bring cups!");
  }));

const LETTER = "runtime/shell/test/message-press.fixture.tsx";

/**
 * Opens the page of `LETTER`. `hold` performs an action while the server
 * sees nothing that the page sends from its first gesture on.
 */
async function openLetter({ page, install, writer, open }: Deployment) {
  const hold = await holdGestures(page);
  const address = await install(LETTER, "root");
  await writer(address);
  await open(address);
  const send = page.getByRole("button", { name: "Send", exact: true });
  await send.waitFor();
  await settled(page);
  return {
    address,
    hold,
    send,
    place: page.getByLabel("Place"),
    message: page.locator('cf-textarea[aria-label="Message"] textarea'),
    sent: page.locator('[data-ui-pattern="Letter"] p'),
    alert: page.getByRole("alert"),
  };
}

it("sends the text that a reviewed press showed and keeps a later letter", () =>
  withPatterns(
    async (deployment) => {
      const { page } = deployment;
      const f = await openLetter(deployment);
      await f.hold(
        async () => {
          await f.place.fill("Garden");
          await f.message.fill("See you at ten");
          await f.send.click();
        },
        async () => {
          // The page shows what the press does only once it has sent it.
          expect(await f.sent.innerText()).toBe("");
          expect(await f.message.inputValue()).toBe("See you at ten");
          expect(await f.alert.count()).toBe(0);
        },
      );
      expect(await f.alert.count()).toBe(0);
      expect(await f.sent.innerText()).toBe("See you at ten / Garden");
      expect(await f.message.inputValue()).toBe("");

      await f.hold(
        async () => {
          await f.place.fill("Harbor");
          await f.message.fill("See you at nine");
          await f.send.click();
          await f.place.press("End");
          await page.keyboard.type("s");
          await f.message.press("End");
          await page.keyboard.type("!");
        },
        async () => expect(await f.alert.count()).toBe(0),
      );
      expect(await f.alert.count()).toBe(0);
      expect(await f.sent.innerText()).toBe("See you at nine / Harbor");
      expect(await f.place.inputValue()).toBe("Harbors");
      expect(await f.message.inputValue()).toBe("See you at nine!");
    },
    false,
    [LETTER],
  ));

it("refuses a reviewed press whose disclosed value changes, until the next press", () =>
  withPatterns(
    async (deployment) => {
      const { page, secondDevice } = deployment;
      const f = await openLetter(deployment);
      await f.place.fill("Garden");
      await settled(page);
      const other = await secondDevice(f.address);
      const place = other.getByLabel("Place");
      await place.waitFor();
      await settled(other);
      await f.hold(
        async () => {
          await f.message.fill("See you at ten");
          await f.send.click();
        },
        async () => {
          await place.fill("Harbor");
          await settled(other);
          const field = await f.place.elementHandle();
          await page.waitForFunction(
            (field) => Reflect.get(field!, "value") === "Harbor",
            field,
          );
          await f.message.press("End");
          await page.keyboard.type("!");
        },
      );
      await f.alert.waitFor();
      expect(await f.sent.innerText()).toBe("");
      expect(await f.message.inputValue()).toBe("See you at ten!");

      await f.send.hover();
      await page.mouse.down();
      expect(await f.alert.count()).toBe(0);
      await page.mouse.up();
      await settled(page);
      expect(await f.sent.innerText()).toBe("See you at ten! / Harbor");
      expect(await f.alert.count()).toBe(0);
    },
    false,
    [LETTER],
  ));

const ORDER = "runtime/shell/test/order-press.fixture.tsx";

it("refuses a reviewed press if a value that it sends has changed", () =>
  withPatterns(
    async ({ page, install, open, writer, secondDevice }) => {
      const hold = await holdGestures(page);
      const address = await install(ORDER, "root");
      await writer(address);
      await open(address);
      await page.getByRole("button", { name: "Add", exact: true }).click();
      const send = page.getByRole("button", { name: "Send", exact: true });
      await send.waitFor();
      await settled(page);
      const other = await secondDevice(address);
      const more = other.getByRole("button", { name: "More", exact: true });
      await more.waitFor();
      await settled(other);
      const sent = page.getByLabel("Sent", { exact: true });
      const alert = page.getByRole("alert");

      // The button discloses only the name, which stays the same.
      await hold(() => send.click(), async () => {
        await more.click();
        await settled(other);
        await page.getByText("2 Tea", { exact: true }).waitFor();
      });
      await alert.waitFor();
      expect(await sent.innerText()).toBe("");

      await send.press("Enter");
      await settled(page);
      expect(await sent.innerText()).toBe("2 Tea");
      expect(await alert.count()).toBe(0);
    },
    false,
    [ORDER],
  ));

it("uses the browser clock until a timestamped row commits or is refused", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const hold = await holdGestures(page);
    const address = await install(
      "runtime/shell/test/event-clock.fixture.tsx",
      "root",
    );
    await writer(address);
    await open(address);
    const click = (name: string) =>
      page.getByRole("button", { name, exact: true }).click();
    await click("Start");
    await settled(page);
    const start = Number(await page.locator("main i").innerText());
    const marker = `Marker ${start - 1000}`;
    const now = start - 3000;
    await page.clock.setFixedTime(now);
    const notes = page.getByRole("paragraph");
    await hold(() => click("Add"), async () => {
      await page.getByText(`Note ${now}`, { exact: true }).waitFor();
      expect(await notes.allTextContents()).toEqual([`Note ${now}`, marker]);
    });
    const confirmed = await notes.allTextContents();
    expect(confirmed).toEqual([marker, expect.stringMatching(/^Note \d+$/)]);
    expect(Number(confirmed[1].slice(5))).toBeGreaterThanOrEqual(start);
    await hold(() => click("Early entry"), async () => {
      await page.getByText(`Early ${now}`, { exact: true }).waitFor();
    });
    expect(await page.getByRole("alert").innerText()).toBe(
      "The pattern says: Too late",
    );
    expect(await notes.allTextContents()).toEqual(confirmed);
  }));

it("draws a checklist row, its editor and the counts before the reply", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const hold = await holdGestures(page);
    const address = await install(
      "patterns/product/primitives/check-list/main.tsx",
      "root",
    );
    await writer(address);
    await open(address);
    const input = page.getByLabel("New item", { exact: true });
    const title = page.getByLabel("Title of Milk", { exact: true });
    const status = page.locator('p[role="status"]');
    await input.waitFor();
    await input.fill("Milk");
    await input.blur();
    await settled(page);
    await hold(
      () => page.getByRole("button", { name: "Add", exact: true }).click(),
      async () => {
        await title.waitFor();
        expect(await status.innerText()).toBe("1 left, 0 done");
        await title.evaluate((element) =>
          element.setAttribute("data-test-same", "")
        );
      },
    );
    expect(await title.getAttribute("data-test-same")).toBe("");
    await hold(
      () => page.getByLabel("Toggle 1: Milk", { exact: true }).click(),
      async () => {
        await page.getByText("0 left, 1 done", { exact: true }).waitFor();
        expect(
          await page.locator("cf-checkbox").evaluate((box) =>
            Reflect.get(box, "checked")
          ),
        ).toBe(true);
        expect(await title.count()).toBe(1);
      },
    );
    await hold(
      () => page.getByRole("button", { name: "Edit 1: Milk" }).click(),
      async () => {
        await page.locator('input[aria-label="Title of Milk"]:enabled')
          .waitFor();
        expect(await title.inputValue()).toBe("Milk");
      },
    );
    await hold(
      () => page.getByRole("button", { name: "Remove 1: Milk" }).click(),
      async () => {
        await title.waitFor({ state: "detached" });
        expect(await status.innerText()).toBe("0 left, 0 done");
      },
    );
    expect(await title.count()).toBe(0);
    expect(await status.innerText()).toBe("0 left, 0 done");
    for (const name of ["Milk", "Rice"]) {
      await input.fill(name);
      await input.blur();
      await settled(page);
      await page.getByRole("button", { name: "Add", exact: true }).click();
      await settled(page);
    }
    await page.getByLabel("Toggle 1: Milk", { exact: true }).click();
    await settled(page);
    const clear = page.getByRole("button", { name: "Clear completed" });
    await hold(() => clear.click(), async () => {
      await title.waitFor({ state: "detached" });
      expect(await page.getByLabel("Title of Rice").count()).toBe(1);
      expect(await status.innerText()).toBe("1 left, 0 done");
      expect(await clear.count()).toBe(0);
    });
    expect(await status.innerText()).toBe("1 left, 0 done");
  }));

it("waits for a list with a hidden review before deciding it is empty", () =>
  withPatterns(async ({ page, install, writer, open, secondDevice }) => {
    const address = await install(
      "runtime/shell/test/private-reviews.fixture.tsx",
      "root",
    );
    const owner = await secondDevice(address);
    await owner.getByRole("button", { name: "Write", exact: true }).click();
    await settled(owner);
    await owner.getByText("Hidden comment", { exact: true }).waitFor();
    await owner.close();
    const hold = await holdGestures(page);
    await writer(address);
    await open(address);
    const check = page.getByRole("button", { name: "Check", exact: true });
    await check.waitFor();
    expect(await page.getByText("Hidden comment").count()).toBe(0);
    // Treating the view as an empty list would throw locally without
    // sending the signed press that hold waits for.
    await hold(() => check.click(), async () => {
      expect(await page.getByText("Empty list").count()).toBe(0);
      expect(await page.getByText("Hidden comment").count()).toBe(0);
    });
    expect(await page.getByText("Hidden comment").count()).toBe(0);
  }));

it("draws a parent handler passed into an embedded button before the reply", () =>
  withPatterns(async ({ page, install, writer, open }) => {
    const hold = await holdGestures(page);
    const address = await install(
      "runtime/shell/test/child-verb.fixture.tsx",
      "root",
    );
    await writer(address);
    await open(address);
    const message = page.getByText("s2 done ok", { exact: true });
    await hold(
      () => page.getByRole("button", { name: "Done", exact: true }).click(),
      () => message.waitFor(),
    );
    expect(await message.count()).toBe(1);
    await page.reload();
    await message.waitFor();
  }));
