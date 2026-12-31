/** Selects the signed row transport and binds reconnects to one principal. */

import { parseAddressLenient } from "@commonfabric/client/address";
import { type EndSession, invitesBack } from "@commonfabric/client/protocol";
import {
  authenticateSocket,
  bindBootstrapKey,
  onSigningLookup,
  sessionSocket,
  signSocketInvocation,
} from "../../client/src/host/transport.ts";
import {
  encodeScope,
  fullScope,
  type LabelBound,
  parseDid,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { MountError, type RowPeer } from "./peer.ts";
import { RowMountVfs } from "./vfs.ts";

/** Returns the advertised row identity. Session discovery verifies its signature before use. */
export async function rowServer(base: string, request = fetch) {
  const response = await request(new URL("/.well-known/cf-server", base), {
    credentials: "omit",
    redirect: "error",
    cache: "no-store",
  });
  if (
    response.status === 404 ||
    response.headers.get("content-type")?.includes("text/html")
  ) {
    await response.body?.cancel();
    return;
  }
  if (!response.ok) {
    await response.body?.cancel();
    throw new MountError("EAGAIN");
  }
  const description = await response.json();
  if (description.kind === "legacy") return;
  if (
    typeof description.identity !== "string" ||
    !parseDid(description.identity) || typeof description.socket !== "string"
  ) throw new MountError("EACCES");
  return description.identity;
}

/** Accepts public data or a nonempty conjunction of distinct principals. */
export function readCeiling(value: string): LabelBound {
  if (value === "public") return [];
  const ids = value.split(",").sort();
  if (ids.some((id, index) => !parseDid(id) || ids[index - 1] === id)) {
    throw new MountError("EINVAL");
  }
  return ids;
}

/** Signed CRAB links and a narrower sandbox scope, checked by the deployment. */
export interface MountDelegation {
  /** Canonical encoded links in issuer order, as hex. */
  chain: string[];
  /** Maximum requested role, defaulting to reader. */
  role?: "owner" | "writer" | "reader";
  /** Allowed lineage and verb pairs, defaulting to no verbs. */
  verbs?: [string, string][] | "all";
  /** Spaces named in the mount. */
  spaces: string[];
}

/**
 * Returns the failure of operations after the server ended or refused the
 * session. Only `EAGAIN` lets the mount connect again by itself, so a reason
 * that is not listed here stops it, unless the server states a time with a
 * reason that this client does not know (CONN-27).
 */
function endError(end: EndSession) {
  const reason = [
    end.reason,
    ...(end.kind === "refused" ? end.features : []),
  ].join(" ");
  if (invitesBack(end)) {
    const retryAt = Date.now() + end.retryAfterMs;
    return new MountError("EAGAIN", undefined, reason, retryAt);
  }
  switch (end.reason) {
    case "restart":
    case "expired":
    case "unavailable":
      return new MountError("EAGAIN", undefined, reason);
    case "authority":
    case "authentication":
      return new MountError("EACCES", undefined, reason);
    default:
      return new MountError("EIO", undefined, reason);
  }
}

/** Opens a row-only session. A refused read ceiling is never retried without it. */
export async function openRowPeer(
  base: string,
  key: SigningKey,
  identity: string,
  reads?: LabelBound,
  delegation?: MountDelegation,
): Promise<RowPeer> {
  const origin = new URL(base);
  const chain = delegation?.chain.map((hex) => Uint8Array.fromHex(hex)) ?? [];
  if (delegation && (!chain.length || !reads || !delegation.spaces.length)) {
    throw new MountError("EINVAL");
  }
  const scope = reads && encodeScope(
    delegation
      ? {
        spaces: [...delegation.spaces].sort(),
        role: delegation.role ?? "reader",
        reads,
        further: false,
        verbs: delegation.verbs === "all"
          ? "all"
          : (delegation.verbs ?? []).map((
            [id, name],
          ) => [Uint8Array.fromHex(id), name]),
      }
      : { ...fullScope, reads, further: false },
  );
  const socket = await sessionSocket(base, identity);
  let ended: MountError | undefined;
  let lost: ((error?: MountError) => void) | undefined;
  // The reason arrives while the socket is still open. Passing it on at once
  // keeps a send on the closing socket from reporting a lost connection.
  const onEnd = (message: EndSession) => {
    ended = endError(message);
    lost?.(ended);
  };
  try {
    const welcome = await authenticateSocket(
      socket,
      { key, identity, scope, chain, onEnd },
    );
    let bootstrap: RowPeer["bootstrap"];
    if (!delegation) {
      const response = await fetch(new URL("/api/bootstrap", origin), {
        redirect: "error",
        credentials: "omit",
        headers: { Authorization: "Bearer " + welcome.token.toHex() },
      });
      if (response.ok) {
        const metadata = await response.json();
        bindBootstrapKey(socket, metadata);
        const { spaceId, instances } = metadata;
        const root = instances?.[0];
        if (
          root && /^[a-f0-9]{64}$/.test(spaceId) &&
          /^[a-f0-9]{64}$/.test(root.instanceId) &&
          Number.isInteger(root.rootViewId)
        ) bootstrap = { spaceId, root };
      } else await response.body?.cancel();
    }
    if (socket.readyState !== WebSocket.OPEN) throw new MountError("EAGAIN");
    return {
      binding: JSON.stringify([
        origin.origin,
        key.did,
        identity,
        scope?.toHex(),
        chain.map((link) => link.toHex()),
      ]),
      bootstrap,
      sign: (request, signal) =>
        signSocketInvocation(socket, request, false, signal),
      listen(deliver, close, consumed) {
        lost = close;
        if (consumed) onSigningLookup(socket, consumed);
        socket.onmessage = ({ data }) => deliver(new Uint8Array(data));
        socket.onclose = () => close(ended);
        if (socket.readyState !== WebSocket.OPEN) close(ended);
      },
      send(bytes) {
        if (socket.readyState !== WebSocket.OPEN) {
          throw new MountError("EAGAIN");
        }
        socket.send(bytes);
      },
      close() {
        socket.close();
      },
    };
  } catch (error) {
    socket.close();
    throw ended ?? error;
  }
}

/** Selects the mount before any legacy connection is created. */
export async function selectRowMount(
  base: string,
  seedFile: string,
  names: string[],
  deployment: string | undefined,
  readBound?: string,
  delegationFile?: string,
  journalDirectory = seedFile + ".row-writes",
) {
  const identity = await rowServer(base);
  if (!identity && deployment === undefined) return;
  if (!deployment || deployment !== identity) throw new MountError("EACCES");
  const key = new SigningKey(await Deno.readFile(seedFile));
  const spaces = names.length
    ? names.map((name) => name === "home" ? key.did : name)
    : [key.did];
  if (spaces.some((did) => !parseDid(did))) throw new MountError("EINVAL");
  const authority = parseAddressLenient("cf://" + new URL(base).host).authority;
  const reads = readBound === undefined ? undefined : readCeiling(readBound);
  const delegation = delegationFile === undefined
    ? undefined
    : { ...JSON.parse(await Deno.readTextFile(delegationFile)), spaces };
  const reopen = () => openRowPeer(base, key, identity, reads, delegation);
  const peer = await reopen();
  try {
    const mount = new RowMountVfs(peer, {
      authority,
      spaces,
      reopen,
      journalDirectory,
    });
    await mount.recover();
    return mount;
  } catch (error) {
    peer.close();
    throw error;
  }
}
