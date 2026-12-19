/** Transfers unconfirmed gestures to a replacement engine build. */

import type {
  PendingEventsStore,
  UnconfirmedAction,
} from "../host/pending-events.ts";
import { verifyPrincipalSignature } from "../identity/mod.ts";
import type { EndSession } from "../protocol/mod.ts";
import { loadBuild } from "./manifest.ts";

/** Reads the deployment's current build in publication order. */
export async function newestBuild(
  base: URL,
  identity?: string,
  request = fetch,
  scope: "startup" | "complete" = "complete",
) {
  const response = await request(new URL("/.well-known/cf-server", base), {
    credentials: "omit",
    cache: "no-store",
    redirect: "error",
  });
  if (!response.ok) throw new Error("Server description unavailable");
  const { signature, ...description } = await response.json();
  const bytes = new TextEncoder().encode(
    "cf-row/description\0" + base.host + "\0" + JSON.stringify(description),
  );
  if (
    (identity !== undefined && description.identity !== identity) ||
    typeof description.identity !== "string" || typeof signature !== "string" ||
    !verifyPrincipalSignature(
      description.identity,
      bytes,
      Uint8Array.fromHex(signature),
    )
  ) throw new Error("Invalid server description signature");
  const path = description.builds?.[0]?.manifest;
  if (
    typeof path !== "string" ||
    !/^\/assets\/[a-f0-9]{64}\/build-manifest\.json$/.test(path)
  ) {
    throw new Error("Missing current engine build");
  }
  return await loadBuild(new URL(path, base), request, scope);
}

/** Handles a terminal session message after the host has paused submissions. */
export async function reloadForUpdate(
  message: EndSession,
  store: PendingEventsStore,
  reload: () => void,
  unconfirmed: (
    actions: readonly UnconfirmedAction[],
    proceed: () => void,
    error: unknown,
  ) => void,
) {
  if (
    message.kind === "closing"
      ? message.reason !== "features"
      : message.reason !== "update-required"
  ) return false;
  const result = await store.persist();
  if (result.saved) reload();
  else {
    let chosen = false;
    unconfirmed(result.actions, () => {
      if (chosen) return;
      chosen = true;
      reload();
    }, result.error);
  }
  return true;
}
