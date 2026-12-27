/** Product navigation beside the path that holds an address. */

import {
  isUrlParameter,
  type UrlParameters,
} from "@commonfabric/client/render";
import { readRowPath, rowPath } from "@commonfabric/client/address";

/** State local to the shell displaying a canonical address. */
export interface RowLocation {
  /** The full canonical address, including its deployment. */
  address: string;

  /** Shell chrome visible beside the pattern. */
  panel?: "members" | "history" | "inspector";

  /** Whether to preserve the embedding route. */
  embed: boolean;

  /**
   * Values the pattern at this address shares with the URL, by name. They
   * follow the `#`, which a browser keeps from every server, because they can
   * be private to the viewer.
   */
  parameters?: ReadonlyMap<string, string>;
}

/** Longest fragment of a space link, in characters, with its `#`. */
const fragmentLimit = 2048;

/** Builds a fresh location without inheriting the previous query or fragment. */
export function rowLocation(base: URL, state: RowLocation) {
  const url = new URL(rowPath(state.address, state.embed, base.host), base);
  if (state.panel) {
    if (!["members", "history", "inspector"].includes(state.panel)) {
      throw new Error("Unknown panel");
    }
    url.searchParams.set("panel", state.panel);
  }
  const parameters = new URLSearchParams();
  for (const [name, value] of state.parameters ?? []) {
    if (!isUrlParameter(name)) throw new Error("Unknown parameter");
    parameters.set(name, value);
  }
  url.hash = parameters.toString();
  return url;
}

/**
 * Reads only a location in a form of SHARE-29: the one `rowLocation()` writes,
 * or the one that names the page's own deployment. `readRowPath()` checks the
 * path. The query has to equal the written one after percent-decoding, since a
 * chat app or another carrier may escape more characters than the writer.
 */
export function readLocation(url: URL): RowLocation {
  const panel = url.searchParams.get("panel");
  if (
    panel !== null && panel !== "members" && panel !== "history" &&
    panel !== "inspector"
  ) throw new Error("Unknown panel");
  const { address, embed } = readRowPath(url.pathname, url.host);
  const shared = new URLSearchParams(url.hash.slice(1));
  const parameters = new Map(shared);
  const state: RowLocation = {
    address,
    embed,
    ...(panel ? { panel } : {}),
    ...(parameters.size ? { parameters } : {}),
  };
  const canonical = rowLocation(url, state);
  if (
    decodeURIComponent(canonical.search) !== decodeURIComponent(url.search) ||
    url.hash.length > fragmentLimit ||
    parameters.size !== shared.size
  ) {
    throw new Error("Invalid row location");
  }
  return state;
}

/**
 * Returns the tab's ID, and keeps it in the page's history entry from now on.
 * The tab's stored actions are found by it. Another fragment opens an entry
 * without the ID, and the same address opened again takes it from its entry.
 * This event comes before `hashchange`, whose listener can load the page again.
 *
 * Call this before anything awaits.
 */
export function keepTab(): string {
  const tab: string = history.state?.cfTab ?? crypto.randomUUID();
  globalThis.addEventListener("popstate", () => showLocation(tab));
  return tab;
}

/**
 * Records the tab's ID, so that it survives a reload, and gives the page's URL
 * the path `rowLocation()` writes, so that a link copied from the address bar is
 * the short one. Except for the URL `/`, the query and the fragment stay as the
 * person opened them.
 *
 * Call this once the page is drawn. In Chrome on macOS, a change of the history
 * entry delays the next connection by about 20 ms.
 */
export function showLocation(tab: string, state?: RowLocation) {
  let url = new URL(location.href);
  if (state && isPersonal(url)) url = rowLocation(url, state);
  else if (state) url.pathname = rowPath(state.address, state.embed, url.host);
  if (history.state?.cfTab === tab && url.href === location.href) return;
  history.replaceState({ ...history.state, cfTab: tab }, "", url.href);
}

/** Tells whether a URL opens the root of the viewer's own space. */
export function isPersonal({ pathname }: Pick<URL, "pathname">) {
  return pathname === "/" || pathname === "/index.html";
}

/** Milliseconds before a change of the URL that the browser refused is retried. */
const retryDelay = 1000;

/** The parameters of a page's URL, with what the shell needs to keep them. */
export interface PageParameters extends UrlParameters {
  /**
   * Takes the fragment of a URL the person moved to. Returns whether the page
   * has to open again, which it does once the pattern has read a parameter.
   */
  moved(url: URL): boolean;
}

/**
 * Lets the pattern on the page read and change the parameters of its URL. A
 * change drops every parameter the pattern has not claimed, and leaves out a
 * value too long to be in a link.
 */
export function pageParameters(
  state: RowLocation,
  replace: (url: URL) => void,
): PageParameters {
  const claimed = new Set<string>();
  // One control can change the URL before another has read its own value.
  let opened = state.parameters;
  const current = () => state.parameters ?? new Map<string, string>();
  const link = () => rowLocation(new URL(location.href), state);
  let retry: ReturnType<typeof setTimeout> | undefined;
  function show() {
    retry = undefined;
    const url = link();
    if (url.href === location.href) return;
    try {
      replace(url);
    } catch (error) {
      if (!(error instanceof DOMException)) throw error;
      // A browser limits how often a page changes its URL.
      retry = setTimeout(show, retryDelay);
    }
  }
  return {
    read(name) {
      if (claimed.has(name)) return current().get(name);
      claimed.add(name);
      return opened?.get(name);
    },
    write(name, value) {
      claimed.add(name);
      const next = new Map(
        [...current()].filter(([key]) => key !== name && claimed.has(key)),
      );
      state.parameters = next;
      if (value !== undefined) {
        next.set(name, value);
        if (link().hash.length > fragmentLimit) next.delete(name);
      }
      if (retry === undefined) show();
    },
    moved({ hash }) {
      if (claimed.size) return true;
      opened = state.parameters = new Map(
        hash.length > fragmentLimit
          ? []
          : [...new URLSearchParams(hash.slice(1))].filter(([name]) =>
            isUrlParameter(name)
          ),
      );
      return false;
    },
  };
}

/** Opens a released URL on the trusted activation delivered by the mount. */
export function openExternalUrl(
  url: string,
  browser: {
    open(url: string, target: string, features: string): void;
    location: Pick<Location, "assign">;
  },
) {
  switch (new URL(url).protocol) {
    case "http:":
    case "https:":
      browser.open(url, "_blank", "noopener,noreferrer");
      break;
    case "mailto:":
    case "tel:":
      browser.location.assign(url);
      break;
  }
}
