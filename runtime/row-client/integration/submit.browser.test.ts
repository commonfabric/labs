/** Checks the text committed by native row handlers from real Chrome editors. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import type { Locator } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { decodeClientMessage } from "../src/protocol/mod.ts";
import { chrome, unitOnly, withShell } from "./browser.ts";

describe("submit", { ignore: unitOnly }, () => {
  it("commits one row per submission with the live text and clears controlled drafts", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const args = await build(
        fromFileUrl(new URL("./submit/main.tsx", import.meta.url)),
        dir,
        "127.0.0.1:0",
        undefined,
        false,
        undefined,
        "rust",
      );
      await withShell(args, (host) =>
        chrome(async (page) => {
          const opened = page.waitForEvent("websocket");
          await page.goto("http://" + host + "/?viewer=0");
          const socket = await opened;
          let actions = 0;
          let edits = 0;
          socket.on("framesent", ({ payload }) => {
            if (
              typeof payload !== "string" &&
              decodeClientMessage(new Uint8Array(payload)).kind === "event"
            ) actions++;
          });
          const rows = page.locator("main ol li");
          const expected: string[] = [];
          const submit = async (
            editor: Locator,
            key: string,
            value: string,
          ) => {
            await commitGesture(socket, () => editor.press(key));
            expected.push(value);
            expect(await rows.nth(expected.length - 1).textContent()).toBe(
              value,
            );
            expect(actions).toBe(expected.length + edits);
          };
          for (
            const [selector, key] of [
              ["cf-input input", "Enter"],
              ["cf-textarea textarea", "Control+Enter"],
            ]
          ) {
            const editors = page.locator(selector);
            const editor = editors.first();
            for (const text of ["  first π  ", "second", ""]) {
              if (text === "") await editor.blur();
              await editor.fill(text);
              await submit(editor, key, text);
            }
            const composition = (type: string) =>
              editor.evaluate((node, type) => {
                node.dispatchEvent(
                  new CompositionEvent(type, { bubbles: true, composed: true }),
                );
              }, type);
            await composition("compositionstart");
            await editor.fill("に");
            await editor.press(key);
            expect(actions).toBe(expected.length + edits);
            await editor.fill("日本");
            await composition("compositionend");
            await submit(editor, key, "日本");
            for (const [index, timing] of ["immediate", "debounce"].entries()) {
              const controlled = editors.nth(index + 1);
              const strategy = await controlled.evaluate((node) => {
                const root = node.getRootNode();
                if (root instanceof ShadowRoot) {
                  return Reflect.get(root.host, "timingStrategy");
                }
              });
              expect(strategy).toBe(timing);
              await commitGesture(socket, () => controlled.fill(timing));
              edits++;
              await submit(controlled, key, timing);
              expect(await controlled.inputValue()).toBe("");
            }
          }
          expect(await rows.allTextContents()).toEqual(expected);
        }));
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});

describe("shared button", { ignore: unitOnly }, () => {
  for (const compiler of ["rust", "ts"] as const) {
    it(`commits a private handler for both viewers and survives reload with ${compiler}`, async () => {
      const dir = await Deno.makeTempDir();
      try {
        const args = await build(
          fromFileUrl(new URL("./submit/counter.tsx", import.meta.url)),
          dir,
          "127.0.0.1:0",
          undefined,
          false,
          undefined,
          compiler,
        );
        await withShell(args, (host) =>
          chrome(async (actor) => {
            const peer = await actor.context().newPage();
            const opened = actor.waitForEvent("websocket");
            const pages = [actor, peer];
            for (const [viewer, page] of pages.entries()) {
              await page.goto("http://" + host + "/?viewer=" + viewer);
              await page.locator('body[data-ready="true"]').waitFor();
              await page.getByText("0", { exact: true }).waitFor();
            }
            expect(await actor.getByLabel("Development identity").inputValue())
              .not.toBe(
                await peer.getByLabel("Development identity").inputValue(),
              );
            await commitGesture(await opened, () =>
              actor.getByRole("button", { name: "Increment" }).click());
            for (const page of pages) {
              await page.getByText("1", { exact: true }).waitFor();
            }
            await actor.reload();
            await actor.getByText("1", { exact: true }).waitFor();
          }));
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  }
});

describe("T-CLIENT-25", { ignore: unitOnly }, () => {
  it("copies the viewer DID and delivers only a parsed principal", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const args = await build(
        fromFileUrl(
          new URL(
            "../../../base/pattern-language/test/principal.tsx",
            import.meta.url,
          ),
        ),
        dir,
        "127.0.0.1:0",
        undefined,
        false,
        undefined,
        "rust",
      );
      await withShell(args, (host) =>
        chrome(async (page) => {
          const origin = "http://" + host;
          const socket = page.waitForEvent("websocket");
          await page.context().grantPermissions([
            "clipboard-read",
            "clipboard-write",
          ], { origin });
          const events: string[] = [];
          page.on(
            "websocket",
            (socket) =>
              socket.on("framesent", ({ payload }) => {
                if (
                  typeof payload !== "string" &&
                  decodeClientMessage(new Uint8Array(payload)).kind === "event"
                ) events.push("event");
              }),
          );
          await page.goto(origin + "/?viewer=0");
          await page.locator('body[data-ready="true"]').waitFor();
          const display = page.locator("cf-principal");
          const did = await display.textContent();
          expect(did).toMatch(/^did:peer:3zQm/);
          await display.getByRole("button", { name: "Copy" }).click();
          expect(await page.evaluate(() => navigator.clipboard.readText()))
            .toBe(
              did,
            );
          const input = page.getByRole("textbox", { name: "Principal DID" });
          await input.fill("invalid");
          await input.blur();
          expect(await page.locator("main span").textContent()).toBe("Title");
          await input.fill(did!);
          await commitGesture(await socket, () => input.blur());
          await page.getByText("matched", { exact: true }).waitFor();
          expect(events).toEqual(["event"]);
        }));
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
