/**
 * Keeps an owner's standing share of their own rows current in a loom: the
 * standing form of the reviewed snapshot copy in `share-snapshot.ts`, for a
 * trusted host that holds the owner's recorded consent instead of a click.
 * Unlike that module, nothing here asks for a consent token: the caller is the
 * host, and its attestation of the owner's consent and of the rows' label is
 * the authority. This module is absent from authored pattern imports.
 * `docs/specs/cfc-persisted-declassification.md` §3.1 describes the sheet it
 * writes.
 */

import type { JSONSchema, JSONValue } from "@commonfabric/api";
import { cfcAtom } from "@commonfabric/api/cfc";
import { isDID } from "@commonfabric/identity/did";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import type { CfcConfClause } from "@commonfabric/memory/v2/cfc-release-authority";

import { ContextualFlowControl } from "../cfc.ts";
import type { NormalizedFullLink } from "../link-utils.ts";
import type { Runtime } from "../runtime.ts";
import type { IExtendedStorageTransaction } from "../storage/interface.ts";
import { internalVerifierRead } from "../storage/reactivity-log.ts";
import { isRetryableCommitRejection } from "../storage/rejection.ts";
import { setCfcImplementationIdentity } from "../storage/extended-storage-transaction.ts";
import { droppedStoredClaim } from "./claim-preservation.ts";
import { normalizeClause } from "./clause.ts";
import { readStoredCfcMetadata } from "./metadata.ts";
import {
  principalClaimSpelling,
  principalClaimSubject,
} from "./represents-principal.ts";
import { loadStoredCfcEnvelope } from "./prepare.ts";
import {
  shareCopyRetainedClauses,
  SNAPSHOT_SHARE_WRITER,
} from "./share-snapshot.ts";
import { snapshotJsonValue } from "./share-snapshot-value.ts";

/** What one call to {@link commitStandingShare} replaces or removes. */
export interface StandingShareRequest {
  /** The loom: the space the sheet lives in, and whose members may read it. */
  readonly space: string;

  /** The share within the actor's sheet that this call replaces or removes. */
  readonly shareId: string;

  /** The share's new JSON value, or undefined to remove the share. */
  readonly value: JSONValue | undefined;

  /**
   * The label the host's ingest declares for `value`. Each clause is decided
   * by `shareCopyRetainedClauses()`, as a snapshot share decides it.
   */
  readonly sourceLabel: readonly CfcConfClause[];
}

/** The sheet as stored: the owner, and that owner's shares by id. */
export interface StandingSheet {
  readonly owner: string;
  readonly shares: Readonly<Record<string, JSONValue>>;
}

/** Why {@link commitStandingShare} refused, for a host to act on. */
export type StandingShareRefusal =
  /** The request names no loom DID, or no usable share id. */
  | "invalid-request"
  /** The runtime has no authenticated acting principal. */
  | "unauthenticated"
  /** A clause of `sourceLabel` is not the actor's to release. */
  | "refused-clause"
  /** Every sheet address holds a document the writer may not overwrite. */
  | "addresses-taken"
  /** An address derived from the actor holds a locked sheet naming another. */
  | "foreign-sheet"
  /**
   * The store could not apply the write as it stands, typically because
   * another run changed the sheet first: retry from a fresh read.
   */
  | "commit-conflict"
  /** The store refused the write for good; retrying will not land it. */
  | "commit-refused";

/** A refusal from {@link commitStandingShare}, with its reason. */
export class StandingShareError extends Error {
  /** Why the share was refused. */
  readonly reason: StandingShareRefusal;

  constructor(
    reason: StandingShareRefusal,
    message: string,
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = "StandingShareError";
    this.reason = reason;
  }
}

/** How many addresses an owner's sheet may take in one loom. */
export const STANDING_SHEET_ATTEMPTS = 4;

/**
 * The cause of the address an owner's sheet takes in a loom on `attempt`. The
 * owner comes from the authenticated actor, so no caller can name another
 * person's sheet.
 */
