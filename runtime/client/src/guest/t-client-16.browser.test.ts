/** Drives the shipped guest SDK and the row component across real Chrome ports. */

import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import type { GuestGrant } from "@commonfabric/pattern-language/guest";
import { describe, it } from "@commonfabric/test-support/test";
import type { Page } from "playwright-core";

import {
  chrome,
  root,
  run,
  serve,
  unitOnly,
  webkit,
} from "../../integration/browser.ts";
import { playwrightInstalled } from "../../integration/playwright.ts";
import type { BrowserGuest } from "./browser-guest.ts";
import type * as Guest from "./mod.ts";

declare global {
  interface Window {
    /** Locations refused to the frames a document embeds. */
    blocked: string[];
    fixture: BrowserGuest;
  }
}

/** Runs in the document that embeds a guest, whose policy its frame obeys. */
function recordBlocked() {
  self.blocked = [];
  document.addEventListener("securitypolicyviolation", (event) => {
    if (event.effectiveDirective === "frame-src") {
      self.blocked.push(event.blockedURI);
    }
  });
}

const space = "1".repeat(64);
const plan = "2".repeat(64);
const prefix = `/spaces/${space}/plans/${plan}/files/`;
const picture =
  '<svg xmlns="http://www.w3.org/2000/svg" width="7" height="5"/>';

/**
 * Loads browser modules and records all HTTP requests outside the shell.
 * With `held`, the page admits only its server's scripts, and each guest
 * sits in the server's holder document as it does in the shell.
 */
async function exercise(
  test: (page: Page, requests: string[]) => Promise<void>,
  held = false,
  browser: (visit: (page: Page) => Promise<void>) => Promise<void> = chrome,
) {
  const bundle = (entry: string) =>
    run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "--minify",
      "--frozen",
      entry,
    ]);
  const [adapter, component, script, holder] = await Promise.all([
    bundle("runtime/client/src/guest/mod.ts"),
    bundle("runtime/ui/src/v2/row-components.ts"),
    bundle("runtime/client/src/guest/browser-guest.ts"),
    Deno.readTextFile(
      new URL("runtime/core/server/src/guest-frame.html", root),
    ),
  ]);
  const files = new Map([
    ["index.html", '<img src="cf-asset:pic.svg">'],
    ["guest.js", script],
    ["art/pic.svg", picture],
  ]);
  const requests: string[] = [];
  await serve((request) => {
    const path = new URL(request.url).pathname;
    if (path === "/") {
      return new Response('<!doctype html><link rel="icon" href="data:,">', {
        headers: {
          "Content-Type": "text/html",
          "Content-Security-Policy": held
            ? "script-src 'self'; frame-src 'self'"
            : "frame-src 'none'",
        },
      });
    }
    if (held && path === "/.guest") {
      return new Response(holder, { headers: { "Content-Type": "text/html" } });
    }
    if (path === "/host.js" || path === "/component.js") {
      return new Response(path === "/host.js" ? adapter : component, {
        headers: { "Content-Type": "text/javascript" },
      });
    }
    requests.push(path);
    const file = files.get(path.slice(prefix.length));
    if (
      path.startsWith(prefix) && file &&
      request.headers.get("authorization") === "Bearer private"
    ) return new Response(file);
    return new Response(null, { status: 404 });
  }, (origin) =>
    browser(async (page) => {
      await page.goto(origin);
      await page.evaluate(recordBlocked);
      await page.evaluate(setup, {
        space,
        plan,
        held,
        files: Array.from(files, ([specifier, text]) => {
          const bytes = new TextEncoder().encode(text);
          return {
            specifier,
            hash: sha256(bytes).toHex(),
            size: bytes.length,
            type: specifier.endsWith("svg") ? "image/svg+xml" : "text/plain",
          };
        }),
      });
      await test(page, requests);
    }));
}

