/**
 * Covers the event streams that keep an open drill-down page current: what a
 * page is sent when it connects, what a serving tick sends it, and which pages
 * are rendered at all.
 */

import { expect } from "@std/expect";

import {
  LIVE_PAGE_CLIENT,
  livePage,
  type LivePageEvent,
  livePageResponse,
  livePages,
} from "./live-page.ts";
import { LIVE_PAGE_UPDATE } from "./live-page-client.ts";
import { receivedText } from "./sent-text.ts";
import { faviconHref } from "./favicon.ts";
import type { Route } from "./types.ts";
import { SERVING_VERSION } from "./version.ts";
import { describe, it } from "@commonfabric/test-support/test";

const decoder = new TextDecoder();

/** A live route whose markup is whatever `markup` holds when it renders. */
function counter(path = "/counted") {
  const state = { markup: "one", renders: 0, urls: [] as string[] };
  const route: Route = {
    path,
    live: true,
    handler: (_req, url) => {
      state.renders++;
      state.urls.push(url.href);
      return new Response(`<main>${state.markup}</main>`);
    },
  };
  return { state, route };
}

/**
 * Opens the stream for `page` and reads it one event at a time. `markup` reads
 * a page event and returns the markup the page then holds, which is the
 * event's edits applied to the markup it held before.
 */
function watch(pages: ReturnType<typeof livePages>, page: string) {
  const response = pages.open(
    new URL(`http://dashboard/events?page=${encodeURIComponent(page)}`),
  );
  const reader = response.body!.getReader();
  let held = "";
  const next = async (): Promise<string> => {
    const { value, done } = await reader.read();
    if (done) throw new Error("the event stream ended");
    return decoder.decode(value);
  };
  return {
    response,
    next,
    async markup(): Promise<string> {
      held = receivedText(held, markupOf(await next()).html);
      return held;
    },
    close: () => reader.cancel(),
  };
}

/** The markup a page event carries, failing on any other event. */
function markupOf(event: string): LivePageEvent {
  expect(event).toMatch(/^event: page\n/);
  return JSON.parse(event.match(/^data: (.*)$/m)![1]);
}

