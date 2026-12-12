/**
 * Records the root delegation of every space that owns itself and has none
 * recorded yet, from the delegation records the stores hold
 * (`docs/specs/profile-delegation.md`, "The root delegation is recorded").
 *
 * A space created to own itself before its genesis could name its root
 * delegation has the root recorded the first time an admitted open presents
 * it. This records it without waiting for that open: the space that created
 * it holds the delegation in a record keyed by the created space, and a
 * delegation the space's own key signed over that space, which nothing but
 * that key can produce, is its root.
 */

import { toFileUrl } from "@std/path";

import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { isFabricPlainObject } from "@commonfabric/data-model";
import { isDID } from "@commonfabric/identity/did";
import type { MemorySpace } from "../interface.ts";
import { aclDocId, isACL } from "../acl.ts";
import { listSpaceStores, spaceStorePath } from "./dump.ts";
import * as Engine from "./engine.ts";
import { readSpaceKind } from "./genesis-root.ts";
import { rootDelegationOf } from "./session-open-auth.ts";

export type RootDelegationBackfillOptions = {
  /** The memory stores to read and record in. */
  stores: readonly URL[];

  /**
   * The id of the document in which a space records the delegations it holds
   * over `space`, which is the same in every space.
   */
  recordId: (space: MemorySpace) => string;

  /** Root delegations found elsewhere, such as another server's stores. */
  roots?: readonly Uint8Array[];

  /**
   * Spaces whose records to look for besides the stores' own, such as those
   * another server's run found missing.
   */
  lookFor?: readonly MemorySpace[];

  /**
   * Whether the deployment holding the stores has not passed the
   * post-quantum identity plan's cut-over. A root is recorded on a signature
   * made with an Ed25519 key alone, which counts only before cut-over, so a
   * run not told this throws before reading anything.
   */
  beforeCutOver: boolean;
};

export type RootDelegationBackfill = {
  /** The spaces whose root this run recorded, with its CID. */
  recorded: { space: string; cid: string }[];

  /**
   * Every root delegation found that verifies, in the stores' records or in
   * `roots`, recorded here or not, for another server to record from.
   */
  found: Uint8Array[];

  /** The spaces the run looked for a root for and found none. */
  missing: MemorySpace[];

  /** Spaces for which more than one root delegation was found. */
  ambiguous: MemorySpace[];
};

/**
 * Records the root delegation of each space in `options.stores` that owns
 * itself through one: its access list makes its own DID OWNER, it declares a
 * kind, as a profile does, it has history, and it records no root. The root
 * is recorded when exactly one delegation the space's key issued over the
 * space, covering a session open and never expiring, is found in the stores'
 * delegation records or in `options.roots`. A space that declares no kind is
 * left alone, since a Home's user can issue such a delegation over the Home
 * and its holder could write it where a record would be read. Each store is
 * opened and closed in turn, and the record is written as the memory server
 * writes it, so a server holding the stores may run meanwhile. A space
 * recording a root keeps it, and the root reported is the one it records.
 */
export async function backfillRootDelegations(
  options: RootDelegationBackfillOptions,
): Promise<RootDelegationBackfill> {
  if (!options.beforeCutOver) {
    throw new Error(
      "Root delegations are recorded only before cut-over, when a signature " +
        "made with an Ed25519 key alone still counts",
    );
  }
  const stores = options.stores.flatMap((store) =>
    listSpaceStores(store).flatMap(({ space }) => {
      const path = spaceStorePath(store, space);
      return path === null ? [] : [{ space, url: toFileUrl(path) }];
    })
  );

  const candidates = new Map<MemorySpace, URL>();
  for (const { space, url } of stores) {
    await withEngine(url, (engine) => {
      const acl = Engine.readState(engine, { id: aclDocId(space) })?.document
        ?.value;
      if (
        isDID(space) && Engine.serverSeq(engine) > 0 &&
        readSpaceKind(engine) !== undefined &&
        Engine.recordedRootDelegation(engine) === undefined &&
        isACL(acl) && acl[space] === "OWNER"
      ) {
        candidates.set(space, url);
      }
    });
  }

  const roots = new Map<string, Map<string, Uint8Array>>();
  const consider = async (bytes: Uint8Array): Promise<void> => {
    const delegation = await rootDelegationOf(bytes);
    if (delegation === undefined) return;
    const space = delegation.payload.iss;
    const byCid = roots.get(space) ?? new Map<string, Uint8Array>();
    byCid.set(delegation.cid, delegation.bytes);
    roots.set(space, byCid);
  };
  for (const bytes of options.roots ?? []) await consider(bytes);
  const records = [
    ...new Set([...candidates.keys(), ...(options.lookFor ?? [])]),
  ].map((space) => options.recordId(space));
  for (const { url } of stores) {
    const held = await withEngine(url, (engine) =>
      records.flatMap((id) => {
        const value = Engine.readState(engine, { id })?.document?.value;
        const delegations = isFabricPlainObject(value)
          ? value.delegations
          : undefined;
        return Array.isArray(delegations)
          ? delegations.flatMap((delegation) =>
            delegation instanceof FabricBytes ? [delegation.slice()] : []
          )
          : [];
      }));
    for (const bytes of held) await consider(bytes);
  }

  const result: RootDelegationBackfill = {
    recorded: [],
    found: [...roots.values()].flatMap((byCid) => [...byCid.values()]),
    missing: [],
    ambiguous: [],
  };
  for (const [space, url] of candidates) {
    const found = [...(roots.get(space)?.keys() ?? [])];
    if (found.length === 0) {
      result.missing.push(space);
    } else if (found.length > 1) {
      result.ambiguous.push(space);
    } else {
      // An open may have recorded a root since the store was read.
      const cid = await withEngine(url, (engine) => {
        Engine.recordRootDelegation(engine, found[0]);
        return Engine.recordedRootDelegation(engine);
      });
      if (cid !== undefined) result.recorded.push({ space, cid });
    }
  }
  return result;
}

/** Opens the store at `url`, runs `use` on it, and closes it. */
async function withEngine<T>(
  url: URL,
  use: (engine: Engine.Engine) => T,
): Promise<T> {
  const engine = await Engine.open({ url });
  try {
    return use(engine);
  } finally {
    Engine.close(engine);
  }
}
