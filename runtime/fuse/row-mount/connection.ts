/** Selects the signed row transport and binds reconnects to one principal. */

import { parseAddressLenient } from "@commonfabric/row-client/address";
import {
  type Bytes,
  decodeControl,
  encodeControl,
} from "@commonfabric/row-client/protocol";

import {
  authenticateSocket,
  sessionSocket,
} from "../../row-client/src/host/transport.ts";
import {
  encodeScope,
  fullScope,
  type LabelBound,
  parseDid,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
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
    !parseDid(description.identity) || typeof description.socket !== "string" ||
    typeof description.signature !== "string"
  ) throw new MountError("EACCES");
  return description.identity;
}

/** Adds the protocol's optional scope only to Open. Renewal and signature
 * verification remain owned by the shared row transport. */
function scoped(socket: WebSocket, scope: Bytes, chain: readonly Bytes[]) {
  return new Proxy(socket, {
    get(target, key) {
      if (key === "send") {
        return (bytes: Bytes) => {
          const control = decodeControl(bytes);
          target.send(
            control.kind === "open"
              ? encodeControl({ ...control, scope, chain })
              : bytes,
          );
        };
      }
      const value = Reflect.get(target, key, target);
      return typeof value === "function" ? value.bind(target) : value;
    },
    set(target, key, value) {
      return Reflect.set(target, key, value, target);
    },
  });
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
  try {
    const welcome = await authenticateSocket(
      scope ? scoped(socket, scope, chain) : socket,
      { key, identity },
    );
    let bootstrap: RowPeer["bootstrap"];
    if (!delegation) {
      const response = await fetch(new URL("/api/bootstrap", origin), {
        redirect: "error",
        credentials: "omit",
        headers: { Authorization: "Bearer " + welcome.token.toHex() },
      });
      if (response.ok) {
        const { spaceId, instances } = await response.json();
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
      listen(deliver, lost) {
        socket.onmessage = ({ data }) => deliver(new Uint8Array(data));
        socket.onclose = lost;
        if (socket.readyState !== WebSocket.OPEN) lost();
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
    throw error;
  }
}

/** Selects the mount before any legacy connection is created. */
export async function selectRowMount(
  base: string,
  seedFile: string,
  names: string[],
  readBound?: string,
  delegationFile?: string,
  journalDirectory = seedFile + ".row-writes",
) {
  const identity = await rowServer(base);
  if (!identity) return;
  const key = new SigningKey(await Deno.readFile(seedFile));
  const spaces = names.length
    ? names.map((name) => name === "home" ? key.did : name)
    : [key.did];
  if (spaces.some((did) => !parseDid(did))) throw new MountError("EINVAL");
  const authority = parseAddressLenient("cf://" + new URL(base).host).authority;
  const reads = readBound === "public" ? [] : readBound?.split(",").sort();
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