describe("livePages()", () => {
  it("sends a page its markup and the serving version as it connects", async () => {
    const { route } = counter();
    const page = watch(livePages([route], "v1"), "/counted");
    expect(page.response.headers.get("content-type")).toBe("text/event-stream");
    expect(await page.next()).toBe(": connected\n\n");
    expect(markupOf(await page.next())).toEqual({
      version: "v1",
      html: "<main>one</main>",
    });
    await page.close();
  });

  it("sends a tick's rendering only when the markup changed", async () => {
    const { state, route } = counter();
    const pages = livePages([route], "v1");
    const page = watch(pages, "/counted");
    await page.next();
    await page.markup();

    await pages.tick();
    expect(await page.next()).toMatch(/^event: ping\ndata: 1\n\n$/);
    expect(state.renders).toBe(2);

    state.markup = "two";
    await pages.tick();
    expect(await page.next()).toMatch(/^event: ping\ndata: 2\n/);
    expect(await page.markup()).toBe("<main>two</main>");
    await page.close();
  });

  it("sends a second page the markup the first already holds, and the first nothing", async () => {
    const { route } = counter();
    const pages = livePages([route], "v1");
    const first = watch(pages, "/counted");
    await first.next();
    await first.next();

    const second = watch(pages, "/counted");
    await second.next();
    expect(markupOf(await second.next()).html).toBe("<main>one</main>");

    await pages.tick();
    // The heartbeat is the next thing the first page hears, not a copy of
    // the markup it has.
    expect(await first.next()).toMatch(/^event: ping\n/);
    await first.close();
    await second.close();
  });

  it("renders the page each stream names, with its query", async () => {
    const { state, route } = counter();
    const page = watch(livePages([route], "v1"), "/counted?repo=loom");
    await page.next();
    await page.next();
    expect(state.urls).toEqual(["http://dashboard/counted?repo=loom"]);
    await page.close();
  });

  it("stops rendering a page once the last browser showing it has gone", async () => {
    const { state, route } = counter();
    const pages = livePages([route], "v1");
    const page = watch(pages, "/counted");
    await page.next();
    await page.next();
    await page.close();
    await pages.tick();
    expect(state.renders).toBe(1);
  });

  it("refuses a stream for a route that is not live, or not a route", async () => {
    const { route } = counter();
    const still: Route = { ...route, path: "/still", live: undefined };
    const pages = livePages([route, still], "v1");
    for (
      const page of [
        "/still",
        "/nowhere",
        "//elsewhere.example/counted",
        "http://[",
        "",
      ]
    ) {
      const response = pages.open(
        new URL(`http://dashboard/events?page=${encodeURIComponent(page)}`),
      );
      expect(response.status).toBe(404);
      await response.body?.cancel();
    }
  });

  it("applies later renderings while one never finishes, and drops one that finishes late", async () => {
    const { state, route } = counter();
    const held: Array<(response: Response) => void> = [];
    let hold = false;
    const slow: Route = {
      ...route,
      handler: (req, url) =>
        hold
          ? new Promise<Response>((resolve) => held.push(resolve))
          : route.handler(req, url),
    };
    const pages = livePages([slow], "v1");
    const page = watch(pages, "/counted");
    await page.next();
    await page.markup();

    hold = true;
    await Promise.race([pages.tick(), Promise.resolve()]);
    expect(await page.next()).toMatch(/^event: ping\n/);
    hold = false;
    state.markup = "two";
    await pages.tick();
    expect(await page.next()).toMatch(/^event: ping\n/);
    expect(await page.markup()).toBe("<main>two</main>");

    held[0](new Response("<main>stale</main>"));
    await pages.tick();
    // The heartbeat follows the page it already holds, not the late one.
    expect(await page.next()).toMatch(/^event: ping\n/);
    state.markup = "three";
    await pages.tick();
    await page.next();
    expect(await page.markup()).toBe("<main>three</main>");
    await page.close();
  });

  it("renders an open page for a change at once, even while a rendering never finishes", async () => {
    const { state, route } = counter();
    let hold = false;
    const slow: Route = {
      ...route,
      handler: (req, url) =>
        hold ? new Promise<Response>(() => {}) : route.handler(req, url),
    };
    const pages = livePages([slow], "v1");
    const page = watch(pages, "/counted");
    await page.next();
    await page.markup();

    state.markup = "two";
    void pages.render();
    expect(await page.markup()).toBe("<main>two</main>");

    hold = true;
    void pages.render();
    hold = false;
    state.markup = "three";
    void pages.render();
    expect(await page.markup()).toBe("<main>three</main>");
    await page.close();
  });

  it("keeps a page's stream open through a rendering that throws", async () => {
    const { state, route } = counter();
    let fail = false;
    const flaky: Route = {
      ...route,
      handler: (req, url) => {
        if (fail) throw new Error("source unreachable");
        return route.handler(req, url);
      },
    };
    const pages = livePages([flaky], "v1");
    const page = watch(pages, "/counted");
    await page.next();
    await page.markup();

    const logged: unknown[][] = [];
    const error = console.error;
    console.error = (...args: unknown[]) => logged.push(args);
    try {
      fail = true;
      await pages.tick();
    } finally {
      console.error = error;
    }
    expect(logged).toEqual([["live page /counted:", "source unreachable"]]);
    await page.next();

    fail = false;
    state.markup = "two";
    await pages.tick();
    await page.next();
    expect(await page.markup()).toBe("<main>two</main>");
    await page.close();
  });

  it("sends a page holding the markup the edits to it, and a page that joins the whole of it", async () => {
    const { state, route } = counter();
    const items = (changed: string) =>
      Array.from({ length: 200 }, (_, i) => `<li>${i === 100 ? changed : i}</li>`)
        .join("");
    state.markup = items("100");
    const pages = livePages([route], "v1");
    const first = watch(pages, "/counted");
    await first.next();
    await first.markup();

    state.markup = items("a hundred");
    await pages.tick();
    await first.next();
    const edits = markupOf(await first.next()).html;
    expect(typeof edits).not.toBe("string");
    expect(JSON.stringify(edits).length).toBeLessThan(50);
    expect(receivedText(`<main>${items("100")}</main>`, edits)).toBe(
      `<main>${items("a hundred")}</main>`,
    );

    const second = watch(pages, "/counted");
    await second.next();
    expect(markupOf(await second.next()).html).toBe(
      `<main>${items("a hundred")}</main>`,
    );
    await first.close();
    await second.close();
  });
});

