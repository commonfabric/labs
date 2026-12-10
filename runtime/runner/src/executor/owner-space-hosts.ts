/**
 * Spaces hosted by a user's own toolshed (serving-loop.md §2, "A space hosted
 * by the owner's own toolshed"): a toolshed outside the deployment, which
 * keeps some of the user's spaces in a store of its own and which the
 * deployment's route does not reach. The user's home space site table records
 * where each space lives (`siteTableSchema`); a serving runtime serving a
 * space reads the table in its owner's home and reads each space whose
 * recorded host is an origin the deployment's operator allows at that host
 * rather than through the route. Reads only: nothing is written into such a
 * space, here or at its host.
 */

import { siteTableCause, siteTableSchema } from "@commonfabric/home-schemas";
import type { MemorySpace } from "@commonfabric/memory/interface";
import { servedRefusal } from "@commonfabric/memory/v2/client";
import type { Runtime } from "../runtime.ts";
import {
  type OwnerSpaceHost,
  type OwnerSpaceHosts,
  readHttpOrigin,
} from "../space-host.ts";
import type { RoutedScope } from "./routed-plane.ts";

export type { OwnerSpaceHost, OwnerSpaceHosts } from "../space-host.ts";

/** One origin the operator allows, a host suffix where it starts `*.`. */
type AllowedOrigin = {
  readonly protocol: string;
  readonly port: string;
  /** The host itself, or the suffix after `*.` that a host must end with. */
  readonly host: string;
  readonly wildcard: boolean;
};

/**
 * The origins at which a deployment reads a space its owner's site table
 * records: HTTP or HTTPS
 * origins, each exact or with a first label of `*`, which allows every host
 * one or more labels deeper with the same scheme and port. Built by
 * {@link parseSpaceHostOrigins}.
 */
export interface SpaceHostOrigins {
  /** The entries as configured, for the startup log. */
  readonly configured: readonly string[];

  /** Whether `origin` is one of the allowed origins. */
  allows(origin: URL): boolean;
}

/**
 * Parses the comma-separated value, or the entries, of the setting that lists the allowed
 * space host origins (`SERVER_EXECUTION_SPACE_HOST_ORIGINS`): the origins it
 * lists, or the reason the first entry that is not one was refused. An absent or blank
 * value allows none, and returns `undefined`.
 */
export function parseSpaceHostOrigins(
  value: string | readonly string[] | undefined,
): { origins: SpaceHostOrigins } | { refused: string } | undefined {
  const entries = typeof value === "string" ? value.split(",") : value ?? [];
  const configured = entries.map((entry) => entry.trim())
    .filter((entry) => entry !== "");
  if (configured.length === 0) return undefined;
  const allowed: AllowedOrigin[] = [];
  for (const entry of configured) {
    const read = readHttpOrigin(entry, "allowed space host origin");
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
 * Returns the spaces `table`, `owner`'s home space site table, records at an
 * origin `allowed` allows, each with that origin and `owner` as the identity
 * its toolshed must answer as. The table's last row for a space with a valid
 * origin decides, as it does for a browser's runtime; a space whose deciding
 * row names any other origin, the deployment's own among them, is not hosted
 * by the owner's toolshed, and is read where it would be without the table,
 * as is the owner's home itself.
 */
export function ownerSpaceHostsFromSiteTable(
  table: unknown,
  owner: MemorySpace,
  allowed: SpaceHostOrigins,
): OwnerSpaceHosts {
  const latest = new Map<MemorySpace, URL>();
  for (const row of Array.isArray(table) ? table : []) {
    const space = row?.did;
    if (typeof space !== "string" || !space.startsWith("did:")) continue;
    // The table lives in the owner's home, which is read where the
    // deployment reads it before any of the table's rows apply.
    if (space === owner) continue;
    const read = readHttpOrigin(row.host, "space host");
    if ("refused" in read) continue;
    latest.set(space as MemorySpace, read.origin);
  }
  const hosts = new Map<MemorySpace, OwnerSpaceHost>();
  for (const [space, origin] of latest) {
    if (allowed.allows(origin)) {
      hosts.set(space, { address: origin, audience: owner });
    }
  }
  return hosts;
}

/**
 * Reads the spaces `owner`'s home space site table records at an allowed
 * origin, through `runtime`. Only the owner's home is read, so a row anywhere
 * else redirects nothing of this owner's. Each host must answer as `owner`: a
 * session open names the identity of the server that sent its challenge as
 * its audience, so a toolshed under any other identity, another user's among
 * them, gets no open signed for it, whether dialed or reached through a relay
 * at the recorded origin.
 */
export async function readOwnerSpaceHosts(
  runtime: Runtime,
  owner: MemorySpace,
  allowed: SpaceHostOrigins,
): Promise<OwnerSpaceHosts> {
  const table = runtime.getCell(owner, siteTableCause(owner), siteTableSchema);
  await table.sync();
  return ownerSpaceHostsFromSiteTable(table.get(), owner, allowed);
}

/**
 * Why a serving runtime writes nothing into `space`, which its owner's own
 * toolshed hosts, or `undefined` for a space `hosts` does not name. Such a
 * space's writes, event appends and access-list changes are refused here,
 * before anything leaves this process: neither its host nor the deployment's
 * route is sent one, so no store is created for the space on either side.
 */
export function ownerHostedWriteRefusal(
  hosts: OwnerSpaceHosts | undefined,
  space: MemorySpace,
): string | undefined {
  return hosts?.has(space) === true
    ? `space ${space} is hosted by its owner's own toolshed, which a ` +
      "serving runtime only reads"
    : undefined;
}

/**
 * `scope` with every append, commit, access-list change and watch in a space
 * `hosts` names refused as its owner refuses one (`isServedRefusal()` with
 * code `refused`), so the outbox and the wave treat it as the deterministic
 * refusal it is. A watch would open a session in the space through the
 * route, which reads it from the deployment rather than its host.
 */
export function refusingOwnerHostedSpaces(
  scope: RoutedScope,
  hosts: OwnerSpaceHosts,
): RoutedScope {
  return refusingSpaces(
    scope,
    (space) => ownerHostedWriteRefusal(hosts, space),
  );
}

/**
 * `scope` with every append, commit, access-list change and watch in a space
 * for which `refusal` gives a reason refused with that reason, as its owner
 * refuses one (`isServedRefusal()` with code `refused`).
 */
export function refusingSpaces(
  scope: RoutedScope,
  refusal: (space: MemorySpace) => string | undefined,
): RoutedScope {
  const refused = (space: MemorySpace): Promise<never> | undefined => {
    const reason = refusal(space);
    return reason === undefined
      ? undefined
      : Promise.reject(servedRefusal("refused", reason));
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
