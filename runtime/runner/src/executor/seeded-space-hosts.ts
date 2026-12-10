/**
 * Spaces at a host the launch names (serving-loop.md §2, "A space at a host
 * the launch names"): a runtime whose own key owns spaces another server
 * holds, such as a person's own toolshed, running under that person's key,
 * whose home space their deployment holds. The operator names each such
 * space's host when the process starts (`SERVER_EXECUTION_SPACE_HOSTS`), and
 * every serving runtime's storage manager seeds its `spaceHostMap` with
 * them, so a session in one is an ordinary one at that host, signed by the
 * runtime's own key, rather than one through the route, which would place
 * the space on this process's store. Reads only: nothing is written into
 * such a space from here.
 */

import type { MemorySpace } from "@commonfabric/memory/interface";
import { isWellFormedDID } from "@commonfabric/identity/did";
import { protectedOnItsWay, readHttpOrigin } from "../space-host.ts";
import { refusingSpaces } from "./owner-space-hosts.ts";
import type { RoutedScope } from "./routed-plane.ts";

/** Each space at a host the launch names, with that host's origin. */
export type SeededSpaceHosts = Readonly<Record<string, string>>;

/**
 * Parses the comma-separated value, or the entries, of the setting that names
 * spaces' hosts (`SERVER_EXECUTION_SPACE_HOSTS`): each entry a space's DID,
 * `=`, and an HTTPS origin, or an HTTP one on this machine: the process
 * signs its sessions there with its own key, so nothing between it and the
 * host may take the signed open to another server. Returns the hosts, or the reason the
 * first entry that is not one was refused. An absent or blank value names
 * none, and returns `undefined`.
 */
export function parseSeededSpaceHosts(
  value: string | readonly string[] | undefined,
): { hosts: SeededSpaceHosts } | { refused: string } | undefined {
  const entries = typeof value === "string" ? value.split(",") : value ?? [];
  const configured = entries.map((entry) => entry.trim())
    .filter((entry) => entry !== "");
  if (configured.length === 0) return undefined;
  const hosts: Record<string, string> = {};
  for (const entry of configured) {
    const separator = entry.lastIndexOf("=");
    const space = entry.slice(0, Math.max(separator, 0)).trim();
    if (!isWellFormedDID(space)) {
      return { refused: `${entry}: not a space's DID, \`=\` and an origin` };
    }
    if (space in hosts) {
      return { refused: `${entry}: ${space} is named twice` };
    }
    const read = readHttpOrigin(
      entry.slice(separator + 1).trim(),
      "space host",
    );
    if ("refused" in read) return { refused: `${entry}: ${read.refused}` };
    if (!protectedOnItsWay(read.origin)) {
      return { refused: `${entry}: an HTTP host must be on this machine` };
    }
    hosts[space] = read.origin.origin;
  }
  return { hosts };
}

/**
 * Why a serving runtime writes nothing into `space`, which `hosts` names, or
 * `undefined` for a space it does not name. A served write crosses as the
 * deployment's delegating identity, which the space's host does not list
 * (04-protocol.md §4.3.12–§4.3.13), so it is refused here, before anything
 * leaves this process: neither that host nor the route is sent one, so no
 * copy of the space is made on this process's store.
 */
export function seededSpaceWriteRefusal(
  hosts: ReadonlyMap<MemorySpace, string>,
  space: MemorySpace,
): string | undefined {
  const host = hosts.get(space);
  return host !== undefined
    ? `space ${space} is held at ${host}, which a serving runtime only reads`
    : undefined;
}

/**
 * `scope` with every append, commit, access-list change and watch in a space
 * `hosts` names refused (`seededSpaceWriteRefusal()`). A watch would open a
 * session in the space through the route, which reads it from this
 * process's store rather than its host.
 */
export function refusingSeededSpaces(
  scope: RoutedScope,
  hosts: ReadonlyMap<MemorySpace, string>,
): RoutedScope {
  return refusingSpaces(
    scope,
    (space) => seededSpaceWriteRefusal(hosts, space),
  );
}