describe("LIVE_PAGE_CLIENT", () => {
  it("expects the version the streams report, so it reloads on any other", async () => {
    const { route } = counter();
    const page = watch(livePages([route]), "/counted");
    await page.next();
    const { version } = markupOf(await page.next());
    expect(version).toBe(SERVING_VERSION);
    expect(LIVE_PAGE_CLIENT).toContain(
      `const VERSION = ${JSON.stringify(version)};`,
    );
    await page.close();
  });

  it("follows the page's own stream and reloads on any other version", () => {
    /** The browser the script runs in, as far as the script reaches it. */
    class FakeSource {
      readonly listeners = new Map<string, (event: { data: string }) => void>();
      readyState = 1;
      constructor(readonly url: string) {
        sources.push(this);
      }
      addEventListener(
        type: string,
        listener: (event: { data: string }) => void,
      ): void {
        this.listeners.set(type, listener);
      }
      close(): void {}
    }
    const sources: FakeSource[] = [];
    let reloads = 0;
    const location = {
      pathname: "/test-selection",
      search: "?x=1",
      reload: () => reloads++,
    };
    const document = {
      getElementById: () => null,
      querySelector: () => null,
      addEventListener: () => {},
    };
    class DOMParser {
      parseFromString() {
        return { querySelector: () => null };
      }
    }
    new Function(
      "document",
      "location",
      "EventSource",
      "DOMParser",
      "setInterval",
      "addEventListener",
      LIVE_PAGE_CLIENT.match(/^<script>([\s\S]*)<\/script>$/)![1],
    )(document, location, FakeSource, DOMParser, () => 0, () => {});

    expect(sources.map((source) => source.url)).toEqual([
      "/events?page=%2Ftest-selection%3Fx%3D1",
    ]);
    const deliver = (version: string) =>
      sources[0].listeners.get("page")!({
        data: JSON.stringify({ version, html: "<main></main>" }),
      });
    deliver(SERVING_VERSION);
    expect(reloads).toBe(0);
    deliver(`${SERVING_VERSION}-next`);
    expect(reloads).toBe(1);
  });
});

