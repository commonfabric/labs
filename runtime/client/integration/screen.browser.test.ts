import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { projectWindow, readVisible } from "../src/boot/mod.ts";
import { chrome, serve, unitOnly } from "./browser.ts";

/** Loads the compiler and server DOM only in the browser suite. */
function screens() {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Both read the environment on import, outside the unit runner’s grants.
  return import("./screen.ts");
}

describe("cold browser", { ignore: unitOnly }, () => {
  it("keeps interactive member views and minimum text across a list move", async () =>
    (await screens()).childSlots());
  for (const survey of ["home", "fabrichat"] as const) {
    it(
      "emits all child plans and their own bindings for " + survey,
      async () => (await screens()).checkBundle(survey),
    );
  }
  it("T-CLIENT-9 adopts one response before the composer accepts input", async () =>
    (await screens()).openScreen(
      "Composer",
      async (page, _origin, committed) => {
        await page.locator("cf-input input").fill("draft");
        await page.locator(".draft").getByText("draft", { exact: true })
          .waitFor();
        await page.getByText("Increment", { exact: true }).click();
        await page.locator("strong").getByText("1", { exact: true }).waitFor();
        await committed;
      },
    ));
  it("T-CLIENT-10 refuses hidden fields and malformed URLs before encoding", async () => {
    await (await screens()).openScreen("Composer", async (page) => {
      const unrelated = await page.context().newPage();
      await unrelated.route("**/*", async (route) => {
        const response = await route.fetch({
          headers: {
            "sec-fetch-mode": "navigate",
            "sec-fetch-dest": "document",
            "sec-fetch-site": "same-origin",
          },
        });
        await route.fulfill({
          contentType: "text/html",
          body: (await response.text()).replace("<strong>0", "<strong>wrong"),
        });
      });
      const rejected = unrelated.waitForEvent("pageerror");
      await unrelated.goto(page.url());
      expect((await rejected).message).toContain("Unrelated first screen");
    }, { redaction: true });
    const key = "https://private.invalid/" + crypto.randomUUID();
    const seen: number[] = [];
    const badges = await readVisible([1, 1, 3], (id) => {
      seen.push(id);
      return Promise.resolve(id);
    }, new AbortController().signal);
    expect(seen).toEqual([1, 3]);
    expect(badges.size).toBe(2);
    const rows = projectWindow(
      [
        key,
        "javascript:alert(1)",
        "//other",
        "no URL",
        "https://",
        "https://example.org/",
      ],
      (row) => row !== key,
      new Map([["src", { kind: "Url" }], ["href", { kind: "Url" }]]),
      (row) => row,
    );
    expect(rows.map((row) => row.get("href"))).toEqual(
      rows.map((row) => row.get("src")),
    );
    expect(rows.map((row) => row.get("src"))).toEqual([
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      "https://example.org/",
    ]);
    // Exercise the URL projection independently of the native release, which
    // can refuse the whole subscription for a private URL.
    const visible = rows.map((row) => row.get("href"));
    const links = visible.map((href) =>
      href ? '<a href="' + href + '">link</a>' : "<a>hidden</a>"
    ).join("");
    const response = "<!doctype html>" + links +
      '<script type="application/json">' + JSON.stringify(visible) +
      "</script>";
    await serve(
      () =>
        new Response(response, { headers: { "content-type": "text/html" } }),
      (origin) =>
        chrome(async (page) => {
          const html = await (await page.goto(origin))!.text();
          expect(html).not.toContain(key);
          expect(html).not.toContain("javascript:");
          expect(await page.locator("a[href]").allTextContents()).toEqual([
            "link",
          ]);
          expect(await page.locator("a[href]").getAttribute("href")).toBe(
            "https://example.org/",
          );
        }),
    );
  });
  for (const workload of ["Lunch Poll", "Topics"] as const) {
    it(
      "T-CLIENT-15 measures " + workload,
      async () =>
        (await screens()).measure(
          workload,
          Deno.args.includes("--strict-wasm"),
        ),
    );
  }
});
