/**
 * Copies explicitly reviewed JSON snapshots for the trusted host share surface.
 * This module is absent from authored pattern imports. Host consent authorizes
 * only a new copy; source documents and their labels remain unchanged. The
 * copy carries no source endorsements; the actor-private receipt records its
 * source and content digest without granting authority over other values.
 */

import type { JSONValue } from "@commonfabric/api";
import { CFC_ATOM_TYPE, type CfcAtom, cfcAtom } from "@commonfabric/api/cfc";
import { hashStringOf } from "@commonfabric/data-model";
import { isDID } from "@commonfabric/identity/did";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  type CfcConfClause,
  clauseAlternatives,
  clauseHasActorUserAlternative,
} from "@commonfabric/memory/v2/cfc-release-authority";

import { type Cell, cellRuntime } from "../cell.ts";
import type { Runtime } from "../runtime.ts";
import { parseLink } from "../link-utils.ts";
import type { NormalizedFullLink } from "../link-utils.ts";
import type { IExtendedStorageTransaction } from "../storage/interface.ts";
import { internalVerifierRead } from "../storage/reactivity-log.ts";
import {
  evidenceHolds,
  isTrustedGestureOn,
  readEvidence,
} from "./host-review.ts";
import {
  FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES,
  normalizeClause,
} from "./clause.ts";
import { cfcLabelViewFromMetadata } from "./label-view-state.ts";
import { readStoredCfcMetadata } from "./metadata.ts";
import { cfcObservationFitsCeiling } from "./observation.ts";
import { collectConsumedLabel, loadStoredCfcEnvelope } from "./prepare.ts";
import { PROMPT_CAVEAT_FAMILY_KINDS } from "./prompt-caveat-kinds.ts";
import { representsPrincipalSubject } from "./represents-principal.ts";
import { snapshotJsonValue } from "./share-snapshot-value.ts";
import { setCfcImplementationIdentity } from "../storage/extended-storage-transaction.ts";

/** Destination whose stored identity or resolved space determines the audience. */
export type SnapshotShareAudience =
  | { readonly user: Cell<unknown> }
  | { readonly space: Cell<unknown> };

/** Type-only brand for host-held consent objects. */
declare const consentBrand: unique symbol;

/** One-use review authority held only by the trusted host. */
export interface SnapshotShareConsent {
  /** Nominal token whose identity is verified against a private host registry. */
  readonly [consentBrand]: true;
}

/** Frozen preview for the trusted host's confirmation view. */
export interface PreparedSnapshotShare {
  /** Exact JSON payload whose disclosure the host presents for confirmation. */
  readonly value: JSONValue;

  /** Verified reader or space whose access the host presents for confirmation. */
  readonly audience: CfcAtom;

  /** One-use authority bound to this preview and authenticated actor. */
  readonly consent: SnapshotShareConsent;
}

/** Runtime-owned state behind an opaque review token. */
interface ConsentState {
  /** Source handle with no retained transaction. */
  readonly source: Cell<unknown>;

  /** Resolved source address whose later retargeting invalidates consent. */
  readonly sourceLink: NormalizedFullLink;

  /** Destination handle whose attested audience must remain unchanged. */
  readonly requestedAudience: SnapshotShareAudience;

  /** Verified actor at preparation. */
  readonly actor: string;

  /** Reviewed JSON snapshot. */
  readonly value: JSONValue;

  /** Reviewed audience atom. */
  readonly audience: CfcAtom;

  /** Resolved destination address. */
  readonly destination: NormalizedFullLink;

  /** Unique host event identity used for the copy and receipt. */
  readonly eventId: string;

  /** Host-bound recommendation lists updated with the reviewed copy. */
  readonly appendBooksTo?: {
    readonly recommended: Cell<unknown>;
    readonly received: Cell<unknown>;
    readonly recommendedLink: NormalizedFullLink;
    readonly receivedLink: NormalizedFullLink;
  };
}

const consents = new WeakMap<SnapshotShareConsent, ConsentState>();
/** Builtin implementation identity that alone writes reviewed snapshot copies. */
export const SNAPSHOT_SHARE_WRITER = "cfc-share-snapshot";