describe("LIVE_PAGE_CLIENT updates", () => {
  it("announces a rendering to the page before bringing main up to date, and takes its favicon", () => {
    let page: ((event: { data: string }) => void) | undefined;
    class FakeSource {
      readonly readyState = 1;
      addEventListener(
        type: string,
        listener: (event: { data: string }) => void,
      ): void {
        if (type === "page") page = listener;
      }
      close(): void {}
    }
    const part = (html: string) => ({
      outerHTML: html,
      innerHTML: "",
      children: [],
      replaceWith: () => {},
    });
    const next = part("<main></main>");
    const announced: CustomEvent[] = [];
    const main = {
      ...part("<main></main>"),
      dispatchEvent: (event: CustomEvent) => announced.push(event),
    };
    const link = (href: string) => {
      const attributes = new Map([["href", href]]);
      return {
        getAttribute: (name: string) => attributes.get(name) ?? null,
        setAttribute: (name: string, value: string) =>
          attributes.set(name, value),
      };
    };
    const icon = link("data:,");
    class DOMParser {
      parseFromString() {
        return {
          querySelector: (selector: string) =>
            selector === "main" ? next : link("/bad.png"),
        };
      }
    }
    new Function(
      "document",
      "location",
      "EventSource",
      "DOMParser",
      "setInterval",
      "addEventListener",
      LIVE_PAGE_CLIENT.match(/^<script>([\s\S]*)<\/script>$/)![1],
    )(
      {
        getElementById: () => null,
        querySelector: (selector: string) =>
          selector === "main" ? main : icon,
        addEventListener: () => {},
      },
      { pathname: "/counted", search: "", reload: () => {} },
      FakeSource,
      DOMParser,
      () => 0,
      () => {},
    );

    page!({
      data: JSON.stringify({ version: SERVING_VERSION, html: "<main></main>" }),
    });
    expect(announced.map((event) => event.type)).toEqual([LIVE_PAGE_UPDATE]);
    expect(announced[0].detail).toBe(next);
    expect(announced[0].bubbles).toBe(true);
    expect(icon.getAttribute("href")).toBe("/bad.png");
  });

  it("parses the whole markup, applying each event's edits to the markup before", () => {
    let page: ((event: { data: string }) => void) | undefined;
    class FakeSource {
      readonly readyState = 1;
      addEventListener(
        type: string,
        listener: (event: { data: string }) => void,
      ): void {
        if (type === "page") page = listener;
      }
      close(): void {}
    }
    const parsed: string[] = [];
    class DOMParser {
      parseFromString(html: string) {
        parsed.push(html);
        return { querySelector: () => null };
      }
    }
    new Function(
      "document",
      "location",
      "EventSource",
      "DOMParser",
      "setInterval",
      "addEventListener",
      LIVE_PAGE_CLIENT.match(/^<script>([\s\S]*)<\/script>$/)![1],
    )(
      {
        getElementById: () => null,
        querySelector: () => null,
        addEventListener: () => {},
      },
      { pathname: "/counted", search: "", reload: () => {} },
      FakeSource,
      DOMParser,
      () => 0,
      () => {},
    );

    const deliver = (html: unknown) =>
      page!({ data: JSON.stringify({ version: SERVING_VERSION, html }) });
    deliver("<main><b>1h ago</b><p>kept</p></main>");
    deliver({ from: 37, edits: [[9, 2, "2h"]] });
    deliver({ from: 37, edits: [] });
    deliver("<main>whole again</main>");
    expect(parsed).toEqual([
      "<main><b>1h ago</b><p>kept</p></main>",
      "<main><b>2h ago</b><p>kept</p></main>",
      "<main><b>2h ago</b><p>kept</p></main>",
      "<main>whole again</main>",
    ]);
  });
});

describe("livePage()", () => {
  const content = {
    title: "Things",
    styles: ".thing{color:red}",
    head: "counted just now",
    body: "<p>three things</p>",
  };

  it("puts everything a rendering changes inside main, and the client after it", () => {
    const html = livePage(content);
    const main = html.slice(html.indexOf("<main>"), html.indexOf("</main>"));
    expect(html).toContain("<title>Things</title>");
    expect(html).toContain(".thing{color:red}");
    expect(main).toContain("<b>Things</b>");
    expect(main).toContain(`id="live-badge"`);
    expect(main).toContain("<span>counted just now</span>");
    expect(main).toContain("<p>three things</p>");
    expect(html.indexOf(LIVE_PAGE_CLIENT)).toBeGreaterThan(
      html.indexOf("</main>"),
    );
    expect(html).not.toContain("<script>{}</script>");
  });

  it("wears the status it is given as the tab's favicon, and an empty one for gray", () => {
    const head = (html: string) => html.slice(0, html.indexOf("</head>"));
    for (const status of ["good", "warn", "bad"] as const) {
      expect(head(livePage({ ...content, status }))).toContain(
        `<link rel="icon" href="${faviconHref(status)}">`,
      );
    }
    for (const status of ["unknown", undefined] as const) {
      expect(head(livePage({ ...content, status }))).toContain(
        `<link rel="icon" href="data:,">`,
      );
    }
  });

  it("runs the page's own script before the client opens the stream", () => {
    const html = livePage({ ...content, script: "listen();" });
    const own = html.indexOf("<script>{listen();}</script>");
    expect(own).toBeGreaterThan(html.indexOf("</main>"));
    expect(own).toBeLessThan(html.indexOf(LIVE_PAGE_CLIENT));
  });

  it("answers with the page as HTML, with the status it is given", async () => {
    const ok = livePageResponse(content);
    expect(ok.status).toBe(200);
    expect(ok.headers.get("content-type")).toBe("text/html; charset=utf-8");
    expect(await ok.text()).toBe(livePage(content));
    expect(livePageResponse(content, 503).status).toBe(503);
  });
});
