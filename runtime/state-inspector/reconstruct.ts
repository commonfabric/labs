// State-at-(branch, seq) reconstruction by replaying the append-only revision log.
//
// A memory v2 entity document has the shape `{ value: <FabricValue>, source?: … }`.
// Each `revision` row is one operation on that document:
//   - op="set"    → data is the whole replacement document
//   - op="patch"  → data is a JSON-Patch array applied to the document
//   - op="delete" → tombstone (document becomes absent)
//
// Replaying in (seq, op_index) order up to a target seq yields the document as
// of that point in the space's total order. This is the autopsy primitive:
// value-at-seq with no live runtime.
//
// Patch application reuses the SERVER's applier (`@commonfabric/memory/v2/patch`)
// rather than a re-implementation. That matters for fidelity: the server's
// JSON-Patch dialect includes a custom `splice` op and has specific add/remove
// strictness and missing-key creation semantics that a hand-rolled RFC-6902
// applier would get subtly wrong. `applyPatch` is offline-safe (pure value ops;
// no live runtime/cell). See runtime/memory/v2/patch.ts.

import {
  type FabricValue,
  isFabricArray,
  isFabricPlainObject,
} from "@commonfabric/data-model";
import { applyPatchToDocument } from "@commonfabric/memory/v2/patch";
import {
  decodeStoredDocumentPayload,
  decodeStoredPatchListPayload,
  type EntityDocument as StoredDocument,
  type PatchOp,
} from "@commonfabric/memory/v2";
import { isArrayIndexPropertyName } from "@commonfabric/js-values/arrays";

import type { SpaceDb, ValueCell } from "./db.ts";
import { decodeStored } from "./decode.ts";

export interface EntityAddress {
  id: string;
  scope?: string;
  branch?: string;
}

export interface ReconstructOptions extends EntityAddress {
  /** Replay revisions with seq <= atSeq. Defaults to latest. */
  atSeq?: number;
}

/**
 * A stored document as the inspector reads one. It is memory's
 * `EntityDocument` except for `source`, which memory declares as an
 * `EntityRef`. A legacy result document holds a sigil link to its process cell
 * there, and the inspector reads such documents, so `source` is any
 * `FabricValue` here.
 *
 * The members are written out because `Omit<StoredDocument, "source">` does
 * not keep them: on a type that has a string index signature, `Omit` drops
 * every named key and leaves the index signature. `reconstructOutcome()`
 * returns one of memory's documents as one of these, so a change to memory's
 * type that stops it being assignable to this one stops this file compiling.
 */
export type EntityDocument = {
  value?: FabricValue;
  source?: FabricValue;
  [key: string]: FabricValue;
};

export interface PathSelection {
  /** Whether every segment selected an own property. */
  found: boolean;

  /** The selected value. This can be `undefined` when `found` is true. */
  value: FabricValue;
}

/**
 * Navigates own properties using exact string segments and reports whether the
 * selected property exists. Array segments must be canonical array-index
 * property names. The values with own properties to select are arrays, plain
 * objects, and strings, whose own properties are `length` and one per
 * character index. A `FabricSpecialObject` holds its contents privately, so no
 * segment selects anything within one.
 */
export function selectAtPath(
  root: FabricValue,
  path: string[],
): PathSelection {
  const notFound = { found: false, value: undefined };
  let cur: FabricValue = root;
  for (const key of path) {
    if (isFabricArray(cur)) {
      if (!isArrayIndexPropertyName(key)) return notFound;
      const index = Number(key);
      if (!Object.hasOwn(cur, index)) return notFound;
      cur = cur[index];
    } else if (isFabricPlainObject(cur)) {
      if (!Object.hasOwn(cur, key)) return notFound;
      cur = cur[key];
    } else if (typeof cur === "string") {
      if (key === "length") {
        cur = cur.length;
      } else if (isArrayIndexPropertyName(key) && Number(key) < cur.length) {
        cur = cur[Number(key)];
      } else {
        return notFound;
      }
    } else {
      return notFound;
    }
  }
  return { found: true, value: cur };
}

