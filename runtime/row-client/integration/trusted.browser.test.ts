/// <reference path="./review-page.ts" />
import { expect } from "@std/expect";
import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Review,
  ReviewBook,
  type SignedGesture,
} from "../src/trusted/mod.ts";
import { chrome, root, run, serve, unitOnly } from "./browser.ts";

/** Loads a shell on loopback and records any guest network request. */
async function open(runPage: (page: Page, origin: string) => Promise<void>) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/row-client/integration/review-page.ts",
  ]);
  const requests: string[] = [];
  await serve((request) => {
    const path = new URL(request.url).pathname;
    requests.push(path);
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
  expect(requests).toEqual(["/", "/review.js"]);
}

describe("shell boundaries", { ignore: unitOnly }, () => {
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

  it("T-CLIENT-16 blocks guest fetch, preserves taint and caps the whole frame", () =>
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
    }));

  it("T-CLIENT-12 checks real shell signatures and commits the nonce with the handler", async () => {
    const cwd = new URL("runtime/core/", root);
    await run("cargo", [
      "build",
      "--locked",
      "--manifest-path",
      "../row-client/integration/native/Cargo.toml",
      "--target-dir",
      "target",
    ], cwd);
    const dir = await Deno.makeTempDir();
    try {
      await open(async (page) => {
        const principal_key = await page.evaluate(() =>
          document.reviewApi.publicKey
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
            "target/debug/row-review",
            [dir + "/claims"],
            cwd,
            {
              server: { record: snapshot, scenario, now: Date.now() },
              event: { gesture, row, arguments: { total: "999" } },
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
        const forged = await page.evaluate(async (challenge) => {
          const key = await crypto.subtle.generateKey("Ed25519", false, [
            "sign",
            "verify",
          ]) as CryptoKeyPair;
          const payload = JSON.stringify(challenge);
          const bytes = new TextEncoder().encode("cf-gesture\n" + payload);
          return {
            payload,
            signature: Array.from(
              new Uint8Array(
                await crypto.subtle.sign("Ed25519", key.privateKey, bytes),
              ),
            ),
          };
        }, review);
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