/** Follows a host binding's one pointer without observing its private target. */
function appendTarget(
  cell: Cell<unknown>,
  tx: IExtendedStorageTransaction,
): Cell<unknown> {
  const binding = cell.getAsNormalizedFullLink();
  const pointer = tx.readValueOrThrow(binding, {
    meta: internalVerifierRead,
    nonRecursive: true,
  });
  const link = parseLink(pointer, binding);
  if (!link?.id || !link.space) {
    throw new Error("Snapshot recommendation binding is not a cell link");
  }
  return cellRuntime(cell).getCellFromLink(link);
}

/** Resolves an audience from persisted identity evidence, never authored schema. */
function resolveAudience(
  requested: SnapshotShareAudience,
  tx: IExtendedStorageTransaction,
): {
  audience: CfcAtom;
  destination: NormalizedFullLink;
} {
  const target = "user" in requested ? requested.user : requested.space;
  const destination = target.withTx(tx).resolveAsCell()
    .getAsNormalizedFullLink();
  if ("space" in requested) {
    if (!isDID(destination.space)) {
      throw new Error("Snapshot audience must name a space DID");
    }
    return { audience: cfcAtom.space(destination.space), destination };
  }
  const metadata = readStoredCfcMetadata(tx, destination);
  const view = cfcLabelViewFromMetadata(metadata, destination.path);
  const subjects = new Set(
    view?.entries.filter((entry) =>
      entry.path.length === 0 && entry.observes !== "followRef"
    )
      .flatMap((entry) => entry.label.integrity ?? [])
      .flatMap((atom) => {
        const subject = representsPrincipalSubject(atom);
        return subject === undefined ? [] : [subject];
      }),
  );
  if (subjects.size !== 1) {
    throw new Error(
      "Snapshot recipient requires one persisted principal attestation",
    );
  }
  return { audience: cfcAtom.user([...subjects][0]), destination };
}

/** Whether `atom` is an object atom whose type is one of `types`. */
const isAtomOfType = (atom: unknown, types: ReadonlySet<string>) =>
  isObjectNotArray(atom) && typeof atom.type === "string" &&
  types.has(atom.type);

/**
 * Whether every alternative of `clause` is a `Caveat` whose kind `admits`: a
 * risk obligation that names no reader.
 */
const isCaveatClause = (
  clause: CfcConfClause,
  admits: (kind: unknown) => boolean = () => true,
) => {
  const alternatives = clauseAlternatives(clause);
  return alternatives.length > 0 &&
    alternatives.every((atom) =>
      isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat &&
      admits(atom.kind)
    );
};

/** Whether a display admits a caveat of `kind`, as §8.10.6's ceiling does. */
const isDisplayedCaveatKind = (kind: unknown) =>
  typeof kind === "string" &&
  PROMPT_CAVEAT_FAMILY_KINDS.includes(kind);

/**
 * The source clauses a shared copy keeps, deciding each clause on its own
 * after normalization:
 *
 * - a clause whose every alternative is a `Caveat` is kept, since it names no
 *   reader and keeping it only narrows the copy;
 * - a clause with the actor's `User` as an alternative, and no `Caveat` or
 *   `Expires` alternative, is released, and its other alternatives are not
 *   carried;
 * - a clause that already admits `audience` is kept;
 * - any other clause refuses the whole share.
 *
 * The second case takes the actor's release path for that clause, specs
 * §3.1.8 requirement 3 (03-core-concepts.md): "Each alternative of an
 * OR-clause is an independent release path *for that clause only*." It
 * releases into a new value and leaves the source's label as it is, and it
 * discharges no other clause (invariant 11). An `Expires` or `Caveat`
 * alternative is malformed under requirement 2, so such a clause is refused.
 * `docs/specs/cfc-persisted-declassification.md` §3.1 says how this sits
 * beside §8.12.7.
 */