/**
 * Navigates own properties using exact string segments. Array segments must be
 * canonical array-index property names.
 */
export function getAtPath(root: FabricValue, path: string[]): FabricValue {
  return selectAtPath(root, path).value;
}

interface RevRow {
  seq: number;
  op_index: number;
  op: string;
  data: ValueCell;
}

const MAX_SEQ = Number.MAX_SAFE_INTEGER;

/**
 * Read a stored document payload through the memory layer's rule, with THIS
 * package's decoder. The rule — handle an absent payload without asking the
 * decoder, and refuse a root that is not a tree of paths — belongs to the engine
 * and is shared rather than re-derived. The decoder is ours, because a durable
 * file may hold untagged plain-JSON rows that the engine's own boundary decoder
 * does not accept. `cell` is a `revision.data` or `snapshot.value` cell of
 * `space`, in whichever form the row holds it.
 */
function storedDocument(space: SpaceDb, cell: ValueCell): StoredDocument {
  return decodeStoredDocumentPayload(decodeStored, space.valueText(cell));
}

/** Read a stored patch-list payload through the same shared rule. */
function storedPatchList(space: SpaceDb, cell: ValueCell): PatchOp[] {
  return decodeStoredPatchListPayload(decodeStored, space.valueText(cell));
}

/** Does this DB carry a given table? (legacy/partial DBs lack branch/snapshot.) */
function hasTable(space: SpaceDb, name: string): boolean {
  return !!space.get<{ 1: number }>(
    "SELECT 1 FROM sqlite_master WHERE type='table' AND name = ?",
    name,
  );
}

/** One branch a read consults, and the seq its rows are visible up to. */
export interface BranchReadLink {
  branch: string;

  /** Rows with `seq <= atSeq` on this branch are visible from the read. */
  atSeq: number;
}

// A chain depends on the `branch` table, which an offline space file does not
// gain while we hold it open read-only, so it is derived once per (space,
// branch, seq) and reused. Without this a space-wide scan would re-derive the
// same chain for every entity it reconstructs.
const chainCache = new WeakMap<SpaceDb, Map<string, BranchReadLink[]>>();

/**
 * The branches a read on `branch` at `atSeq` consults, nearest first, each with
 * the seq it is read at — the engine's `readRowForBranch` ancestry (`engine.ts`)
 * resolved as a list instead of walked per entity.
 *
 * This is the ONE encoding of "what can a read on this branch see". A read
 * resolves the first link that holds a row; a space-wide scan enumerates the
 * union across links. Both have to agree, or a listing reports itself complete
 * while omitting entities the same branch reads fine.
 */
export function branchReadChain(
  space: SpaceDb,
  branch: string,
  atSeq: number = MAX_SEQ,
): BranchReadLink[] {
  let perSpace = chainCache.get(space);
  if (!perSpace) chainCache.set(space, perSpace = new Map());
  const key = `${atSeq}\u0000${branch}`;
  const hit = perSpace.get(key);
  if (hit) return hit;

  const chain: BranchReadLink[] = [];
  const seen = new Set<string>();
  let current = branch;
  let cut = atSeq;
  // `seen` guards a malformed cycle in `parent_branch`; without it a space
  // whose branch table points back at itself would recur forever.
  while (!seen.has(current)) {
    seen.add(current);
    chain.push({ branch: current, atSeq: cut });
    if (!hasTable(space, "branch")) break;
    const b = space.get<
      { parent_branch: string | null; fork_seq: number | null }
    >("SELECT parent_branch, fork_seq FROM branch WHERE name = ?", current);
    // The default branch is named "" (falsy) — test for null/undefined, not truthiness.
    if (!b || b.parent_branch === null || b.parent_branch === undefined) break;
    // Inherit at min(seq, fork_seq), with `?? 0` matching the engine's fallback
    // exactly (engine.ts) — a malformed null fork_seq must not leak the parent's
    // post-fork head into the child.
    cut = Math.min(cut, b.fork_seq ?? 0);
    current = b.parent_branch;
  }
  perSpace.set(key, chain);
  return chain;
}

