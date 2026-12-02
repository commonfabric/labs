// First, so that the document it installs is there when Lit loads.
import { mount, settle } from "../../test-utils/dom.ts";

import type { RuntimeClient } from "@commonfabric/runtime-client";
import { ContextProvider } from "@lit/context";
import { expect } from "@std/expect";

import { runtimeContext } from "../../runtime-context.ts";
import { CFLinkPreview } from "./index.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** A request the component made, which the test answers. */
type Request = {
  path: string;
  respond(response: Response): void;
};

/** A JSON response carrying `body`. */
function json(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    headers: { "Content-Type": "application/json" },
  });
}

/** Resolves once `element` has shown whatever its requests have returned. */
async function settled(element: CFLinkPreview): Promise<void> {
  await settle();
  await element.updateComplete;
}

/**
 * Resolves with the first element matching `selector` in `element`'s shadow
 * root, once one is there.
 */
function rendered(element: CFLinkPreview, selector: string): Promise<Element> {
  const root = element.shadowRoot!;
  const { promise, resolve } = Promise.withResolvers<Element>();
  const check = () => {
    const match = root.querySelector(selector);
    if (!match) return;
    observer.disconnect();
    resolve(match);
  };
  const observer = new MutationObserver(check);
  observer.observe(root, { childList: true, subtree: true, attributes: true });
  check();
  return promise;
}

describe("CFLinkPreview", () => {
  let requests: Request[];

  /** A runtime whose every request waits for the test to answer it. */
  const runtime = {
    fetchToolshed(path: string) {
      const { promise, resolve } = Promise.withResolvers<Response>();
      requests.push({ path, respond: resolve });
      return promise;
    },
  } as unknown as RuntimeClient;

  /** A preview for `url`, mounted. */
  function preview(url: string): Promise<CFLinkPreview> {
    return mount(Object.assign(new CFLinkPreview(), { url, runtime }));
  }

  beforeEach(() => {
    requests = [];
  });

  afterEach(() => {
    document.body.replaceChildren();
  });

  it("renders nothing, and fetches nothing, without a URL", async () => {
    const element = await preview("");

    expect(element.shadowRoot!.querySelector("*")).toBeNull();
    expect(requests).toEqual([]);
  });

  it("fetches the preview of its URL from the link-preview endpoint, and shows a placeholder meanwhile", async () => {
    const element = await preview("https://example.com/a?b=c");

    expect(requests.map((request) => request.path)).toEqual([
      "/api/link-preview/https%3A%2F%2Fexample.com%2Fa%3Fb%3Dc",
    ]);
    expect(element.shadowRoot!.querySelector(".preview-card.loading"))
      .not.toBeNull();
    expect(element.shadowRoot!.querySelector("a")).toBeNull();
  });

  it("renders a card linking to the URL with the fetched title, description, and image", async () => {
    const element = await preview("https://example.com/page");

    requests[0].respond(json({
      title: "Example",
      description: "An example page",
      image: "https://example.com/image.png",
    }));
    const card = await rendered(element, "a.preview-card:not(.fallback)");

    expect(card.getAttribute("href")).toBe("https://example.com/page");
    expect(card.getAttribute("target")).toBe("_blank");
    expect(card.querySelector(".preview-title")!.textContent).toBe("Example");
    expect(card.querySelector(".preview-description")!.textContent).toBe(
      "An example page",
    );
    expect(card.querySelector("img")!.getAttribute("src")).toBe(
      "https://example.com/image.png",
    );
    expect(card.querySelector(".preview-domain")!.textContent).toBe(
      "example.com",
    );
  });

  it("titles an image with no title by its domain, and renders no description it was not given", async () => {
    const element = await preview("https://example.com/page");

    requests[0].respond(json({ image: "https://example.com/image.png" }));
    const card = await rendered(element, "a.preview-card:not(.fallback)");

    expect(card.querySelector(".preview-title")!.textContent).toBe(
      "example.com",
    );
    expect(card.querySelector(".preview-description")).toBeNull();
  });

  it("renders no image it was not given", async () => {
    const element = await preview("https://example.com/page");

    requests[0].respond(json({ title: "Example" }));
    const card = await rendered(element, "a.preview-card:not(.fallback)");

    expect(card.querySelector(".preview-title")!.textContent).toBe("Example");
    expect(card.querySelector("img")).toBeNull();
  });

  it("renders a link showing the domain when the preview has neither title nor image", async () => {
    const element = await preview("https://example.com/page");

    requests[0].respond(json({ description: "Only a description" }));
    const card = await rendered(element, "a.preview-card.fallback");

    expect(card.getAttribute("href")).toBe("https://example.com/page");
    expect(card.textContent!.trim()).toBe("example.com");
  });

  it("renders a link showing the domain when the endpoint fails", async () => {
    const element = await preview("https://example.com/page");

    requests[0].respond(new Response("Bad gateway", { status: 502 }));
    const card = await rendered(element, "a.preview-card.fallback");

    expect(card.textContent!.trim()).toBe("example.com");
  });

  it("links to `#` for a URL that is not http or https, or does not parse", async () => {
    for (
      const [url, shown] of [
        ["javascript:alert(1)", ""],
        ["not a url", "not a url"],
      ]
    ) {
      const element = await preview(url);

      requests.at(-1)!.respond(json({ title: "Trap" }));
      const card = await rendered(element, "a.preview-card:not(.fallback)");

      expect(card.getAttribute("href")).toBe("#");
      expect(card.querySelector(".preview-domain")!.textContent).toBe(shown);
      element.remove();
    }
  });

  it("shows the preview of the URL it has now, whichever response arrives last", async () => {
    const element = await preview("https://first.example/");

    element.url = "https://second.example/";
    await element.updateComplete;
    requests[1].respond(json({ title: "Second" }));
    await rendered(element, "a.preview-card:not(.fallback)");
    requests[0].respond(json({ title: "First" }));
    await settled(element);

    expect(element.shadowRoot!.querySelector(".preview-title")!.textContent)
      .toBe("Second");
  });

  it("still shows the placeholder when the request for an earlier URL fails", async () => {
    const element = await preview("https://first.example/");

    element.url = "https://second.example/";
    await element.updateComplete;
    requests[0].respond(new Response("Bad gateway", { status: 502 }));
    await settled(element);

    expect(element.shadowRoot!.querySelector(".preview-card.loading"))
      .not.toBeNull();
  });

  it("shows the preview that arrives after it is removed and added again", async () => {
    const element = await preview("https://example.com/page");

    element.remove();
    document.body.append(element);
    await element.updateComplete;
    expect(requests.length).toBe(1);
    requests[0].respond(json({ title: "Example" }));
    const card = await rendered(element, "a.preview-card:not(.fallback)");

    expect(card.querySelector(".preview-title")!.textContent).toBe("Example");
  });

  it("renders a link showing the domain without a runtime, and the preview once a host provides one", async () => {
    const element = await mount(
      Object.assign(new CFLinkPreview(), { url: "https://example.com/page" }),
    );
    expect(
      element.shadowRoot!.querySelector("a.preview-card.fallback")!
        .textContent!.trim(),
    ).toBe("example.com");
    expect(requests).toEqual([]);

    const host = document.createElement("div");
    new ContextProvider(host, {
      context: runtimeContext,
      initialValue: runtime,
    });
    document.body.append(host);
    host.append(element);
    await element.updateComplete;
    expect(requests.length).toBe(1);
    requests[0].respond(json({ title: "Example" }));
    const card = await rendered(element, "a.preview-card:not(.fallback)");

    expect(card.querySelector(".preview-title")!.textContent).toBe("Example");
  });
});
