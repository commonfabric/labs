/** Checks the shared editor independently on the shipped shared-note source. */

import { expect } from "@std/expect";

import type { Page, WebSocket } from "playwright-core";

import { run } from "../../integration/browser.ts";
import { commitGesture } from "../../scripts/browser-transfers.ts";
import { parseDid } from "../../src/identity/mod.ts";
import { decodeSigned } from "../../src/trusted/interaction.ts";
import { decodeTextEdit, textHandler } from "../../src/protocol/mod.ts";
import { provision } from "./catalog.ts";
import { instantiatePlan } from "./instantiate.ts";
import type { Person } from "./server.ts";
import { receivedMessage } from "../../integration/received.ts";

/** Resolves on an editor mutation or rejects when the browser reports a fault. */
async function observe(page: Page, selector: string, absent = false) {
  await page.evaluate(
    ({ selector, absent }) =>
      new Promise<void>((resolve, reject) => {
        const observer = new MutationObserver(check);
        const signal = AbortSignal.timeout(12000);
        const failed = () => {
          observer.disconnect();
          reject(new Error("Missing editor transition " + selector));
        };
        signal.addEventListener("abort", failed, { once: true });
        function check() {
          const editor = document.querySelector("cf-code-editor");
          if (!editor?.shadowRoot) return;
          observer.observe(editor.shadowRoot, {
            attributes: true,
            childList: true,
            subtree: true,
          });
          if (
            (editor.matches(selector) ||
              !!editor.shadowRoot.querySelector(selector)) !== absent
          ) {
            signal.removeEventListener("abort", failed);
            observer.disconnect();
            resolve();
          }
        }
        observer.observe(document, {
          attributes: true,
          childList: true,
          subtree: true,
        });
        check();
      }),
    { selector, absent },
  );
}

/** Checks literal canaries in binary and UTF-16 payloads at either byte alignment. */
export function contains(frame: Uint8Array, canary: string) {
  return ["utf-8", "utf-16le", "utf-16be"].some((encoding) =>
    [0, 1].some((offset) =>
      new TextDecoder(encoding).decode(frame.subarray(offset)).includes(canary)
    )
  );
}

/** Uses the native browser entry with the prebuilt Wasm core. */
export async function mountSurvey(
  page: Page,
  person: Person,
  identity: string,
  space: string,
  source: string,
  wasm: string,
  onFrame?: (bytes: Uint8Array) => void,
) {
  const errors: string[] = [];
  const edits: number[] = [];
  let navigations = 0;
  page.on("framenavigated", (frame) => {
    if (frame === page.mainFrame()) navigations++;
  });
  const sockets: WebSocket[] = [];
  page.on("pageerror", (error) => {
    errors.push(error.message);
    console.error(error.message);
  });
  page.on("console", (msg) => {
    if (msg.type() === "error") {
      errors.push(msg.text());
      console.error(msg.text());
    }
  });
  page.on("websocket", (socket) => {
    sockets.push(socket);
    if (onFrame) {
      socket.on("framereceived", ({ payload }) => {
        if (typeof payload !== "string") onFrame(receivedMessage(payload));
      });
    }
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") {
        throw new Error("Expected binary editor traffic");
      }
      const bytes = new Uint8Array(payload);
      if (bytes[5] !== 41) return;
      const message = decodeSigned(bytes);
      if (message.kind === "event" && message.target.handler === textHandler) {
        decodeTextEdit(message.arguments);
        edits.push(bytes.byteLength);
      }
    });
  });
  await page.context().route(
    person.origin + "/main.js",
    (route) => route.fulfill({ contentType: "text/javascript", body: source }),
  );
  await page.context().route(
    person.origin + "/commonfabric_core_wasm.wasm",
    (route) => route.fulfill({ contentType: "application/wasm", path: wasm }),
  );
  await page.goto(person.origin + "/.well-known/cf-server");
  await page.evaluate(
    (config) => sessionStorage.setItem("row-fixture", JSON.stringify(config)),
    { seed: person.seed, space, identity },
  );
  await page.setContent(
    '<!doctype html><link rel="icon" href="data:,"><main id="app"></main><script type=module src="/main.js"></script>',
  );
  return { page, errors, edits, sockets, navigations: () => navigations };
}

async function editor(
  page: Page,
  person: Person,
  identity: string,
  space: string,
  source: string,
  wasm: string,
) {
  const mounted = await mountSurvey(
    page,
    person,
    identity,
    space,
    source,
    wasm,
  );
  const content = page.locator("cf-code-editor textarea");
  const confirmed = async (version: number) => {
    await observe(
      page,
      'cf-code-editor[data-version="' + version + '"][data-pending=false]',
    );
    return await content.inputValue();
  };
  expect(await confirmed(0)).toBe("");
  expect(await page.getByLabel("Development identity").inputValue()).toBe(
    person.key.did,
  );
  const select = (from: number, to = from) =>
    content.evaluate((input, { from, to }) => {
      if (!(input instanceof HTMLTextAreaElement)) {
        throw new Error("Expected editor");
      }
      input.focus();
      input.setSelectionRange(from, to);
    }, { from, to });
  return {
    ...mounted,
    content,
    confirmed,
    select,
  };
}