export const standingSheetCause = (owner: string, attempt: number) => ({
  sharedBy: owner,
  attempt,
});

/** The stored root schema of `link`, or "unreadable"; undefined for none. */
function storedRootSchema(
  tx: IExtendedStorageTransaction,
  link: NormalizedFullLink,
): JSONSchema | undefined | "unreadable" {
  const envelope = loadStoredCfcEnvelope(tx, link);
  if (envelope.status === "unreadable") return "unreadable";
  if (envelope.status === "none") return undefined;
  return envelope.schema;
}

/** Whether a stored root schema carries the snapshot writer's lock. */
function carriesSheetLock(schema: JSONSchema | undefined): boolean {
  const root = schema === undefined
    ? undefined
    : ContextualFlowControl.getSchemaAtPath(schema, []);
  const lock = isObjectNotArray(root) && isObjectNotArray(root.ifc)
    ? root.ifc.writeAuthorizedBy
    : undefined;
  return Array.isArray(lock) && lock.includes(SNAPSHOT_SHARE_WRITER);
}

/**
 * The owner's sheet in `space`, as a reader such as the Weaver accepts it: the
 * first of the owner's addresses whose document carries the snapshot writer's
 * lock. The owner is the one the address derives from, never the one the
 * document names. Undefined when no address holds a locked document.
 */
export function readStandingSheet(
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  space: string,
  owner: string,
): { link: NormalizedFullLink; value: unknown } | undefined {
  if (!isDID(space)) return undefined;
  for (let attempt = 0; attempt < STANDING_SHEET_ATTEMPTS; attempt++) {
    const link = runtime.getCell(space, standingSheetCause(owner, attempt))
      .getAsNormalizedFullLink();
    const schema = storedRootSchema(tx, link);
    if (schema !== "unreadable" && carriesSheetLock(schema)) {
      return { link, value: tx.readValueOrThrow(link) };
    }
  }
  return undefined;
}

/**
 * The owner of the standing sheet stored in the document `link` names, or
 * undefined when that document is not one a reader may show an owner for.
 * Three things have to agree: the stored root schema carries the snapshot
 * writer's lock; the stored root label says exactly one principal authored
 * it, in the form the runtime mints; and the document's address is one of
 * those derived for that principal in its space. A document that carries the
 * claim under some other writer's lock, or at some other address, has an
 * author and is no one's standing share.
 */
export function standingSheetOwnerOf(
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  link: NormalizedFullLink,
): string | undefined {
  const root = { ...link, path: [] };
  const schema = storedRootSchema(tx, root);
  if (schema === "unreadable" || !carriesSheetLock(schema)) return undefined;
  // One claim, in the form the runtime mints. A principal claim spelled as a
  // string, a second claim even for the same person, or a claim with another
  // key may have been written by someone other than the principal it names.
  const authors: string[] = [];
  for (const entry of readStoredCfcMetadata(tx, root)?.labelMap.entries ?? []) {
    if (entry.path.length !== 0) continue;
    for (const atom of entry.label.integrity ?? []) {
      const spelling = principalClaimSpelling(atom);
      if (spelling === "string") return undefined;
      if (spelling !== "object") continue;
      const subject = principalClaimSubject(atom, "authored-by");
      if (subject === undefined) continue;
      if (
        Object.keys(atom as Record<string, unknown>).length !== 2 ||
        !isDID(subject)
      ) {
        return undefined;
      }
      authors.push(subject);
    }
  }
  if (authors.length !== 1) return undefined;
  const [owner] = authors;
  for (let attempt = 0; attempt < STANDING_SHEET_ATTEMPTS; attempt++) {
    const derived = runtime.getCell(
      link.space,
      standingSheetCause(owner!, attempt),
    ).getAsNormalizedFullLink();
    if (derived.id === link.id && (link.scope ?? "space") === "space") {
      return owner;
    }
  }
  return undefined;
}

/**
 * The sheet's schema: its label, the snapshot writer's lock, and the claim
 * that the principal each write acts for authored it, which the lock is what
 * admits.
 */
