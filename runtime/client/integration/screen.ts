/** Exercises the documented development launch with a fresh Chrome profile. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import type { Page } from "playwright-core";

import { sha256 } from "@commonfabric/content-hash";

import { planFacts } from "../bench/bench-install.ts";
import { build } from "../scripts/build-browser.ts";
import { buildFixture } from "../scripts/native-fixture.ts";
import { prerenderWindow } from "../../ui/src/v2/test-utils/prerender.ts";
import { buildShell, prepareShell } from "../src/boot/assets.ts";
import { checkBudget, firstScreen, networkSample } from "../src/boot/mod.ts";
import {
  decodeServerMessage,
  encodeMessage,
  FrameReader,
} from "../src/protocol/mod.ts";
import { chrome, root, run, serve } from "./browser.ts";
import { receivedMessage } from "./received.ts";

const workloads = {
  "Lunch Poll": [
    "base/pattern-language/survey/lunch-poll/main.tsx",
    "lunch-poll",
    "Join poll",
  ],
  "Topics": ["base/pattern-language/survey/topics/ui.tsx", "topics", "Topics"],
  "Composer": ["runtime/client/integration/fixture.tsx", "", "Increment"],
};

/** Checks the emitted private bundle independently of native installation. */
export async function checkBundle(survey: "home" | "fabrichat") {
  const dir = await Deno.makeTempDir();
  try {
    const entry = new URL(
      survey === "home"
        ? "patterns/system/home/main.tsx"
        : "base/pattern-language/fabrichat/portable.tsx",
      root,
    );
    await build(fromFileUrl(entry), dir);
    const manifest = JSON.parse(
      await Deno.readTextFile(dir + "/manifest.json"),
    );
    const config = JSON.parse(await Deno.readTextFile(dir + "/demo.json"));
    const [main, ...children] = manifest.plans;
    expect(main.hash).toBe(manifest.root);
    expect(children).toHaveLength(survey === "home" ? 4 : 2);
    expect(new Set(children.map((child: { hash: string }) => child.hash)))
      .toEqual(
        new Set(main.links.map((link: { hash: string }) => link.hash)),
      );
    const inputs = [];
    const paths = manifest.plans.map((artifact: { file: string }) =>
      dir + "/" + artifact.file
    );
    const { fixture } = await buildFixture(
      dir,
      fromFileUrl(new URL("runtime/client/demo/fixtures.rs", root)),
    );
    const facts = await planFacts(fixture, paths);
    for (const [i, artifact] of manifest.plans.entries()) {
      const bytes = await Deno.readFile(paths[i]);
      expect(sha256(bytes).toHex()).toBe(artifact.hash);
      for (const [input, relation, field] of artifact.inputs) {
        expect(facts[i].inputs).toContain(input);
        expect(facts[i].fields[relation]).toContain(field);
        inputs.push([input, relation, field]);
      }
    }
    expect(new Set(paths).size).toBe(manifest.plans.length);
    expect(config.plans).toEqual(paths);
    expect(config.libraries).toEqual([]);
    expect(config.bootstrap.inputs).toEqual(inputs);
    if (survey === "home") {
      expect(inputs.length).toBeGreaterThan(main.inputs.length);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/**
 * Builds in a fresh directory with a new space, browser process and profile. If
 * `before` is given, a separate browser opens the page for it first, and closes
 * before the browser for `visit` starts.
 */
export async function openScreen(
  workload: keyof typeof workloads,
  visit: (
    page: Page,
    origin: string,
    committed: Promise<void>,
  ) => Promise<void>,
  { redaction = false, before }: {
    redaction?: boolean;
    before?: (page: Page) => Promise<void>;
  } = {},
) {
  const dir = await Deno.makeTempDir();
  const [path, bootstrap, text] = workloads[workload];
  try {
    const [cmd, ...args] = await build(
      fromFileUrl(new URL(path, root)),
      dir,
      "127.0.0.1:0",
      bootstrap
        ? fromFileUrl(
          new URL("runtime/client/demo/" + bootstrap + ".json", root),
        )
        : undefined,
    );
    const server = new Deno.Command(cmd, { args, stderr: "piped" }).spawn();
    const ready = Promise.withResolvers<string>();
    let log = "";
    const drain = server.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
      new WritableStream({
        write(chunk) {
          log += chunk;
          const match = log.match(/listening on (127\.0\.0\.1:\d+)\n/);
          if (match) ready.resolve("http://" + match[1]);
        },
        close() {
          ready.reject(new Error(log));
        },
      }),
    );
    try {
      const origin = await ready.promise;
      if (before) {
        await chrome(async (page) => {
          const response = await page.goto(origin + "/?viewer=0");
          expect(response?.ok()).toBe(true);
          await page.locator("body[data-ready]").waitFor({ state: "attached" });
          await before(page);
        });
      }
      const secret = crypto.randomUUID();
      for (const viewer of redaction ? [0, 1] : [0]) {
        await chrome(async (page) => {
          const url = origin + "/?viewer=" + viewer;
          const committed = Promise.withResolvers<void>();
          page.on("websocket", (socket) => {
            socket.on("framereceived", ({ payload }) => {
              if (typeof payload === "string") {
                throw new Error("Unexpected text frame");
              }
              const message = decodeServerMessage(receivedMessage(payload));
              if (
                message.kind === "frame" &&
                message.outcomes.some((o) => o.kind === "committed")
              ) {
                committed.resolve();
              }
            });
          });
          const failed = Promise.withResolvers<never>();
          page.on("pageerror", failed.reject);
          const requests: string[] = [];
          page.on("request", (req) => requests.push(req.url()));
          await page.addInitScript(() => {
            // A worker has its own global WebAssembly object.
            Object.defineProperty(globalThis, "WebAssembly", {
              value: undefined,
            });
            let original: Element[] = [];
            const observer = new MutationObserver(() => {
              original = Array.from(document.querySelectorAll("main *"));
            });
            observer.observe(document, { childList: true, subtree: true });
            document.addEventListener("row-mounted", () => {
              observer.disconnect();
              const main = document.querySelector("main")!;
              if (
                !original.length ||
                original.some((node, i) =>
                  main.querySelectorAll("*")[i] !== node
                )
              ) throw new Error("Replaced server element");
              new MutationObserver((records) => {
                if (
                  records.some((record) =>
                    record.type === "childList" ||
                    record.type === "characterData"
                  )
                ) {
                  document.body.dataset.changed = "true";
                }
              }).observe(main, {
                childList: true,
                characterData: true,
                subtree: true,
              });
            });
          });
          const response = await Promise.race([
            page.goto(url),
            failed.promise,
          ]);
          if (!response?.ok()) throw new Error("Failed navigation " + log);
          await Promise.race([
            page.locator("body[data-ready]").waitFor({ state: "attached" }),
            failed.promise,
          ]);
          expect(await page.locator("main").textContent()).toContain(text);
          expect(await page.locator("body").getAttribute("data-changed"))
            .toBeNull();
          expect(page.workers()).toHaveLength(1);
          expect(requests).toEqual([url, page.workers()[0].url()]);
          expect(page.workers()[0].url().startsWith("blob:" + origin + "/"))
            .toBe(true);
          expect(
            await page.evaluate(() =>
              ["row-deliver", "row-tick"].map((name) =>
                (performance.getEntriesByName(name)[0] as PerformanceMark)
                  .detail
              )
            ),
          ).toEqual([1, 1]);
          expect(
            await page.evaluate(() =>
              (performance.getEntriesByName(
                "row-first-tick",
              )[0] as PerformanceMark).detail
            ),
          ).toBe(0);
          if (redaction && viewer === 0) {
            expect((await page.request.get(origin)).status()).toBe(403);
            const editor = page.locator("cf-input input");
            await editor.fill(secret);
            await editor.press("Enter");
            await page.locator("p").getByText(secret, { exact: true })
              .waitFor();
            await committed.promise;
          } else {
            if (redaction) {
              const html = await response!.text();
              expect(html).not.toContain(secret);
              const bytes = await page.evaluate(() =>
                JSON.parse(document.getElementById("first")!.textContent!)
                  .state.first
              );
              const decoded = Uint8Array.fromBase64(bytes);
              for (const encoding of ["utf-8", "utf-16le", "utf-16be"]) {
                for (const offset of [0, 1]) {
                  expect(
                    new TextDecoder(encoding).decode(
                      decoded.subarray(offset),
                    ),
                  ).not.toContain(secret);
                }
              }
              expect(await page.locator("p").textContent()).toBe("");
            }
            await visit(page, origin, committed.promise);
          }
          const closed = Promise.withResolvers<void>();
          page.workers()[0].once("close", () => closed.resolve());
          const main = await page.locator("main").elementHandle();
          if (!main) throw new Error("Missing mounted view");
          if (workload === "Topics") {
            await main.evaluate((node) => node.remove());
          } else {
            await page.evaluate(() =>
              globalThis.dispatchEvent(new PageTransitionEvent("pagehide"))
            );
          }
          await closed.promise;
          expect(await main.textContent()).toBe("");
        });
      }
    } catch (error) {
      console.error(log);
      throw error;
    } finally {
      stop(server);
      await Promise.all([server.status, drain]);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/**
 * Reads the sizes and times of the page's launch, and prints them on one line
 * after `name`.
 */
async function launchSample(page: Page, name: string) {
  const entry = await page.workers()[0].evaluate(() => {
    const marks = performance.getEntriesByName("row-first-entry", "mark");
    if (marks.length !== 1) throw new Error("Expected one first core entry");
    return performance.timeOrigin + marks[0].startTime;
  });
  const sample = await page.evaluate(networkSample, entry);
  console.log(name, JSON.stringify(sample));
  return sample;
}

/**
 * Checks the actual single-response launch through worker takeover. The first
 * page that Chrome opens on a machine can start several times slower than the
 * next ones. So this launches the page twice, prints the times of both, and
 * holds the second to the budget.
 */
export async function measure(
  workload: "Lunch Poll" | "Topics",
  strictWasm: boolean,
) {
  await openScreen(workload, async (page) => {
    const sample = await launchSample(page, workload);
    expect(sample.subresources).toBe(0);
    expect(sample.transfer).toBeGreaterThanOrEqual(sample.navigation);
    expect(sample.workerTransfer).toBeGreaterThan(sample.decodedWasm);
    expect(sample.workerMs).toBeGreaterThan(0);
    expect(sample.deliveryMs).toBeGreaterThanOrEqual(sample.startMs);
    expect(sample.fromFirstByteMs).toBeGreaterThanOrEqual(sample.deliveryMs);
    if (sample.fromFirstByteMs > 150) {
      console.warn(
        `CLIENT-61: ${workload} took ${sample.fromFirstByteMs} ms to become interactive (proposed p95 150 ms)`,
      );
    }
    const environment = Deno.env.get("GITHUB_ACTIONS") === "true"
      ? "ci"
      : "local";
    checkBudget(sample, strictWasm, environment);
  }, {
    before: async (page) => {
      await launchSample(page, workload + ", first launch");
    },
  });
}

if (import.meta.main) {
  const failures: unknown[] = [];
  for (const workload of ["Lunch Poll", "Topics"] as const) {
    try {
      await measure(workload, Deno.args.includes("--strict-wasm"));
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length) {
    throw new AggregateError(failures, "Cold browser checks failed");
  }
}

/** A failed startup can close the server before teardown. */
function stop(server: Deno.ChildProcess) {
  try {
    server.kill();
  } catch (e) {
    if (!(e instanceof Deno.errors.NotFound)) throw e;
  }
}

/** Sends checked member deliveries through the prefilled shell and its worker. */
export async function childSlots() {
  const dir = await Deno.makeTempDir();
  const core = new URL("runtime/core/", root);
  const window = prerenderWindow();
  try {
    const wasm = dir + "/test.wasm";
    await run("bash", ["wasm/build-browser.sh", wasm], core);
    const bin = Deno.env.get("CF_TEST_BIN_DIR");
    const vectors = await new Deno.Command(
      bin ? join(bin, "browser_vectors") : "cargo",
      {
        cwd: core,
        args: [
          ...bin ? [] : [
            "run",
            "--locked",
            "--example",
            "browser_vectors",
            "--",
          ],
          "--slots",
        ],
      },
    ).output();
    if (!vectors.success) {
      throw new Error(new TextDecoder().decode(vectors.stderr));
    }
    const frames = new FrameReader(vectors.stdout, "payload");
    const request = encodeMessage({
      kind: "subscribe",
      subId: 1,
      requestId: 1,
      space: "01",
      instance: "02",
      view: 0,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 65536 },
      heldPlanHashes: [],
      includeChanges: true,
    });
    const generation = crypto.randomUUID();
    const initial = await firstScreen(
      window.document as unknown as Document,
      generation,
      request,
      frames.blob(),
    );
    const { js, worker, map } = await buildShell();
    const config = {
      generation,
      live: "/live",
      viewer: 0,
      viewers: ["reader"],
    };
    const shell = prepareShell(
      await Deno.readFile(wasm),
      worker,
      js,
      false,
      map,
    );
    const connected = Promise.withResolvers<WebSocket>();
    await serve((req) => {
      if (new URL(req.url).pathname !== "/live") {
        return shell.assets.get(new URL(req.url).pathname)?.(req) ??
          shell.response(initial, config);
      }
      const { socket, response } = Deno.upgradeWebSocket(req, {
        protocol: "cf-row-v1",
      });
      socket.onopen = () => connected.resolve(socket);
      return response;
    }, (origin) =>
      chrome(async (page) => {
        await page.goto(origin);
        await page.locator('body[data-ready="true"]').waitFor();
        const socket = await connected.promise;
        const buttons = page.locator("main button");
        expect(await buttons.allTextContents()).toEqual(["red", "blue"]);
        expect(await page.locator("main").textContent()).toContain(
          "plain <b>title</b>",
        );
        expect(await page.locator("main b").count()).toBe(0);
        const red = await buttons.first().elementHandle();
        if (!red) throw new Error("Missing first child");
        await red.click();
        await page.getByRole("button", { name: "red1" }).waitFor();
        socket.send(frames.blob());
        await page.locator("main button").nth(1).filter({ hasText: "red1" })
          .waitFor();
        expect(await red.evaluate((node) => node.isConnected)).toBe(true);
        await red.click();
        await page.getByRole("button", { name: "red2" }).waitFor();
        socket.send(frames.blob());
        await page.getByRole("button", { name: "red2" }).waitFor({
          state: "detached",
        });
        expect(await buttons.allTextContents()).toEqual(["blue"]);
        expect(await red.evaluate((node) => node.isConnected)).toBe(false);
        socket.send(frames.blob());
        await page.getByRole("button", { name: "green" }).click();
        await page.getByRole("button", { name: "green1" }).waitFor();
        expect(await buttons.allTextContents()).toEqual(["blue", "green1"]);
        frames.end();
        socket.close();
      }));
  } finally {
    await window.happyDOM.close();
    await Deno.remove(dir, { recursive: true });
  }
}