/** Session services for the real adapter. The event budget has a fixed clock. */
async function setup(options: {
  space: string;
  plan: string;
  held: boolean;
  files: Guest.GuestFile[];
}) {
  const module = new URL("/host.js", location.href).href;
  const ui = new URL("/component.js", location.href).href;
  const api: typeof Guest = await import(module);
  (await import(ui)).registerRowComponents();
  const mount = api.createGuestMount(
    new URL(location.href),
    "private",
    options.space,
    options.plan,
    options.held ? new URL("/.guest", location.href) : undefined,
  );
  const [html, script, image] = options.files;
  const calls: number[] = [];
  const presenceLabels: number[] = [];
  let pointer: unknown;
  const viewer = "did:example:viewer";
  let label = 1;
  let theme: Record<string, string> = {};
  async function add(
    grants: GuestGrant[] = [],
    corrupt?: string,
    parent: HTMLElement = document.body,
  ) {
    const element = document.createElement("cf-iframe") as Parameters<
      typeof mount
    >[0];
    parent.append(element);
    const check = (file: Guest.GuestFile) =>
      file.specifier === corrupt ? { ...file, hash: "0".repeat(64) } : file;
    const frame = await mount<number>(element, {
      version: 1,
      document: check(html),
      script: check(script),
      assets: new Map([["pic.svg", check(image)]]),
      grants,
    }, {
      bindings: {
        version: 1,
        inputs: {
          items: { collection: { text: "string", owner: "principal" } },
        },
        self: {},
        participants: {},
        verbs: { save: { args: "string" } },
        presence: { pointer: "number" },
      },
      bounds: {
        eventsPerSecond: 1,
        queuedEvents: 0,
        window: 2,
        presencePerSecond: 10,
        presenceBytes: 64,
      },
      viewer,
      empty: 0,
      join: (a, b) => a | b,
      clock: { now: () => 0 },
      read({ items: { cursor, count } }) {
        return {
          theme: { mode: String(label), ...theme },
          collections: {
            items: {
              label,
              more: true,
              rows: Array.from({ length: count }, (_, i) => ({
                id: "private-row-" + (cursor + i),
                label: 0,
                fields: {
                  text: { value: String(cursor + i), label: 0 },
                  owner: { value: viewer, label: 0 },
                },
              })),
            },
          },
          members: { label: 0, value: [{ principal: viewer, role: "owner" }] },
          presence: {
            pointer: {
              label: 0,
              value: pointer === undefined ? [] : [{
                principal: viewer,
                own: true,
                number: 1,
                value: pointer,
                label: 0,
              }],
            },
          },
        };
      },
      call(_name, _args, seen) {
        calls.push(seen);
        return Promise.resolve(
          seen & 2
            ? { kind: "refused", class: "policy", reason: "private" }
            : { kind: "committed" },
        );
      },
      presenceSize: () => 8,
      present(_name, change, seen) {
        presenceLabels.push(seen);
        if (seen & 2) return;
        pointer = "value" in change ? change.value : undefined;
        frame.refresh();
      },
    });
    return { element, frame };
  }
  const state = {
    add,
    calls,
    presenceLabels,
    setTheme(value: Record<string, string>) {
      theme = value;
    },
    setLabel(value: number) {
      label = value;
    },
    max: api.MAX_GUEST_FRAMES,
    frames: [] as Awaited<ReturnType<typeof add>>[],
  };
  Object.assign(self, { state });
  return state;
}

declare global {
  interface Window {
    state: Awaited<ReturnType<typeof setup>>;
  }
}

/** Waits for the document and its first complete projection. */
async function open(page: Page, grants: GuestGrant[] = [], held = false) {
  const index = await page.evaluate(async (grants) => {
    const { frames, add } = self.state;
    const item = await add(grants);
    frames.push(item);
    return document.querySelectorAll("cf-iframe").length - 1;
  }, grants);
  const element = await page.locator("cf-iframe").nth(index).locator("iframe")
    .elementHandle();
  let frame = (await element!.contentFrame())!;
  if (held) {
    const guest = await frame.locator("iframe").elementHandle();
    frame = (await guest!.contentFrame())!;
  }
  await frame.waitForLoadState();
  await frame.evaluate(async () => {
    await self.fixture.ready;
  });
  return frame;
}