const sheetSchema = (confidentiality: readonly CfcConfClause[]) =>
  ({
    type: "object",
    additionalProperties: true,
    ifc: {
      confidentiality: [...confidentiality],
      writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER],
      addIntegrity: [{
        kind: "authored-by",
        subject: { __ctCurrentPrincipal: true },
      }],
    },
  }) as const satisfies JSONSchema;

/** `clauses`, normalized, each once. */
function uniqueClauses(clauses: readonly CfcConfClause[]): CfcConfClause[] {
  const unique: CfcConfClause[] = [];
  for (const clause of clauses.map((clause) => normalizeClause(clause))) {
    if (!unique.some((kept) => deepEqual(kept, clause))) unique.push(clause);
  }
  return unique;
}

/** What one of the actor's sheet addresses holds, as the writer judges it. */
type SheetSlot =
  | {
    /** The actor's sheet, empty once its last share was removed. */
    readonly kind: "ours";
    readonly shares: Readonly<Record<string, JSONValue>>;
    readonly clauses: readonly CfcConfClause[];
  }
  | { readonly kind: "free" }
  | { readonly kind: "blocked" };

/**
 * Reads what one of the actor's sheet addresses holds, through verifier reads
 * that keep conflict checks without adding the stored label to the
 * transaction. A document carrying the snapshot writer's lock is the actor's
 * sheet, the address being the actor's; one that names another owner is a
 * trusted host's defect and refuses. An empty unlocked document is free when
 * the sheet's schema keeps every claim it stores and its label declares no
 * clause the sheet's lacks, which is what the store will check. Anything
 * else blocks the address.
 */
function readSheetSlot(
  tx: IExtendedStorageTransaction,
  link: NormalizedFullLink,
  actor: string,
  label: readonly CfcConfClause[],
): SheetSlot {
  const schema = storedRootSchema(tx, link);
  if (schema === "unreadable") return { kind: "blocked" };
  const value = tx.readValueOrThrow(link, { meta: internalVerifierRead });
  if (schema === undefined) {
    return value === undefined ? { kind: "free" } : { kind: "blocked" };
  }
  // The clauses the stored schema declares: the component a later write must
  // keep (§8.12.8). The rows' clauses are declared too, since the host
  // attests them rather than the runtime reading them labelled.
  const clauses = uniqueClauses(
    (readStoredCfcMetadata(tx, link)?.labelMap.entries ?? [])
      .filter((entry) => entry.origin === "declared")
      .flatMap((entry) => entry.label.confidentiality ?? []),
  );
  if (carriesSheetLock(schema)) {
    if (value === undefined) return { kind: "ours", shares: {}, clauses };
    if (
      !isObjectNotArray(value) || value.owner !== actor ||
      !isObjectNotArray(value.shares)
    ) {
      throw new StandingShareError(
        "foreign-sheet",
        "Standing share found a locked sheet at the actor's address that names another owner",
      );
    }
    return {
      kind: "ours",
      shares: value.shares as Record<string, JSONValue>,
      clauses,
    };
  }
  // An unlocked document holding a value is someone's, and whether an absent
  // lock admits every writer is open in the specification (§14.3.4), so only
  // an empty one is taken.
  const fits = value === undefined &&
    clauses.every((clause) => label.some((kept) => deepEqual(kept, clause))) &&
    droppedStoredClaim(schema, sheetSchema(label)) === undefined;
  return fits ? { kind: "free" } : { kind: "blocked" };
}

/**
 * Replaces or removes one share in the authenticated actor's sheet in a loom,
 * and returns the sheet's address, or undefined when a removal found no
 * sheet. The sheet is one raw inline document at the first of the actor's
 * {@link STANDING_SHEET_ATTEMPTS} addresses that holds the actor's sheet or
 * is free; its label is `anyOf(User(actor), Space(space))`, the clauses
 * `shareCopyRetainedClauses()` keeps from `sourceLabel`, and every clause the
 * stored sheet already carries, and its root is labeled `authored-by` the
 * actor. Refusals are {@link StandingShareError}s.
 */