/** One (scope, entity) a read on a branch can see, and where it comes from. */
export interface VisibleRevisionRow {
  scope: string;
  id: string;

  /** Revisions on the branch that OWNS it — the history a read can reach. */
  revisions: number;

  /** The chain link that owns it. */
  link: BranchReadLink;
}

/**
 * Every (scope, entity) this branch has RECORDS for, each attributed to the
 * nearest branch holding it — `resolveBranchRow`'s rule applied to a whole
 * space instead of one entity.
 *
 * Records, not readable entities: an entity whose head is a `delete` is
 * enumerated here, because a tombstone is something the branch holds and
 * several callers need to know about it. `visibleEntityRows` is the read-
 * visible set, and drops them. Do not mistake one for the other — the reason
 * this function exists is that the ancestry rule was being written once per
 * caller and drifting one caller at a time, and a caller that reads this as
 * "what a read returns" reintroduces exactly that.
 *
 * Enumeration and reading have to agree about what a branch can see, or a view
 * reports one domain while describing another: a listing that covers inherited
 * entities beside a scope list that does not, or a page naming a per-user scope
 * while showing no cells in it. Narrow with `scope` or `id` when only part of
 * the space is wanted; the remaining shape is identical either way.
 */
export function visibleRevisionRows(
  space: SpaceDb,
  opts: { branch?: string; scope?: string; id?: string } = {},
): VisibleRevisionRow[] {
  const conditions = ["branch = ?", "seq <= ?"];
  if (opts.scope !== undefined) conditions.push("scope_key = ?");
  if (opts.id !== undefined) conditions.push("id = ?");
  const sql = `SELECT scope_key, id, count(*) revs FROM revision
     WHERE ${conditions.join(" AND ")} GROUP BY scope_key, id`;
  const rows: VisibleRevisionRow[] = [];
  const claimed = new Set<string>();
  for (const link of branchReadChain(space, opts.branch ?? "")) {
    const params: (string | number)[] = [link.branch, link.atSeq];
    if (opts.scope !== undefined) params.push(opts.scope);
    if (opts.id !== undefined) params.push(opts.id);
    for (
      const r of space.all<{ scope_key: string; id: string; revs: number }>(
        sql,
        ...params,
      )
    ) {
      const key = `${r.scope_key}\u0000${r.id}`;
      if (claimed.has(key)) continue;
      claimed.add(key);
      rows.push({ scope: r.scope_key, id: r.id, revisions: r.revs, link });
    }
  }
  return rows;
}

/**
 * Ids whose stored rows match every pattern of `like`, across each branch the
 * read can reach. A pattern is matched against a row's payload text as SQL's
 * `LIKE` matches: `%` stands for any run of characters and `_` for any one,
 * and letters match in either case.
 *
 * SQLite applies the patterns to a row it holds as text; a row held by value
 * id is read back and tested here.
 *
 * The patterns are a CANDIDATE filter — each hit is reconstructed and tested
 * properly by the caller — so a union across the chain is enough and no
 * ownership arbitration belongs here: an id matched on a parent but overridden
 * on the child reconstructs to the child's value and fails the real test on its
 * own. Searching local rows only is what goes wrong, by never offering an
 * inherited entity as a candidate at all.
 */
export function candidatesMatching(
  space: SpaceDb,
  opts: { branch: string; scope: string; like: readonly string[] },
): string[] {
  const stmt = space.db.prepare(
    `SELECT id, data FROM revision
     WHERE branch = ? AND scope_key = ? AND seq <= ?
       AND (typeof(data) <> 'text'
         OR (${opts.like.map(() => "data LIKE ?").join(" AND ") || "1"}))
     ORDER BY id`,
  );
  const matchers = opts.like.map(likeMatcher);
  const ids = new Set<string>();
  try {
    for (const link of branchReadChain(space, opts.branch)) {
      const rows = stmt.iter(
        link.branch,
        opts.scope,
        link.atSeq,
        ...opts.like,
      ) as Iterable<{ id: string; data: ValueCell }>;
      for (const { id, data } of rows) {
        if (ids.has(id)) continue;
        const text = space.valueText(data);
        if (text !== null && matchers.every((matches) => matches(text))) {
          ids.add(id);
        }
      }
    }
  } finally {
    stmt.finalize();
  }
  return [...ids];
}