export function shareCopyRetainedClauses(
  confidentiality: readonly CfcConfClause[],
  actor: string,
  audience: CfcAtom,
): CfcConfClause[] {
  const retained: CfcConfClause[] = [];
  for (const source of confidentiality) {
    const clause = normalizeClause(source);
    const alternatives = clauseAlternatives(clause);
    if (isCaveatClause(clause)) {
      retained.push(clause);
      continue;
    }
    if (
      alternatives.some((atom) =>
        isAtomOfType(atom, FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES)
      )
    ) {
      throw new Error(
        "Sharing refuses a clause with a Caveat or Expires alternative",
      );
    }
    if (clauseHasActorUserAlternative(clause, actor)) continue;
    if (!alternatives.some((atom) => deepEqual(atom, audience))) {
      throw new Error(
        "Sharing may release only clauses that name the authenticated actor's User as an alternative; other clauses must already admit the recipient",
      );
    }
    retained.push(clause);
  }
  return retained;
}

/** Reads the exact snapshot and verifies ownership of every released clause. */
function inspect(source: Cell<unknown>, requested: SnapshotShareAudience) {
  const runtime = cellRuntime(source);
  const tx = runtime.edit();
  try {
    const actor = tx.getCfcState().trustSnapshot?.actingPrincipal;
    if (!isDID(actor)) {
      throw new Error("Snapshot sharing requires an authenticated actor");
    }
    const target = "user" in requested ? requested.user : requested.space;
    if (cellRuntime(target) !== runtime) {
      throw new Error("Snapshot handles must belong to the same runtime");
    }
    const sourceLink = source.withTx(tx).resolveAsCell()
      .getAsNormalizedFullLink();
    const sourceValue = source.withTx(tx).get();
    const consumed = collectConsumedLabel(tx);
    const actorAtom = cfcAtom.user(actor);
    if (
      runtime.cfcReadMaxConfidentiality === undefined &&
      // A display admits a prompt caveat without discharging it (§8.10.6),
      // and the preview is a display to the actor; the caveat travels on to
      // the copy. Any other caveat must fit as any other clause does.
      !cfcObservationFitsCeiling(
        consumed.confidentiality.filter((clause) =>
          !isCaveatClause(clause, isDisplayedCaveatKind)
        ),
        [actorAtom],
      )
    ) {
      throw new Error(
        "Snapshot source exceeds the authenticated actor's read ceiling",
      );
    }
    const value = snapshotJsonValue(sourceValue);
    const resolved = resolveAudience(requested, tx);
    const audience = snapshotJsonValue(resolved.audience) as CfcAtom;
    const retained = shareCopyRetainedClauses(
      consumed.confidentiality,
      actor,
      audience,
    );
    const evidence = readEvidence(tx, "Snapshot sharing");
    return {
      actor,
      sourceLink,
      value,
      retained,
      evidence,
      ...resolved,
      audience,
    };
  } finally {
    tx.abort();
  }
}

/** Prepares an immutable snapshot and verified audience for host confirmation. */
export function prepareSnapshotShare(
  source: Cell<unknown>,
  audience: SnapshotShareAudience,
  appendBooksTo?: {
    recommended: Cell<unknown>;
    received: Cell<unknown>;
  },
): PreparedSnapshotShare {
  const inspected = inspect(source, audience);
  let boundAppendTargets: ConsentState["appendBooksTo"];
  if (appendBooksTo) {
    if (
      cellRuntime(appendBooksTo.recommended) !== cellRuntime(source) ||
      cellRuntime(appendBooksTo.received) !== cellRuntime(source)
    ) throw new Error("Snapshot append targets must use the source runtime");
    const tx = cellRuntime(source).edit();
    let recommendedLink: NormalizedFullLink;
    let receivedLink: NormalizedFullLink;
    try {
      recommendedLink = appendTarget(appendBooksTo.recommended, tx)
        .getAsNormalizedFullLink();
      receivedLink = appendTarget(appendBooksTo.received, tx)
        .getAsNormalizedFullLink();
    } finally {
      tx.abort();
    }
    if (
      recommendedLink.scope !== "user" ||
      recommendedLink.space !== inspected.destination.space ||
      receivedLink.scope !== "space" ||
      receivedLink.space !== inspected.destination.space ||
      !isObjectNotArray(inspected.value) ||
      !Array.isArray(inspected.value.books)
    ) throw new Error("Snapshot recommendation targets are invalid");
    boundAppendTargets = {
      recommended: appendBooksTo.recommended.withTx(undefined),
      received: appendBooksTo.received.withTx(undefined),
      recommendedLink,
      receivedLink,
    };
  }
  const consent = Object.freeze({}) as SnapshotShareConsent;
  consents.set(consent, {
    ...inspected,
    source: source.withTx(undefined),
    requestedAudience: audience,
    eventId: crypto.randomUUID(),
    ...(boundAppendTargets && { appendBooksTo: boundAppendTargets }),
  });
  return Object.freeze({
    value: inspected.value,
    audience: inspected.audience,
    consent,
  });
}