/** Checks simultaneous edits, rebased selections and DATA-84 at both endpoints. */
export async function editorControl(
  url: string,
  identity: string,
  people: Person[],
  tabs: Page[],
  wasm: string,
) {
  const source = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/demo/main.ts",
  ]);
  const { space, driver, plan } = await provision(
    url,
    identity,
    people[0].key,
    "shared-note",
    people[1].key.did,
  );
  try {
    const instance = await instantiatePlan(
      driver,
      plan.lock.lineage,
      new Map(),
      true,
    );
    expect(instance.status).toBe("committed");
    const [ada, bea] = await Promise.all(
      tabs.map(async (p, index) =>
        editor(
          await p.context().newPage(),
          people[index],
          identity,
          space,
          source,
          wasm,
        )
      ),
    );
    const viewers = [ada, bea];
    let text = "Picnic on Sunday\nbring a blanket\nbring plates";
    let version = 0;
    const synced = async () => {
      version++;
      for (const v of viewers) expect(await v.confirmed(version)).toBe(text);
    };
    await ada.content.fill(text);
    await synced();
    const caret = (index: number) =>
      '[data-caret="' + parseDid(people[index].key.did)!.toHex() + '"]';
    // Leave Bea's edit in transit until Ada's commit reaches both browsers.
    for (const same of [true, false]) {
      const a = text.indexOf("\n");
      const b = same ? a : text.length;
      await bea.select(b);
      await ada.select(a);
      await people[1].hold(async () => {
        await bea.content.press("B");
        const local = await bea.content.evaluate((input) => {
          if (!(input instanceof HTMLTextAreaElement)) {
            throw new Error("Expected textarea");
          }
          return [
            input.value,
            input.selectionStart,
            document.querySelector("cf-code-editor")?.getAttribute(
              "data-pending",
            ),
          ];
        });
        expect(local).toEqual([
          text.slice(0, b) + "B" + text.slice(b),
          b + 1,
          "true",
        ]);
        await ada.content.press("A");
        text = text.slice(0, a) + "A" + text.slice(a);
        expect(await ada.confirmed(++version)).toBe(text);
        await observe(
          bea.page,
          'cf-code-editor[data-version="' + version + '"][data-pending=true]',
        );
        text = text.slice(0, b + 1) + "B" + text.slice(b + 1);
        expect(await bea.content.inputValue()).toBe(text);
      });
      await synced();
      await observe(ada.page, caret(1) + '[data-from="' + (b + 2) + '"]');
      await observe(bea.page, caret(0));
    }
    let start = text.indexOf("bring a blanket");
    await ada.select(0);
    await people[0].hold(async () => {
      await ada.content.press("!");
      expect(await ada.content.inputValue()).toBe("!" + text);
      await observe(ada.page, "cf-code-editor[data-pending=true]");
      await bea.select(start, start + 15);
      await observe(
        ada.page,
        caret(1) + '[data-from="' + (start + 1) + '"][data-to="' +
          (start + 16) + '"]',
      );
    });
    text = "!" + text;
    start++;
    await synced();
    await bea.page.locator('cf-textarea[aria-label="Comment"] textarea').fill(
      "I have two",
    );
    await commitGesture(
      bea.sockets[0],
      () =>
        bea.page.getByRole("button", { name: "Post comment", exact: true })
          .click(),
    );
    const checkMark = async (words: string) => {
      for (const viewer of viewers) {
        const selector = 'mark[data-from="' + start + '"][data-to="' +
          (start + words.length) + '"]';
        await observe(viewer.page, selector);
        expect(await viewer.page.locator(selector).textContent()).toBe(words);
        expect(await viewer.page.locator("article").innerText()).toContain(
          "I have two",
        );
      }
    };
    await checkMark("bring a blanket");
    for (
      const [offset, removed, insert, expected] of [
        [-1, 0, "!", "bring a blanket"],
        [0, 0, "please ", "please bring a blanket"],
        [13, 0, "along ", "please bring along a blanket"],
        [28, 0, "!", "please bring along a blanket"],
        [19, 9, "", "please bring along "],
        [0, 19, "", ""],
      ] as const
    ) {
      const at = start + offset;
      await ada.select(at, at + removed);
      if (insert) await ada.page.keyboard.insertText(insert);
      else await ada.content.press("Backspace");
      text = text.slice(0, at) + insert + text.slice(at + removed);
      if (offset < 0) start++;
      await synced();
      await checkMark(expected);
    }
    expect(ada.edits.length + bea.edits.length).toBe(version);
    for (const viewer of viewers) {
      expect(viewer.sockets).toHaveLength(1);
      expect(viewer.navigations()).toBe(1);
    }
    await observe(ada.page, caret(1));
    await bea.page.close();
    await observe(ada.page, caret(1), true);
    await ada.page.close();
    for (const viewer of viewers) expect(viewer.errors).toEqual([]);
    return {
      space,
      hash: plan.hash,
      instance,
      version,
      checked: [
        "pending typing",
        "same and different offsets",
        "remote carets",
        "departure",
        "selection during pending edit",
        "DATA-84 prefix and collapse",
      ],
      editEventBytes: viewers.map((v) => v.edits),
    };
  } finally {
    await driver.close();
  }
}