/**
 * Helper for `candidatesMatching()`, which returns a test for the texts SQL's
 * `LIKE` matches against `pattern`. The test matches letters outside ASCII in
 * either case too, where `LIKE` holds them to their own, so it passes every
 * text `LIKE` does and possibly more. Each run of the pattern between two `%`
 * is searched for in turn, so a text is read once per run however many `%`
 * the pattern holds.
 */
function likeMatcher(pattern: string): (text: string) => boolean {
  const sources = pattern.split("%").map((run) =>
    [...run].map((character) =>
      character === "_"
        ? "[\\s\\S]"
        : character.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&")
    ).join("")
  );
  if (sources.length === 1) {
    const whole = new RegExp(`^${sources[0]}$`, "iu");
    return (text) => whole.test(text);
  }
  const first = new RegExp(`^${sources[0]}`, "iu");
  const between = sources.slice(1, -1).filter((source) => source !== "")
    .map((source) => new RegExp(source, "giu"));
  const last = new RegExp(`${sources[sources.length - 1]}$`, "giu");
  return (text) => {
    const start = first.exec(text);
    if (start === null) return false;
    let at = start[0].length;
    for (const run of between) {
      run.lastIndex = at;
      const found = run.exec(text);
      if (found === null) return false;
      at = found.index + found[0].length;
    }
    last.lastIndex = at;
    return last.test(text);
  };
}

/**
 * The branch that owns one entity's records, or undefined when no branch the
 * read can reach holds any.
 *
 * A pass describing ONE entity's history asks this: nearest-branch ownership
 * decides which log the reader can reach, and it hides a parent's writes for an
 * entity the child overrode exactly as it hides the parent's value.
 *
 * NOT a readability check. It follows `visibleRevisionRows` in enumerating
 * RECORDS, so a tombstoned entity has an owning branch while a read of it
 * returns nothing — which is right for a history (a delete is a write worth
 * showing) and wrong as a gate. A caller that needs "can this be read" must
 * reconstruct, or take the entity from `visibleEntityRows`.
 */
export function owningLink(
  space: SpaceDb,
  opts: { branch?: string; scope?: string; id: string },
): BranchReadLink | undefined {
  // `scope` is NOT optional in meaning, only in spelling: ownership is a
  // property of (scope, entity), and the same id can be owned by different
  // branches in `space` and in a user scope. Left unfiltered, the first scoped
  // row to come back would decide, so this defaults the way the rest of the
  // package does rather than answering about an arbitrary scope.
  return visibleRevisionRows(space, {
    ...opts,
    scope: opts.scope ?? "space",
  })[0]?.link;
}

/**
 * Resolve the single revision row visible for `id` at `atSeq` on `branch`,
 * replicating the engine's `readRowForBranch` (`engine.ts`): take the latest
 * local row at/before `atSeq`; if the branch has NONE, inherit the parent's row
 * at `min(atSeq, fork_seq)`, on up to the root. Inheritance resolves WHICH
 * branch owns the visible row; a patch row on a branch with no base of its own
 * replays over what that branch inherits (`reconstructWithinBranch`).
 */
function resolveBranchRow(
  space: SpaceDb,
  branch: string,
  scope: string,
  id: string,
  atSeq: number,
): { row: RevRow; branch: string } | undefined {
  for (const link of branchReadChain(space, branch, atSeq)) {
    const row = space.get<RevRow>(
      `SELECT seq, op_index, op, data FROM revision
       WHERE branch = ? AND id = ? AND scope_key = ? AND seq <= ?
       ORDER BY seq DESC, op_index DESC LIMIT 1`,
      link.branch,
      id,
      scope,
      link.atSeq,
    );
    if (row) return { row, branch: link.branch };
  }
  return undefined;
}