/**
 * Creates the reviewed copy after a host-trusted share gesture. The host
 * transport is trusted; this checks the renderer mark, stale state, actor, and
 * one-use authority, without claiming a hostile-host intent proof.
 */
export async function commitSnapshotShare(
  consent: SnapshotShareConsent,
  event: unknown,
): Promise<Cell<JSONValue>> {
  const state = consents.get(consent);
  if (!state) {
    throw new Error("Snapshot consent is unknown or already consumed");
  }
  consents.delete(consent);
  if (!isTrustedGestureOn(event, "ShareSnapshot")) {
    throw new Error("Snapshot sharing requires a trusted host share gesture");
  }
  const current = inspect(state.source, state.requestedAudience);
  if (
    current.actor !== state.actor || !deepEqual(current.value, state.value) ||
    !deepEqual(current.audience, state.audience) ||
    !deepEqual(current.sourceLink, state.sourceLink) ||
    !deepEqual(current.destination, state.destination)
  ) {
    throw new Error(
      "Snapshot review is stale; review the value and audience again",
    );
  }
  const runtime = cellRuntime(state.source);
  const tx = runtime.edit();
  try {
    if (tx.getCfcState().trustSnapshot?.actingPrincipal !== state.actor) {
      throw new Error("Snapshot actor changed after review");
    }
    // These comparisons bind the reviewed read closure to the committing
    // transaction. They authorize only this immutable, separately reviewed
    // copy; verifier reads retain conflict checks without adding the private
    // source's label back to the explicitly released output.
    if (!evidenceHolds(tx, current.evidence)) {
      throw new Error("Snapshot review changed before commit");
    }
    setCfcImplementationIdentity(tx, {
      kind: "builtin",
      builtinId: SNAPSHOT_SHARE_WRITER,
    });
    const confidentiality = [...current.retained, {
      anyOf: [cfcAtom.user(state.actor), state.audience],
    }];
    const shared = runtime.getCell<JSONValue>(state.destination.space, {
      sharedSnapshot: state.eventId,
    }, {
      ifc: { confidentiality, writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER] },
    }, tx);
    shared.set(state.value);
    if (state.appendBooksTo) {
      const targets = state.appendBooksTo;
      if (
        !deepEqual(
          appendTarget(targets.recommended, tx).getAsNormalizedFullLink(),
          targets.recommendedLink,
        ) ||
        !deepEqual(
          appendTarget(targets.received, tx).getAsNormalizedFullLink(),
          targets.receivedLink,
        )
      ) throw new Error("Snapshot recommendation targets changed");
      const books = (state.value as { books: JSONValue[] }).books;
      for (let index = 0; index < books.length; index++) {
        const book = shared.key("books", index);
        (runtime.getCellFromLink(
          targets.recommendedLink,
          undefined,
          tx,
        ) as Cell<unknown[]>).push(book);
        (runtime.getCellFromLink(targets.receivedLink, undefined, tx) as Cell<
          unknown[]
        >).push(book);
      }
    }
    const link = shared.getAsNormalizedFullLink();
    tx.markCreateOnly?.(link);
    const receipt = runtime.getCell(state.destination.space, {
      snapshotShareReceipt: state.eventId,
    }, {
      type: "object",
      additionalProperties: true,
      ifc: {
        confidentiality: [...current.retained, cfcAtom.user(state.actor)],
        writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER],
      },
    }, tx);
    receipt.set({
      eventId: state.eventId,
      actor: state.actor,
      audience: state.audience,
      valueDigest: hashStringOf(state.value),
      destination: link.id,
      destinationSpace: link.space,
      sourceId: state.sourceLink.id,
    });
    tx.markCreateOnly?.(receipt.getAsNormalizedFullLink());
    const result = await tx.commit().settled;
    if (result.error) {
      throw new Error(`Snapshot share failed: ${result.error.message}`);
    }
    return shared.withTx(undefined);
  } catch (error) {
    tx.abort();
    throw error;
  }
}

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
   * by {@link shareCopyRetainedClauses}, as a snapshot share decides it.
   */
  readonly sourceLabel: readonly CfcConfClause[];
}

