/** Transfers unconfirmed gestures to a replacement engine build. */

import type {
  PendingEventsStore,
  UnconfirmedAction,
} from "../host/pending-events.ts";
import { verifyDescription } from "../identity/mod.ts";
import type { EndSession } from "../protocol/mod.ts";
import { understoodFeatures } from "../trusted/interaction.ts";
import { loadBuild } from "./manifest.ts";

/** Signals a failed description transfer that the shell can retry. */
export class DeploymentUnavailable extends Error {}

/** Signed response gathered while a navigation loads its shell module. */
export interface SignedDescription {
  /** Origin that served the description. */
  readonly origin: string;

  /** Original signed JSON for the receiving build to verify. */
  readonly body: string;

  /** Monotonic time when the response headers arrived. */
  readonly received: number;

  /** Deployment clock at the time of the response. */
  readonly date: number;
}

/** Reads the response before parsing so a broken transfer remains retryable. */
async function readDescription(
  base: URL,
  request: typeof fetch,
): Promise<SignedDescription> {
  function unavailable(cause: unknown): never {
    throw new DeploymentUnavailable("Server description unavailable", {
      cause,
    });
  }
  let response: Response;
  try {
    response = await request(new URL("/.well-known/cf-server", base), {
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
    });
  } catch (cause) {
    return unavailable(cause);
  }
  if (!response.ok) {
    const error = new Error(
      "Server description unavailable (HTTP " + response.status + ")",
    );
    if (response.status === 429 || response.status >= 500) unavailable(error);
    throw error;
  }
  return {
    origin: base.origin,
    received: performance.now(),
    date: Date.parse(response.headers.get("Date") ?? ""),
    body: await response.text().catch(unavailable),
  };
}

/** Verifies the description against the current authority and optional pin. */
export async function deploymentDescription(
  base: URL,
  identity?: string,
  request = fetch,
  initial?: SignedDescription,
) {
  if (initial) {
    const checked = checkDescription(base, identity, initial);
    // The module download can outlast the description's signed lifetime.
    const age = performance.now() - initial.received;
    const lifetime = checked.description.validFor;
    if (Number.isSafeInteger(lifetime) && age >= 0 && age < lifetime) {
      return checked;
    }
    identity ??= checked.description.identity;
  }
  return checkDescription(
    base,
    identity,
    await readDescription(base, request),
  );
}

const understood: ReadonlySet<string> = new Set(understoodFeatures);

/** Checks the signed authority and optional pin before using any metadata. */
function checkDescription(
  base: URL,
  identity: string | undefined,
  signed: SignedDescription,
) {
  if (signed.origin !== base.origin) {
    throw new Error("Unexpected deployment origin");
  }
  const body = JSON.parse(signed.body);
  const requires: unknown = body?.requires;
  if (
    !Array.isArray(requires) ||
    !requires.every((feature): feature is string => typeof feature === "string")
  ) throw new Error("Invalid description requirements");
  // deno-lint-ignore no-explicit-any
  const description: any = verifyDescription(base.host, body);
  if (description === undefined) {
    // A deployment that requires a feature this client lacks may sign its
    // description in a form the client cannot read. The client then reports
    // what the deployment would answer to its `open` (CONN-7).
    const absent = requires.filter((feature) => !understood.has(feature));
    throw new Error(
      absent.length
        ? "update-required " + absent.join(", ")
        : "Invalid server description signature",
    );
  }
  if (identity !== undefined && description.identity !== identity) {
    throw new Error("Invalid server description signature");
  }
  return {
    description,
    signed,
    received: signed.received,
    date: signed.date,
  };
}

/** Reads the deployment's current build in publication order. */
export async function newestBuild(
  base: URL,
  identity?: string,
  request = fetch,
  scope: "startup" | "complete" = "complete",
) {
  const { description, signed } = await deploymentDescription(
    base,
    identity,
    request,
  );
  const path = description.builds?.[0]?.manifest;
  if (
    typeof path !== "string" ||
    !/^\/assets\/[a-f0-9]{64}\/build-manifest\.json$/.test(path)
  ) {
    throw new Error("Missing current engine build");
  }
  const build = await loadBuild(new URL(path, base), request, scope);
  return { ...build, signedDescription: signed };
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
  await storeThenReload(store, reload, unconfirmed);
  return true;
}

/**
 * Stores the unconfirmed actions, then calls `reload`. If they cannot be
 * stored, `unconfirmed` gets them, and `reload` runs once the person proceeds.
 */
export async function storeThenReload(
  store: PendingEventsStore,
  reload: () => void,
  unconfirmed: (
    actions: readonly UnconfirmedAction[],
    proceed: () => void,
    error: unknown,
  ) => void,
) {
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
}
