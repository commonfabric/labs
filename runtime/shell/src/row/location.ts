/** Product navigation beside one canonical address component. */

import {
  isUrlParameter,
  type UrlParameters,
} from "@commonfabric/client/render";
import { rowPath } from "@commonfabric/client/address";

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
  const url = new URL(rowPath(state.address, state.embed), base);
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
 * Reads only a location the canonical writer could produce. The path and query
 * are compared after percent-decoding, since a chat app or a carrier may
 * escape a character such as `~` that the writer leaves bare (SHARE-29).
 */
export function readLocation(url: URL): RowLocation {
  const embed = url.pathname.startsWith("/.embed/");
  const address = decodeURIComponent(url.pathname.split("/").at(-1)!);
  const panel = url.searchParams.get("panel");
  if (
    panel !== null && panel !== "members" && panel !== "history" &&
    panel !== "inspector"
  ) throw new Error("Unknown panel");
  const shared = new URLSearchParams(url.hash.slice(1));
  const parameters = new Map(shared);
  const state: RowLocation = {
    address,
    embed,
    ...(panel ? { panel } : {}),
    ...(parameters.size ? { parameters } : {}),
  };
  const canonical = rowLocation(url, state);
  const page = ({ pathname, search }: URL) =>
    decodeURIComponent(pathname + search);
  if (
    page(canonical) !== page(url) || url.hash.length > fragmentLimit ||
    parameters.size !== shared.size
  ) {
    throw new Error("Invalid row location");
  }
  return state;
}

/**
 * Lets the pattern on the page read and change the parameters of its URL. A
 * change drops every parameter the pattern has not claimed, and leaves out a
 * value too long to be in a link.
 */
export function pageParameters(
  state: RowLocation,
  replace: (url: URL) => void,
): UrlParameters {
  const claimed = new Set<string>();
  // One control can change the URL before another has read its own value.
  const opened = state.parameters;
  const current = () => state.parameters ?? new Map<string, string>();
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
      if (value !== undefined) next.set(name, value);
      const link = () =>
        rowLocation(new URL(location.href), { ...state, parameters: next });
      let url = link();
      if (url.hash.length > fragmentLimit) {
        next.delete(name);
        url = link();
      }
      state.parameters = next;
      if (url.href !== location.href) replace(url);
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