/**
 * Reconstruct a patched document on `branch`, replicating the engine's
 * `reconstructPatchedDocument`: pick a base — the latest `snapshot` (if
 * present and at/after the latest `set`/`delete`) else the latest
 * `set`/`delete` at/before `(rowSeq, rowOpIndex)` — then apply that branch's
 * `patch` rows strictly after the base up to the cut. A `set`/snapshot decodes
 * to its document and a `delete` starts from `{}`. With no base on the branch
 * at all, its patches were written over the document it inherits, which its
 * parent holds as of the fork point (`inheritedDocument`), and they replay
 * over that, as the engine reads them.
 */
function reconstructWithinBranch(
  space: SpaceDb,
  branch: string,
  scope: string,
  id: string,
  rowSeq: number,
  rowOpIndex: number,
  options: { exact?: boolean; visited?: Set<string> } = {},
): StoredDocument {
  // Tuple bounds follow the revision index's order, so SQLite can seek to
  // the requested range instead of filtering the instance's entire history.
  const base = space.get<RevRow>(
    `SELECT seq, op_index, op, data FROM revision
     WHERE branch = ? AND id = ? AND scope_key = ? AND op IN ('set','delete')
       AND (seq, op_index) <= (?, ?)
     ORDER BY seq DESC, op_index DESC LIMIT 1`,
    branch,
    id,
    scope,
    rowSeq,
    rowOpIndex,
  );

  let doc: StoredDocument | undefined = base && base.op === "set"
    ? storedDocument(space, base.data)
    : base
    ? {}
    : undefined;
  let baseSeq = base ? base.seq : 0;
  let baseOpIndex = base ? base.op_index : -1;

  // Prefer a snapshot base when it's at/after the set/delete base — the engine
  // does this for speed AND it future-proofs against any revision compaction
  // behind a snapshot. The snapshot is keyed by seq only and represents the full
  // materialized document at that seq, so patches strictly AFTER its seq apply.
  // An exact-row reconstruction wants the state after one row, not after its
  // whole commit, so it takes no snapshot at the row's own seq (the engine's
  // `readRevision` draws the same line).
  if (hasTable(space, "snapshot")) {
    const snap = space.get<{ seq: number; value: ValueCell }>(
      options.exact
        ? `SELECT seq, value FROM snapshot
           WHERE branch = ? AND id = ? AND scope_key = ? AND seq < ?
           ORDER BY seq DESC LIMIT 1`
        : `SELECT seq, value FROM snapshot
           WHERE branch = ? AND id = ? AND scope_key = ? AND seq <= ?
           ORDER BY seq DESC LIMIT 1`,
      branch,
      id,
      scope,
      rowSeq,
    );
    if (snap && snap.seq >= baseSeq) {
      // A snapshot is a materialized document, held to the same root rule as
      // any other. Decoding it without that check lets a malformed one through
      // for later patches to rebuild a valid-looking document over.
      doc = storedDocument(space, snap.value);
      baseSeq = snap.seq;
      baseOpIndex = MAX_SEQ; // patches with seq > snapshot.seq only
    }
  }

  // No set, delete or snapshot on this branch: start from what it inherits.
  if (doc === undefined) {
    doc = inheritedDocument(
      space,
      branch,
      scope,
      id,
      options.visited ?? new Set(),
    );
  }

  const patches = space.all<RevRow>(
    `SELECT seq, op_index, op, data FROM revision
     WHERE branch = ? AND id = ? AND scope_key = ? AND op = 'patch'
       AND (seq, op_index) > (?, ?)
       AND (seq, op_index) <= (?, ?)
     ORDER BY seq ASC, op_index ASC`,
    branch,
    id,
    scope,
    baseSeq,
    baseOpIndex,
    rowSeq,
    rowOpIndex,
  );
  for (const p of patches) {
    // `applyPatchToDocument`, not bare `applyPatch`: a root op can replace the
    // document with any value, and the engine rejects at the FIRST patch that
    // leaves a non-document. Checking only the final result would let a later
    // patch restore an object and launder the invalid step before it.
    doc = applyPatchToDocument(doc, storedPatchList(space, p.data));
  }
  return doc;
}

