/**
 * Spaces held by a user's own toolshed (serving-loop.md §2, "A space held by
 * the owner's own toolshed"): a toolshed outside the deployment, which holds
 * some of the user's spaces in a store of its own and which the deployment's
 * route does not reach. The user records where each such space is held in
 * their home space's space cell, under `spaceHolders`; a serving runtime
 * serving a space reads the record in its owner's home and reads each
 * recorded space at its holder rather than through the route. The deployment
 * bounds the addresses a record may name by the origins its operator allows.
 * Reads only: nothing is written into a recorded space, here or at its holder.
 */

import type { JSONSchema } from "@commonfabric/api";
import { isPlainObject } from "@commonfabric/js-values/types";
import type { MemorySpace } from "@commonfabric/memory/interface";
import { servedRefusal } from "@commonfabric/memory/v2/client";
import type { Runtime } from "../runtime.ts";
import {
  readHttpOrigin,
  type SpaceHolder,
  type SpaceHolders,
} from "../space-host.ts";
import type { RoutedScope } from "./routed-plane.ts";

export type { SpaceHolder, SpaceHolders } from "../space-host.ts";

/** One origin the operator allows, a host suffix where it starts `*.`. */
type AllowedOrigin = {
  readonly protocol: string;
  readonly port: string;
  /** The host itself, or the suffix after `*.` that a host must end with. */
  readonly host: string;
  readonly wildcard: boolean;
};

/**
 * The origins a deployment allows a user's record to name: HTTP or HTTPS
 * origins, each exact or with a first label of `*`, which allows every host
 * one or more labels deeper with the same scheme and port. Built by
 * {@link parseHolderOrigins}.
 */
export interface HolderOrigins {
  /** The entries as configured, for the startup log. */
  readonly configured: readonly string[];

  /** Whether `origin` is one of the allowed origins. */
  allows(origin: URL): boolean;
}

/**
 * Parses the comma-separated value of the setting that lists the allowed
 * holder origins (`SERVER_EXECUTION_HOLDER_ORIGINS`): the origins it lists, or
 * the reason the first entry that is not one was refused. An absent or blank
 * value allows none, and returns `undefined`.
 */
export function parseHolderOrigins(
  value: string | undefined,
): { origins: HolderOrigins } | { refused: string } | undefined {
  const configured = (value ?? "").split(",").map((entry) => entry.trim())
    .filter((entry) => entry !== "");
  if (configured.length === 0) return undefined;
  const allowed: AllowedOrigin[] = [];
  for (const entry of configured) {
    const read = readHttpOrigin(entry, "allowed holder origin");
    if ("refused" in read) return { refused: `${entry}: ${read.refused}` };
    const { protocol, port, hostname } = read.origin;
    const wildcard = hostname.startsWith("*.");
    const host = wildcard ? hostname.slice(2) : hostname;
    if (host === "" || host.includes("*")) {
      return { refused: `${entry}: only a whole first label may be \`*\`` };
    }
    allowed.push({ protocol, port, host, wildcard });
  }
  return {
    origins: {
      configured,
      allows: (origin) =>
        allowed.some((entry) =>
          entry.protocol === origin.protocol && entry.port === origin.port &&
          (entry.wildcard
            ? origin.hostname.endsWith(`.${entry.host}`)
            : origin.hostname === entry.host)
        ),
    },
  };
}

/**
 * Returns the holders `record`, the value of `owner`'s home space cell's
 * `spaceHolders`, names: each space DID with its holder's origin where
 * `allowed` allows it, which must answer as `owner`, and with the reason it is
 * refused where `allowed` does not or the entry is malformed. Fields the
 * record does not define are ignored.
 */
export function spaceHoldersFromRecord(
  record: unknown,
  owner: MemorySpace,
  allowed: HolderOrigins,
): SpaceHolders {
  const holders = new Map<MemorySpace, SpaceHolder>();
  if (!isPlainObject(record)) return holders;
  for (const [space, entry] of Object.entries(record)) {
    if (!space.startsWith("did:")) continue;
    const address = isPlainObject(entry) ? entry.address : undefined;
    const read = readHttpOrigin(address, "holder address");
    holders.set(
      space as MemorySpace,
      "refused" in read
        ? { refused: `its recorded holder address is refused: ${read.refused}` }
        : allowed.allows(read.origin)
        ? { address: read.origin, audience: owner }
        : {
          refused: `its recorded holder ${read.origin.origin} is not an ` +
            "origin this deployment allows",
        },
    );
  }
  return holders;
}

/** The part of a home space cell this module reads. */
const HOME_RECORD_SCHEMA = {
  type: "object",
  properties: {
    spaceHolders: {
      type: "object",
      additionalProperties: {
        type: "object",
        properties: { address: { type: "string" } },
      },
    },
  },
} as const satisfies JSONSchema;

/**
 * Reads the holders `owner` records in their home space, the space whose DID
 * is the owner's own, through `runtime`. Only the owner's home is read, so a
 * record anywhere else redirects nothing of this owner's. Each holder must
 * answer as `owner`: a session open names the identity of the server that
 * sent its challenge as its audience, so a toolshed under any other identity,
 * another user's among them, gets no open signed for it, whether dialed or
 * reached through a relay at the recorded address.
 */
export async function readSpaceHolders(
  runtime: Runtime,
  owner: MemorySpace,
  allowed: HolderOrigins,
): Promise<SpaceHolders> {
  const cell = runtime.getSpaceCell(owner, HOME_RECORD_SCHEMA);
  await cell.sync();
  return spaceHoldersFromRecord(cell.get()?.spaceHolders, owner, allowed);
}

/**
 * Why a serving runtime writes nothing into `space`, which its owner records
 * as held by their own toolshed, or `undefined` for a space `holders` does not
 * name. A recorded space's writes, event appends and access-list changes are
 * refused here, before anything leaves this process: neither the holder nor
 * the deployment's route is sent one, so no store is created for the space on
 * either side.
 */
export function heldSpaceWriteRefusal(
  holders: SpaceHolders | undefined,
  space: MemorySpace,
): string | undefined {
  return holders?.has(space) === true
    ? `space ${space} is held by its owner's own toolshed, which a serving ` +
      "runtime only reads"
    : undefined;
}

/**
 * `scope` with every append, commit, access-list change and watch in a space
 * `holders` names refused as its owner refuses one (`isServedRefusal()` with
 * code `refused`), so the outbox and the wave treat it as the deterministic
 * refusal it is. A watch would open a session in the space through the
 * route, which reads it from the deployment rather than its holder.
 */
export function refusingHeldSpaces(
  scope: RoutedScope,
  holders: SpaceHolders,
): RoutedScope {
  const refused = (space: MemorySpace): Promise<never> | undefined => {
    const refusal = heldSpaceWriteRefusal(holders, space);
    return refusal === undefined
      ? undefined
      : Promise.reject(servedRefusal("refused", refusal));
  };
  return {
    append: (space, entry) => refused(space) ?? scope.append(space, entry),
    commit: (space, batch) => refused(space) ?? scope.commit(space, batch),
    acl: (space, change) => refused(space) ?? scope.acl(space, change),
    watchDocument: (space, id, onChange) =>
      refused(space) ?? scope.watchDocument(space, id, onChange),
    dispose: () => scope.dispose(),
  };
}
