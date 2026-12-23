import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly } from "../../integration/browser.ts";
import { rowPath } from "../../src/address/mod.ts";
import { buildShell } from "../../src/boot/assets.ts";
import { didFromDigest } from "@commonfabric/identity/peer";

const origin = "https://shop.example";
const did = didFromDigest(new Uint8Array(32));
const target = "cf://shop.example/" + did + "/~root";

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
      await page.evaluate(() =>
        customElements.whenDefined("cf-map").then(() => {})
      );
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

  it("copies plain text, reports denial, displays profiles and follows only local links", async () => {
    const { js } = await buildShell("src/bindings/mod.ts");
    await chrome(async (page) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.context().grantPermissions([
        "clipboard-read",
        "clipboard-write",
      ], { origin });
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
      expect(await badge.locator("a").getAttribute("href")).toBe(
        rowPath(target, false),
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
      expect(await anchor.getAttribute("href")).toBe(rowPath(target, false));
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
      await page.waitForURL(origin + rowPath(target, false));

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
            <main><cf-profile-badge id="hosted"></cf-profile-badge></main>
            <cf-profile-badge id="bare"></cf-profile-badge>
            <script type="module">
              import {componentBindings, providePeople} from "/controls.js";
              globalThis.host = { answers: {}, batches: [], changed() {} };
              providePeople(document.querySelector("main"), {
                resolve(references) {
                  host.batches.push(references);
                  return Promise.resolve(references.map((reference) =>
                    host.answers[reference.address ?? reference.principal] ??
                      { state: "unknown" }
                  ));
                },
                subscribe(references, changed) {
                  host.changed = changed;
                  return () => {};
                },
              });
              componentBindings.register();
            </script>`,
        });
      });
      await page.goto(origin);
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

      // Not in the viewer's people: the address as the pattern wrote it.
      await hosted.evaluate((node) =>
        Reflect.set(node, "person", { address: "ada@example.com" })
      );
      await hosted.locator("a[data-face=unknown]").waitFor();
      expect(await name.textContent()).toBe("ada@example.com");
      expect(await ring()).toBe("none");
      // A chip keeps the circle, where the ring and the seal are drawn.
      await hosted.evaluate((node) => node.setAttribute("variant", "chip"));
      expect(
        await hosted.locator(".avatar").evaluate((node) =>
          getComputedStyle(node).display
        ),
      ).toBe("grid");
      await hosted.evaluate((node) => node.removeAttribute("variant"));
      const reserved = await box();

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
      ).toBe(5);

      // With no host, every face is not in the viewer's people.
      const bare = page.locator("#bare");
      await bare.evaluate((node) =>
        Reflect.set(node, "person", { address: "lin@example.com" })
      );
      await bare.locator("a[data-face=unknown]").waitFor();
      expect(await bare.locator(".name").textContent()).toBe(
        "lin@example.com",
      );
      await bare.evaluate((node) => Reflect.set(node, "variant", "circle"));
      expect(await bare.locator(".name").isVisible()).toBe(false);
      expect(errors).toEqual([]);
    });
  });
});