/**
 * The document `branch` inherits for `id`: what its parent holds, read in
 * full, as of the fork point, or `{}` when the parent holds nothing there or
 * the branch inherits nothing (the default branch, a store without a `branch`
 * table, or a branch with no parent). This is the engine's fallback in
 * `reconstructPatchedDocument` for patches with no base on their own branch,
 * fork point `?? 0` included, and where a replay of a branch's own writes
 * starts (`entityTimeline`). `visited` holds the branches already asked on
 * this read, so a malformed cycle in `parent_branch` ends rather than recurs.
 * Throws when the parent's document does not decode, or when the row it
 * resolves to holds an operation other than `set`, `patch` or `delete`.
 */
export function inheritedDocument(
  space: SpaceDb,
  branch: string,
  scope: string,
  id: string,
  visited: Set<string> = new Set(),
): StoredDocument {
  // The default branch is named "" (falsy) — test for it by value.
  if (branch === "" || !hasTable(space, "branch") || visited.has(branch)) {
    return {};
  }
  visited.add(branch);
  const lineage = space.get<
    { parent_branch: string | null; fork_seq: number | null }
  >("SELECT parent_branch, fork_seq FROM branch WHERE name = ?", branch);
  if (
    !lineage || lineage.parent_branch === null ||
    lineage.parent_branch === undefined
  ) return {};
  const resolved = resolveBranchRow(
    space,
    lineage.parent_branch,
    scope,
    id,
    lineage.fork_seq ?? 0,
  );
  if (!resolved || resolved.row.op === "delete") return {};
  if (resolved.row.op === "set") {
    return storedDocument(space, resolved.row.data);
  }
  if (resolved.row.op !== "patch") {
    // Replayed as a patch, an operation no reader understands would pass as
    // a document; the engine refuses it too.
    throw new Error(`Unsupported revision operation: ${resolved.row.op}`);
  }
  return reconstructWithinBranch(
    space,
    resolved.branch,
    scope,
    id,
    resolved.row.seq,
    resolved.row.op_index,
    { visited },
  );
}

/**
 * The document a stored row produces: the state after exactly that row and
 * before any later operation of the same commit. This package's spelling of
 * the engine's `readRevision`, for checking a compaction's materialized
 * boundaries against the backup they were materialized from. Throws when
 * the row is not there; a `delete` row produces `undefined`.
 */
export function reconstructRevision(
  space: SpaceDb,
  opts: EntityAddress & { seq: number; opIndex: number },
): StoredDocument | undefined {
  const branch = opts.branch ?? "";
  const scope = opts.scope ?? "space";
  const row = space.get<RevRow>(
    `SELECT seq, op_index, op, data FROM revision
     WHERE branch = ? AND id = ? AND scope_key = ? AND seq = ? AND op_index = ?`,
    branch,
    opts.id,
    scope,
    opts.seq,
    opts.opIndex,
  );
  if (row === undefined) {
    throw new Error(
      `no revision of ${opts.id} (${scope}) at ${opts.seq}/${opts.opIndex}`,
    );
  }
  if (row.op === "delete") return undefined;
  if (row.op === "set") return storedDocument(space, row.data);
  return reconstructWithinBranch(
    space,
    branch,
    scope,
    opts.id,
    row.seq,
    row.op_index,
    { exact: true },
  );
}

/**
 * The result of reconstructing an entity, naming WHY there is no document when
 * there is none. Four unrelated situations leave an entity without a document
 * at a (branch, seq), and a reader told only "no document" cannot tell a routine
 * deletion from a corrupt payload. `reconstructDocument` collapses `deleted`,
 * `empty` and `absent` back to `undefined` for callers that do not care, and
 * rethrows an `undecodable` one; the callers that report entities to a human
 * read this instead, and never have to catch.
 */
export type ReconstructOutcome =
  | { status: "present"; document: EntityDocument }
  /** The visible head row is a `delete` — the entity was removed. */
  | { status: "deleted" }
  /** The visible head row is a `set` that stored no data. */
  | { status: "empty" }
  /** No revision row is visible at this (branch, scope, seq). */
  | { status: "absent" }
  /** The stored payload did not decode. `error` is the original throw. */
  | { status: "undecodable"; error: unknown };