describe("T-CLIENT-16", { ignore: unitOnly }, () => {
  it("applies the first theme over the port after an unthemed mount", () =>
    exercise(async (page) => {
      const frame = await open(page);
      const read = () =>
        frame.evaluate(() => ({
          scheme: document.documentElement.getAttribute("data-color-scheme"),
          density: document.documentElement.getAttribute("data-density"),
          color: getComputedStyle(document.body).color,
        }));
      expect(await read()).toEqual({
        scheme: null,
        density: null,
        color: "rgb(52, 55, 60)",
      });
      await page.evaluate(() => {
        self.state.setTheme({
          colorScheme: "dark",
          density: "compact",
          "--cf-theme-color-text": "#123456",
        });
        self.state.frames[0].frame.refresh();
      });
      await frame.locator("html[data-density=compact]").waitFor({
        state: "attached",
      });
      expect(await read()).toEqual({
        scheme: "dark",
        density: "compact",
        color: "rgb(18, 52, 86)",
      });
    }));

  for (const held of [false, true]) {
    const where = held ? " in the server's holder document" : "";
    it(
      "inherits the host theme in a native control and a live opaque guest" +
        where,
      () =>
        exercise(async (page) => {
          await page.evaluate(async () => {
            const provider = document.createElement("cf-theme");
            const inner = document.createElement("cf-theme");
            const button = document.createElement("cf-button");
            provider.append(inner);
            inner.append(button);
            document.body.append(provider);
            if (
              !("setHostTheme" in provider) ||
              typeof provider.setHostTheme !== "function"
            ) throw new Error("Missing host hook");
            provider.setHostTheme({
              density: "compact",
              colorScheme: "dark",
              colors: { primary: "#345678" },
              tokens: {
                "--cf-theme-color-text": "#123456",
                "--cf-theme-color-background": "url(https://foreign.invalid/)",
                "--unrelated": "private",
              },
            });
            self.state.frames.push(await self.state.add([], undefined, inner));
          });
          const outer = page.locator("cf-iframe iframe");
          const guest = held ? outer.contentFrame().locator("iframe") : outer;
          const frame = await (await guest.elementHandle())!.contentFrame();
          // A frame hides the page behind it where its color scheme differs from
          // that of the document around it.
          const schemes = async () => [
            await outer.evaluate((frame) =>
              getComputedStyle(frame).colorScheme
            ),
            await guest.evaluate((frame) =>
              getComputedStyle(frame).colorScheme
            ),
          ];
          const read = () =>
            frame!.evaluate(async () => {
              const guest = await self.fixture.ready;
              const root = document.documentElement;
              return {
                scheme: root.dataset.colorScheme,
                density: root.dataset.density,
                color: getComputedStyle(document.body).color,
                text: guest.theme["--cf-theme-color-text"],
                primary: guest.theme["--cf-theme-color-primary"],
                spacing: guest.theme["--cf-theme-spacing-normal"],
                origin: self.origin,
                unrelated: guest.theme["--unrelated"] ?? null,
                external: JSON.stringify(guest.theme).includes(
                  "foreign.invalid",
                ),
              };
            });
          const native = await page.locator("cf-button").evaluate((button) => {
            const style = getComputedStyle(button);
            return [
              style.getPropertyValue("--cf-theme-color-text"),
              style.getPropertyValue("--cf-theme-spacing-normal"),
            ];
          });
          expect(native[0]).toBe("#123456");
          expect(native[1]).toBeTruthy();
          expect(await read()).toEqual({
            scheme: "dark",
            density: "compact",
            color: "rgb(18, 52, 86)",
            text: native[0],
            primary: "#345678",
            spacing: native[1],
            origin: "null",
            unrelated: null,
            external: false,
          });
          expect(await schemes()).toEqual(["dark", "dark"]);
          await page.evaluate(() => {
            const provider = document.querySelector("cf-theme")!;
            if (
              "setHostTheme" in provider &&
              typeof provider.setHostTheme === "function"
            ) {
              provider.setHostTheme({
                density: "spacious",
                colorScheme: "light",
                colors: { text: "#654321" },
              });
            }
          });
          await frame!.locator("html[data-density=spacious]").waitFor({
            state: "attached",
          });
          const updated = await read();
          expect(updated).toMatchObject({
            scheme: "light",
            text: "#654321",
            color: "rgb(101, 67, 33)",
          });
          expect(updated.spacing).not.toBe(native[1]);
          expect(await schemes()).toEqual(["light", "light"]);
          // The mount's own handle carries a scheme the element did not report.
          await page.evaluate(() => {
            const { element, frame } = self.state.frames.at(-1)!;
            element.style.colorScheme = "dark";
            frame.refresh();
          });
          if (held) {
            await guest.evaluate((frame) => {
              const root = frame.ownerDocument.documentElement;
              if (root.style.colorScheme === "dark") return;
              return new Promise<void>((resolve) => {
                new MutationObserver(() => resolve()).observe(root, {
                  attributeFilter: ["style"],
                });
              });
            });
          }
          expect(await schemes()).toEqual(["dark", "dark"]);
        }, held),
    );

    it(
      "isolates two opaque guests and blocks network and extra scripts" + where,
      () =>
        exercise(async (page, requests) => {
          const one = await open(page, [], held);
          const two = await open(
            page,
            ["pointer-lock", "gamepad", "autoplay"],
            held,
          );
          await two.evaluate(() => {
            self.name = "other";
          });
          await one.evaluate(() => self.fixture.broadcast("one"));
          await two.evaluate(() => self.fixture.broadcast("two"));
          expect(await one.evaluate(() => self.fixture.received)).toEqual([
            "one",
          ]);
          expect(await two.evaluate(() => self.fixture.received)).toEqual([
            "two",
          ]);
          const result = await one.evaluate(() => self.fixture.isolation());
          expect(result).toMatchObject({
            origin: "null",
            storage: true,
            cookie: true,
            dom: true,
            top: true,
            siblings: 0,
            indexed: true,
            named: true,
            worker: true,
            popup: true,
            fetched: false,
            status: 0,
            title: "",
          });
          // The holder's policy reports what it refuses beside the guest's own.
          const refused = held
            ? [...new Set(result!.violations)]
            : result!.violations;
          expect(refused.sort()).toEqual(
            held
              ? ["connect-src", "default-src", "frame-src", "script-src-elem"]
              : [
                "connect-src",
                "connect-src",
                "connect-src",
                "connect-src",
                "default-src",
                "frame-src",
                "script-src-elem",
                "script-src-elem",
              ],
          );
          expect(
            await page.locator("iframe").evaluateAll((frames) =>
              frames.map(
                (f) => [f.getAttribute("sandbox"), f.getAttribute("allow")],
              )
            ),
          ).toEqual([
            ["allow-scripts", null],
            ["allow-scripts allow-pointer-lock", "gamepad *; autoplay *"],
          ]);
          expect(
            await one.evaluate(async () => {
              const { assets } = await self.fixture.ready;
              const inline = document.images[0];
              const blob = new Image();
              blob.src = (await assets.url("pic.svg"))!;
              await Promise.all([inline.decode(), blob.decode()]);
              return [
                inline.src.startsWith("data:image/svg+xml;base64,"),
                inline.naturalWidth,
                blob.src.startsWith("blob:"),
                blob.naturalWidth,
                new TextDecoder().decode(await assets.bytes("pic.svg")),
              ];
            }),
          ).toEqual([true, 7, true, 7, picture]);
          expect(requests.sort()).toEqual(
            ["art/pic.svg", "guest.js", "index.html"].map((name) =>
              prefix + name
            ),
          );
        }, held),
    );
    it(
      "blocks guest navigation to the shell and to another origin" + where,
      () =>
        exercise(async (page, requests) => {
          const shell = new URL(page.url()).origin;
          const expected: string[] = [];
          const blocked: string[] = [];
          await serve((request) => {
            requests.push(request.url);
            return new Response(null, { status: 404 });
          }, async (other) => {
            for (const origin of [shell, other]) {
              for (const kind of ["location", "refresh", "anchor"] as const) {
                const guest = await open(page, [], held);
                const embedder = guest.parentFrame()!;
                if (held) await embedder.evaluate(recordBlocked);
                expect(await guest.evaluate(() => location.href)).toBe(
                  "about:srcdoc",
                );
                const url = origin + "/blocked/" + kind;
                // Chrome redacts the path of a cross-origin violation, and every
                // location is cross-origin to the holder's opaque origin.
                expected.push(origin === shell && !held ? url : origin);
                await guest.evaluate(
                  (attempt) => self.fixture.isolation(attempt),
                  { kind, url },
                );
                await embedder.waitForFunction(() => self.blocked.length);
                for (
                  const uri of await embedder.evaluate(() =>
                    self.blocked.splice(0)
                  )
                ) blocked.push(uri);
                await page.evaluate(() =>
                  self.state.frames.at(-1)!.frame.unmount()
                );
              }
            }
          });
          expect(requests.sort()).toEqual(
            ["art/pic.svg", "guest.js", "index.html"].map((name) =>
              prefix + name
            ),
          );
          expect(blocked).toEqual(expected);
        }, held),
    );

    describe("WebRTC" + where, () => {
      // No supported browser enforces the policy's `webrtc` directive yet, so
      // the constructors have to be missing wherever the guest's script runs.

      const withoutRtc = async (page: Page) => {
        const guest = await open(page, [], held);
        expect(await guest.evaluate(() => self.fixture.rtc())).toEqual([]);
        expect(await guest.evaluate(() => self.fixture.nestedRtc())).toEqual(
          [],
        );
        expect(await page.evaluate(() => "RTCPeerConnection" in self)).toBe(
          true,
        );
      };

      it("gives a guest and its nested frame no constructor in Chrome", () =>
        exercise(withoutRtc, held));

      it("gives a guest and its nested frame no constructor in WebKit", {
        ignore: !playwrightInstalled("webkit"),
      }, () => exercise(withoutRtc, held, webkit));
    });
  }

  it("ignores extra window messages and keeps the original port", () =>
    exercise(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      const guest = await open(page);
      await guest.evaluate(() => {
        // A reply on the spare port follows any SDK handshake on that port.
        self.addEventListener("message", (event) => {
          const [port] = event.ports;
          if (port) port.onmessage = () => port.postMessage("received");
        });
      });
      const reply = await page.evaluate(async () => {
        const target = self.state.frames[0].element.shadowRoot!
          .querySelector("iframe")!.contentWindow!;
        const { port1, port2 } = new MessageChannel();
        const first = new Promise<unknown>((resolve) => {
          port1.onmessage = ({ data }) => resolve(data);
        });
        target.postMessage({ kind: "guest-port" }, "*");
        target.postMessage({ kind: "guest-port" }, "*", [port2]);
        port1.postMessage("marker");
        const reply = await first;
        port1.close();
        return reply;
      });
      expect(reply).toBe("received");
      expect(
        await guest.evaluate(async () =>
          (await self.fixture.ready).verbs.save("a")
        ),
      ).toEqual({ kind: "committed" });
      expect(errors).toEqual([]);
    }));

  it("windows rows, joins labels and resets handles on remount", () =>
    exercise(async (page, requests) => {
      const one = await open(page);
      const initial = await one.evaluate(async () => {
        const guest = await self.fixture.ready;
        const rows = guest.inputs.items!;
        const row = guest.rowId(rows[1]);
        const moved = Promise.withResolvers<void>();
        const off = guest.onChange(() => moved.resolve());
        guest.window(rows, 1, 2);
        await moved.promise;
        off();
        const updated = Promise.withResolvers<void>();
        guest.onChange(() => updated.resolve());
        guest.presence.pointer.set(17);
        await updated.promise;
        return {
          row,
          same: row === guest.rowId(rows[0]),
          rows,
          id: guest.self.id,
          member: guest.participants[0].id,
          entry: guest.presence.pointer.entries[0],
          results: await Promise.all([
            guest.verbs.save("a"),
            guest.verbs.save("b"),
          ]),
          messages: self.fixture.messages,
        };
      });
      expect(initial.same).toBe(true);
      expect(initial.rows).toEqual([{ text: "1", owner: initial.id }, {
        text: "2",
        owner: initial.id,
      }]);
      expect(initial.member).toBe(initial.id);
      expect(initial.entry).toMatchObject({
        value: 17,
        principal: initial.id,
        own: true,
      });
      expect(initial.results).toEqual([{ kind: "committed" }, {
        kind: "busy",
      }]);
      expect(initial.messages[0]).toMatchObject({ kind: "init" });
      expect(JSON.stringify(initial.messages)).not.toMatch(/did:|private-row-/);
      await page.evaluate(() => self.state.setLabel(2));
      const two = await open(page);
      expect(
        await two.evaluate(async () => {
          const guest = await self.fixture.ready;
          guest.presence.pointer.set(29);
          // The verb reply follows the presence request on the same port.
          return await guest.verbs.save("a");
        }),
      ).toMatchObject({ kind: "refused", class: "policy" });
      expect(await page.evaluate(() => self.state.presenceLabels)).toEqual([
        1,
        2,
      ]);
      const detached = page.waitForEvent(
        "framedetached",
        (frame) => frame === one,
      );
      expect(
        await page.evaluate(() => {
          const { frames, calls, setLabel } = self.state;
          const [a, b] = frames;
          const labels = frames.map((f) => f.frame.label);
          a.frame.unmount();
          b.frame.unmount();
          setLabel(0);
          return {
            calls,
            labels,
            after: frames.map((f) => f.frame.label),
            removed: frames.every((f) =>
              !f.element.shadowRoot?.querySelector("iframe")
            ),
          };
        }),
      ).toEqual({
        calls: [1, 2],
        labels: [1, 2],
        after: [0, 0],
        removed: true,
      });
      await detached;
      const fresh = await open(page);
      const next = await fresh.evaluate(async () => {
        const guest = await self.fixture.ready;
        return [
          guest.self.id,
          guest.rowId(guest.inputs.items![1]),
          (await guest.verbs.save("a")).kind,
          guest.presence.pointer.entries.map((entry) => entry.value),
        ];
      });
      expect(next[0]).not.toBe(initial.id);
      expect(next[1]).not.toBe(initial.row);
      expect(next[2]).toBe("committed");
      expect(next[3]).toEqual([17]);
      expect(requests.length).toBe(3);
    }));

  it("pauses offscreen delivery and catches up with only the visible state", () =>
    exercise(async (page) => {
      const guest = await open(page);
      const hidden = await page.evaluate(async () => {
        const { frames, setLabel } = self.state;
        const { frame, element } = frames[0];
        const target = element.shadowRoot!.querySelector("iframe")!;
        const offscreen = Promise.withResolvers<void>();
        const observer = new IntersectionObserver(([entry]) => {
          if (!entry.isIntersecting) offscreen.resolve();
        });
        observer.observe(target);
        element.style.display = "none";
        await offscreen.promise;
        observer.disconnect();
        setLabel(2);
        frame.refresh();
        await new Promise(requestAnimationFrame);
        return frame.label;
      });
      expect(hidden).toBe(1);
      await guest.evaluate(async () => {
        const api = await self.fixture.ready;
        const caught = Promise.withResolvers<string>();
        api.onChange(() => caught.resolve(api.theme.mode));
        Object.assign(self, { caught: caught.promise });
      });
      await page.evaluate(() => {
        const { frames, setLabel } = self.state;
        setLabel(4);
        frames[0].element.style.display = "block";
      });
      expect(await guest.evaluate(() => Reflect.get(self, "caught"))).toBe("4");
      expect(await page.evaluate(() => self.state.frames[0].frame.label)).toBe(
        5,
      );
    }));

  it("rejects every mismatched file, unknown grants and excess mounts", () =>
    exercise(async (page) => {
      const errors = await page.evaluate(async () => {
        const { add, max } = self.state;
        const failures: string[] = [];
        async function reject(attempt: ReturnType<typeof add>) {
          try {
            await attempt;
          } catch (error) {
            failures.push((error as Error).message);
          }
        }
        const dialog = document.createElement("dialog");
        const content = document.createElement("section");
        dialog.append(content);
        document.body.append(dialog);
        await reject(add([], undefined, content));
        for (const path of ["index.html", "guest.js", "art/pic.svg"]) {
          await reject(add([], path));
        }
        for (
          const name of [
            "fullscreen",
            "camera",
            "microphone",
            "geolocation",
            "clipboard-read",
          ]
        ) await reject(add([name as GuestGrant]));
        if (
          document.querySelector("iframe") ||
          Array.from(document.querySelectorAll("cf-iframe")).some((e) =>
            e.shadowRoot?.querySelector("iframe")
          )
        ) throw new Error("Mounted invalid guest");
        const mounts = Array.from({ length: max }, () => add());
        await reject(add());
        const frames = await Promise.all(mounts);
        for (const { frame } of frames) frame.unmount();
        (await add()).frame.unmount();
        return failures;
      });
      expect(errors).toEqual([
        "Cannot mount a guest inside a `dialog`",
        ...Array(3).fill("Guest file does not match the plan"),
        ...Array(5).fill("Unknown guest grant"),
        "Guest frame limit reached",
      ]);
    }));
});
