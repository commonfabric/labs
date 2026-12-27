/** Drives native compiler output through the development shell and Chrome. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import type { Page } from "playwright-core";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture, transfers } from "../scripts/browser-transfers.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import { chrome, root, run, unitOnly, withShell } from "./browser.ts";
import { type Wire, withProxy } from "./wire.ts";
import { receivedMessage } from "./received.ts";

const builder = "runtime/client/scripts/build-browser.ts";
const origin = "http://demo.localhost:8092";

/** Records arrival and worker replies on the receiver's own page clock. */
function observeMessages() {
  globalThis.WebSocket = class extends WebSocket {
    constructor(...args: ConstructorParameters<typeof WebSocket>) {
      super(...args);
      this.addEventListener("message", () => performance.mark("received"));
    }
  };
  globalThis.Worker = class extends Worker {
    constructor(...args: ConstructorParameters<typeof Worker>) {
      super(...args);
      this.addEventListener("message", ({ data }) => {
        performance.mark("reply", { detail: data.tick instanceof Uint8Array });
      });
    }
  };
}

/** Times a peer update so a local prediction cannot satisfy the DOM check. */
async function timePeerUpdate(
  page: Page,
  text: string,
  act: () => Promise<void>,
) {
  const target = page.getByText(text, { exact: true });
  expect(await target.count()).toBe(0);
  await page.evaluate((text) => {
    performance.clearMarks("received");
    performance.clearMarks("reply");
    performance.clearMarks("updated");
    const root = document.querySelector("main")!;
    const observer = new MutationObserver(() => {
      if (!root.textContent?.includes(text)) return;
      performance.mark("updated");
      observer.disconnect();
    });
    observer.observe(root, {
      childList: true,
      characterData: true,
      subtree: true,
    });
  }, text);
  await act();
  await target.waitFor();
  const sample = await page.evaluate(() => {
    const received = performance.getEntriesByName("received");
    const replies = performance.getEntriesByName("reply") as PerformanceMark[];
    const updated = performance.getEntriesByName("updated")[0];
    return {
      frames: received.length,
      combinedReplies: replies.map((entry) => entry.detail),
      recvToDomMs: updated.startTime - received[0].startTime,
    };
  });
  console.log(sample);
  expect(sample.frames).toBe(1);
  expect(sample.combinedReplies).toEqual([true]);
  expect(sample.recvToDomMs).toBeGreaterThanOrEqual(0);
  expect(sample.recvToDomMs).toBeLessThan(50);
}

/** Checks the upgrade on the wire and waits for a receipt per gesture. */
async function navigate(
  page: Page,
  viewer: number,
  wire: Wire,
  reload: boolean,
) {
  const [socket] = await Promise.all([
    page.waitForEvent("websocket"),
    (async () => {
      const response = reload
        ? await page.reload()
        : await page.goto(origin + "/?viewer=" + viewer);
      expect(response?.status()).toBe(200);
      expect(await response!.text()).toContain(
        '<meta name="viewport" content="width=device-width,initial-scale=1">',
      );
      await page.locator('body[data-ready="true"]').waitFor();
    })(),
  ]);
  const live = new URL(socket.url()).pathname;
  const identity = await page.getByLabel("Development identity").inputValue();
  const { resources, total } = await transfers(page);
  expect(resources.map(({ name }) => name.split(".").pop()).sort()).toEqual([
    "js",
    "js",
    "wasm",
  ]);
  for (const { transferSize } of resources) {
    if (reload) expect(transferSize).toBe(0);
    else expect(transferSize).toBeGreaterThan(0);
  }
  if (reload) expect(total).toBeLessThan(60_000);
  console.log({
    viewer,
    reload,
    httpBytes: total,
    assetBytes: resources.map((entry) => entry.transferSize),
  });

  async function commit(action: () => Promise<void>) {
    await commitGesture(socket, action);
    expect(wire(live).outbound[0]).toBe(0xc2);
  }

  function checkWire() {
    expect(socket.isClosed()).toBe(false);
    const { inbound } = wire(live);
    const end = inbound.indexOf("\r\n\r\n");
    const headers = inbound.subarray(0, end).toString();
    expect(headers).toMatch(/^HTTP\/1.1 101 /);
    expect(headers).toMatch(
      /^Sec-WebSocket-Extensions: permessage-deflate\b/im,
    );
    expect(inbound[end + 4]).toBe(0xc2);
  }

  const editor = (label: string) =>
    page.locator(`cf-input[aria-label="${label}"] input`);
  return {
    page,
    identity,
    checkWire,
    commit,
    click: (name: string) =>
      commit(() => page.getByRole("button", { name, exact: true }).click()),
    fill: (label: string, value: string) => editor(label).fill(value),
  };
}