/** The `status` values that carry no document. */
export type AbsenceStatus = Exclude<ReconstructOutcome["status"], "present">;

/**
 * Reconstruct an entity document at a (branch, seq) by replicating the engine's
 * read path (`read()` → `readRowForBranch` → `reconstructPatchedDocument` in
 * `runtime/memory/v2`), proven identical by `reconstruct-parity.test.ts` which
 * drives the real engine. Branch inheritance resolves the visible ROW (not a
 * merged log), and a patched row replays over its branch's base, or, with no
 * base on that branch, over what the branch inherits at its fork point.
 *
 * A decode failure is returned as `undecodable` rather than thrown, so that one
 * corrupt entity does not abort a walk over a whole space.
 */
export function reconstructOutcome(
  space: SpaceDb,
  opts: ReconstructOptions,
): ReconstructOutcome {
  const branch = opts.branch ?? "";
  const scope = opts.scope ?? "space";
  const atSeq = opts.atSeq ?? MAX_SEQ;

  const resolved = resolveBranchRow(space, branch, scope, opts.id, atSeq);
  if (!resolved) return { status: "absent" };

  const { row, branch: rb } = resolved;
  if (row.op === "delete") return { status: "deleted" };
  try {
    // A `set` stores no data only when `data` is NULL. An empty string is a
    // payload, and a malformed one — it belongs with the decode failures below.
    //
    // The engine reads a NULL payload as `null` and rejects it as a document,
    // so this names as `empty` what the engine names an error. Both carry no
    // document, which is what `reconstructDocument` reports either way; the
    // status is finer than the engine's because a listing that says "(no data)"
    // tells a reader something "(undecodable)" does not.
    if (row.op === "set" && row.data === null) return { status: "empty" };
    // Both arms return a document already held to the root rule — `storedDocument`
    // checks the payload it decodes, and every boundary inside the patch chain is
    // checked as it is crossed — so a present outcome here carries a document no
    // reader has to re-test, and a malformed one arrives as the shared rule's own
    // error, naming the shape it found.
    const document = row.op === "set"
      ? storedDocument(space, row.data)
      // patch: reconstruct within the branch that owns the resolved row.
      : reconstructWithinBranch(
        space,
        rb,
        scope,
        opts.id,
        row.seq,
        row.op_index,
      );
    return { status: "present", document };
  } catch (error) {
    return { status: "undecodable", error };
  }
}

/**
 * The document an entity holds at a (branch, seq), or `undefined` when it holds
 * none. Throws the decode error for a payload that does not decode. Callers that
 * distinguish a tombstone from corruption call {@link reconstructOutcome}.
 */
export function reconstructDocument(
  space: SpaceDb,
  opts: ReconstructOptions,
): EntityDocument | undefined {
  const outcome = reconstructOutcome(space, opts);
  if (outcome.status === "undecodable") throw outcome.error;
  return outcome.status === "present" ? outcome.document : undefined;
}

export interface ValueAtResult {
  exists: boolean;

  /** The full reconstructed document (`{ value, source, … }`). */
  document?: EntityDocument;

  /** The value navigated to `path` within `document.value`. */
  value?: FabricValue;
}

/** A reconstructed value result that distinguishes a missing selected path. */
export interface SelectedValueAtResult extends ValueAtResult {
  /** Whether the requested path exists within a reconstructed document. */
  pathExists: boolean;
}

/** Reconstruct then navigate into `document.value` by path. */
export function getValueAt(
  space: SpaceDb,
  opts: ReconstructOptions,
  path: string[] = [],
): SelectedValueAtResult {
  const document = reconstructDocument(space, opts);
  if (document === undefined) return { exists: false, pathExists: false };
  if (!Object.hasOwn(document, "value")) {
    return { exists: true, document, pathExists: false };
  }
  const selected = selectAtPath(document.value, path);
  return {
    exists: true,
    document,
    pathExists: selected.found,
    value: selected.value,
  };
}