export async function commitStandingShare(
  runtime: Runtime,
  request: StandingShareRequest,
): Promise<NormalizedFullLink | undefined> {
  const { space, shareId, sourceLabel } = request;
  if (!isDID(space)) {
    throw new StandingShareError(
      "invalid-request",
      "Standing share needs a loom space DID",
    );
  }
  if (
    typeof shareId !== "string" || shareId === "" || shareId === "__proto__"
  ) {
    throw new StandingShareError(
      "invalid-request",
      "Standing share needs a share id",
    );
  }
  const value = request.value === undefined
    ? undefined
    : snapshotJsonValue(request.value);
  // The actor is read in a transaction of its own because the addresses
  // derive from it and must load before the writing transaction reads them:
  // a runtime that has not loaded one would read it as empty and take it.
  const probe = runtime.edit();
  const actor = probe.getCfcState().trustSnapshot?.actingPrincipal;
  probe.abort();
  if (!isDID(actor)) {
    throw new StandingShareError(
      "unauthenticated",
      "Standing share requires an authenticated actor",
    );
  }
  const audience = cfcAtom.space(space);
  let retained: CfcConfClause[] = [];
  if (value !== undefined) {
    try {
      retained = shareCopyRetainedClauses(sourceLabel, actor, audience);
    } catch (error) {
      throw new StandingShareError(
        "refused-clause",
        (error as Error).message,
        { cause: error },
      );
    }
  }
  const label = uniqueClauses([
    { anyOf: [cfcAtom.user(actor), audience] },
    ...retained,
  ]);
  const addresses = Array.from(
    { length: STANDING_SHEET_ATTEMPTS },
    (_, attempt) => runtime.getCell(space, standingSheetCause(actor, attempt)),
  );
  await Promise.all(addresses.map((cell) => cell.sync()));
  const tx = runtime.edit();
  try {
    // The address, the sheet's `owner` and its label all name `actor`, and
    // the runtime resolves the sheet's authorship from this transaction's own
    // principal, so the two have to be the same person.
    if (tx.getCfcState().trustSnapshot?.actingPrincipal !== actor) {
      throw new StandingShareError(
        "unauthenticated",
        "Standing share's acting principal changed before its write",
      );
    }
    const slots = addresses.map((cell, attempt) => {
      const link = cell.getAsNormalizedFullLink();
      return { attempt, link, slot: readSheetSlot(tx, link, actor, label) };
    });
    const target = slots.find(({ slot }) => slot.kind === "ours") ??
      (value === undefined
        ? undefined
        : slots.find(({ slot }) => slot.kind === "free"));
    if (target === undefined) {
      tx.abort();
      if (value === undefined) return undefined;
      throw new StandingShareError(
        "addresses-taken",
        "Standing share found every sheet address in the loom taken by documents it may not overwrite",
      );
    }
    const shares: Record<string, JSONValue> = target.slot.kind === "ours"
      ? {
        ...snapshotJsonValue(target.slot.shares) as Record<string, JSONValue>,
      }
      : {};
    if (value === undefined) delete shares[shareId];
    else shares[shareId] = value;
    setCfcImplementationIdentity(tx, {
      kind: "builtin",
      builtinId: SNAPSHOT_SHARE_WRITER,
    });
    const stored = target.slot.kind === "ours" ? target.slot.clauses : [];
    runtime.getCell<JSONValue>(
      space,
      standingSheetCause(actor, target.attempt),
      sheetSchema(uniqueClauses([...label, ...stored])),
      tx,
    ).setRawUntyped(
      Object.keys(shares).length === 0
        ? undefined
        : { owner: actor, shares } satisfies StandingSheet,
      true,
    );
    const result = await tx.commit().settled;
    if (result.error) {
      throw new StandingShareError(
        isRetryableCommitRejection(result.error)
          ? "commit-conflict"
          : "commit-refused",
        `Standing share failed: ${result.error.message}`,
        { cause: result.error },
      );
    }
    return target.link;
  } catch (error) {
    tx.abort();
    throw error;
  }
}
