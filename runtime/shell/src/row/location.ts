/** Product navigation beside one canonical address component. */

import { rowPath } from "@commonfabric/row-client/address";

/** State local to the shell displaying a canonical address. */
export interface RowLocation {
  /** The full canonical address, including its deployment. */
  address: string;

  /** Shell chrome visible beside the pattern. */
  panel?: "members" | "history" | "inspector";

  /** Whether to preserve the embedding route. */
  embed: boolean;
}

/** Builds a fresh location without inheriting the previous query or fragment. */
export function rowLocation(base: URL, state: RowLocation) {
  const url = new URL(rowPath(state.address, state.embed), base);
  if (state.panel) {
    if (!["members", "history", "inspector"].includes(state.panel)) {
      throw new Error("Unknown panel");
    }
    url.searchParams.set("panel", state.panel);
  }
  return url;
}

/** Reads only a location the canonical writer could produce. */
export function readLocation(url: URL): RowLocation {
  const embed = url.pathname.startsWith("/.embed/");
  const address = decodeURIComponent(url.pathname.split("/").at(-1)!);
  const panel = url.searchParams.get("panel");
  if (
    panel !== null && panel !== "members" && panel !== "history" &&
    panel !== "inspector"
  ) throw new Error("Unknown panel");
  const state: RowLocation = { address, embed, ...(panel ? { panel } : {}) };
  if (rowLocation(url, state).href !== url.href) {
    throw new Error("Invalid row location");
  }
  return state;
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
