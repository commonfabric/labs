/// <reference path="./review-page.ts" />
import { expect } from "@std/expect";
import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { decodeSigned } from "../src/trusted/interaction.ts";
import { SigningKey } from "../src/identity/mod.ts";
import { coseToBeSigned } from "@commonfabric/identity/cose";
import {
  type GuestEvent,
  type Review,
  ReviewBook,
  type SignedGesture,
} from "../src/trusted/mod.ts";
import { fromFileUrl, join } from "@std/path";
import { buildFixture } from "../scripts/native-fixture.ts";
import {
  browserWasm,
  chrome,
  root,
  run,
  serve,
  unitOnly,
  withServer,
} from "./browser.ts";

/** Loads a shell on loopback and records any guest network request. */
async function open(
  runPage: (page: Page, origin: string) => Promise<void>,
  wasm?: Uint8Array<ArrayBuffer>,
) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/integration/review-page.ts",
  ]);
  const requests: string[] = [];
  await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
    if (path === "/guest.wasm" && wasm) {
      return new Response(wasm, {
        headers: { "content-type": "application/wasm" },
      });
    }
    if (path === "/review.js") {
      return new Response(bundle, {
        headers: { "content-type": "text/javascript" },
      });
    }
    return new Response(
      '<!doctype html><link rel="icon" href="data:,"><main></main><script type=module src=/review.js></script>',
      { headers: { "content-type": "text/html" } },
    );
  }, (origin) =>
    chrome(async (page) => {
      await page.goto(origin);
      await page.locator("body[data-ready]").waitFor({ state: "attached" });
      await runPage(page, origin);
    }));
  expect(requests).toEqual(
    wasm ? ["/", "/review.js", "/guest.wasm"] : ["/", "/review.js"],
  );
}

