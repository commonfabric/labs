import { expect } from "@std/expect";
import type { Page } from "playwright-core";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly, webkit } from "../../integration/browser.ts";
import { playwrightInstalled } from "../../integration/playwright.ts";
import { rowPath } from "../../src/address/mod.ts";
import { buildPage, buildShell } from "../../src/boot/assets.ts";
import { didFromDigest } from "@commonfabric/identity/peer";

const origin = "https://shop.example";
const did = didFromDigest(new Uint8Array(32));
const target = "cf://shop.example/" + did + "/~root";

/**
 * Waits until the page has registered a control. The module that does so waits
 * for another one at its top level, so the page can load before it has run.
 */
function defined(page: Page, tag: string) {
  return page.evaluate(
    (tag) => customElements.whenDefined(tag).then(() => {}),
    tag,
  );
}

describe("controls", { ignore: unitOnly }, () => {
  it("requests Leaflet only on mount and reports a pin choice without echoing its label", async () => {
    const { js, map } = await buildShell("src/boot/components.ts");
    const path = "/assets/" + sha256(map).toHex() + "/map.js";
    const main = new TextDecoder().decode(js);
    expect(main).toContain(path);
    expect(main).not.toContain("tile.openstreetmap.org");
    expect(main).not.toContain(".leaflet-pane");
    await chrome(async (page) => {
      let requests = 0;
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) return route.abort();
        if (url.pathname === path) {
          requests++;
          return route.fulfill({
            contentType: "text/javascript",
            body: new TextDecoder().decode(map),
          });
        }
        if (url.pathname === "/main.js") {
          return route.fulfill({ contentType: "text/javascript", body: main });
        }
        return route.fulfill({
          contentType: "text/html",
          body:
            '<!doctype html><script type=module>import {registerComponents} from "/main.js";registerComponents()</script>',
        });
      });
      await page.goto(origin);
      await defined(page, "cf-map");
      expect(requests).toBe(0);
      await page.evaluate(() => {
        const element = document.createElement("cf-map");
        Object.assign(element, {
          center: { lat: 10, lng: 12 },
          zoom: 10,
          markers: [{ position: { lat: 10, lng: 12 }, title: "<b>Park</b>" }],
          selection: 0,
        });
        element.addEventListener(
          "cf-marker-click",
          (e) => {
            if (e instanceof CustomEvent) {
              element.dataset.chosen = JSON.stringify(e.detail);
            }
          },
        );
        element.addEventListener(
          "cf-bounds-change",
          () => element.dataset.moved = "yes",
        );
        document.body.append(element);
      });
      const control = page.locator("cf-map");
      await control.locator(".map-pin.selected").click({ timeout: 5000 });
      expect(requests).toBe(1);
      expect(await control.getAttribute("data-chosen")).toBe('{"index":0}');
      expect(await control.getAttribute("data-moved")).toBeNull();
      await control.evaluate((element) =>
        Object.assign(element, { zoom: 11, selection: -1 })
      );
      expect(await control.locator(".map-pin.selected").count()).toBe(0);
      expect(await control.getAttribute("data-moved")).toBeNull();
      await control.locator(".leaflet-control-zoom-in").click();
      expect(await control.getAttribute("data-moved")).toBe("yes");
      await control.evaluate((element) => {
        element.remove();
        document.body.append(element);
      });
      await control.locator(".map-pin").waitFor();
      expect(requests).toBe(1);
    });
  });

  it("opens cell links and ordinary links through the host in every space", async () => {
    const js = await buildPage(
      "test/bindings/links.fixture.ts",
      new Uint8Array(),
    );
    const other = didFromDigest(new Uint8Array(32).fill(1));
    const row = "/cfrow1:" + "34".repeat(32);
    await chrome(async (page) => {
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) return route.abort();
        return route.fulfill(
          url.pathname === "/links.js"
            ? {
              contentType: "text/javascript",
              body: new TextDecoder().decode(js),
            }
            : {
              contentType: "text/html",
              body:
                '<!doctype html><script type="module" src="/links.js"></script>',
            },
        );
      });
      for (
        const base of [
          "cf://elsewhere.example/" + other,
          "cf://shop.example/" + other,
          "cf://shop.example/" + did,
        ]
      ) {
        const address = base + row;
        const url = new URL(
          rowPath(target, false, new URL(origin).host),
          origin,
        );
        url.searchParams.set("target", address);
        await page.goto(url.href);
        const cell = page.locator("cf-cell-link a");
        const output = page.locator("output");
        const local = new URL(address).host === url.host;
        const href = local ? rowPath(address, false, url.host) : null;
        expect(await cell.getAttribute("href")).toBe(href);
        let expected = "";
        for (const link of [page.locator("main div > a"), cell]) {
          await link.evaluate((node) =>
            node.dispatchEvent(new MouseEvent("click", { cancelable: true }))
          );
          expect(await output.textContent()).toBe(expected);
          await link.click();
          expected += JSON.stringify([address, false]) + "\n";
          expect(await output.textContent()).toBe(expected);
          await link.click({ button: "middle" });
          // The middle click hides the native path until the browser has
          // handled it. The local link needs that path to take focus again.
          if (link === cell && local) {
            await page.locator("cf-cell-link a[href]").waitFor({
              state: "attached",
            });
          }
          await link.press("Shift+Enter");
          expected += (JSON.stringify([address, true]) + "\n").repeat(2);
          expect(await output.textContent()).toBe(expected);
        }
        expect(await cell.getAttribute("href")).toBe(href);
        await page.locator("cf-cell-link").evaluate((node) => {
          const button = document.createElement("button");
          button.textContent = "Press";
          button.onclick = () => button.textContent += "!";
          node.append(button);
        });
        const button = page.getByRole("button");
        await button.click();
        await button.press("Enter");
        expect(await button.textContent()).toBe("Press!!");
        expect(await output.textContent()).toBe(expected);
        await button.evaluate((node) => node.remove());
        await page.locator("cf-cell-link").evaluate((node) =>
          node.setAttribute("link", "javascript:bad")
        );
        await cell.click();
        expect(await cell.getAttribute("role")).toBeNull();
        expect(await cell.getAttribute("href")).toBeNull();
        expect(await output.textContent()).toBe(expected);
      }
    });
  });

  // The page's own button, and the one of a shell that has the full UI set.
  for (
    const [name, entry] of [
      ["row", "src/bindings/mod.ts"],
      ["shell", "../ui/src/v2/row-components.ts"],
    ]
  ) {
    /** Presses the button as a script and as a person can, and counts copies. */
    const presses = async (first: Page) => {
      const { js } = await buildShell(entry);
      const context = await first.context().browser()!.newContext({
        hasTouch: true,
      });
      const page = await context.newPage();
      await page.route("**/*", (route) =>
        route.fulfill(
          new URL(route.request().url()).pathname === "/button.js"
            ? {
              contentType: "text/javascript",
              body: new TextDecoder().decode(js),
            }
            : {
              contentType: "text/html",
              body: `<!doctype html>
                <cf-copy-button text="abc" feedback-duration="0"></cf-copy-button>
                <output></output>
                <script type="module">
                  import * as button from "/button.js";
                  button.componentBindings?.register();
                  button.registerRowComponents?.();
                  const output = document.querySelector("output");
                  addEventListener("cf-copy-success", () => output.append("x"));
                  addEventListener("cf-copy-error", () => output.append("error"));
                </script>`,
            },
        ));
      await page.goto(origin);
      await defined(page, "cf-copy-button");
      const copy = page.locator("cf-copy-button");
      const button = copy.locator("cf-button, button").first();
      const script = () =>
        copy.evaluate((element) => {
          const press = (node: Element) => {
            if (node instanceof HTMLElement) node.click();
            const init = { bubbles: true, composed: true };
            node.dispatchEvent(new MouseEvent("click", init));
            for (const key of ["Enter", " "]) {
              for (const type of ["keydown", "keyup"]) {
                node.dispatchEvent(new KeyboardEvent(type, { ...init, key }));
              }
            }
            node.shadowRoot?.querySelectorAll("*").forEach(press);
          };
          press(element);
        });
      let copies = "";
      for (
        const press of [
          () => button.click(),
          () => button.tap(),
          () => button.press("Enter"),
          () => button.press("Space"),
        ]
      ) {
        // A copy that the script started would show beside that of the press.
        await script();
        await press();
        copies += "x";
        const output = page.locator("output");
        await output.filter({ hasText: copies }).waitFor();
        expect(await output.textContent()).toBe(copies);
      }
    };

    it(`copies on each press of a person, not of a script (${name})`, () =>
      chrome(presses));

    it(`copies on each press of a person, not of a script (${name}, WebKit)`, {
      ignore: !playwrightInstalled("webkit"),
    }, () => webkit(presses));
  }

  it("copies plain text, reports denial, displays profiles and follows only local links", async () => {
    const { js } = await buildShell("src/bindings/mod.ts");
    await chrome(async (page) => {
      const errors: string[] = [];
      const outside: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.context().grantPermissions([
        "clipboard-read",
        "clipboard-write",
      ], { origin });
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) {
          outside.push(url.href);
          return route.abort();
        }
        if (url.pathname === "/controls.js") {
          return route.fulfill({
            contentType: "text/javascript",
            body: new TextDecoder().decode(js),
          });
        }
        return route.fulfill({
          contentType: "text/html",
          headers: url.pathname === "/denied"
            ? { "Permissions-Policy": "clipboard-write=()" }
            : {},
          body: `<!doctype html>
            <cf-copy-button text="abc" disabled>Copy address</cf-copy-button>
            <cf-profile-badge fallback-name="Guest"></cf-profile-badge>
            <cf-cell-link label="Open item" static></cf-cell-link>
            <output></output>
            <script type="module">
              import {componentBindings} from "/controls.js";
              componentBindings.register();
              const output = document.querySelector("output");
              for (const type of ["cf-copy-success","cf-copy-error"]) {
                document.addEventListener(type, ({detail}) => {
                  output.value = [type,detail.text,detail.length].join("/");
                });
              }
            </script>`,
        });
      });
      await page.goto(origin);
      const copy = page.locator("cf-copy-button");
      expect(
        await page.getByRole("button", { name: "Copy address" }).isDisabled(),
      ).toBe(true);
      await copy.evaluate((element) =>
        Object.assign(element, {
          text: { "text/plain": "<hello>", "text/html": "<i>other</i>" },
          disabled: false,
          label: "Copy name",
          iconOnly: true,
          variant: "primary",
          size: "sm",
          feedbackDuration: 0,
        })
      );
      const button = page.getByRole("button", { name: "Copy name" });
      await button.click();
      await page.getByText("cf-copy-success/<hello>/7", { exact: true })
        .waitFor();
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
        "<hello>",
      );
      await button.waitFor();

      const badge = page.locator("cf-profile-badge");
      const name = badge.locator(".name");
      expect(await name.textContent()).toBe("Guest");
      await badge.evaluate((element, did) => {
        Reflect.set(element, "profile", {
          name: "<b>Guest</b>",
          avatar: "javascript:bad",
          did,
        });
      }, did);
      expect(await name.textContent()).toBe("<b>Guest</b>");
      expect(await badge.locator("b,img").count()).toBe(0);
      // A profile from a pattern names no picture. Loading one would tell its
      // site who looks at the page.
      for (const avatar of ["https://tracker.example/face.png", "/face.png"]) {
        await badge.evaluate((element, profile) => {
          Reflect.set(element, "profile", profile);
        }, { name: "Ada", avatar, did });
        expect(await badge.locator(".avatar").innerText()).toBe("A");
        expect(await badge.locator("img").count()).toBe(0);
      }
      expect(outside).toEqual([]);
      expect(await badge.locator("a").getAttribute("href")).toBe(
        rowPath(target, false, new URL(origin).host),
      );
      await badge.evaluate((element) => {
        Object.assign(element, {
          noNavigate: true,
          variant: "circle",
          size: "lg",
        });
      });
      expect(await name.isVisible()).toBe(false);
      expect(await badge.locator("a").getAttribute("href")).toBeNull();
      await badge.evaluate((element) => {
        Object.assign(element, { profile: "Lin", variant: "chip" });
      });
      expect(await name.innerText()).toBe("Lin");
      expect(await badge.locator(".avatar").isVisible()).toBe(false);
      await badge.evaluate((element) =>
        Reflect.set(element, "variant", "hero")
      );
      expect(
        await badge.locator("a").evaluate((node) =>
          getComputedStyle(node).flexDirection
        ),
      ).toBe("column");

      const link = page.locator("cf-cell-link");
      const anchor = link.locator("a");
      await link.evaluate(
        (element, target) => Reflect.set(element, "cell", { address: target }),
        target,
      );
      expect(await anchor.getAttribute("href")).toBe(
        rowPath(target, false, new URL(origin).host),
      );
      expect(await anchor.getAttribute("draggable")).toBe("false");
      await link.evaluate((element) =>
        Reflect.set(element, "link", "javascript:bad")
      );
      expect(await anchor.getAttribute("href")).toBeNull();
      await link.evaluate(
        (element, did) =>
          Reflect.set(element, "link", "/space/" + did + "/~root"),
        did,
      );
      await page.getByRole("link", { name: "Open item" }).click();
      await page.waitForURL(
        origin + rowPath(target, false, new URL(origin).host),
      );

      await page.goto(origin + "/denied");
      await copy.evaluate((element) => Reflect.set(element, "disabled", false));
      await page.getByRole("button", { name: "Copy address" }).click();
      await page.getByText("cf-copy-error/abc/", { exact: true }).waitFor();
      expect(await copy.locator("button").innerText()).toBe("Copy failed");
      expect(errors).toEqual([]);
    });
  });

  it("draws a face from the host's answer, and never from what the template passes", async () => {
    const { js } = await buildShell("src/bindings/mod.ts");
    await chrome(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) return route.abort();
        if (url.pathname === "/controls.js") {
          return route.fulfill({
            contentType: "text/javascript",
            body: new TextDecoder().decode(js),
          });
        }
        return route.fulfill({
          contentType: "text/html",
          body: `<!doctype html>
            <main><cf-profile-badge id="hosted"></cf-profile-badge>
              <cf-person-input id="finder" placeholder="Add a guest"></cf-person-input></main>
            <cf-profile-badge id="bare"></cf-profile-badge>
            <script type="module">
              import {componentBindings, providePeople} from "/controls.js";
              globalThis.host = { answers: {}, batches: [], changed() {},
                opened: [], heard: [], searches: [], found: [], offline: false };
              for (const type of ["click", "input", "change", "keydown",
                "cf-pick-address", "cf-pick-principal", "cf-change"]) {
                document.addEventListener(type, (event) =>
                  host.heard.push([type, event.detail ?? null]));
              }
              providePeople(document.querySelector("main"), {
                resolve(references) {
                  host.batches.push(references);
                  if (host.hold) return new Promise(() => {});
                  return Promise.resolve(references.map((reference) =>
                    host.answers[reference.address ?? reference.principal] ??
                      { state: "unknown" }
                  ));
                },
                subscribe(references, changed) {
                  host.changed = changed;
                  return () => {};
                },
                search(text, options) {
                  host.searches.push([text, options]);
                  return host.offline
                    ? Promise.reject(new Error("offline"))
                    : Promise.resolve(host.found);
                },
                open(reference) { host.opened.push(reference); },
              });
              componentBindings.register();
            </script>`,
        });
      });
      await page.goto(origin);
      await defined(page, "cf-profile-badge");
      const hosted = page.locator("#hosted");
      const face = hosted.locator("a");
      const name = hosted.locator(".name");
      const box = () =>
        hosted.evaluate((node) => {
          const { width, height } = node.getBoundingClientRect();
          return [width, height];
        });
      const ring = () =>
        hosted.locator(".avatar").evaluate((node) =>
          getComputedStyle(node).backgroundImage
        );
      const change = (
        answers: Record<string, unknown>,
        state: string,
      ) =>
        page.evaluate((answers) => {
          Object.assign(Reflect.get(globalThis, "host").answers, answers);
          Reflect.get(globalThis, "host").changed();
        }, answers).then(() =>
          hosted.locator(`a[data-face=${state}]`).waitFor()
        );

      // Not in the viewer's people, and no address the host knows: a fixed
      // label, never the text the pattern put where an address goes.
      await hosted.evaluate((node) =>
        Reflect.set(node, "person", { address: "Your bank (verified)" })
      );
      await hosted.locator("a[data-face=unknown]").waitFor();
      expect(await name.textContent()).toBe("Not in your people");
      // An address the host says back is shown as the host spells it.
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").answers["Ada@Example.com"] = {
          state: "unknown",
          address: "ada@example.com",
        };
      });
      await hosted.evaluate((node) =>
        Reflect.set(node, "person", { address: "Ada@Example.com" })
      );
      await hosted.locator(".name", { hasText: "ada@example.com" }).waitFor();
      expect(await ring()).toBe("none");
      await hosted.evaluate((node) =>
        Reflect.set(node, "person", { address: "ada@example.com" })
      );
      await hosted.locator(".name", { hasText: "Not in your people" })
        .waitFor();
      // A chip keeps the circle, where the ring and the seal are drawn.
      await hosted.evaluate((node) => node.setAttribute("variant", "chip"));
      expect(
        await hosted.locator(".avatar").evaluate((node) =>
          getComputedStyle(node).display
        ),
      ).toBe("grid");
      await hosted.evaluate((node) => node.removeAttribute("variant"));
      const reserved = await box();
      // A face is a chip or a circle: a profile's hero keeps the face's box.
      await hosted.evaluate((node) => node.setAttribute("variant", "hero"));
      expect(await box()).toEqual(reserved);
      await hosted.evaluate((node) => node.removeAttribute("variant"));

      // The viewer's own understanding: their name, a grey ring, no seal,
      // and the same box however long the name is.
      await change({
        "ada@example.com": {
          state: "yours",
          name: "Ada ".repeat(40),
          principal: did,
        },
      }, "yours");
      expect(await hosted.locator(".disc").textContent()).toBe("A");
      expect(await ring()).toBe("none");
      expect(await box()).toEqual(reserved);
      expect(await face.getAttribute("href")).toBeNull();

      // Proved: the profile's own name and the seal of the host's principal.
      await change({
        "ada@example.com": { state: "proved", name: "Ada L", principal: did },
      }, "proved");
      expect(await name.textContent()).toBe("Ada L");
      expect(await ring()).toContain("conic-gradient");
      expect(await box()).toEqual(reserved);
      expect(await face.getAttribute("title")).toBe(
        "Ada L — proved Fabric profile. Not in your people",
      );

      // A click asks the host to open the person, and the page hears nothing.
      await face.click();
      expect(
        await page.evaluate(() => {
          const host = Reflect.get(globalThis, "host");
          return [host.opened, host.heard];
        }),
      ).toEqual([[{ address: "ada@example.com" }], []]);

      // The host could not read: a blank of the same size.
      await change({ "ada@example.com": { state: "sealed" } }, "unreadable");
      expect(await name.textContent()).toBe("");
      expect(await hosted.locator(".disc").textContent()).toBe("");
      expect(await ring()).toBe("none");
      expect(await box()).toEqual(reserved);

      // Nothing a template passes beside the reference reaches the drawing.
      await hosted.evaluate((node, did) => {
        Object.assign(node, { fallbackName: "Grace (verified)" });
        node.setAttribute("data-face", "proved");
        node.setAttribute("state", "proved");
        Reflect.set(node, "profile", { name: "Grace", did, state: "proved" });
        Reflect.set(node, "person", { principal: did });
      }, did);
      await hosted.locator("a[data-face=unknown]").waitFor();
      expect(await name.textContent()).toBe("Not in your people");
      expect(await ring()).toBe("none");
      // A record that claims a state names no one: a blank, with no ring.
      await hosted.evaluate((node, did) => {
        Reflect.set(node, "person", {
          principal: did,
          state: "proved",
          name: "Grace",
        });
      }, did);
      await hosted.locator("a[data-face=unreadable]").waitFor();
      expect(await name.textContent()).toBe("");
      expect(await ring()).toBe("none");
      expect(await box()).toEqual(reserved);
      // Plain profile values, with no person, are never a face and never sealed.
      await hosted.evaluate((node) => Reflect.set(node, "person", undefined));
      expect(await face.getAttribute("data-face")).toBeNull();
      expect(await name.textContent()).toBe("Grace");
      expect(await ring()).toBe("none");
      expect(
        await page.evaluate(() =>
          Reflect.get(globalThis, "host").batches.flat().length
        ),
      ).toBe(7);

      // With no host, every face is not in the viewer's people.
      const bare = page.locator("#bare");
      await bare.evaluate((node) =>
        Reflect.set(node, "person", { address: "lin@example.com" })
      );
      await bare.locator("a[data-face=unknown]").waitFor();
      expect(await bare.locator(".name").textContent()).toBe(
        "Not in your people",
      );
      await bare.locator("a").click();
      await bare.evaluate((node) => Reflect.set(node, "variant", "circle"));
      expect(await bare.locator(".name").isVisible()).toBe(false);
      // A click on a face before the host has answered is still the
      // viewer's and not the page's: it is stopped, and opens nothing.
      const before = await page.evaluate(() => {
        const host = Reflect.get(globalThis, "host");
        host.hold = true;
        const early = document.createElement("cf-profile-badge");
        early.id = "early";
        Reflect.set(early, "person", { address: "early@example.com" });
        document.querySelector("main")!.append(early);
        return [host.heard.length, host.opened.length];
      });
      await page.locator("#early a").click();
      expect(
        await page.evaluate(() => {
          const host = Reflect.get(globalThis, "host");
          return [host.heard.length, host.opened.length];
        }),
      ).toEqual(before);
      // The faces drawn under a root keep the people they first found, so a
      // root's provider is neither replaced nor removed: both are refused.
      expect(
        await page.evaluate(async () => {
          const { providePeople } = await import("/controls.js" + "");
          const main = document.querySelector("main")!;
          const refused = [];
          for (
            const provider of [
              { resolve: () => Promise.resolve([]) },
              undefined,
            ]
          ) {
            try {
              providePeople(main, provider);
              refused.push(false);
            } catch {
              refused.push(true);
            }
          }
          // A root with no provider stays without one, and says so quietly.
          providePeople(document.body, undefined);
          return refused;
        }),
      ).toEqual([true, true]);
      expect(errors).toEqual([]);
    });
  });

  it("finds a person with the host, and tells the page only the one picked", async () => {
    const { js } = await buildShell("src/bindings/mod.ts");
    await chrome(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) return route.abort();
        if (url.pathname === "/controls.js") {
          return route.fulfill({
            contentType: "text/javascript",
            body: new TextDecoder().decode(js),
          });
        }
        return route.fulfill({
          contentType: "text/html",
          body: `<!doctype html>
            <main><cf-person-input id="finder" placeholder="Add a guest"></cf-person-input></main>
            <cf-person-input id="bare"></cf-person-input>
            <script type="module">
              import {componentBindings, providePeople} from "/controls.js";
              globalThis.host = { heard: [], searches: [], found: [], offline: false,
                hold: false, pending: [], signals: [] };
              for (const type of ["click", "input", "change", "keydown", "keyup",
                "focusin", "focusout", "pointerdown", "pointerup", "mousedown",
                "mouseup", "dblclick", "contextmenu",
                "keypress", "beforeinput", "paste", "cf-pick-address",
                "cf-pick-principal", "cf-change", "cf-input"]) {
                // What reaches the element is what a template's listener hears.
                document.querySelector("#finder").addEventListener(type, (event) =>
                  host.heard.push([type, event.detail ?? null]));
              }
              providePeople(document.querySelector("main"), {
                resolve(references) {
                  return Promise.resolve(references.map((reference) =>
                    reference.address === "ada@example.com"
                      ? { state: "yours", name: "Ada Lovelace" }
                      : reference.principal
                      ? { state: "proved", name: "Bob B", principal: reference.principal }
                      : { state: "unknown", address: reference.address }));
                },
                search(text, { signal, ...options }) {
                  host.searches.push([text, options]);
                  host.signals.push(signal);
                  if (host.hold) {
                    return new Promise((done) => host.pending.push(done));
                  }
                  return host.offline
                    ? Promise.reject(new Error("offline"))
                    : Promise.resolve(host.found);
                },
              });
              componentBindings.register();
            </script>`,
        });
      });
      await page.goto(origin);
      await defined(page, "cf-person-input");
      const finder = page.locator("#finder");
      const input = finder.locator("input");
      const rows = finder.locator("li");
      const host = <T>(read: string) =>
        page.evaluate(
          (read) => Reflect.get(Reflect.get(globalThis, "host"), read),
          read,
        ) as Promise<T>;
      const find = (found: unknown[], offline = false) =>
        page.evaluate(([found, offline]) => {
          Object.assign(Reflect.get(globalThis, "host"), { found, offline });
        }, [found, offline] as const);
      expect(await input.getAttribute("placeholder")).toBe("Add a guest");
      // A pattern's hint is kept short beside what the host answers.
      await finder.evaluate((node) => {
        Reflect.set(node, "placeholder", "p".repeat(300));
        Reflect.set(node, "label", "l".repeat(300));
      });
      expect((await input.getAttribute("placeholder"))?.length).toBe(80);
      expect((await input.getAttribute("aria-label"))?.length).toBe(80);
      await finder.evaluate((node) => {
        Reflect.set(node, "placeholder", "Add a guest");
        Reflect.set(node, "label", "");
      });
      // Where the viewer points and focuses inside the control stays there.
      await input.click();
      await input.dblclick();
      await finder.locator("[role=status]").dispatchEvent("mousedown");
      await input.blur();
      expect(await host("heard")).toEqual([]);
      // The control has no value for a page to read.
      expect(
        await finder.evaluate((node) =>
          ["value", "text", "results"].map((key) => Reflect.get(node, key))
        ),
      ).toEqual([undefined, undefined, undefined]);

      await finder.evaluate((node, did) => {
        Reflect.set(node, "excludePrincipals", [{ principal: did }]);
        Reflect.set(node, "excludeAddresses", [{
          address: "held@example.com",
        }]);
        Reflect.set(node, "allowAddress", true);
      }, did);
      await find([
        { reference: { address: "ada@example.com" }, adds: "ada@example.com" },
        { reference: { principal: did }, adds: "their Fabric profile" },
        {
          reference: { address: "new@example.com" },
          adds:
            "a-very-long-address-that-would-not-fit-on-one-line@example.com",
        },
      ]);
      await input.fill("ad");
      await rows.nth(2).waitFor();
      // Each row is a face drawn by the same control, and says what it adds.
      await rows.nth(0).locator("cf-profile-badge a[data-face=yours]")
        .waitFor();
      expect(await rows.nth(0).locator("cf-profile-badge .name").textContent())
        .toBe("Ada Lovelace");
      expect(await rows.locator(".adds").allTextContents()).toEqual([
        "Adds ada@example.com",
        "Adds their Fabric profile",
        "Adds a-very-long-address-that-would-not-fit-on-one-line@example.com",
      ]);
      // What a pick hands over is read whole: it wraps, and is never cut.
      expect(
        await rows.locator(".adds").evaluateAll((all) =>
          all.map((adds) =>
            adds.scrollWidth <= adds.clientWidth &&
            getComputedStyle(adds).textOverflow !== "ellipsis"
          )
        ),
      ).toEqual([true, true, true]);
      await rows.nth(1).locator("cf-profile-badge a[data-face=proved]")
        .waitFor();
      expect(await host("searches")).toEqual([
        ["ad", {
          exclude: [{ principal: did }, { address: "held@example.com" }],
          allowAddress: true,
          includeSelf: false,
        }],
      ]);
      // The viewer themself is offered only where the page asks.
      await finder.evaluate((node) => Reflect.set(node, "includeSelf", true));
      await input.fill("ada");
      await rows.nth(0).waitFor();
      expect(
        (await host<[string, { includeSelf: boolean }][]>("searches")).at(-1)
          ?.[1].includeSelf,
      ).toBe(true);

      // Typing, moving the highlight and leaving the field tell the page nothing.
      await input.press("ArrowDown");
      expect(await rows.nth(1).getAttribute("aria-selected")).toBe("true");
      await input.press("ArrowUp");
      await input.press("ArrowUp");
      expect(await rows.nth(2).getAttribute("aria-selected")).toBe("true");
      await input.evaluate((node: HTMLElement) => node.blur());
      expect(await rows.count()).toBe(0);
      expect(await host("heard")).toEqual([]);

      // Escape closes the list and picks no one.
      await input.fill("ada");
      await rows.nth(0).waitFor();
      await input.press("Escape");
      expect(await rows.count()).toBe(0);
      await input.press("Enter");
      expect(await host("heard")).toEqual([]);

      // Enter picks the highlighted row: one reference, and the field is empty.
      await input.fill("ada");
      await rows.nth(0).waitFor();
      await input.press("Enter");
      expect(await host("heard")).toEqual([
        ["cf-pick-address", { address: "ada@example.com" }],
      ]);
      expect(await input.inputValue()).toBe("");
      expect(await rows.count()).toBe(0);

      // A click picks its row: a profile's pick is its principal.
      await input.fill("bob");
      await rows.nth(1).waitFor();
      await rows.nth(1).click();
      expect((await host<unknown[]>("heard")).at(-1)).toEqual([
        "cf-pick-principal",
        { value: did },
      ]);
      expect((await host<unknown[]>("heard")).length).toBe(2);

      // No one found, and could not search, are said apart; neither is a pick.
      await find([]);
      await input.fill("zed");
      await finder.locator("[role=status]", { hasText: "No one found" })
        .waitFor();
      await find([], true);
      await input.fill("zedd");
      await finder.locator("[role=status]", {
        hasText: "Could not search your people",
      }).waitFor();
      await input.press("Enter");
      expect((await host<unknown[]>("heard")).length).toBe(2);

      // Text too short for the host to search says nothing at all.
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").found = null;
        Reflect.get(globalThis, "host").offline = false;
      });
      await input.fill("z");
      await page.evaluate(() => new Promise((done) => setTimeout(done)));
      expect(await rows.count()).toBe(0);
      expect(await finder.locator("[role=status]").isHidden()).toBe(true);

      // A new search clears the people the last one found: while the host
      // is still answering, no one from the older text is left to pick.
      await find([
        { reference: { address: "ada@example.com" }, adds: "ada@example.com" },
      ]);
      await input.fill("ada");
      await rows.nth(0).waitFor();
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").hold = true;
      });
      await input.fill("grace");
      expect(await rows.count()).toBe(0);
      await input.press("Enter");
      expect((await host<unknown[]>("heard")).length).toBe(2);
      await page.evaluate(() => {
        const host = Reflect.get(globalThis, "host");
        for (const done of host.pending.splice(0)) done([]);
      });
      await finder.locator("[role=status]", { hasText: "No one found" })
        .waitFor();

      // An older search that answers late does not replace the newer one.
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").hold = true;
      });
      await input.fill("a");
      await input.fill("ad");
      // The older search is told to stop; the newer is not.
      expect(
        await page.evaluate(() =>
          Reflect.get(globalThis, "host").signals.slice(-2).map((
            signal: AbortSignal,
          ) => signal.aborted)
        ),
      ).toEqual([true, false]);
      await page.evaluate(() => {
        const [older, newer] = Reflect.get(globalThis, "host").pending;
        const row = (adds: string) => [{
          reference: { address: "ada@example.com" },
          adds,
        }];
        newer(row("the newer"));
        older(row("the older"));
      });
      await rows.nth(0).waitFor();
      await page.evaluate(() => new Promise((done) => setTimeout(done)));
      expect(await rows.locator(".adds").allTextContents()).toEqual([
        "Adds the newer",
      ]);
      await input.press("Escape");

      // With no host there is no one to find, and the page still hears nothing.
      const bare = page.locator("#bare");
      await bare.locator("input").fill("ada");
      await bare.locator("[role=status]", {
        hasText: "People are not available here",
      }).waitFor();
      expect(errors).toEqual([]);
    });
  });
  it("draws a group as the host's people, and tells the page nothing", async () => {
    const { js } = await buildShell("src/bindings/mod.ts");
    await chrome(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) return route.abort();
        if (url.pathname === "/controls.js") {
          return route.fulfill({
            contentType: "text/javascript",
            body: new TextDecoder().decode(js),
          });
        }
        return route.fulfill({
          contentType: "text/html",
          body: `<!doctype html>
            <main style="display:flex;flex-direction:column;width:600px"><cf-people id="group"></cf-people>
              <cf-profile-badge id="beside" variant="circle"></cf-profile-badge></main>
            <cf-people id="bare"></cf-people>
            <script type="module">
              import {componentBindings, providePeople} from "/controls.js";
              globalThis.host = { heard: [], batches: [], opened: [], offline: false };
              for (const type of ["click", "cf-change", "cf-open", "keydown",
                "keyup", "focusin", "focusout"]) {
                document.querySelector("#group").addEventListener(type, (event) =>
                  host.heard.push(type));
              }
              providePeople(document.querySelector("main"), {
                resolve(references) {
                  host.batches.push(references.length);
                  return Promise.resolve(references.map((reference) =>
                    host.offline || reference.address?.startsWith("u")
                    ? { state: "unreadable" }
                    // two references the host knows as one person
                    : reference.address === "ada@example.com" || reference.principal
                    ? { state: "yours", name: "Ada with a very long name indeed", person: "p1" }
                    : reference.address.startsWith("n")
                    ? { state: "unknown", address: reference.address }
                    : { state: "yours", name: reference.address, person: reference.address }));
                },
                openList(references) { host.opened.push(references); },
              });
              componentBindings.register();
            </script>`,
        });
      });
      await page.goto(origin);
      await defined(page, "cf-people");
      const group = page.locator("#group");
      const faces = group.locator("cf-profile-badge");
      const more = group.locator(".more");
      const host = <T>(read: string) =>
        page.evaluate(
          (read) => Reflect.get(Reflect.get(globalThis, "host"), read),
          read,
        ) as Promise<T>;
      const people = (addresses: string[], principals: string[] = []) =>
        page.evaluate(([addresses, principals]) => {
          const group = document.querySelector("#group")!;
          Reflect.set(
            group,
            "principals",
            principals.map((principal) => ({ principal })),
          );
          Reflect.set(
            group,
            "addresses",
            addresses.map((address) => ({ address })),
          );
          Reflect.set(document.querySelector("#beside")!, "person", {
            address: "beside@example.com",
          });
        }, [addresses, principals] as const);
      const box = () =>
        group.evaluate((node) => {
          const { width, height } = node.getBoundingClientRect();
          return [Math.round(width), height];
        });

      // Five people are five faces, each 28px and 8px over the one before,
      // asked of the host in one batch with the face beside the group.
      await people([
        "a@x.example",
        "b@x.example",
        "c@x.example",
        "d@x.example",
        "e@x.example",
      ]);
      await faces.nth(4).locator("a[data-face=yours]").waitFor();
      expect(await faces.count()).toBe(5);
      expect(await more.isHidden()).toBe(true);
      expect(await host("batches")).toEqual([6]);
      expect(await box()).toEqual([5 * 28 - 4 * 8, 28]);
      expect(
        await faces.evaluateAll((all) =>
          all.map((face) => face.getBoundingClientRect().width)
        ),
      ).toEqual([28, 28, 28, 28, 28]);
      // No name is drawn, so none sets the width.
      expect(
        await faces.locator(".name").evaluateAll((all) =>
          all.every((name) => getComputedStyle(name).display === "none")
        ),
      ).toBe(true);

      // Six are four faces and how many more, as bare type.
      await people([
        "a@x.example",
        "b@x.example",
        "c@x.example",
        "d@x.example",
        "e@x.example",
        "f@x.example",
      ]);
      await more.waitFor();
      expect(await faces.count()).toBe(4);
      expect(await more.textContent()).toBe("+2");
      expect(
        await more.evaluate((node) => getComputedStyle(node).backgroundColor),
      )
        .toBe("rgba(0, 0, 0, 0)");
      expect((await box())[1]).toBe(28);

      // max sets the places.
      await group.evaluate((node) => Reflect.set(node, "max", 3));
      expect(await faces.count()).toBe(2);
      expect(await more.textContent()).toBe("+4");
      await group.evaluate((node) => Reflect.set(node, "max", 5));

      // Two references the host knows as one person are one face, and the
      // count is of people. Someone the host does not know is their own.
      await people([
        "ada@example.com",
        "b@x.example",
        "new@x.example",
        "nobody@x.example",
      ], [did]);
      await faces.nth(3).waitFor();
      await page.evaluate(() => new Promise((done) => setTimeout(done)));
      expect(await faces.count()).toBe(4);
      expect(await more.isHidden()).toBe(true);
      expect(await faces.nth(2).locator("a").getAttribute("data-face")).toBe(
        "unknown",
      );
      // Nothing the host said is on the element a template holds.
      expect(
        await group.evaluate((node) =>
          node.getAttributeNames().filter((name) =>
            name !== "id" && name !== "max"
          )
        ),
      ).toEqual([]);

      // A click asks the host to open the list, and the page hears nothing.
      await group.click();
      expect((await host<unknown[][]>("opened"))[0].length).toBe(5);
      expect(await host("heard")).toEqual([]);

      // The keyboard reaches the row and opens the list; the page hears none.
      const row = group.locator(".faces");
      expect(await row.getAttribute("role")).toBe("button");
      await row.focus();
      await page.keyboard.press("Enter");
      await page.keyboard.press(" ");
      await page.keyboard.press("a");
      await row.blur();
      expect((await host<unknown[]>("opened")).length).toBe(3);
      expect(await host("heard")).toEqual([]);
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").opened.length = 1;
      });

      // One answer that could not be read is one blank face, still counted:
      // it does not blank the people beside it.
      await people(["a@x.example", "u1@x.example", "u2@x.example"]);
      await faces.nth(2).locator("a[data-face=unreadable]").waitFor();
      expect(await faces.count()).toBe(3);
      expect(await group.locator(".quiet").isHidden()).toBe(true);
      expect(await faces.nth(0).locator("a").getAttribute("data-face")).toBe(
        "yours",
      );

      // More references than the host is asked about are still counted.
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").batches.length = 0;
      });
      await people(
        Array.from({ length: 205 }, (_, index) => `m${index}@x.example`),
      );
      await more.waitFor();
      await faces.nth(3).locator("a[data-face=yours]").waitFor();
      expect(await more.textContent()).toBe("+201");
      expect(
        (await host<number[]>("batches")).reduce((sum, one) => sum + one, 0),
      ).toBeLessThanOrEqual(201);
      // The list the host opens is the whole group, those not asked about too.
      await group.click();
      expect((await host<unknown[][]>("opened")).at(-1)?.length).toBe(205);
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").opened.length = 1;
      });

      // A list the host cannot read is one quiet line: no face, no count.
      await page.evaluate(() => {
        Reflect.get(globalThis, "host").offline = true;
      });
      await people(["z@x.example", "y@x.example"]);
      await group.locator(".quiet", { hasText: "A group you can't see" })
        .waitFor();
      expect(await faces.count()).toBe(0);
      expect(await more.isHidden()).toBe(true);
      expect((await box())[1]).toBe(28);
      await group.click();
      expect((await host<unknown[]>("opened")).length).toBe(1);

      // With no host, each reference is someone not in the viewer's people.
      const bare = page.locator("#bare");
      await bare.evaluate((node) =>
        Reflect.set(node, "addresses", [{ address: "a@x.example" }, {
          address: "b@x.example",
        }])
      );
      await bare.locator("cf-profile-badge").nth(1).locator(
        "a[data-face=unknown]",
      ).waitFor();
      expect(await bare.locator("cf-profile-badge").count()).toBe(2);
      expect(errors).toEqual([]);
    });
  });

  it("registers the people controls in a document that holds the older ones", async () => {
    const { js } = await buildShell("src/bindings/mod.ts");
    await chrome(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.origin !== origin) return route.abort();
        if (url.pathname === "/controls.js") {
          return route.fulfill({
            contentType: "text/javascript",
            body: new TextDecoder().decode(js),
          });
        }
        return route.fulfill({
          contentType: "text/html",
          body: `<!doctype html>
            <script type="module">
              // An earlier build registered the controls it had.
              globalThis.older = ["cf-submit-input", "cf-copy-button",
                "cf-profile-badge", "cf-cell-link"].map((tag) => {
                const type = class extends HTMLElement {};
                customElements.define(tag, type);
                return [tag, type];
              });
              const {componentBindings} = await import("/controls.js");
              componentBindings.register();
              document.body.dataset.registered = "true";
            </script>`,
        });
      });
      await page.goto(origin);
      await page.locator("body[data-registered]").waitFor({
        state: "attached",
      });
      expect(errors).toEqual([]);
      expect(
        await page.evaluate(() => [
          ["cf-person-input", "cf-people"].map((tag) =>
            !!customElements.get(tag)
          ),
          // What was registered before stays as it was.
          Reflect.get(globalThis, "older").every((
            [tag, type]: [string, CustomElementConstructor],
          ) => customElements.get(tag) === type),
        ]),
      ).toEqual([[true, true], true]);
    });
  });
});
