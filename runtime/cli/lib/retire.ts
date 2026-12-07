import {
  decodeDelegation,
  DelegationError,
  legacySpaceDid,
  verifyDelegation,
} from "@commonfabric/identity";
import { isWellFormedDID } from "@commonfabric/identity/did";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { ACL, DID } from "@commonfabric/memory/acl";
import { isDeletedSpaceError } from "@commonfabric/memory/v2/client";
import {
  ACLManager,
  type JSONSchema,
  type Runtime,
} from "@commonfabric/runner";
import type { AclConnectionDeps } from "./acl.ts";
import { loadIdentity } from "./identity.ts";
import { loadPieces, type SpaceConfig } from "./piece.ts";
import { noteWroteTo } from "./write-receipt.ts";

/** What {@link retireIdentity} did with one space. */
export interface RetiredSpace {
  /** The space's DID. */
  readonly space: DID;

  /**
   * `deleted` when this run deleted it, `already-deleted` when an earlier
   * deletion had, `absent` when the server holds no such space, and `kept`
   * when anyone besides the identity can read it, or it is not the
   * identity's.
   */
  readonly outcome: "deleted" | "already-deleted" | "absent" | "kept";

  /** With `kept`, why. */
  readonly reason?: string;
}

/**
 * What {@link survey} plans for one space: an outcome that needs no write,
 * its deletion, or why a space only the identity can read cannot be deleted.
 */
type Step =
  | RetiredSpace
  | { readonly space: DID; readonly outcome: "delete" }
  | {
    readonly space: DID;
    readonly outcome: "blocked";
    readonly reason: string;
  };

/** What {@link survey} reads of the Home space list's entries. */
const spaceListSchema = {
  type: "array",
  items: {
    type: "object",
    properties: { did: { type: "string" }, name: { type: "string" } },
  },
} as const satisfies JSONSchema;

/** What {@link recordsIn} reads of each document: an allocation's DID. */
const allocationSchema = {
  type: "object",
  properties: { did: { type: "string" } },
} as const satisfies JSONSchema;

/** How many documents {@link recordsIn} reads at once. */
const RECORD_READS = 64;

/**
 * Deletes, from the memory server at `config.apiUrl`, the data of the identity
 * `config` names that nobody else can read: each space whose access list names
 * only the identity, at OWNER, or, for a space that owns itself, only the
 * space, which the identity acts for through a delegation its key issued to the
 * identity. Its Home space goes last. A space anyone else can read, through an
 * entry of its list or `"*"`, is kept, so that nobody else loses anything they
 * could see, and `report` says who else can read it.
 *
 * It finds the spaces from the Home's space list and profiles, and, in each
 * space it will delete, the Home included, from each document whose `did` names
 * a space, as an `inSpace` allocation record does, holding the delegations that
 * space records over the spaces it names. Only spaces nobody else can read or
 * write are read this way, so what it follows was written by the identity or by
 * a runtime acting for it. A DID in such a field that names no space the
 * identity can read, such as a person's, is reported as kept or absent. A Home
 * anyone else can read is kept, and then nothing is followed.
 *
 * Every space is read before anything is deleted, and when a space only the
 * identity can read cannot be deleted, nothing is: one that owns itself and
 * declares no kind, which only its own key deletes, or one the identity holds a
 * delegation over that the server refuses. Each space is deleted after every
 * space it records, and the Home last, so a failure leaves no space without its
 * record, and running this again carries on: a space deleted earlier reads as
 * `already-deleted`, and so does a Home an earlier run finished with. Deletion
 * ends each space for good (INV-15), so this runs only when `confirm` is the
 * identity's own DID.
 *
 * @throws Error when `confirm` is not the identity's DID, when the Home space
 *   holds data but no access list the identity can read, when a space only the
 *   identity can read cannot be deleted, or when a read or a deletion fails,
 *   naming the space.
 */