describe("shell boundaries", { ignore: unitOnly }, () => {
  it("T-CLIENT-24 signs a paired template action directly on Enter and click", async () => {
    const dir = await Deno.makeTempDir();
    try {
      await Deno.mkdir(join(dir, "public"));
      const { fixture } = await buildFixture(
        dir,
        fromFileUrl(new URL("./review.rs", import.meta.url)),
      );
      const wasm = join(dir, "review.wasm");
      await run(
        "bash",
        ["wasm/build-browser.sh", wasm],
        new URL("runtime/core/", root),
      );
      const bundle = await run(Deno.execPath(), [
        "bundle",
        "--platform",
        "browser",
        "runtime/client/integration/live-review.ts",
      ]);
      await withServer(
        fixture,
        [dir],
        async (addr) =>
          await chrome(async (page) => {
            const signed: ReturnType<typeof decodeSigned>[] = [];
            page.on("websocket", (socket) =>
              socket.on("framesent", ({ payload }) => {
                if (typeof payload !== "string" && payload[5] === 41) {
                  signed.push(decodeSigned(new Uint8Array(payload)));
                }
              }));
            const origin = "http://" + addr;
            page.on("console", (m) => {
              if (m.type() === "error") {
                console.error(m.text());
              }
            });
            await page.context().route(
              origin + "/review.js",
              (route) =>
                route.fulfill({ contentType: "text/javascript", body: bundle }),
            );
            await page.context().route(
              origin + "/review.wasm",
              (route) =>
                route.fulfill({ contentType: "application/wasm", path: wasm }),
            );
            await page.context().route(
              origin + "/room.json",
              (route) =>
                route.fulfill({
                  contentType: "application/json",
                  path: join(dir, "room.json"),
                }),
            );
            // Establish the directory's loopback origin before loading the test bundle.
            const mount = async (tab: Page) => {
              await tab.goto(origin + "/.well-known/cf-server");
              await tab.setContent(
                '<!doctype html><main></main><script type="module" src="/review.js"></script>',
              );
            };
            await mount(page);
            const input = page.locator("cf-submit-input input");
            const main = page.locator("main");
            for (const [index, note] of ["Plant roses", "Sow peas"].entries()) {
              await input.fill(note, { timeout: 10000 });
              expect(await main.getAttribute("data-request")).toBeNull();
              expect(await main.getAttribute("data-events")).toBe(
                index === 0 ? null : "1",
              );
              if (index === 0) {
                await page.locator("cf-submit-input").dispatchEvent("submit", {
                  detail: { text: "scripted" },
                });
                await page.keyboard.down("Enter");
                await page.keyboard.down("Enter");
                await page.keyboard.up("Enter");
              } else await page.locator("cf-submit-input button").click();
              expect(await page.getByRole("dialog").count()).toBe(0);
              await page.locator("main p", { hasText: note }).waitFor({
                timeout: 5000,
              });
              expect(await main.getAttribute("data-events")).toBe(
                String(index + 1),
              );
              expect(await main.getAttribute("data-outcome")).toBe("committed");
              expect(signed).toHaveLength(index + 1);
              expect(signed[index]).toMatchObject({
                kind: "event",
                authority: { kind: "review" },
                eventSeq: BigInt(index + 1),
              });
              expect(await main.getAttribute("data-request")).toBeNull();
            }
            // A remote edit while the button is held cancels just this
            // activation, including the component's draft-clearing default.
            const peer = await page.context().newPage();
            await mount(peer);
            const rename = peer.getByRole("button", { name: "Rename room" });
            const title = page.locator("main strong");
            await input.fill("Held draft");
            await page.locator("cf-submit-input button").hover();
            await page.mouse.down();
            await rename.click();
            await title.filter({ hasText: "Mint room" }).waitFor();
            await rename.click();
            await title.filter({ hasText: "Garden room" }).waitFor();
            await page.mouse.up();
            expect(await main.getAttribute("data-refusals")).toBe("1");
            expect(await input.inputValue()).toBe("Held draft");
            expect(signed).toHaveLength(2);
            await input.fill("");
            await page.getByRole("button", { name: "Water herbs" }).focus();
            await page.keyboard.down("Space");
            await rename.click();
            await title.filter({ hasText: "Mint room" }).waitFor();
            await page.keyboard.up("Space");
            expect(await main.getAttribute("data-refusals")).toBe("2");
            expect(signed).toHaveLength(2);

            await page.getByLabel("Native input").focus();
            await page.keyboard.down("Enter");
            await page.keyboard.down("Enter");
            await page.keyboard.up("Enter");
            await page.locator("main p", { hasText: "Water herbs" }).waitFor({
              timeout: 5000,
            });
            expect(await main.getAttribute("data-events")).toBe("3");
            expect(signed).toHaveLength(3);
            // The inner button has no reviewed binding. Neither its
            // keyboard nor its pointer click can activate the outer action.
            const inner = page.locator("cf-message-input cf-button").last();
            await inner.hover();
            await page.mouse.down();
            await rename.click();
            await title.filter({ hasText: "Garden room" }).waitFor();
            await page.mouse.up();
            await inner.press("Enter");
            expect(await main.getAttribute("data-refusals")).toBe("2");
            await rename.click();
            await title.filter({ hasText: "Mint room" }).waitFor();
            expect(await main.getAttribute("data-events")).toBe("3");
            expect(signed).toHaveLength(3);
            // An unrelated delivery leaves the reviewed title unchanged.
            await page.locator("span", { hasText: "Pick mint" }).hover();
            await page.mouse.down();
            await peer.locator("cf-submit-input input").fill("Add compost");
            await peer.locator("main strong", { hasText: "Mint room" })
              .waitFor();
            await peer.locator("cf-submit-input input").press("Enter");
            await page.locator("main p", { hasText: "Add compost" }).waitFor();
            await page.mouse.up();
            await page.locator("main p", { hasText: "Pick mint" }).waitFor();
            const message = page.locator("cf-message-input").first();
            await message.locator("input").fill("Keep this draft");
            await message.locator("cf-button").hover();
            await page.mouse.down();
            await rename.click();
            await title.filter({ hasText: "Garden room" }).waitFor();
            await page.mouse.up();
            expect(await main.getAttribute("data-refusals")).toBe("3");
            expect(await message.locator("input").inputValue()).toBe(
              "Keep this draft",
            );
            expect(signed).toHaveLength(4);
            await message.locator("cf-button").click();
            await page.locator("main p", { hasText: "Keep this draft" })
              .waitFor();
            expect(signed).toHaveLength(5);
            // Make the ARIA host focusable as a custom element would.
            const custom = page.getByRole("button", { name: "Water lilies" });
            await custom.evaluate((element) =>
              element.setAttribute("tabindex", "0")
            );
            await custom.focus();
            await page.keyboard.down("Space");
            await rename.click();
            await title.filter({ hasText: "Mint room" }).waitFor();
            await page.keyboard.up("Space");
            expect(await main.getAttribute("data-refusals")).toBe("4");
            expect(signed).toHaveLength(5);
            // A nested radio owns Space, even while the disclosure
            // of its enclosing reviewed control is changing.
            const radio = page.getByRole("radio", { name: "Weekly" });
            await radio.evaluate((element) =>
              element.setAttribute("tabindex", "0")
            );
            await radio.focus();
            await page.keyboard.down("Space");
            await rename.click();
            await title.filter({ hasText: "Garden room" }).waitFor();
            await page.keyboard.up("Space");
            await radio.click();
            expect(await main.getAttribute("data-refusals")).toBe("4");
            expect(signed).toHaveLength(5);

            // A new socket can be ready before the worker has reset.
            // A press in that interval must leave the draft for retry.
            await message.locator("input").fill("Save seeds");
            await main.dispatchEvent("reconnect");
            await page.locator("main[data-reset=pending]").waitFor();
            await message.locator("cf-button").click();
            expect(await message.locator("input").inputValue()).toBe(
              "Save seeds",
            );
            expect(await main.getAttribute("data-refusals")).toBe("5");
            await message.locator("input").press("Enter");
            expect(await message.locator("input").inputValue()).toBe(
              "Save seeds",
            );
            await message.locator("cf-button").press("Space");
            expect(await message.locator("input").inputValue()).toBe(
              "Save seeds",
            );
            await input.fill("Wait for the room");
            await input.press("Enter");
            expect(await input.inputValue()).toBe("Wait for the room");
            expect(await main.getAttribute("data-refusals")).toBe("8");
            const area = page.locator("cf-textarea textarea");
            await area.fill("Keep editing");
            await area.press("Enter");
            expect(await area.inputValue()).toBe("Keep editing\n");
            expect(await main.getAttribute("data-refusals")).toBe("8");
            await area.press("Control+Enter");
            await area.press("Meta+Enter");
            await page.locator('cf-input[aria-label="Quick note"] input').press(
              "Enter",
            );
            expect(await main.getAttribute("data-refusals")).toBe("11");
            expect(signed).toHaveLength(5);
            await main.dispatchEvent("release-reset");
            await rename.click();
            await title.filter({ hasText: "Mint room" }).waitFor();
            await message.locator("cf-button").click();
            await page.locator("main p", { hasText: "Save seeds" }).waitFor();
            expect(signed).toHaveLength(6);
            // The connection is replaced while the button is held. Only a
            // changed title cancels the press.
            for (const renamed of [false, true]) {
              const draft = renamed ? "Keep this one" : "Prune apples";
              await message.locator("input").fill(draft);
              await message.locator("cf-button").hover();
              await page.mouse.down();
              await main.dispatchEvent("reconnect");
              await page.locator("main[data-reset=pending]").waitFor();
              if (renamed) {
                await rename.click();
              } else {
                await peer.locator("cf-submit-input input").fill("Dig beds");
                await peer.locator("cf-submit-input input").press("Enter");
              }
              await main.dispatchEvent("release-reset");
              // The page shows what changed while it had no connection.
              await (renamed
                ? title.filter({ hasText: "Garden room" })
                : page.locator("main p", { hasText: "Dig beds" })).waitFor();
              await page.mouse.up();
              if (renamed) {
                expect(await main.getAttribute("data-refusals")).toBe("12");
                expect(await message.locator("input").inputValue()).toBe(draft);
              } else {
                await page.locator("main p", { hasText: draft }).waitFor();
                expect(await main.getAttribute("data-refusals")).toBe("11");
              }
              expect(signed).toHaveLength(7);
            }
            await peer.close();
            expect(await page.getByRole("dialog").count()).toBe(0);
            expect((await page.locator("main p").allTextContents()).sort())
              .toEqual([
                "Add compost",
                "Dig beds",
                "Keep this draft",
                "Pick mint",
                "Plant roses",
                "Prune apples",
                "Save seeds",
                "Sow peas",
                "Water herbs",
              ]);

            await main.dispatchEvent("cards");
            const press = async (name: string) => {
              const before = Number(await main.getAttribute("data-events"));
              await page.getByRole("button", { name, exact: true }).click();
              await page.locator(
                `main[data-events="${before + 1}"][data-outcome]`,
              ).waitFor();
              return await main.getAttribute("data-outcome");
            };
            const card = async (name: string) => {
              expect(await press(name)).toBe("committed");
              const event = signed.at(-1)!;
              if (event.kind !== "event" || event.authority.kind !== "review") {
                throw new Error("Missing press");
              }
              const { path } = event.authority;
              const address = new DataView(
                path.buffer,
                path.byteOffset,
                path.byteLength,
              );
              expect(address.getUint32(0, true)).toBe(2);
              expect(address.getUint32(8, true)).toBe(1);
              // The outer list row distinguishes cards whose inner
              // templates can have the same singleton row.
              return path.slice(16, 48).toHex();
            };
            expect(await press("Populate")).toBe("committed");
            const otherRow = await card("One");
            expect(await card("Three")).not.toBe(otherRow);
            await main.dispatchEvent("supplier");
            expect(await press("Add")).toBe("committed");
            await card("Value");
            // A refusal can end the subscription. Start each case from a
            // fresh delivery of the same stored cards.
            for (const mismatch of ["row", "subscription", "instance"]) {
              await mount(page);
              await page.locator("main strong").waitFor();
              await main.dispatchEvent("cards");
              await main.evaluate((node, data) => {
                Object.assign(node.dataset, data);
                delete node.dataset.reason;
              }, { mismatch, otherRow });
              expect(await press("Three")).toBe("rejected");
              expect(await main.getAttribute("data-reason")).toBe(
                "stale-render",
              );
            }
          }),
      );
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
  for (const trigger of ["blur", "expiry", "composition"]) {
    it(
      "discards a debounced change after an equal reset on " + trigger,
      () =>
        open(async (page) => {
          const now = new Date("2026-01-01T00:00:00Z");
          await page.clock.install({ time: now });
          await page.clock.pauseAt(new Date(now.getTime() + 10000));
          const editor = page.locator("cf-input input");
          const composing = trigger === "composition";
          const result = await editor.evaluate((input, composing) => {
            if (!(input instanceof HTMLInputElement)) {
              throw new Error("Missing editor");
            }
            input.focus();
            const options = { bubbles: true, composed: true };
            if (composing) {
              input.dispatchEvent(
                new CompositionEvent("compositionstart", options),
              );
            }
            input.value = "unfinished";
            input.dispatchEvent(
              new InputEvent("input", { ...options, isComposing: composing }),
            );
            document.reviewApi.reset();
            const after = input.value;
            if (composing) {
              input.dispatchEvent(
                new CompositionEvent("compositionend", options),
              );
            }
            return [after, input.value];
          }, composing);
          expect(result).toEqual([composing ? "unfinished" : "", ""]);
          if (trigger === "blur") await editor.blur();
          await page.clock.runFor(301);
          expect(await page.evaluate(() => document.reviewApi.edits)).toEqual(
            [],
          );
          await editor.fill("fresh");
          await page.clock.runFor(299);
          expect(await page.evaluate(() => document.reviewApi.edits)).toEqual(
            [],
          );
          await page.clock.runFor(1);
          expect(await page.evaluate(() => document.reviewApi.edits)).toEqual([
            "fresh",
          ]);
        }),
    );
  }

  it("delivers an opaque row handle once through the board controls", () =>
    open(async (page) => {
      await page.evaluate(() => {
        const source = document.createElement("cf-drag-source");
        Object.assign(source, {
          cell: "item-7",
          type: "board-card",
          textContent: "Move",
        });
        const target = document.createElement("cf-drop-zone");
        Object.assign(target, { accept: "board-card", textContent: "Here" });
        for (const element of [source, target]) {
          element.style.cssText = "display:block;width:120px;height:60px";
        }
        target.addEventListener("cf-drop", (event) => {
          target.dataset.dropped = (target.dataset.dropped ?? "") +
            (event as CustomEvent).detail.sourceCell;
        });
        document.querySelector("main")!.append(source, target);
      });
      await page.locator("cf-drag-source .drag-body").dragTo(
        page.locator("cf-drop-zone"),
      );
      await page.locator('cf-drop-zone[data-dropped="item-7"]').waitFor();
    }));

  it("drops a row by touch after a hold, and scrolls without one", () =>
    open(async (page) => {
      await page.setViewportSize({ width: 390, height: 600 });
      const session = await page.context().newCDPSession(page);
      await session.send("Emulation.setTouchEmulationEnabled", {
        enabled: true,
      });
      await page.evaluate(() => {
        const source = document.createElement("cf-drag-source");
        Object.assign(source, {
          cell: { relation: 1, id: "item-7" },
          type: "card",
        });
        const target = document.createElement("cf-drop-zone");
        Object.assign(target, { accept: "card" });
        for (const element of [source, target]) {
          const content = document.createElement("p");
          content.textContent = "Card";
          content.style.cssText = "margin:0;width:200px;height:200px";
          element.append(content);
        }
        const dropped: unknown[] = [];
        target.addEventListener("cf-drop", (event) => {
          dropped.push((event as CustomEvent).detail.sourceCell);
          target.dataset.dropped = JSON.stringify(dropped);
        });
        document.querySelector("main")!.append(source, target);
        document.body.style.height = "3000px";
      });
      const [from, to] = await Promise.all(
        ["cf-drag-source", "cf-drop-zone"].map(async (name) => {
          const { x, y } = (await page.locator(name).boundingBox())!;
          return { x: x + 50, y: y + 150 };
        }),
      );
      const touch = (
        type: string,
        ...touchPoints: { x: number; y: number }[]
      ) =>
        session.send("Input.dispatchTouchEvent", {
          type: type as "touchStart",
          touchPoints,
        });
      const move = async (a: typeof from, b: typeof from) => {
        for (let step = 1; step <= 10; step++) {
          await touch("touchMove", {
            x: a.x + (b.x - a.x) * step / 10,
            y: a.y + (b.y - a.y) * step / 10,
          });
        }
      };
      const target = page.locator("cf-drop-zone");
      const body = page.locator("cf-drag-source .drag-body.dragging");

      // The browser takes the touch away, for example for a call.
      await touch("touchStart", from);
      await body.waitFor();
      await move(from, to);
      await touch("touchCancel");
      await body.waitFor({ state: "detached" });
      expect(await target.getAttribute("data-dropped")).toBeNull();

      await touch("touchStart", from);
      await body.waitFor();
      await move(from, to);
      await touch("touchEnd");
      await body.waitFor({ state: "detached" });
      const dropped = '[{"relation":1,"id":"item-7"}]';
      expect(await target.getAttribute("data-dropped")).toBe(dropped);
      expect(await page.evaluate(() => scrollY)).toBe(0);

      // The page scrolls up under a finger that moves at once.
      await touch("touchStart", from);
      await move(from, { x: from.x, y: 20 });
      await touch("touchEnd");
      await page.waitForFunction(() => scrollY > 0);
      expect(await target.getAttribute("data-dropped")).toBe(dropped);
    }));

  it("refuses invalid guest labels without changing the next event", async () =>
    open(async (page) => {
      const result = await page.evaluate(async () => {
        const received: GuestEvent[] = [];
        const refusals: string[] = [];
        const done = Promise.withResolvers<void>();
        const event = {
          send(event: GuestEvent) {
            received.push(event);
          },
        };
        const first = "a".repeat(20_000);
        const second = "b".repeat(13_000);
        const guest = await document.reviewApi.openGuest(
          `<script>
            const values = [];
            onmessage = ({data}) => {
              values.push(data);
              if (data !== "go") return;
              for (const verb of ["oversized", "malformed", "valid", "done"]) {
                parent.postMessage({verb, value: values}, "*");
              }
            };
          </script>`,
          new Map([
            ["oversized", { requires: [first, second], event }],
            ["malformed", { requires: ["\uD800"], event }],
            ["valid", { requires: [first], event }],
          ]),
          (reason) => {
            if (reason === "channel") done.resolve();
            else refusals.push(reason);
          },
        );
        try {
          guest.deliver("first", [first]);
          guest.deliver("overflow", ["team", second]);
          guest.deliver("malformed", [["alice", "\uDC00"]]);
          guest.deliver("go", [first]);
          await done.promise;
          return { received, refusals };
        } finally {
          guest.dispose();
        }
      });
      expect(result.refusals).toEqual(["label", "label", "label", "label"]);
      expect(result.received).toEqual([{
        integrity: "guest",
        value: ["first", "go"],
        label: ["a".repeat(20_000)],
      }]);
    }, await browserWasm()));

  it("T-CLIENT-16 blocks guest fetch, preserves taint and caps the whole frame", async () =>
    open(async (page, origin) => {
      const source = `<script>
      onmessage = async e => {
        if(e.data !== "go") return;
        const blocked = new Promise(resolve => onsecuritypolicyviolation = e => resolve(e.effectiveDirective));
        const result = await fetch("${origin}/blocked").then(()=> "fetched",()=>blocked);
        parent.postMessage({verb:"private", value:result},"*");
        parent.postMessage({verb:"public",value:"confidential"},"*");
        for(let i=0;i<10;i++)parent.postMessage({verb:"private",value:i},"*");
      };
    </script>`;
      const { events, refusals } = await page.evaluate(
        (html) => document.reviewApi.guest(html),
        source,
      );
      expect(events.map((e) => e.value)).toEqual(["connect-src", 0, 1]);
      expect(
        events.every((e) =>
          e.integrity === "guest" && e.label.includes("alice")
        ),
      ).toBe(true);
      expect(refusals).toEqual(["label", ...Array(8).fill("rate")]);
    }, await browserWasm()));

  it("T-CLIENT-12 checks real shell signatures and commits the nonce with the handler", async () => {
    const cwd = new URL("runtime/core/", root);
    const bin = Deno.env.get("CF_TEST_BIN_DIR");
    if (!bin) {
      await run("cargo", [
        "build",
        "--locked",
        "--manifest-path",
        "../client/integration/native/Cargo.toml",
        "--target-dir",
        "target",
      ], cwd);
    }
    const dir = await Deno.makeTempDir();
    try {
      await open(async (page) => {
        const principal_key = await page.evaluate(() =>
          document.reviewApi.signingKey
        );
        const book = new ReviewBook({
          session: "alice",
          principal_key,
          claim_class: 0,
        });
        const review = book.issue({
          plan_hash: "plan",
          template_hash: "template",
          action_node: "Approve",
          instance: "poll",
          owning_row: "first",
          positions: { space: 4 },
          disclosed_bindings: { amount: "10" },
          inputs: ["note"],
        }, 60000);
        const { inputs } = review;
        const record = book.lookup(review.nonce)!;
        const verify = async (
          gesture?: SignedGesture,
          scenario = "",
          row = "first",
          snapshot = record,
        ) => {
          const raw = await run(
            bin ? join(bin, "row-review") : "target/debug/row-review",
            [dir + "/claims"],
            cwd,
            {
              server: { record: snapshot, scenario, now: Date.now() },
              // The native transaction fixture reads a JSON object from stdin.
              event: {
                gesture: gesture && {
                  payload: gesture.payload,
                  key: Array.from(gesture.key),
                  signature: Array.from(gesture.signature),
                },
                row,
                arguments: { total: "999" },
              },
            },
          );
          return JSON.parse(raw);
        };
        const sign = async (value: Review) => {
          const response = page.evaluate(
            (data) => document.reviewApi.confirm(data),
            value,
          );
          const dialog = page.locator("body > dialog");
          await dialog.getByRole("textbox").fill(inputs[0]);
          await dialog.getByText("Confirm").click();
          return await response;
        };
        const payload = JSON.stringify(review);
        const forger = new SigningKey();
        const forged = {
          payload,
          key: forger.publicKey,
          signature: forger.sign(
            coseToBeSigned(new TextEncoder().encode("cf-gesture\n" + payload)),
          ),
        };
        expect(await verify()).toBe("Missing");
        expect(await verify(forged)).toBe("Signature");
        const canceled = page.evaluate(
          (data) =>
            document.reviewApi.confirm(data).then(
              () => "signed",
              () => "aborted",
            ),
          review,
        );
        await page.locator("dialog button").first().evaluate((button) => {
          (button as HTMLElement).click();
          button.parentElement!.append(document.createElement("cf-iframe"));
        });
        expect(await canceled).toBe("aborted");
        const signed = await sign(review);
        expect(signed.signature).toHaveLength(3309);
        expect(signed.key).toHaveLength(1952);
        expect(await verify({ ...signed, key: forger.publicKey })).toBe(
          "Signature",
        );
        for (const length of [64, 5261]) {
          expect(await verify({ ...signed, signature: new Uint8Array(length) }))
            .toBe("Signature");
        }
        expect(await verify({ ...signed, payload: signed.payload + " " })).toBe(
          "Signature",
        );
        expect(await verify(signed, "", "first", { ...record, session: "bob" }))
          .toBe("Session");
        expect(
          await verify(signed, "", "first", {
            ...record,
            expires_at: record.issued_at - 1,
          }),
        ).toBe("Time");
        expect(
          await verify(
            await sign({ ...review, disclosed_bindings: { amount: "15" } }),
          ),
        ).toBe("Digest");
        expect(await verify(signed, "", "second")).toBe("Target");
        expect(await verify(await sign({ ...review, owning_row: "second" })))
          .toBe("Target");
        const future = { space: 6 };
        expect(
          await verify(
            await sign({ ...review, positions: future }),
            "",
            "first",
            { ...record, positions: future },
          ),
        ).toBe("Position");
        expect(await verify(await sign({ ...review, inputs: ["total"] }))).toBe(
          "Binding",
        );
        expect(await verify(signed, "presence")).toBe("Presence");
        expect(await verify(signed, "unendorsed")).toBe("Endorsement");
        expect(await verify(signed, "revoked")).toBe("Authorization");
        expect(await verify(signed, "stale")).toEqual({
          Stale: { amount: "12" },
        });
        expect(await verify(signed, "rollback")).toBe("Commit");
        expect((await verify(signed, "sibling")).arguments).toEqual({
          total: "10",
          memo: "note",
        });
        expect(await verify(signed)).toBe("Replay");
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
