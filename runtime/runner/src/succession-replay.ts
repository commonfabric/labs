/**
 * Re-deriving the succession a piece's earlier source updates imply, under
 * the matching rules this runtime has.
 *
 * A source update records, for each module of the next pattern, the module of
 * the previous one it succeeds, as the runtime making the update matches them
 * (`deriveModulePredecessors()` in `compilation-cache/cell-cache.ts`). A
 * runtime whose rules match less than another's, such as one whose table of
 * moved pattern keys lacks a move the update crossed, records less, and every
 * later update composes over what the piece recorded, so what it left out
 * stays out. A source update therefore first re-derives the piece's earlier
 * source updates under its own rules, each at the history position it
 * recorded at, unless the piece's `pieceSourceDelegations` member says they
 * were re-derived under these rules or later ones already
 * (`MODULE_SUCCESSION_RULES`), and composes over the result
 * (`PatternManager.prepareSourceUpdate()`).
 */

import {
  deriveModulePredecessors,
  type SourceDoc,
} from "./compilation-cache/cell-cache.ts";
import {
  copyStampedEdges,
  type MutableStampedEdges,
  recordEdge,
  type StampedEdges,
} from "./module-delegations.ts";
import type { PieceSourceRevision } from "./runner.ts";

/** One of a piece's earlier source transitions, as a replay reads it. */
export type SuccessionTransition = {
  /** The pattern the transition moved the piece from. */
  readonly previous: string;

  /** The pattern the transition moved the piece to. */
  readonly next: string;

  /** The history position the transition stamped the edges it recorded with. */
  readonly position: number;
};

/**
 * The transitions of `history` that a source update may have made, oldest
 * first: each revision but a baseline whose pattern differs from the one
 * before it, with the position the transition into it stamped. A transition
 * stamps one past the history's length as it read it, and one that appended
 * a baseline before its own revision read one revision fewer.
 */
export function pieceSourceTransitions(
  history: readonly PieceSourceRevision[],
): SuccessionTransition[] {
  const transitions: SuccessionTransition[] = [];
  for (let index = 1; index < history.length; index++) {
    const before = history[index - 1];
    const revision = history[index];
    if (
      revision.operation === "baseline" ||
      before.pattern.identity === revision.pattern.identity
    ) {
      continue;
    }
    transitions.push({
      previous: before.pattern.identity,
      next: revision.pattern.identity,
      position: before.operation === "baseline" ? index : index + 1,
    });
  }
  return transitions;
}

/** A verified source closure, by module identity, as a replay loads one. */
export type SuccessionClosureLoader = (
  identity: string,
) => Promise<ReadonlyMap<string, SourceDoc> | undefined>;

/**
 * Returns, as `edges`, a copy of `recorded` to which each of `transitions`
 * that was a source update adds the edge from each module of its next pattern to the
 * module of its previous one that module succeeds, as this runtime matches
 * them, stamped with the transition's position. `load` supplies the two
 * closures; a transition either of whose closures it does not return, or does
 * not return with the entry module, leaves the replay incomplete.
 *
 * A transition that is no source update moves the piece's source and grants
 * nothing (`applyPieceSourceTransition()`), and its history revision reads
 * like a source update's, so a transition adds edges only where the record
 * shows it was one. A source update always matches the two entry modules,
 * which is the evidence: from the earliest position `recorded` holds a stamp
 * at, the edge between the two entries stamped with the transition's
 * position; before it, the next entry's source document listing the previous
 * entry among its delegations, which a source update stages there once it
 * commits. A transition whose staging failed before the member recorded it
 * adds nothing. That document is the space's rather than the piece's, so a
 * source update of another piece between the same two patterns evidences a
 * transition of this one that was no source update as well, which
 * `docs/specs/cfc-conformance-statement.md` carries as a residual. The
 * listing is read once, as `load` finds it, and the transition's commit does
 * not read it again, so a listing staged after that read leaves its edge out
 * of this replay, which the member then records as done. Missing a late
 * listing only narrows what the replay grants.
 *
 * Only the edges a match makes are added. The transition also took in each
 * predecessor's attested list as it was written then, and the document holding
 * that list may have grown since, so none of it is.
 *
 * `complete` says whether every transition the record does not rule out had
 * both closures at hand. A replay that is not complete adds nothing, returning
 * `recorded`'s edges as they are, and the member records no succession rules
 * for it, so the next source update replays again
 * (`applyPieceSourceTransition()`). Keeping part of it would move the earliest
 * stamp the edges hold, and with it which transitions the next replay takes
 * the record's own evidence for.
 */
export async function replaySuccession(
  recorded: StampedEdges,
  transitions: readonly SuccessionTransition[],
  load: SuccessionClosureLoader,
): Promise<{ edges: MutableStampedEdges; complete: boolean }> {
  const edges = copyStampedEdges(recorded);
  const recordedFrom = earliestStamp(recorded);
  for (const { previous, next, position } of transitions) {
    const inRecord = recordedFrom !== undefined && position >= recordedFrom;
    if (
      inRecord &&
      recorded.get(next)?.get(previous)?.at.includes(position) !== true
    ) {
      continue;
    }
    const before = await load(previous);
    const after = await load(next);
    const nextEntry = after?.get(next);
    if (!before?.has(previous) || nextEntry === undefined) {
      return { edges: copyStampedEdges(recorded), complete: false };
    }
    if (
      !inRecord &&
      !(nextEntry.delegatedModuleIdentities ?? []).includes(previous)
    ) {
      continue;
    }
    const matched = deriveModulePredecessors(
      before,
      [...after!].map(([identity, doc]) => ({
        identity,
        filename: doc.filename,
      })),
      { previous, next },
    );
    for (const [successor, { predecessor }] of matched) {
      recordEdge(edges, successor, predecessor, position);
    }
  }
  return { edges, complete: true };
}

/** The smallest stamp of either kind `edges` holds, if any. */
function earliestStamp(edges: StampedEdges): number | undefined {
  let earliest: number | undefined;
  for (const predecessors of edges.values()) {
    for (const { at, terminal } of predecessors.values()) {
      for (const stamps of [at, terminal]) {
        if (
          stamps.length > 0 && (earliest === undefined || stamps[0] < earliest)
        ) {
          earliest = stamps[0];
        }
      }
    }
  }
  return earliest;
}
