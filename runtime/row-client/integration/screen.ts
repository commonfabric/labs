/** Exercises the documented development launch with a fresh Chrome profile. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import type { Page } from "playwright-core";

import {
  decodeExecutablePlan,
  encodeExecutablePlan,
} from "@commonfabric/pattern-compiler";

import { build } from "../scripts/build-browser.ts";
import { checkBudget, networkSample } from "../src/boot/mod.ts";
import { decodeServerMessage } from "../src/protocol/mod.ts";
import { chrome, root } from "./browser.ts";

const workloads = {
  "Lunch Poll": [
    "base/pattern-language/survey/lunch-poll/main.tsx",
    "lunch-poll",
    "Join poll",
  ],
  "Topics": ["base/pattern-language/survey/topics/ui.tsx", "topics", "Topics"],
  "Composer": ["runtime/row-client/integration/fixture.tsx", "", "Increment"],
};

/** Checks the emitted private bundle independently of native installation. */
export async function checkBundle(survey: string) {
  const dir = await Deno.makeTempDir();
  try {
    const entry = new URL(
      "base/pattern-language/survey/" + survey + "/main.tsx",
      root,
    );
    await build(fromFileUrl(entry), dir);
    const manifest = JSON.parse(
      await Deno.readTextFile(dir + "/manifest.json"),
    );
    const config = JSON.parse(await Deno.readTextFile(dir + "/server.json"));
    const [main, ...children] = manifest.plans;
    expect(main.hash).toBe(manifest.root);
    expect(children).toHaveLength(2);
    expect(new Set(children.map((child: { hash: string }) => child.hash)))
      .toEqual(
        new Set(main.links.map((link: { hash: string }) => link.hash)),
      );
    const inputs = [];
    const paths = [];
    for (const artifact of manifest.plans) {
      const path = dir + "/" + artifact.file;
      paths.push(path);
      const plan = decodeExecutablePlan(await Deno.readFile(path));
      expect(encodeExecutablePlan(plan).planHash.toHex()).toBe(artifact.hash);
      for (const [input, relation, field] of artifact.inputs) {
        expect(plan.inputs.has(input)).toBe(true);
        expect(plan.relations.get(relation)?.fields.has(field)).toBe(true);
        inputs.push([input, relation, field]);
      }
    }
    expect(new Set(paths).size).toBe(3);
    expect(config.plans).toEqual([paths[0]]);
    expect(config.libraries).toEqual(paths.slice(1));
    expect(config.bootstrap.inputs).toEqual(inputs);
    if (survey === "home") {
      expect(inputs.length).toBeGreaterThan(main.inputs.length);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Builds in a fresh directory with a new space, browser process and profile. */
export async function openScreen(
  workload: keyof typeof workloads,
  visit: (
    page: Page,
    origin: string,
    committed: Promise<void>,
  ) => Promise<void>,
  redaction = false,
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
          new URL("runtime/row-client/demo/" + bootstrap + ".json", root),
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
              const message = decodeServerMessage(new Uint8Array(payload));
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

/** Checks the actual single-response launch through worker takeover. */
export async function measure(
  workload: "Lunch Poll" | "Topics",
  strictWasm: boolean,
) {
  await openScreen(workload, async (page) => {
    const sample = await page.evaluate(networkSample);
    console.log(workload, JSON.stringify(sample));
    expect(sample.subresources).toBe(0);
    expect(sample.transfer).toBeGreaterThanOrEqual(sample.navigation);
    expect(sample.workerTransfer).toBeGreaterThan(sample.decodedWasm);
    expect(sample.workerMs).toBeGreaterThan(0);
    expect(sample.fromFirstByteMs).toBeGreaterThanOrEqual(sample.startMs);
    checkBudget(sample, strictWasm);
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