export async function retireIdentity(
  config: Omit<SpaceConfig, "space">,
  confirm: string,
  report: (retired: RetiredSpace) => void,
  deps: AclConnectionDeps = {},
): Promise<void> {
  const me = (await loadIdentity(config.identity)).did();
  if (confirm !== me) {
    throw new Error(
      `--confirm ${confirm} is not the DID of the identity, which is ${me}; ` +
        "nothing was deleted.",
    );
  }
  // Each run of the survey holds, before it reads any space, the delegations
  // the runs before it found, so that no space is read without the grant
  // that reaches it. It runs again while it finds one over a space no
  // earlier run did; there are only as many such spaces as the identity's
  // own records name, so it ends.
  const held = new Map<DID, Uint8Array[]>();
  for (;;) {
    let pieces: Awaited<ReturnType<typeof loadPieces>>;
    try {
      pieces = await (deps.loadPieces ?? loadPieces)({
        ...config,
        space: me,
        deferSpaceCellSync: true,
      });
    } catch (error) {
      // Opening the Home refuses a deleted one, which an earlier run deleted
      // last of all.
      if (!isDeletedSpaceError(error)) throw error;
      report({ space: me, outcome: "already-deleted" });
      return;
    }
    const runtime = pieces.runtime;
    // A connection opened here is closed here; one the caller supplied is
    // the caller's.
    await using _opened = deps.loadPieces ? undefined : runtime;
    for (const delegations of held.values()) {
      for (const delegation of delegations) {
        await runtime.storageManager.addDelegationChain?.([delegation]);
      }
    }
    const surveyed = await survey(runtime, me, config.apiUrl, held);
    if (!Array.isArray(surveyed)) {
      report(surveyed);
      return;
    }
    const [steps, found] = surveyed;
    const unheld = [...found].filter(([over]) => !held.has(over));
    if (unheld.length === 0) {
      await execute(runtime, me, steps, report);
      return;
    }
    for (const [over, delegations] of unheld) held.set(over, delegations);
  }
}

/**
 * Helper for {@link retireIdentity}: what to do with each space the
 * identity's Home leads to, each after the spaces it records and the Home
 * last, and the delegations the spaces it would delete record over the
 * spaces they name; or, for a Home already deleted or absent, what to
 * report. A space that owns itself is the identity's only when `held` holds
 * a delegation over it.
 *
 * @throws Error when the Home space holds data but no access list the
 *   identity can read, or when a space cannot be read.
 */
async function survey(
  runtime: Runtime,
  me: DID,
  apiUrl: string,
  held: ReadonlyMap<DID, readonly Uint8Array[]>,
): Promise<RetiredSpace | [Step[], Map<DID, Uint8Array[]>]> {
  const home = await readAcl(runtime, me);
  if (home === "deleted") return { space: me, outcome: "already-deleted" };
  if (home === "absent") return { space: me, outcome: "absent" };
  if (home === "unlisted" || home === "refused") {
    throw new Error(
      `The Home space ${me} on ${apiUrl} has no access list that the ` +
        "identity can read, so it cannot be deleted; nothing was deleted.",
    );
  }

  const listed = runtime.getHomeSpaceCell().key("defaultPattern").key("spaces")
    .asSchema(spaceListSchema);
  await listed.sync();
  const recorded: DID[] = [...await runtime.homeProfileSpaces()];
  for (const entry of listed.get() ?? []) {
    if (isWellFormedDID(entry?.did)) recorded.push(entry.did);
    else if (entry?.name) recorded.push(await legacySpaceDid(entry.name));
  }

  const found = new Map<DID, { step: Step; children: DID[] }>();
  const delegations = new Map<DID, Uint8Array[]>();
  const visit = async (space: DID, named: readonly DID[] = []) => {
    if (found.has(space)) return;
    const step = await plan(runtime, me, space, held.has(space));
    const children = step.outcome === "delete"
      ? [...named, ...await recordsIn(runtime, space)]
      : [];
    found.set(space, { step, children });
    for (const child of children) {
      const issued = await delegationsTo(runtime, me, child, space);
      if (issued.length > 0) delegations.set(child, issued);
      await visit(child);
    }
  };
  await visit(me, recorded);

  // Each space's step follows those of the spaces it records, so that a
  // space is deleted only once nothing it records is left to find.
  const steps: Step[] = [];
  const ordered = new Set<DID>();
  const order = (space: DID) => {
    const node = found.get(space);
    if (node === undefined || ordered.has(space)) return;
    ordered.add(space);
    for (const child of node.children) order(child);
    steps.push(node.step);
  };
  order(me);
  return [steps, delegations];
}

/**
 * Helper for {@link retireIdentity}: deletes each space `steps` plans to, in
 * order, telling `report` of every step, unless a step says a space only the
 * identity can read cannot be deleted, when it deletes nothing.
 *
 * @throws Error naming each space that cannot be deleted, or the space whose
 *   deletion failed.
 */
async function execute(
  runtime: Runtime,
  me: DID,
  steps: readonly Step[],
  report: (retired: RetiredSpace) => void,
): Promise<void> {
  const blocked = steps.flatMap((step) =>
    step.outcome === "blocked" ? [`${step.space}: ${step.reason}`] : []
  );
  if (blocked.length > 0) {
    throw new Error(
      "Spaces only the identity can read cannot be deleted, so nothing was " +
        `deleted: ${blocked.join("; ")}.`,
    );
  }
  for (const step of steps) {
    if (step.outcome === "blocked") continue;
    if (step.outcome !== "delete") {
      report(step);
      continue;
    }
    try {
      await new ACLManager(runtime, step.space).delete(me);
    } catch (error) {
      throw new Error(
        `Could not delete ${step.space}: ${describeFailure(error)}. Every ` +
          "space that records it was kept; run this again to carry on.",
        { cause: error },
      );
    }
    noteWroteTo(step.space);
    report({ space: step.space, outcome: "deleted" });
  }
}