/** Check the modules actually loaded by the build subprocess. */
async function checkCompiler(directory: string) {
  const modules: string[] = [];
  for await (const file of Deno.readDir(directory)) {
    if (!file.name.endsWith(".json")) continue;
    const { url } = JSON.parse(
      await Deno.readTextFile(join(directory, file.name)),
    );
    modules.push(url);
  }
  checkNativeModules(modules);
}

/** Checks both the static module graph and the modules executed at build time. */
function checkNativeModules(modules: string[]) {
  expect(modules).toContain(
    new URL("../scripts/rust-compiler.ts", import.meta.url).href,
  );
  expect(
    modules.filter((url) =>
      /\/base\/(?:(?:js|pattern)-compiler|pattern-language\/test)\/|\/typescript\/lib\/typescript\.js$|^npm:typescript@/
        .test(url)
    ),
  ).toEqual([]);
}

/** Runs one fresh install through two independent Chrome profiles. */
async function exercise(
  entry: string,
  bootstrap: string,
  visit: (
    viewers: Awaited<ReturnType<typeof navigate>>[],
    reload: boolean,
  ) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  try {
    const coverage = join(dir, "coverage");
    const command = await run(Deno.execPath(), [
      "run",
      "--frozen",
      "-A",
      "--coverage=" + coverage,
      builder,
      "base/pattern-language/survey/" + entry,
      dir,
      "--cache-assets",
      "--bootstrap",
      "runtime/client/demo/" + bootstrap + ".json",
    ]);
    await checkCompiler(coverage);
    for (const file of ["instance.plan", "instance.debug", "instance.lock"]) {
      expect((await Deno.stat(join(dir, file))).size).toBeGreaterThan(0);
    }
    const config = join(dir, "server.json");
    const args = [
      fromFileUrl(new URL("runtime/client/demo/serve.ts", root)),
      "--cache-assets",
      config,
    ];
    expect(command.trimEnd().split("\n").at(-1)).toBe(args.join(" "));
    const server = JSON.parse(await Deno.readTextFile(config));
    server.listen = "127.0.0.1:0";
    await Deno.writeTextFile(config, JSON.stringify(server));
    await withShell(
      [...args, "--dev-origin", origin],
      (local) =>
        withProxy(local, true, (resolver, wire) =>
          chrome(async (alice) => {
            const pages = [alice, await alice.context().browser()!.newPage()];
            await alice.addInitScript(observeMessages);
            const errors: string[] = [];
            const sockets = [0, 0];
            for (const [i, page] of pages.entries()) {
              page.setDefaultTimeout(15000);
              page.on("console", (message) => {
                if (message.type() === "error") errors.push(message.text());
              });
              page.on("pageerror", (error) => errors.push(error.message));
              page.on("websocket", (socket) => {
                sockets[i]++;
                socket.on("framereceived", ({ payload }) => {
                  if (typeof payload === "string") {
                    return errors.push("Unexpected text frame");
                  }
                  const message = decodeServerMessage(receivedMessage(payload));
                  if (message.kind === "frame") {
                    for (const outcome of message.outcomes) {
                      if (outcome.kind !== "committed") {
                        errors.push(JSON.stringify(outcome));
                      }
                    }
                  }
                });
                socket.on("socketerror", (error) => errors.push(String(error)));
              });
            }
            let identities: string[] = [];
            try {
              for (const reload of [false, true]) {
                const viewers = await Promise.all(
                  pages.map((page, i) => navigate(page, i, wire, reload)),
                );
                const users = viewers.map((v) => v.identity);
                expect(new Set(users).size).toBe(2);
                if (reload) expect(users).toEqual(identities);
                identities = users;
                expect(errors).toEqual([]);
                await visit(viewers, reload);
                expect(sockets).toEqual(reload ? [2, 2] : [1, 1]);
                for (const viewer of viewers) viewer.checkWire();
                expect(errors).toEqual([]);
              }
            } catch (error) {
              console.error(
                errors,
                await Promise.all(
                  pages.map((p) => p.locator("body").innerText()),
                ),
              );
              throw error;
            }
          }, [resolver])),
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

describe("Rust-compiled browser plans", { ignore: unitOnly }, () => {
  it("keeps the native build graph free of TypeScript compiler imports", async () => {
    // The builder bundles the host in a separate module graph.
    const modules: string[] = [];
    for (
      const entry of [builder, "runtime/client/src/host/row-client-host.ts"]
    ) {
      const graph = JSON.parse(
        await run(Deno.execPath(), ["info", "--json", "--frozen", entry]),
      );
      for (const { specifier } of graph.modules) modules.push(specifier);
    }
    checkNativeModules(modules);
  });

  it("renders a linked native view and updates its styled projection", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const coverage = join(dir, "coverage");
      await run(Deno.execPath(), [
        "run",
        "--frozen",
        "-A",
        "--coverage=" + coverage,
        builder,
        "runtime/client/integration/linked.tsx",
        dir,
      ]);
      await checkCompiler(coverage);
      const { root: hash, plans } = JSON.parse(
        await Deno.readTextFile(join(dir, "manifest.json")),
      );
      const lock = JSON.parse(
        await Deno.readTextFile(join(dir, "instance.lock")),
      );
      expect(plans).toHaveLength(5);
      expect(plans[0].hash).toBe(hash);
      expect(plans[0].links).toHaveLength(3);
      expect(plans[0].rootViewId).toBe(lock.views.active["entry#Panel.[UI]"]);
      expect(plans[0].rootViewId).toBeGreaterThan(
        lock.views.active["entry#Panel.[UI]/list/0"],
      );
      const config = join(dir, "server.json");
      const server = JSON.parse(await Deno.readTextFile(config));
      const demo = JSON.parse(await Deno.readTextFile(join(dir, "demo.json")));
      expect(demo.plans).toHaveLength(5);
      for (const plan of plans) {
        expect(sha256(await Deno.readFile(join(dir, plan.file))).toHex()).toBe(
          plan.hash,
        );
        for (const link of plan.links) {
          expect(plans).toContainEqual(
            expect.objectContaining({ name: link.target, hash: link.hash }),
          );
        }
      }
      for (const plan of plans.slice(1)) {
        expect(plan.file).toBe("plans/" + plan.hash + ".plan");
        expect(demo.plans).toContain(join(dir, plan.file));
        expect((await Deno.stat(join(dir, "plans", plan.hash + ".debug"))).size)
          .toBeGreaterThan(0);
      }
      server.listen = "127.0.0.1:0";
      await Deno.writeTextFile(config, JSON.stringify(server));
      await withShell([
        "runtime/client/demo/serve.ts",
        config,
      ], (local) =>
        chrome(async (page) => {
          const errors: string[] = [];
          page.on("pageerror", (error) => errors.push(error.message));
          page.on("console", (message) => {
            if (message.type() === "error") errors.push(message.text());
          });
          const socket = page.waitForEvent("websocket");
          const response = await page.goto("http://" + local);
          expect(response?.status()).toBe(200);
          expect(await response!.text()).toContain('content="## Measurements');
          await page.locator('body[data-ready="true"]').waitFor();
          expect(await page.locator("cf-markdown h2").textContent()).toBe(
            "Measurements",
          );
          expect(await page.locator("aside strong").textContent()).toBe(
            "Scale",
          );
          expect(await page.locator("section p").textContent()).toBe(
            "Progress",
          );
          expect(
            await page.locator("section").evaluate((node) => {
              const style = getComputedStyle(node);
              return [style.display, style.color, style.borderTopWidth];
            }),
          ).toEqual(["grid", "rgb(34, 197, 94)", "1px"]);
          const meter = page.getByText("Meter", { exact: true });
          expect(await meter.getAttribute("style")).toContain("15%");
          await commitGesture(await socket, () =>
            page.getByRole("button", { name: "Grow" }).click());
          await page.locator('div[style*="65%"]').waitFor();
          expect(
            await meter.evaluate((node) =>
              getComputedStyle(node).backgroundColor
            ),
          ).toBe("rgb(34, 197, 94)");
          expect(errors).toEqual([]);
        }));
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("updates a style hole in place inside slotted display components", async () => {
    const script = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/client/integration/style-holes.ts",
    ]);
    await chrome(async (page) => {
      await page.addScriptTag({ type: "module", content: script });
      const meter = page.locator("css:light=cf-card > div");
      expect(
        await meter.evaluate((node) => {
          const before = node.getAttribute("style");
          document.dispatchEvent(new Event("resize-meter"));
          return [
            before,
            node.isConnected,
            node.getAttribute("style"),
            getComputedStyle(node).backgroundColor,
          ];
        }),
      ).toEqual([
        "width: 15%",
        true,
        "width: 65%; background-color: #22c55e",
        "rgb(34, 197, 94)",
      ]);
      expect(
        await page.locator("cf-badge").evaluate((node) =>
          node.assignedSlot?.name
        ),
      ).toBe("header");
      expect(
        await page.locator("svg path").evaluate((node) =>
          node instanceof SVGPathElement
        ),
      ).toBe(true);
      expect(
        await page.locator(
          "cf-theme,cf-screen,cf-card,cf-badge,cf-avatar,cf-profile-badge",
        ).evaluateAll((nodes) =>
          nodes.filter((node) => node.shadowRoot).length
        ),
      ).toBe(6);
    });
  });

  it("synchronizes Lunch Poll votes and host changes across reload", async () => {
    await exercise(
      "lunch-poll/main.tsx",
      "lunch-poll",
      async (viewers, reload) => {
        const [alice, bob] = viewers;
        const tally = async (counts: string) => {
          for (const { page } of viewers) {
            await page.getByText("Noodles: " + counts, { exact: true })
              .waitFor();
          }
        };
        for (const { page } of viewers) {
          await page.getByText("Where should we eat?", { exact: true })
            .waitFor();
        }
        if (!reload) {
          for (const { page } of viewers) {
            await page.getByText("Join poll", { exact: true }).waitFor();
          }
          await alice.click("Join poll");
          await bob.click("Join poll");
          await alice.fill("Option title", "Noodles");
          await alice.commit(() =>
            alice.page.locator("cf-input input").press("Enter")
          );
          await alice.click("green");
          await tally("1 green, 0 yellow, 0 red");
          await bob.click("yellow");
          await tally("1 green, 1 yellow, 0 red");
          await timePeerUpdate(
            alice.page,
            "Noodles: 1 green, 0 yellow, 1 red",
            () => bob.click("red"),
          );
          await tally("1 green, 0 yellow, 1 red");
          await bob.click("Claim host");
        }
        await tally("1 green, 0 yellow, 1 red");
        await bob.page.getByText("Reset votes", { exact: true }).waitFor();
        await alice.page.getByText("Reset votes", { exact: true }).waitFor({
          state: "detached",
        });
        if (reload) {
          await bob.click("Reset votes");
          await timePeerUpdate(
            alice.page,
            "Noodles: 0 green, 0 yellow, 0 red",
            () => bob.click("Confirm reset"),
          );
          await tally("0 green, 0 yellow, 0 red");
        }
      },
    );
  });
  it("files a topic and synchronizes a reply in Topics UI", async () => {
    await exercise("topics/ui.tsx", "topics", async (viewers, reload) => {
      const [alice, bob] = viewers;
      if (!reload) {
        for (const { page } of viewers) {
          await page.getByText("0 filed", { exact: true }).waitFor();
        }
        await alice.page.locator("summary").click();
        await alice.fill("Display name", "Alex");
        await alice.fill("Title", "Seed exchange");
        await alice.fill("Body", "Which seeds should we bring?");
        await alice.click("File Topic");
      }
      for (const { page, commit } of viewers) {
        await page.getByText("1 filed", { exact: true }).waitFor();
        await commit(() =>
          page.locator("aside li button").filter({
            hasText: "#1 Seed exchange",
          }).click()
        );
        const article = page.locator("article");
        await article.getByText("Which seeds should we bring?", { exact: true })
          .waitFor();
        await article.getByText("Alex", { exact: true }).waitFor();
      }
      if (!reload) {
        await bob.fill("Display name", "Blair");
        await bob.fill("Comment", "I can bring basil.");
        await bob.click("Post Comment");
      }
      for (const { page } of viewers) {
        const comments = page.locator("article ol");
        await comments.getByText("I can bring basil.", { exact: true })
          .waitFor();
        await comments.getByText("Blair", { exact: true }).waitFor();
      }
    });
  });
});