/** The sheet as stored: the owner, and that owner's shares by id. */
interface StandingSheet {
  readonly owner: string;
  readonly shares: Record<string, JSONValue>;
}

/** How many addresses an owner's sheet may take in one loom. */
export const STANDING_SHEET_ATTEMPTS = 4;

/**
 * The address an owner's sheet takes in a loom on attempt `attempt`. The
 * owner comes from the authenticated actor, so no caller can name another
 * person's sheet; a reader finds a sheet by trying each attempt and taking
 * only a document that carries the snapshot writer's lock.
 */
export const standingSheetCause = (owner: string, attempt: number) => ({
  sharedBy: owner,
  attempt,
});

/** What one sheet address holds, as the writer judges it. */
type SheetSlot =
  | {
    readonly kind: "ours";
    readonly sheet: StandingSheet;
    readonly clauses: readonly CfcConfClause[];
  }
  | { readonly kind: "free"; readonly clauses: readonly CfcConfClause[] }
  | { readonly kind: "blocked" };

/**
 * Reads what one sheet address holds, through verifier reads that keep
 * conflict checks without adding the stored label to the transaction. A
 * document carrying the snapshot writer's lock is this actor's sheet; one
 * carrying it that names another owner refuses, since only a defect in a
 * trusted host writes there. An unlocked document is free to overwrite,
 * provided its label holds no clause the sheet's would lose; anything else
 * blocks the address.
 */
function readSheetSlot(
  tx: IExtendedStorageTransaction,
  link: NormalizedFullLink,
  actor: string,
): SheetSlot {
  const envelope = loadStoredCfcEnvelope(tx, link);
  if (envelope.status === "unreadable") return { kind: "blocked" };
  const value = tx.readValueOrThrow({ ...link, path: [] }, {
    meta: internalVerifierRead,
  });
  if (envelope.status === "none") return { kind: "free", clauses: [] };
  const clauses = envelope.metadata.labelMap.entries.flatMap((entry) =>
    entry.label.confidentiality ?? []
  ).map((clause) => normalizeClause(clause));
  const ifc = (envelope.schema as { ifc?: { writeAuthorizedBy?: unknown } })
    .ifc;
  const lock = ifc?.writeAuthorizedBy;
  if (lock === undefined) return { kind: "free", clauses };
  if (!Array.isArray(lock) || !lock.includes(SNAPSHOT_SHARE_WRITER)) {
    return { kind: "blocked" };
  }
  if (value === undefined) return { kind: "free", clauses };
  if (
    !isObjectNotArray(value) || value.owner !== actor ||
    !isObjectNotArray(value.shares)
  ) {
    throw new Error(
      "Standing share found a locked sheet that is not the actor's",
    );
  }
  return {
    kind: "ours",
    sheet: value as unknown as StandingSheet,
    clauses,
  };
}

/** The runtime's authenticated acting principal, which must be a DID. */
function actingPrincipal(runtime: Runtime): string {
  const tx = runtime.edit();
  try {
    const actor = tx.getCfcState().trustSnapshot?.actingPrincipal;
    if (!isDID(actor)) {
      throw new Error("Standing share requires an authenticated actor");
    }
    return actor;
  } finally {
    tx.abort();
  }
}