/**
 * Helper for {@link survey}: what to do with `space`, as `me`, which acts
 * for it, when it owns itself, if `delegated`. It is deleted only when its
 * access list names nobody but its owner: `me`, or the space itself when
 * `delegated`.
 *
 * @throws Error naming `space` when it cannot be read.
 */
async function plan(
  runtime: Runtime,
  me: DID,
  space: DID,
  delegated: boolean,
): Promise<Step> {
  try {
    const acl = await readAcl(runtime, space);
    if (acl === "deleted") return { space, outcome: "already-deleted" };
    if (acl === "absent") return { space, outcome: "absent" };
    if (acl === "refused") {
      return delegated
        ? {
          space,
          outcome: "blocked",
          reason: "the identity holds a delegation over it, but the server " +
            "refuses the identity",
        }
        : { space, outcome: "kept", reason: "the identity cannot read it" };
    }
    if (acl === "unlisted") {
      return {
        space,
        outcome: "kept",
        reason: "it has no access list, so anyone can read it",
      };
    }
    const members = Object.keys(acl);
    const owner = members.length === 1 &&
        (members[0] === me || (delegated && members[0] === space)) &&
        acl[members[0]] === "OWNER"
      ? members[0]
      : undefined;
    if (owner === undefined) {
      const others = members.filter((who) => who !== me && who !== space);
      const readers = [
        ...others.filter((who) => who !== "*").sort(),
        ...(others.includes("*") ? ["anyone"] : []),
      ];
      return {
        space,
        outcome: "kept",
        reason: readers.length > 0
          ? `others can read it: ${readers.join(", ")}`
          : acl[me] === "OWNER"
          ? "the identity is not its only owner"
          : "the identity does not own it",
      };
    }
    if (owner !== me && await runtime.spaceKind(space) === undefined) {
      return {
        space,
        outcome: "blocked",
        reason: "it owns itself and declares no kind, so only its own key " +
          "can delete it",
      };
    }
    return { space, outcome: "delete" };
  } catch (error) {
    throw new Error(
      `Could not read ${space}: ${describeFailure(error)}; nothing was ` +
        "deleted.",
      { cause: error },
    );
  }
}

/**
 * Helper for {@link survey}: the DIDs that `space`'s `inSpace` allocation
 * records name, read from every document it holds.
 *
 * @throws When the server does not list a space's documents.
 */
async function recordsIn(runtime: Runtime, space: DID): Promise<DID[]> {
  const ids = await runtime.storageManager.open(space).listEntityIds?.();
  if (ids === undefined) {
    throw new Error(
      `The memory server does not list the documents of ${space}`,
    );
  }
  const named: DID[] = [];
  for (let start = 0; start < ids.length; start += RECORD_READS) {
    const records = ids.slice(start, start + RECORD_READS).map((id) =>
      runtime.getCellFromEntityId(space, id, [], allocationSchema)
    );
    await Promise.all(records.map((record) => record.sync()));
    for (const record of records) {
      const did = record.get()?.did;
      if (isWellFormedDID(did)) named.push(did);
    }
  }
  return named;
}

/**
 * Helper for {@link survey}: the delegations `from` records over `space` that
 * `space`'s own key issued to `me`, the identity, over `space`, and that
 * verify. Any other bytes recorded there are passed over.
 */
async function delegationsTo(
  runtime: Runtime,
  me: DID,
  space: DID,
  from: DID,
): Promise<Uint8Array[]> {
  const issued: Uint8Array[] = [];
  for (const bytes of await runtime.recordedDelegations(space, from)) {
    try {
      const delegation = await decodeDelegation(bytes);
      const { iss, sub, aud } = delegation.payload;
      if (iss !== space || sub !== space || aud !== me) continue;
      await verifyDelegation(delegation);
      issued.push(bytes);
    } catch (error) {
      if (!(error instanceof DelegationError)) throw error;
    }
  }
  return issued;
}

/**
 * Helper for {@link survey} and {@link plan}: `space`'s access list as
 * `runtime` reads it; `"unlisted"` when the space holds data but no list;
 * `"absent"` when the server holds no such space; `"deleted"` when the
 * server refuses it as deleted; and `"refused"` when the server refuses the
 * identity access to it.
 *
 * @throws When the list cannot be read for any other reason.
 */
async function readAcl(
  runtime: Runtime,
  space: DID,
): Promise<ACL | "unlisted" | "absent" | "deleted" | "refused"> {
  const acl = await new ACLManager(runtime, space).get();
  const refusal = runtime.storageManager.authorizationError?.(space);
  if (isDeletedSpaceError(refusal)) return "deleted";
  if (refusal !== undefined) return "refused";
  if (!await runtime.spaceExists(space)) return "absent";
  return acl ?? "unlisted";
}
