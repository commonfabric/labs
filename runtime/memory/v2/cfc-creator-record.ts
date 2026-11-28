/**
 * What the store admits of a piece's creator record, the `creator` member a
 * runtime writes on a piece's result document beside `value` and `cfc`.
 *
 * The record names the principal the piece was created for, and commit
 * preparation reads it as an authority: a piece's reclassification releases
 * that principal's own `User` clauses, and a field a source update adds binds
 * them as its owner. Commit preparation admits the record only from the
 * runtime's own setup, but a client that skips its runtime's write path can
 * hand the store any record, and a record naming another principal releases
 * that principal's data wherever an honest runtime later runs the piece. So
 * the store holds a session's commit to the one record it can judge: the
 * principal the session authenticated.
 *
 * A commit a session makes may leave a document's record as it found it, or
 * record one where none was stored when it names the session's principal. It
 * may not change or remove a stored record, except by deleting the document.
 * Every session's commit is judged alike, a session of the deployment's own
 * service or delegating identity included. The commits the server makes
 * itself are not judged (`derived`, `system`, and delegated ones): a serving
 * runtime's writes reach the store as its wave's `derived` commit, and its
 * commit preparation admitted a record that may name a run's actor or the
 * creator of the piece whose run placed a child.
 *
 * This is a stopgap: it keeps a client from forging another principal's
 * record, and does not make the record trustworthy on its own. Ways around it
 * remain (`patterns/dev/test/share-space-declassify/PROPOSAL.md`, Risks), and
 * a record bound into the piece's identity would close them as a class.
 */

// SPEC-PENDING https://github.com/commonfabric/specs/pull/112 The store's
// ruling, stacked on https://github.com/commonfabric/specs/pull/87. That
// pull request has the runtime refuse a record its own setup did not make,
// and names the parent's creator for a child; the store rule here also
// refuses a session's record naming anyone but its principal. It refuses
// more than #87 does and stores nothing new. A runtime on a client, behind
// the default-off `pieceCreatorRecord`, then records none where #87 records
// another principal (`#setupInternal` in the runner). The store's ruling
// states both.

import { type FabricValue, valueEqual } from "@commonfabric/data-model";

/** The member of a stored document that holds a piece's creator record. */
export const CREATOR_RECORD_MEMBER = "creator";

/**
 * Why a session's commit may not leave a document with the creator record
 * `proposed` where it stores `stored`, or `undefined` when it may. Each is the
 * document's `creator` member, `undefined` where the document holds none.
 * `principals` are the principals the session authenticated as: the key that
 * signed it, and the root issuer of the proof chain it presented, if any. A
 * session naming none records no creator.
 */
export const creatorRecordRefusal = (
  stored: unknown,
  proposed: unknown,
  principals: readonly string[],
): string | undefined => {
  if (stored === undefined) {
    if (proposed === undefined) return undefined;
    return typeof proposed === "string" && principals.includes(proposed)
      ? undefined
      : "a session records only its own principal as a piece's creator";
  }
  return proposed !== undefined &&
      valueEqual(proposed as FabricValue, stored as FabricValue)
    ? undefined
    : "a piece records its creator once";
};

/**
 * The member of a piece's result document that pins what the piece's
 * reclassification releases from: the pattern, the argument and its value,
 * the instances its sub-patterns run, and the manifest of its internal
 * documents, as the creator's own setup left them. Commit preparation honors
 * a reclassification only while the piece still matches it, so a change
 * anyone else makes leaves the piece releasing nothing rather than releasing
 * something the creator did not choose.
 */
export const CREATOR_PIN_MEMBER = "creatorPin";

/**
 * Why a session's commit may not leave a document with the pin `proposed`
 * where it stores `stored`, or `undefined` when it may. `stored` and
 * `proposed` are the whole document before and after the commit, `undefined`
 * where there is none; a delete is not judged here. Only a session of the
 * piece's creator, the record the document holds after the commit, writes,
 * changes or removes a pin; any other session leaves it as stored.
 * `principals` are as for {@link creatorRecordRefusal}.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/112 The pin rides
// the creator record's ruling and refuses more than it: a pin binds only a
// reclassification, which is behind its own default-off dial.
export const creatorPinRefusal = (
  stored: Readonly<Record<string, unknown>> | null | undefined,
  proposed: Readonly<Record<string, unknown>> | null | undefined,
  principals: readonly string[],
): string | undefined => {
  if (proposed === undefined) return undefined;
  const before = stored?.[CREATOR_PIN_MEMBER];
  const after = proposed?.[CREATOR_PIN_MEMBER];
  if (
    before === undefined || after === undefined
      ? before === after
      : valueEqual(before as FabricValue, after as FabricValue)
  ) {
    return undefined;
  }
  const creator = proposed?.[CREATOR_RECORD_MEMBER];
  return typeof creator === "string" && principals.includes(creator)
    ? undefined
    : "only a session of a piece's creator pins what it releases";
};