/**
 * Replaces or removes one share in the authenticated actor's sheet in a
 * loom: the standing form of {@link commitSnapshotShare}, for a host that
 * holds the owner's recorded consent instead of a click. It is host-only, as
 * the rest of this module is, and no pattern can reach it.
 *
 * The sheet is one document per owner per loom, at the first of
 * {@link STANDING_SHEET_ATTEMPTS} addresses derived from the actor that is
 * empty, holds an unlocked document, or holds the actor's own sheet. It is
 * written inline as one raw document, so the write lock covers every row and
 * removing the last share removes everything. Its label is
 * `anyOf(User(actor), Space(space))` plus the clauses
 * {@link shareCopyRetainedClauses} keeps from `sourceLabel`, plus any clause
 * the stored sheet already carries, since a stored label cannot lose one.
 *
 * Returns the sheet's address, or undefined when a removal found no sheet.
 */
export async function commitStandingShare(
  runtime: Runtime,
  request: StandingShareRequest,
): Promise<NormalizedFullLink | undefined> {
  const { space, shareId, sourceLabel } = request;
  if (!isDID(space)) throw new Error("Standing share needs a loom space DID");
  if (
    typeof shareId !== "string" || shareId === "" || shareId === "__proto__"
  ) {
    throw new Error("Standing share needs a share id");
  }
  const value = request.value === undefined
    ? undefined
    : snapshotJsonValue(request.value);
  const actor = actingPrincipal(runtime);
  const addresses = Array.from(
    { length: STANDING_SHEET_ATTEMPTS },
    (_, attempt) => runtime.getCell(space, standingSheetCause(actor, attempt)),
  );
  // A runtime that has not loaded a sheet address would read it as empty and
  // take it, or lose the shares already there.
  await Promise.all(addresses.map((cell) => cell.sync()));
  const tx = runtime.edit();
  try {
    if (tx.getCfcState().trustSnapshot?.actingPrincipal !== actor) {
      throw new Error("Standing share actor changed while loading the sheet");
    }
    const audience = cfcAtom.space(space);
    const owned = [{ anyOf: [cfcAtom.user(actor), audience] }];
    const retained = value === undefined
      ? []
      : shareCopyRetainedClauses(sourceLabel, actor, audience);
    const slots = addresses.map((cell, attempt) => {
      const link = cell.getAsNormalizedFullLink();
      return { attempt, link, slot: readSheetSlot(tx, link, actor) };
    });
    const ours = slots.find(({ slot }) => slot.kind === "ours");
    if (value === undefined && ours === undefined) {
      tx.abort();
      return undefined;
    }
    const label = (clauses: readonly CfcConfClause[]) => {
      const all: CfcConfClause[] = [];
      for (
        const clause of [...owned, ...retained, ...clauses].map((clause) =>
          normalizeClause(clause)
        )
      ) {
        if (!all.some((kept) => deepEqual(kept, clause))) all.push(clause);
      }
      return all;
    };
    const target = ours ?? slots.find(({ slot }) =>
      slot.kind === "free" &&
      slot.clauses.every((clause) =>
        label([]).some((kept) => deepEqual(kept, clause))
      )
    );
    if (target === undefined) {
      throw new Error(
        "Standing share found every sheet address in the loom taken; remove the documents there or ask the loom's owner",
      );
    }
    const stored = "clauses" in target.slot ? target.slot.clauses : [];
    // The stored shares are rebuilt as plain data: a value read back from the
    // store does not persist when embedded as it is in a new one.
    const shares: Record<string, JSONValue> = {
      ...snapshotJsonValue(
        target.slot.kind === "ours" ? target.slot.sheet.shares : {},
      ) as Record<string, JSONValue>,
    };
    if (value === undefined) delete shares[shareId];
    else shares[shareId] = value;
    setCfcImplementationIdentity(tx, {
      kind: "builtin",
      builtinId: SNAPSHOT_SHARE_WRITER,
    });
    const sheet = runtime.getCell<JSONValue>(
      space,
      standingSheetCause(actor, target.attempt),
      {
        type: "object",
        additionalProperties: true,
        ifc: {
          confidentiality: label(stored),
          writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER],
        },
      },
      tx,
    );
    sheet.setRawUntyped(
      Object.keys(shares).length === 0
        ? undefined
        : { owner: actor, shares } satisfies StandingSheet,
      true,
    );
    const result = await tx.commit().settled;
    if (result.error) {
      throw new Error(`Standing share failed: ${result.error.message}`);
    }
    return target.link;
  } catch (error) {
    tx.abort();
    throw error;
  }
}
