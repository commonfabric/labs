import { Database } from "@db/sqlite";
import type { FabricValue, JSONSchema } from "@commonfabric/api";
import {
  debugStr,
  hashStringOf,
  isFabricPlainContainer,
  taggedHashStringOf,
  valueEqual,
} from "@commonfabric/data-model";
import { walkSchemaDocumentClosure } from "@commonfabric/data-model-schema/schema-closure";
import { isSubschema } from "@commonfabric/data-model-schema/schema-walk";
import {
  classifySchemaMeta,
  collectExternalSchemaRefHashes,
  SCHEMA_META_MEMBER,
  schemaMetaRefHashes,
} from "@commonfabric/data-model-schema/schema-refs";
import { isArrayIndexPropertyName } from "@commonfabric/js-values/arrays";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import {
  anchorsEnvelopeWith,
  AnchorsLabelError,
  anchorsSchemaDocument,
  anchorsSchemaHash,
  confidentialityOver,
  integrityOver,
} from "./cfc-anchors-label.ts";
import {
  judgeOwnerReleaseByIntent,
  OWNER_RELEASE_BY_INTENT_RECORD_PREFIX,
  parseOwnerReleaseByIntentRecord,
  type VerifiedOwnerReleaseByIntent,
} from "./cfc-owner-release-by-intent.ts";
import {
  CREATOR_RECORD_MEMBER,
  creatorRecordRefusal,
} from "./cfc-creator-record.ts";
import { broaderCellScopes } from "./cfc-scoped-instance-labels.ts";
import { isCfcLabelDocumentContent } from "./cfc-stored-envelope.ts";
import {
  admitsDroppedDeclaredPaths,
  droppedDeclaredPaths,
} from "./envelope-admission.ts";
import { findNumericLabelField } from "./label-metadata-table.ts";
import { mapLinkSchemas } from "./schema-table-links.ts";
import {
  applySqliteCommitWrite,
  RowLabelCommitError,
} from "./sqlite/commit-eval.ts";
export { RowLabelCommitError } from "./sqlite/commit-eval.ts";
import {
  applyPatchToDocument,
  emptyEntityDocument,
  PatchApplyError,
  patchOpChangesParentKeySet,
  touchedPointerPaths,
} from "./patch.ts";
import {
  encodePointer,
  isPrefixPath,
  parentPath,
  parsePointer,
  pathsOverlap,
} from "./path.ts";
import { replaceSchedulerBasisRows } from "./scheduler-basis.ts";
import { TouchedPathIndex } from "./touched-path-index.ts";
import { ExecutionLeases } from "./execution-lease.ts";
import { HeldDocuments } from "./held-documents.ts";
import { prepare, type PreparedStatement } from "./prepared-statement.ts";
import {
  encodeStoredCommit,
  someStoredForm,
  type StoredClientCommit,
} from "./stored-commit.ts";
import {
  insertExecutionOutboxRows,
  type OutboxAppendRow,
} from "./execution-outbox.ts";
import {
  createDefaultOperationCodecRegistry,
  operationBaselineHash,
  type OperationCodec,
  type OperationCodecRegistry,
  sameAnchors,
} from "./operation-codec.ts";
import {
  containsReservedSchemaRefSubstring,
  containsSyncSchemaRefString,
  findSyncSchemaRef,
} from "./sync-schema-ref.ts";
import {
  VALUE_STORE_SCHEMA,
  type ValueCell,
  ValueStore,
} from "./value-store.ts";
import {
  COMMIT_RECORD_SCHEMA,
  CommitRecords,
  encodeResolution,
  resolutionText,
} from "./commit-record.ts";
import { SharedValues } from "./shared-values.ts";
import { aclDocId, isDeletionTombstone } from "../acl.ts";
import { SPACE_INVITES_REVISION_DOC_ID } from "../space-invites.ts";
import { deletionTombstoneOf, readAclHeads } from "./acl-heads.ts";
import { prefixRange } from "./prefix-range.ts";
import {
  type ApplyOpOperation,
  type ApplyOpResolution,
  type BranchInfo,
  type BranchName,
  carriesMarkedSplice,
  type CellScope,
  type ClientCommit,
  type CommitClass,
  commitPreconditionValueHash,
  decodeTrustedMemoryBoundary,
  DEFAULT_BRANCH,
  type DeleteOperation,
  type DerivedWriteAnnotation,
  type EffectIntentEntry,
  encodeMemoryBoundary,
  type EntityDocument,
  type EntityId,
  type EventAppendDecl,
  EventAppendDuplicateError,
  type FieldAnchors,
  getServerExecutionConfig,
  identityOfScopeKey,
  type IntegratedOperation,
  isEntityDocument,
  isOperationAnchorsDocId,
  isScopeKey,
  type OpCursor,
  type Operation,
  operationAnchorsDocId,
  type OperationFieldAddress,
  type OperationFieldQuery,
  type OperationFieldSnapshot,
  parseFieldAnchors,
  type PatchOp,
  type PatchOperation,
  ProtocolError,
  type Reference,
  type ReleaseOpFieldOperation,
  resolvePrincipalSessionKey,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
  scopeOfScopeKey,
  SERVER_EXECUTION_ATTENTION_DOC_ID,
  SERVER_EXECUTION_EFFECTS_DOC_ID,
  type SessionEffectsDocValue,
  type SessionId,
  type SetOperation,
  type SqliteOperation,
  STREAM_ENTRIES_DOC_PREFIX,
  streamEntriesDocId,
  type StreamEventEntry,
  type StreamEventFiredAt,
  type StreamEventsDocValue,
  type StreamLinkRef,
  tableDeclaresRowLabel,
  type ValuePath,
} from "../v2.ts";

// The scope_key vocabulary is PROTOCOL vocabulary and lives in the
// wire-shape module (../v2.ts, beside CellScope) as the ONE definition —
// ledger LD3 (key-vocabulary.md §3). The engine imports it and re-exports
// the names its consumers historically reached through `Engine.*`; it
// defines no scope-key format of its own. Identity DERIVATION stays
// engine-owned: admission threads the authenticated session's
// principal/sessionId into the constructor for `authored` traffic.
export {
  principalOfSessionKey,
  ProtocolError,
  resolveScopeKey,
} from "../v2.ts";

const DEFAULT_SCOPE: CellScope = "space";
// The space scope's one shared instance, per the shared vocabulary (the
// `scope ?? "space"` construction below and every stored default agree).
const DEFAULT_SCOPE_KEY: ScopeKey = "space";
const normalizeScope = (scope: CellScope | undefined): CellScope =>
  scope ?? DEFAULT_SCOPE;

const integratedOperationId = (
  address: {
    branch: BranchName;
    id: EntityId;
    scopeKey: string;
    path: readonly string[];
  },
  epoch: number,
  version: number,
): string =>
  `op:${
    hashStringOf(encodeMemoryBoundary({
      branch: address.branch,
      id: address.id,
      scopeKey: address.scopeKey,
      path: [...address.path],
      epoch,
      version,
    }))
  }`;

const sameEventEntryExceptResolution = (
  left: StreamEventEntry,
  right: StreamEventEntry,
): boolean => {
  const { resolution: _leftResolution, ...leftRest } = left;
  const { resolution: _rightResolution, ...rightRest } = right;
  return valueEqual(leftRest as FabricValue, rightRest as FabricValue);
};

const isEventAttentionResolution = (
  value: StreamEventEntry["resolution"],
): boolean =>
  value?.kind === "dismissed" ||
  (value?.kind === "retried" && typeof value.eventId === "string" &&
    value.eventId !== "");

export const resolveCommitSessionKey = (
  sessionId: SessionId,
  principal?: string,
): string =>
  principal ? resolvePrincipalSessionKey(principal, sessionId) : sessionId;

const PRAGMAS = `
  PRAGMA journal_mode = WAL;
  PRAGMA synchronous = NORMAL;
  PRAGMA busy_timeout = 5000;
  PRAGMA cache_size = -64000;
  PRAGMA temp_store = MEMORY;
  PRAGMA mmap_size = 268435456;
  PRAGMA foreign_keys = ON;
`;

const NEW_DB_PRAGMAS = `
  PRAGMA page_size = 32768;
`;

/** The default branch every store holds, which the schema seeds. */
const SEED_DEFAULT_BRANCH = `
INSERT OR IGNORE INTO branch (name, created_seq, head_seq, status)
VALUES ('', 0, 0, 'active');
`;

// The schema, like the migrations below, opens with an immediate transaction:
// it takes the write lock up front and waits on the busy timeout for it. A
// deferred transaction reads the schema first and writes after, and fails at
// once rather than waiting when another connection committed in between,
// which is what a second connection to a store opens into while the first is
// writing (the serving loop's worker beside the memory server).
const INIT = `
BEGIN IMMEDIATE TRANSACTION;

CREATE TABLE IF NOT EXISTS authorization (
  ref            TEXT    NOT NULL PRIMARY KEY,
  authorization  JSON    NOT NULL,
  created_at     TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS invocation (
  ref         TEXT    NOT NULL PRIMARY KEY,
  iss         TEXT    NOT NULL,
  aud         TEXT,
  cmd         TEXT    NOT NULL,
  sub         TEXT    NOT NULL,
  invocation  JSON    NOT NULL,
  created_at  TEXT    NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_invocation_sub ON invocation (sub);
CREATE INDEX IF NOT EXISTS idx_invocation_cmd ON invocation (cmd);
CREATE INDEX IF NOT EXISTS idx_invocation_iss ON invocation (iss);

CREATE TABLE IF NOT EXISTS "commit" (
  seq                INTEGER NOT NULL PRIMARY KEY,
  branch             TEXT    NOT NULL DEFAULT '',
  session_id         TEXT    NOT NULL,
  local_seq          INTEGER NOT NULL,
  invocation_ref     TEXT,
  authorization_ref  TEXT,
  original           JSON    NOT NULL,
  resolution         JSON    NOT NULL,
  created_at         TEXT    NOT NULL DEFAULT (datetime('now')),
  -- Server-execution v2 commit class: 'authored' | 'derived' | 'system', a
  -- closed set (docs/specs/server-side-execution/protocol.md §1). Determined
  -- by the admission path that processed the commit, never client-supplied.
  -- Written in every flag arm; enforced only under
  -- EXPERIMENTAL_SERVER_EXECUTION. Kept last so migrated stores and fresh
  -- stores agree on column order.
  class              TEXT    NOT NULL DEFAULT 'authored',
  -- The producing lease holder, derived-class commits only (protocol.md §7's
  -- closed metadata list: 'holder' — derived only). NULL on every other
  -- class. Admission verified it against the memory server's lease map before
  -- the insert (serving-loop.md §2), so a stored value names the holder that
  -- actually held the lease at admission time.
  holder             TEXT,
  -- Per-write identity annotations WITHIN a derived commit's body
  -- (protocol.md §1: the addressing/attribution pair, per action run, and
  -- the action whose run made each write) and
  -- the eventIds the commit consequences (protocol.md §7: consequenceOf,
  -- derived only — bounded by the wave's input, never graph-scaled). JSON
  -- arrays; NULL on every non-derived class. Attribution decides nothing
  -- (protocol.md §1); the scopeKey half was CONSUMED at admission to
  -- key scoped rows.
  annotations        JSON,
  consequence_of     JSON,
  -- The watermark this derived commit is current through (protocol.md §4,
  -- §7's closed metadata list: 'derivedThrough' — derived only). NULL on
  -- every other class, and NULL on derived commits produced outside a
  -- serving loop (stage-D-era test waves predate the watermark). The
  -- watermark DOC (one well-known doc per space) rides the commit's own
  -- operations; this column is the metadata half.
  derived_through    INTEGER,
  -- Server-produced AUTHORED commits only (protocol.md §2's delegated
  -- row, §2b): the ORIGINATING chain actor + the capability grant this
  -- commit was admitted under — delegation, never session-identity
  -- impersonation. NULL on every other admission path.
  acting_principal   TEXT,
  acting_session     TEXT,
  capability_ref     TEXT,
  -- The compact form of a row (commit-record.ts): the replay identity of a
  -- row whose \`original\` is a blob, and its chunked confirmed reads. Both
  -- NULL on a row in text form. Declared last so a migrated store, which
  -- gains them by ALTER TABLE, agrees on column order.
  digest             BLOB,
  reads              BLOB,
  FOREIGN KEY (invocation_ref) REFERENCES invocation(ref),
  FOREIGN KEY (authorization_ref) REFERENCES authorization(ref)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_commit_session_local_seq
  ON "commit" (session_id, local_seq);

CREATE TABLE IF NOT EXISTS revision (
  branch      TEXT    NOT NULL DEFAULT '',
  id          TEXT    NOT NULL,
  scope_key   TEXT    NOT NULL DEFAULT 'space',
  seq         INTEGER NOT NULL,
  op_index    INTEGER NOT NULL,
  op          TEXT    NOT NULL,
  data        JSON,
  commit_seq  INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq, op_index),
  FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
);
CREATE INDEX IF NOT EXISTS idx_revision_commit
  ON revision (commit_seq);
-- Serves a read of a branch's revisions in a range of seqs, whatever their
-- ids: the primary key leads with the id and cannot bound such a read.
CREATE INDEX IF NOT EXISTS idx_revision_branch
  ON revision (branch, seq);

CREATE TABLE IF NOT EXISTS head (
  branch    TEXT    NOT NULL,
  id        TEXT    NOT NULL,
  scope_key TEXT    NOT NULL DEFAULT 'space',
  seq       INTEGER NOT NULL,
  op_index  INTEGER NOT NULL,
  op        TEXT    NOT NULL CHECK (op IN ('set', 'patch', 'delete')),
  PRIMARY KEY (branch, id, scope_key)
);

CREATE TABLE IF NOT EXISTS snapshot (
  branch  TEXT    NOT NULL DEFAULT '',
  id      TEXT    NOT NULL,
  scope_key TEXT  NOT NULL DEFAULT 'space',
  seq     INTEGER NOT NULL,
  value   JSON    NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq)
);

CREATE TABLE IF NOT EXISTS op_field_epoch (
  branch         TEXT    NOT NULL DEFAULT '',
  id             TEXT    NOT NULL,
  scope_key      TEXT    NOT NULL DEFAULT 'space',
  path           JSON    NOT NULL,
  epoch          INTEGER NOT NULL,
  codec          TEXT    NOT NULL,
  version        INTEGER NOT NULL,
  baseline_hash  TEXT    NOT NULL,
  materialized   JSON    NOT NULL,
  active         INTEGER NOT NULL DEFAULT 1,
  commit_seq     INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, path)
);

CREATE TABLE IF NOT EXISTS op_submission (
  branch              TEXT    NOT NULL DEFAULT '',
  id                  TEXT    NOT NULL,
  scope_key           TEXT    NOT NULL DEFAULT 'space',
  path                JSON    NOT NULL,
  epoch               INTEGER NOT NULL,
  submission_id       TEXT    NOT NULL,
  codec               TEXT    NOT NULL,
  base_version        INTEGER NOT NULL,
  submitted_payload   JSON    NOT NULL,
  integrated_from     INTEGER NOT NULL,
  integrated_to       INTEGER NOT NULL,
  integrated_payload  JSON    NOT NULL,
  commit_seq          INTEGER NOT NULL,
  op_index            INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, path, epoch, submission_id),
  FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
);
CREATE INDEX IF NOT EXISTS idx_op_submission_commit
  ON op_submission (commit_seq, op_index);

CREATE TABLE IF NOT EXISTS op_integrated (
  branch         TEXT    NOT NULL DEFAULT '',
  id             TEXT    NOT NULL,
  scope_key      TEXT    NOT NULL DEFAULT 'space',
  path           JSON    NOT NULL,
  epoch          INTEGER NOT NULL,
  version        INTEGER NOT NULL,
  op_id          TEXT    NOT NULL UNIQUE,
  submission_id  TEXT    NOT NULL,
  payload        JSON    NOT NULL,
  commit_seq     INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, path, epoch, version),
  FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
);

CREATE TABLE IF NOT EXISTS op_checkpoint (
  branch        TEXT    NOT NULL DEFAULT '',
  id            TEXT    NOT NULL,
  scope_key     TEXT    NOT NULL DEFAULT 'space',
  path          JSON    NOT NULL,
  epoch         INTEGER NOT NULL,
  version       INTEGER NOT NULL,
  materialized  JSON    NOT NULL,
  commit_seq    INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, path, epoch, version),
  FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
);

CREATE TABLE IF NOT EXISTS branch (
  name           TEXT    NOT NULL PRIMARY KEY,
  parent_branch  TEXT,
  fork_seq       INTEGER,
  created_seq    INTEGER NOT NULL DEFAULT 0,
  head_seq       INTEGER NOT NULL DEFAULT 0,
  status         TEXT    NOT NULL DEFAULT 'active',
  created_at     TEXT    NOT NULL DEFAULT (datetime('now')),
  deleted_at     TEXT,
  FOREIGN KEY (parent_branch) REFERENCES branch(name)
);
${SEED_DEFAULT_BRANCH}
-- Unused: the single-deriver lease lives in the memory server's memory
-- (docs/specs/server-side-execution/serving-loop.md §2). Nothing reads or
-- writes this table. TODO(seefeld): Drop it once no deployed process writes
-- its rows.
CREATE TABLE IF NOT EXISTS execution_lease (
  space       TEXT    NOT NULL PRIMARY KEY,
  holder      TEXT    NOT NULL,
  expires_at  INTEGER NOT NULL
);

-- Server-execution v2: the scheduler basis index
-- (docs/specs/server-side-execution/serving-loop.md §3b) — "output current
-- iff these inputs unchanged since these seqs". Ids + seqs ONLY, overwritten
-- in place per (action, action_scope_key); never payloads, never per-run
-- history (payloads or per-run history are the evidence log, FORBIDDEN).
-- Rows are written INSIDE a wave's derived store transaction — never own
-- commits, never pushed to subscribers, never read at admission. Recovery
-- and warm start are the same move: activation re-marks the dirty frontier
-- by comparing recorded input seqs against current heads. The table starts
-- EMPTY: nothing is backfilled from the dropped observation tables (D10).
-- The writer is scheduler-basis.ts (stage D), invoked inside a wave's
-- derived store transaction; nothing invokes it in production until the
-- serving loop lands (plan Phase 1 stages E-F).
-- One standalone table. No FOREIGN KEY clauses anywhere: v1's satellites
-- all hung off scheduler_observation; the v2 index references nothing and
-- nothing references it.
CREATE TABLE IF NOT EXISTS scheduler_basis (
  branch           TEXT    NOT NULL, -- engine-v3 branch, as on every table
  action           TEXT    NOT NULL, -- durable action identity/fingerprint;
                                     --   restart-stable (a per-process
                                     --   component would empty the index
                                     --   exactly when recovery reads it)
  action_scope_key TEXT    NOT NULL, -- the INSTANCE that ran (scopes.md §7
                                     --   M2 re-keying; scope_key vocabulary
                                     --   is today's resolveScopeKey, moving
                                     --   to the wire-shape module per LD3,
                                     --   key-vocabulary.md §3)
  entity_space     TEXT    NOT NULL, -- the input doc's space: foreign reads
                                     --   are logged reads too
                                     --   (serving-loop.md §3b cross-space)
  entity           TEXT    NOT NULL, -- the input doc id
  entity_scope_key TEXT    NOT NULL, -- the input INSTANCE read
  seq              INTEGER NOT NULL, -- the input's seq at read time, in the
                                     --   entity's own space's sequence;
                                     --   in-wave reads share the wave's
                                     --   commit seq
  PRIMARY KEY (branch, action, action_scope_key,
               entity_space, entity, entity_scope_key)
);

-- Server-execution v2: the currency index
-- (docs/specs/server-side-execution/serving-loop.md §3b) — which stored
-- outputs a serving loop vouched for, and what marks them stale. Ids + seqs
-- ONLY, overwritten in place per slice of a piece; never payloads, never
-- per-run history. The writer and every reader is currency-index.ts. Rows
-- are never pushed to subscribers and never read at admission.
--
-- A piece is recorded in slices, one per scope key its computations ran at:
-- 'space' for what every viewer shares, and a user's or a session's key for
-- what was computed for them alone. The slice leads each key, so reading
-- one viewer's slices reads no other viewer's rows.
--
-- One row per recorded slice: the raw id of the piece's result document, the
-- slice's mark (0 clean, 1 a piece that writes one of its inputs is marked,
-- 2 one of its own rows is behind or it was not vouched for), whether it has
-- been clean since its record was stored, the epoch it was recorded under,
-- and whether its latest record was stored not vouched for. A recorded piece
-- always has a 'space' slice.
CREATE TABLE IF NOT EXISTS currency_slice (
  branch    TEXT    NOT NULL,
  slice     TEXT    NOT NULL,
  piece     TEXT    NOT NULL,
  mark      INTEGER NOT NULL,
  was_clean INTEGER NOT NULL,
  epoch     TEXT    NOT NULL,
  unvouched INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (branch, slice, piece)
);
CREATE INDEX IF NOT EXISTS idx_currency_slice_piece
  ON currency_slice (branch, piece);
-- When a slice stops being current whatever its rows say: the time, in
-- milliseconds since the epoch, of the next tick of a clock one of its runs
-- read. No commit marks a slice then, so the index marks it the next time
-- its marks are brought up to date. A slice with no row holds until a commit
-- marks it. The time is a REAL: this store's connection reads an INTEGER as
-- 32 bits, which a time in milliseconds does not fit.
CREATE TABLE IF NOT EXISTS currency_expiry (
  branch     TEXT NOT NULL,
  slice      TEXT NOT NULL,
  piece      TEXT NOT NULL,
  expires_at REAL NOT NULL,
  PRIMARY KEY (branch, slice, piece)
);
CREATE INDEX IF NOT EXISTS idx_currency_expiry_time
  ON currency_expiry (branch, expires_at);
-- The pieces that enclose a recorded piece: a demand for one of theirs is a
-- demand for it.
CREATE TABLE IF NOT EXISTS currency_under (
  branch TEXT NOT NULL,
  piece  TEXT NOT NULL,
  root   TEXT NOT NULL,
  PRIMARY KEY (branch, piece, root)
);
-- The pieces a root encloses, which a judgment asks of each root it would
-- leave unstarted.
CREATE INDEX IF NOT EXISTS idx_currency_under_root
  ON currency_under (branch, root, piece);
-- What a slice read: the document instance, with the seq the slice saw it
-- at. entity_scope_key = '*' is a read whose instance the recording loop
-- could not name, which a change to any instance of the document is ahead
-- of. derived = 1 names a document some computation writes, which a slice is
-- only as current as. paths is the JSON of the paths the slice read in the
-- instance, cut to their first component, and NULL for a read of the whole
-- document: a revision is ahead of the row only where it wrote one of them
-- (currency-index.ts). A store whose table predates the column gains it when
-- it is opened (migrateCurrencyRowPaths), and its rows read as NULL.
CREATE TABLE IF NOT EXISTS currency_read (
  branch           TEXT    NOT NULL,
  slice            TEXT    NOT NULL,
  piece            TEXT    NOT NULL,
  entity_space     TEXT    NOT NULL,
  entity           TEXT    NOT NULL,
  entity_scope_key TEXT    NOT NULL,
  derived          INTEGER NOT NULL,
  seq              INTEGER NOT NULL,
  paths            TEXT,
  PRIMARY KEY (branch, slice, piece, entity_space, entity, entity_scope_key)
);
CREATE INDEX IF NOT EXISTS idx_currency_read_entity
  ON currency_read (branch, entity_space, entity, entity_scope_key);
-- What a piece writes, whoever it runs for: the declared write surface of
-- every computation registered under it (owned = 0), and the cells it owns
-- (owned > 0), which are state a write to is no staleness of. owned = 2 is
-- an owned cell an absent instance of which reads as its default.
CREATE TABLE IF NOT EXISTS currency_write (
  branch TEXT    NOT NULL,
  piece  TEXT    NOT NULL,
  id     TEXT    NOT NULL,
  owned  INTEGER NOT NULL,
  PRIMARY KEY (branch, piece, id)
);
CREATE INDEX IF NOT EXISTS idx_currency_write_id
  ON currency_write (branch, id);
-- The document instances a piece vouches for, each filed under the slice
-- whose scope key is the instance's: a live, clean computation of the piece
-- wrote it, and seq is where the instance stood then. held = 0 is a row the
-- slice's latest record no longer vouches for, kept for its seq: the piece
-- last answered for the instance there, which says whether a later head is
-- an overwrite. paths is the JSON of the paths the slice's computations
-- declare they write in the document, as currency_read.paths holds a read's,
-- and NULL for the whole document.
CREATE TABLE IF NOT EXISTS currency_vouch (
  branch TEXT    NOT NULL,
  slice  TEXT    NOT NULL,
  piece  TEXT    NOT NULL,
  id     TEXT    NOT NULL,
  seq    INTEGER NOT NULL,
  held   INTEGER NOT NULL,
  paths  TEXT,
  PRIMARY KEY (branch, slice, piece, id)
);
CREATE INDEX IF NOT EXISTS idx_currency_vouch_id
  ON currency_vouch (branch, slice, id);
-- The document instances at another key that a slice's runs wrote, as the
-- redirect a run made for one viewer leaves at the user's and the space's
-- key. What such a slot holds was decided by the run, so its row is filed
-- under the run's slice, with the key the slot is at and the seq it stood at
-- when the slice was recorded. A slot several slices' runs wrote has a row
-- for each, and a row behind the slot's head answers for nothing. seq = -1
-- is a slot the slice was recorded as holding a later write than its own. A
-- store whose index was recorded without this table loses those records when
-- it is opened (dropCurrencyRecordsBeforeDecides).
CREATE TABLE IF NOT EXISTS currency_decide (
  branch       TEXT    NOT NULL,
  slice        TEXT    NOT NULL,
  piece        TEXT    NOT NULL,
  id           TEXT    NOT NULL,
  instance_key TEXT    NOT NULL,
  seq          INTEGER NOT NULL,
  PRIMARY KEY (branch, slice, piece, id, instance_key)
);
CREATE INDEX IF NOT EXISTS idx_currency_decide_instance
  ON currency_decide (branch, instance_key, id);
-- The recorded pieces that record a source origin (serving-loop.md §3e). A
-- serving loop follows the origin of each before it leaves a demanded root
-- that rests on the piece unstarted.
CREATE TABLE IF NOT EXISTS currency_origin (
  branch TEXT NOT NULL,
  piece  TEXT NOT NULL,
  PRIMARY KEY (branch, piece)
);
-- The seq the marks are complete through, and the seq the seqs of the
-- reader rows that hold paths are complete through (readers_seq), which an
-- earlier build that serves the same store leaves behind seq. NULL where no
-- build that keeps it has advanced.
CREATE TABLE IF NOT EXISTS currency_cursor (
  branch      TEXT    NOT NULL PRIMARY KEY,
  seq         INTEGER NOT NULL,
  readers_seq INTEGER
);
-- The other spaces a slice read, one row for each, so that a judgment finds
-- the spaces to ask about a slice without reading its read rows.
CREATE TABLE IF NOT EXISTS currency_slice_source (
  branch TEXT NOT NULL,
  slice  TEXT NOT NULL,
  piece  TEXT NOT NULL,
  source TEXT NOT NULL,
  PRIMARY KEY (branch, slice, piece, source)
);
-- What another space last said of an instance of its store that a slice
-- here read: the instance's head seq there, and whether what it holds is
-- stale upstream (stale = 1). That is a derived document no recorded piece
-- of that space writes, or an instance a recorded piece there computes
-- while a slice that decides it is marked or none vouches for it.
CREATE TABLE IF NOT EXISTS currency_import (
  branch    TEXT    NOT NULL,
  source    TEXT    NOT NULL,
  id        TEXT    NOT NULL,
  scope_key TEXT    NOT NULL,
  head      INTEGER NOT NULL,
  stale     INTEGER NOT NULL,
  PRIMARY KEY (branch, source, id, scope_key)
);
-- How far this store has followed each space it reads: the position of that
-- space its last pull returned.
CREATE TABLE IF NOT EXISTS currency_source (
  branch   TEXT    NOT NULL,
  source   TEXT    NOT NULL,
  position INTEGER NOT NULL,
  PRIMARY KEY (branch, source)
);
-- The other spaces whose slices read an instance of this store, each
-- registered when one of them recorded the read. paths is the JSON of the
-- paths the reader's slices read in the instance, taken together, as
-- currency_read.paths holds them, and NULL for a read of the whole document;
-- seq is the seq of the newest revision that wrote one of them, which is the
-- head the reader is told, and position the position at which seq last
-- moved. A row with no paths has neither, and is told the instance's head
-- at the position currency_export holds.
CREATE TABLE IF NOT EXISTS currency_reader (
  branch    TEXT NOT NULL,
  reader    TEXT NOT NULL,
  id        TEXT NOT NULL,
  scope_key TEXT NOT NULL,
  paths     TEXT,
  seq       INTEGER,
  position  INTEGER,
  PRIMARY KEY (branch, reader, id, scope_key)
);
CREATE INDEX IF NOT EXISTS idx_currency_reader_instance
  ON currency_reader (branch, id, scope_key);
-- What this store last told the spaces that read a registered instance: its
-- head seq, whether it is stale upstream, and the position at which either
-- last changed, 0 for a row that has not changed since its instance was
-- first registered. A position is a counter of this store's own, which a
-- reading space pulls from. stale_position is the position at which stale
-- last changed, which a reader row that holds paths is told at, and
-- known_position the position the last write that kept stale_position gave
-- the row: a row whose position differs was moved by a build that does not
-- keep it, and is told at its position.
CREATE TABLE IF NOT EXISTS currency_export (
  branch         TEXT    NOT NULL,
  id             TEXT    NOT NULL,
  scope_key      TEXT    NOT NULL,
  head           INTEGER NOT NULL,
  stale          INTEGER NOT NULL,
  position       INTEGER NOT NULL,
  stale_position INTEGER,
  known_position INTEGER,
  PRIMARY KEY (branch, id, scope_key)
);
CREATE INDEX IF NOT EXISTS idx_currency_export_position
  ON currency_export (branch, position);

-- Server-execution v2: the DURABLE half of the outbox
-- (docs/specs/server-side-execution/serving-loop.md §5, FP1 RULED
-- 2026-08-03) — pending cross-space event appends. Rows are written
-- INSIDE the emitting wave's own store transaction (applyWaveCommit;
-- the basis-row carriage pattern, protocol.md §7) and DELETED on
-- delivery-ack: a queue that empties, never history. A row carries the
-- event (payload bounded by the event, never graph-scaled) plus the
-- ORIGINATING chain actor + capabilityRef the target's admission
-- validates and stamps firedAt from (events.md §2; protocol.md §2's
-- server-produced authored row). Never wire, never commit metadata,
-- never read at admission. The EFFECT half of the outbox is
-- process-local by design and has NO table (serving-loop.md §4's
-- FORBIDDEN "pending effects" table — crash recovery re-misses effects
-- from memo keys). References nothing; nothing references it. The
-- writer/reader module is execution-outbox.ts.
CREATE TABLE IF NOT EXISTS execution_outbox (
  id                INTEGER PRIMARY KEY, -- declared alias of rowid: the
                                      --   delivery-ack handle. Declared so
                                      --   it is STABLE across VACUUM —
                                      --   an implicit rowid can be
                                      --   renumbered by maintenance,
                                      --   letting an ack delete the
                                      --   wrong row (a lost append).
  branch            TEXT    NOT NULL,
  target_space      TEXT    NOT NULL,
  target_stream     TEXT    NOT NULL, -- the target stream SIDECAR doc id
  target_stream_link TEXT,            -- the stream link {id, path, scope?}
                                      --   (JSON) — the delivered entry's
                                      --   self-describing stream field
                                      --   (Phase 3; events §1)
  event_id          TEXT    NOT NULL, -- durable id; the target's dedupe
                                      --   horizon keys on it (events §4)
  payload           TEXT    NOT NULL, -- the event payload, JSON —
                                      --   bounded by the event
  acting_principal  TEXT,             -- the originating chain actor
  acting_session    TEXT,             --   (absent for sessionless chains)
  sessionless_space_scope INTEGER,    -- the OW15 declaration (protocol §2's
                                      --   Phase-3 floor carve-out): 1 iff
                                      --   the chain has NO actor and the
                                      --   entry stamps firedAt
                                      --   {session:"server"}; grant stays
                                      --   mandatory
  capability_ref    TEXT    NOT NULL, -- validated at the target
  created_seq       INTEGER NOT NULL, -- the emitting wave's commit seq
  source_event      TEXT              -- the source event whose handler
                                      --   emitted the row (JSON), absent
                                      --   for a derivation's append
);
CREATE INDEX IF NOT EXISTS idx_execution_outbox_branch
  ON execution_outbox (branch);

CREATE TABLE IF NOT EXISTS blob_store (
  hash          TEXT    NOT NULL PRIMARY KEY,
  data          BLOB    NOT NULL,
  content_type  TEXT    NOT NULL,
  size          INTEGER NOT NULL
);

-- The instance-naming mark (INV-16, docs/specs/memory-v2/09-invariants.md):
-- present once the space holds data a runtime that names instances wrote. At
-- most one row, which the memory server writes in the store transaction of
-- the first commit it admits from a session declaring instanceNames: true,
-- and which names that commit. Nothing updates or deletes it, except a reap
-- of a deleted space (memory/v2/reap.ts), which removes the mark, and the
-- commit it names unless that commit is the deletion.
CREATE TABLE IF NOT EXISTS instance_name_mark (
  singleton   INTEGER NOT NULL PRIMARY KEY CHECK (singleton = 1),
  commit_seq  INTEGER NOT NULL,
  FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
);

-- The compact store. Value objects (value-store.ts) hold what a
-- \`revision.data\` or \`snapshot.value\` cell names by vid; the dictionaries
-- and read chunks (commit-record.ts) hold what a compact \`commit\` row names.
-- Every table is prefixed \`mem_\` because pattern SQL shares this file, and
-- its rows are never updated.
${VALUE_STORE_SCHEMA}
${COMMIT_RECORD_SCHEMA}

-- The store's format: 1 when rows may be in the compact form. An engine
-- refuses a store whose version it does not know.
CREATE TABLE IF NOT EXISTS mem_store_format (
  singleton INTEGER NOT NULL PRIMARY KEY CHECK (singleton = 1),
  version   INTEGER NOT NULL
);

-- The conversion of rows written in text form to the compact form, one row
-- per phase. A store this engine created has every phase \`done\`.
CREATE TABLE IF NOT EXISTS mem_store_migration (
  phase   TEXT    NOT NULL PRIMARY KEY
          CHECK (phase IN ('basis', 'values', 'snapshots', 'commits', 'vacuum')),
  state   TEXT    NOT NULL CHECK (state IN ('pending', 'done', 'failed')),
  cursor  TEXT,
  detail  TEXT
);

COMMIT;
`;

const INSERT_AUTHORIZATION = `
INSERT OR IGNORE INTO authorization (ref, authorization)
VALUES (:ref, :authorization)
`;

const INSERT_INVOCATION = `
INSERT OR IGNORE INTO invocation (ref, iss, aud, cmd, sub, invocation)
VALUES (:ref, :iss, :aud, :cmd, :sub, :invocation)
`;

const INSERT_COMMIT = `
INSERT INTO "commit" (
  seq,
  branch,
  session_id,
  local_seq,
  invocation_ref,
  authorization_ref,
  original,
  resolution,
  class,
  holder,
  annotations,
  consequence_of,
  derived_through,
  acting_principal,
  acting_session,
  capability_ref,
  digest,
  reads
)
VALUES (
  :seq,
  :branch,
  :session_id,
  :local_seq,
  :invocation_ref,
  :authorization_ref,
  :original,
  :resolution,
  :class,
  :holder,
  :annotations,
  :consequence_of,
  :derived_through,
  :acting_principal,
  :acting_session,
  :capability_ref,
  :digest,
  :reads
)
`;

const UPDATE_COMMIT_RESOLUTION = `
UPDATE "commit"
SET resolution = :resolution
WHERE seq = :seq
`;

const INSERT_REVISION = `
INSERT INTO revision (
  branch,
  id,
  scope_key,
  seq,
  op_index,
  op,
  data,
  commit_seq
)
VALUES (
  :branch,
  :id,
  :scope_key,
  :seq,
  :op_index,
  :op,
  :data,
  :commit_seq
)
`;

const UPSERT_HEAD = `
INSERT INTO head (branch, id, scope_key, seq, op_index, op)
VALUES (:branch, :id, :scope_key, :seq, :op_index, :op)
ON CONFLICT (branch, id, scope_key) DO UPDATE
SET seq = :seq, op_index = :op_index, op = :op
`;

const INSERT_SNAPSHOT = `
INSERT OR REPLACE INTO snapshot (branch, id, scope_key, seq, value)
VALUES (:branch, :id, :scope_key, :seq, :value)
`;

const DELETE_OLD_SNAPSHOTS = `
DELETE FROM snapshot
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq NOT IN (
    SELECT seq
    FROM snapshot
    WHERE branch = :branch
      AND id = :id
      AND scope_key = :scope_key
    ORDER BY seq DESC
    LIMIT :retention
  )
`;

// A branch's head only moves forward, which {@link Engine.branchLineages}
// relies on.
const UPDATE_BRANCH_HEAD = `
UPDATE branch
SET head_seq = CASE
  WHEN head_seq < :seq THEN :seq
  ELSE head_seq
END
WHERE name = :branch
`;

const SELECT_HEAD = `
SELECT seq, op_index
FROM head
WHERE branch = :branch AND id = :id AND scope_key = :scope_key
`;

const SELECT_CURRENT_LOCAL = `
SELECT r.seq, r.op_index, r.op, r.data
FROM head h
JOIN revision r
 ON r.branch = h.branch
 AND r.id = h.id
 AND r.scope_key = h.scope_key
 AND r.seq = h.seq
 AND r.op_index = h.op_index
WHERE h.branch = :branch AND h.id = :id AND h.scope_key = :scope_key
`;

const SELECT_CURRENT_ENTITY_IDS = `
SELECT id
FROM head
WHERE branch = :branch
  AND scope_key = :scope_key
  AND op <> 'delete'
ORDER BY id ASC
`;

const SELECT_CURRENT_ENTITY_ID_PAGE = `
SELECT id
FROM head
WHERE branch = :branch
  AND scope_key = :scope_key
  AND op <> 'delete'
ORDER BY id ASC
LIMIT :limit
`;

const SELECT_CURRENT_ENTITY_ID_PAGE_AFTER = `
SELECT id
FROM head
WHERE branch = :branch
  AND scope_key = :scope_key
  AND op <> 'delete'
  AND id > :after
ORDER BY id ASC
LIMIT :limit
`;

const SELECT_CURRENT_ENTITY_ID = `
SELECT 1 AS present
FROM head
WHERE branch = :branch
  AND scope_key = :scope_key
  AND id = :id
  AND op <> 'delete'
LIMIT 1
`;

const SELECT_AT_SEQ_LOCAL = `
SELECT seq, op_index, op, data
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq <= :seq
ORDER BY seq DESC, op_index DESC
LIMIT 1
`;

// The seq of the newest revision of an instance below a seq, on the branch's
// own rows. It selects no revision data, so a `set` row costs no more than a
// `patch` row.
const SELECT_PRECEDING_REVISION_SEQ = `
SELECT seq
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq < :seq
ORDER BY seq DESC
LIMIT 1
`;

// The newest `set` or `delete` at or before a revision, searched no further
// back than `:floor`, which is the newest snapshot's seq (see
// {@link latestBaseAndSnapshot}). The index this walks does not cover `op`, so
// every patch row in the range costs a table fetch; a document patched ten
// thousand times since its last `set` has a snapshot within the last ten of
// them, and the floor is what keeps the walk at that length.
const SELECT_LATEST_BASE = `
SELECT seq, op_index, op, data
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND op IN ('set', 'delete')
  AND seq >= :floor
  AND (
    seq < :seq OR
    (seq = :seq AND op_index <= :op_index)
  )
ORDER BY seq DESC, op_index DESC
LIMIT 1
`;

const SELECT_LATEST_SNAPSHOT = `
SELECT seq, value
FROM snapshot
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq <= :seq
ORDER BY seq DESC
LIMIT 1
`;

// The newest snapshot strictly before a seq. A snapshot at a seq holds the
// state after every operation of that commit, so a reconstruction at an
// exact (seq, op_index) that is not the commit's last operation on the
// document must start below it — see {@link readRevision}.
const SELECT_LATEST_SNAPSHOT_BELOW = `
SELECT seq, value
FROM snapshot
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq < :seq
ORDER BY seq DESC
LIMIT 1
`;

const SELECT_REVISION_ROW = `
SELECT seq, op_index, op, data
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq = :seq
  AND op_index = :op_index
`;

const SELECT_PATCHES = `
SELECT seq, op_index, data
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND op = 'patch'
  AND (
    seq > :base_seq OR
    (seq = :base_seq AND op_index > :base_op_index)
  )
  AND (
    seq < :seq OR
    (seq = :seq AND op_index <= :op_index)
  )
ORDER BY seq ASC, op_index ASC
`;

const SELECT_PATCH_COUNT = `
SELECT COUNT(*) AS count
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND op = 'patch'
  AND seq > :after_seq
  AND seq <= :seq
`;

const SELECT_NEXT_SEQ = `
SELECT COALESCE(MAX(seq), 0) + 1 AS seq
FROM "commit"
`;

const SELECT_SERVER_SEQ = `
SELECT COALESCE(MAX(seq), 0) AS seq
FROM "commit"
`;

const SELECT_DATA_VERSION = `PRAGMA data_version`;

const SELECT_AUTHORED_SEQ_THROUGH = `
SELECT COALESCE(MAX(seq), 0) AS seq FROM "commit"
WHERE class = 'authored' AND seq <= :seq AND branch = :branch
`;

const SELECT_EXISTING_COMMIT = `
SELECT seq, branch, session_id, original, resolution, digest, reads, class,
  holder
FROM "commit"
WHERE session_id = :session_id
  AND local_seq = :local_seq
`;

// The oldest row an instance still has, with the commit it is attributed to.
// Compaction (docs/plans/compact-space.md, I4) attributes the boundary row of
// every instance it truncates to a commit stamped with
// {@link COMPACTION_SESSION_PREFIX}, so this row says whether history below
// it was deleted or never existed — see {@link historyCompactedBelowRow}.
export const SELECT_OLDEST_REVISION_ATTRIBUTION = `
SELECT r.seq AS seq, c.class AS class, c.session_id AS session_id
FROM revision r
JOIN "commit" c ON c.seq = r.commit_seq
WHERE r.branch = :branch
  AND r.id = :id
  AND r.scope_key = :scope_key
ORDER BY r.seq ASC, r.op_index ASC
LIMIT 1
`;

const SELECT_ACTIVE_OPERATION_FIELDS = `
SELECT path, materialized
FROM op_field_epoch
WHERE branch = :branch AND id = :id AND scope_key = :scope_key
  AND active = 1
`;

// The newest `set` or `delete` after a basis, and whether any patch follows
// it, so that a document no write has touched since costs one statement.
const SELECT_SET_DELETE_CONFLICT = `
SELECT
  (SELECT seq
   FROM revision
   WHERE branch = :branch
     AND id = :id
     AND scope_key = :scope_key
     AND seq > :after_seq
     AND seq <= :through_seq
     AND op IN ('set', 'delete')
   ORDER BY seq DESC, op_index DESC
   LIMIT 1) AS seq,
  EXISTS (SELECT 1
          FROM revision
          WHERE branch = :branch
            AND id = :id
            AND scope_key = :scope_key
            AND seq > :after_seq
            AND seq <= :through_seq
            AND op = 'patch') AS patched
`;

const SELECT_PATCH_CONFLICTS = `
SELECT seq, op_index, data
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq > :after_seq
  AND seq <= :through_seq
  AND op = 'patch'
ORDER BY seq DESC, op_index DESC
`;

const SELECT_PENDING_RESOLUTION = `
SELECT seq
FROM "commit"
WHERE session_id = :session_id
  AND local_seq = :local_seq
`;

// True-basis (CT-1910) variants of the conflict scans: identical intervals,
// but writes produced by the layers the read NAMES (`local_seq` in the
// read's declared dependency array, same session) are excluded — the
// accepted own layers the reader's materialized view included; conflicting
// with them would be the self-conflict that forced pending reads to
// over-advance their basis in the first place. The exclusion is the
// DECLARED SET, not a predecessor mask (`local_seq <` the reader's): the
// declared array is the reader's claim of exactly which own layers its
// view sat on, so an own write the array does NOT name conflicts like a
// foreign write whatever its localSeq. That covers both an own write with
// a HIGHER localSeq accepted first (out-of-order submission — e.g. the
// runner's hold-mode admission can release a later blind commit while an
// earlier read-bearing commit waits) and an own PREDECESSOR the client
// omitted while its write is durable — a buggy or selectively-excluding
// client whose view is missing integrated state (the missed-write
// direction of INV-1). The declared shape thus validates itself:
// basisSeq plus the named layers must fully account for the doc's durable
// history at the read path, and the server checks that rather than
// trusting client discipline.
const SELECT_SET_DELETE_CONFLICT_EXCLUDING_SESSION = `
SELECT
  (SELECT r.seq
   FROM revision r
   JOIN "commit" c ON c.seq = r.commit_seq
   WHERE r.branch = :branch
     AND r.id = :id
     AND r.scope_key = :scope_key
     AND r.seq > :after_seq
     AND r.seq <= :through_seq
     AND r.op IN ('set', 'delete')
     AND (c.session_id <> :exclude_session
          OR c.local_seq NOT IN
            (SELECT value FROM json_each(:named_local_seqs)))
   ORDER BY r.seq DESC, r.op_index DESC
   LIMIT 1) AS seq,
  EXISTS (SELECT 1
          FROM revision r
          JOIN "commit" c ON c.seq = r.commit_seq
          WHERE r.branch = :branch
            AND r.id = :id
            AND r.scope_key = :scope_key
            AND r.seq > :after_seq
            AND r.seq <= :through_seq
            AND r.op = 'patch'
            AND (c.session_id <> :exclude_session
                 OR c.local_seq NOT IN
                   (SELECT value FROM json_each(:named_local_seqs)))) AS patched
`;

const SELECT_PATCH_CONFLICTS_EXCLUDING_SESSION = `
SELECT r.seq AS seq, r.op_index AS op_index, r.data AS data
FROM revision r
JOIN "commit" c ON c.seq = r.commit_seq
WHERE r.branch = :branch
  AND r.id = :id
  AND r.scope_key = :scope_key
  AND r.seq > :after_seq
  AND r.seq <= :through_seq
  AND r.op = 'patch'
  AND (c.session_id <> :exclude_session
       OR c.local_seq NOT IN (SELECT value FROM json_each(:named_local_seqs)))
ORDER BY r.seq DESC, r.op_index DESC
`;

const SELECT_COMMIT_REVISIONS = `
SELECT branch, id, scope_key, seq, op_index, op, data, commit_seq
FROM revision
WHERE commit_seq = :commit_seq
ORDER BY op_index ASC
`;

const SELECT_BRANCH = `
SELECT name, parent_branch, fork_seq, created_seq, head_seq, status
FROM branch
WHERE name = :branch
`;

const SELECT_BRANCHES = `
SELECT name, parent_branch, fork_seq, created_seq, head_seq, status
FROM branch
ORDER BY name ASC
`;

const INSERT_BRANCH = `
INSERT INTO branch (
  name,
  parent_branch,
  fork_seq,
  created_seq,
  head_seq,
  status
)
VALUES (
  :name,
  :parent_branch,
  :fork_seq,
  :created_seq,
  :head_seq,
  'active'
)
`;

// A deleted branch keeps its row, and with it its name, parent and fork point,
// which {@link Engine.branchLineages} relies on.
const DELETE_BRANCH = `
UPDATE branch
SET status = 'deleted',
    deleted_at = datetime('now')
WHERE name = :branch
  AND name <> ''
`;

const INSERT_BLOB = `
INSERT OR IGNORE INTO blob_store (hash, data, content_type, size)
VALUES (:hash, :data, :content_type, :size)
`;

const SELECT_BLOB = `
SELECT data, content_type, size
FROM blob_store
WHERE hash = :hash
`;

const INSERT_INSTANCE_NAME_MARK = `
INSERT OR IGNORE INTO instance_name_mark (singleton, commit_seq)
VALUES (1, :commit_seq)
`;

const SELECT_INSTANCE_NAME_MARK = `
SELECT 1 AS marked
FROM instance_name_mark
`;

/**
 * The session id prefix of a compaction commit: the `system`-class commit
 * `cf space compact` inserts, which every row it rewrites or re-attributes
 * points at (docs/plans/compact-space.md, I4). No client session carries it;
 * the engine reads it as the mark that history below a row was deleted.
 */
export const COMPACTION_SESSION_PREFIX = "compaction:";

/** An instance's oldest row and the commit it is attributed to, as
 * {@link SELECT_OLDEST_REVISION_ATTRIBUTION} reads it. */
export type OldestRevisionAttribution = {
  seq: number;
  class: string;
  session_id: string;
};

/**
 * Whether the instance's history below `basisSeq` was compacted away, as
 * opposed to never having existed, given its oldest row `oldest`, which
 * {@link SELECT_OLDEST_REVISION_ATTRIBUTION} reads (undefined for an
 * instance with no row).
 *
 * Reconstructing a basis reads the newest row at or before it, and a basis
 * older than the instance's oldest row reads as absent either way. The two
 * must not be confused: the identity exemption replays a commit's operations
 * on the reader's basis, and a patch applied to nothing can equal the stored
 * document while the same patch applied to the view the reader actually
 * held would not. Compaction marks the distinction in the store itself — the
 * oldest surviving row of every instance it truncated points at a commit
 * whose session id carries {@link COMPACTION_SESSION_PREFIX} — and this reads
 * that mark and nothing else about the row: a boundary that was a `set`
 * before compaction and one that became a `set` are the same case. An
 * instance whose oldest row points at an ordinary commit lost nothing, and a
 * basis older than it is a genuine absence.
 */
export const historyCompactedBelowRow = (
  oldest: OldestRevisionAttribution | undefined,
  basisSeq: number,
): boolean =>
  oldest !== undefined &&
  basisSeq < oldest.seq &&
  oldest.class === "system" &&
  oldest.session_id.startsWith(COMPACTION_SESSION_PREFIX);

/** {@link historyCompactedBelowRow} for the instance's row in `engine`. */
const historyCompactedBelow = (
  engine: Engine,
  options: {
    branch: BranchName;
    id: EntityId;
    scopeKey: string;
    basisSeq: number;
  },
): boolean =>
  historyCompactedBelowRow(
    engine.statement("selectOldestRevisionAttribution").get({
      branch: options.branch,
      id: options.id,
      scope_key: options.scopeKey,
    }) as OldestRevisionAttribution | undefined,
    options.basisSeq,
  );

/** A decoded revision the engine keeps, with the encoded size it stands in
 * for in the cache's byte budget. */
export type DocumentCacheEntry = {
  document: EntityDocument | null;

  /** The entry's weight against the byte budget, in encoded UTF-8 bytes —
   * a proxy for the decoded graph it keeps alive. For a `set` that is the
   * stored row's data; for a reconstruction it is the resulting document
   * as it would be stored: what the entry retains, not the rows replayed
   * to produce it. */
  weight: number;

  /** Set when `document` is the one {@link Engine.shared} holds for a vid
   * cell. That table already gives every revision holding the vid one copy,
   * so the document is not interned in {@link Engine.heldDocuments}. */
  shared?: true;
};

/**
 * One stored revision of a document, as the document cache addresses it: the
 * key it is cached under, and where it sits in its document's history.
 */
export type DocumentRevision = {
  /** The cache key, from {@link documentCacheKey}. */
  key: string;

  /** The document this is a revision of: its branch, id and scope key. */
  address: string;

  /** The commit that wrote the revision. */
  seq: number;

  /** The revision's operation within that commit. */
  opIndex: number;
};

/** A {@link DocumentCacheEntry} the cache holds, with the revision it is. */
export type CachedDocument = DocumentCacheEntry & {
  revision: DocumentRevision;
};

/** One engine's lifetime counters: the document cache's own events, and the
 * replay a rebuild pays where the cache did not shorten it. */
export type DocumentCacheStats = {
  /** Reads served from the cache. A read that resolved to a stored revision
   * lands in this, in `heldHits` or in `misses`. A read of an entity that
   * has no revision at all moves none of them. */
  hits: number;

  /** Reads the cache did not serve that took the copy a reader still holds
   * ({@link Engine.heldDocuments}), decoding and rebuilding nothing. */
  heldHits: number;

  /** Reads that decoded or rebuilt the revision. */
  misses: number;

  /** Entries dropped to hold the byte budget or the entry cap, the engine's
   * own or the coordinator's. */
  evictions: number;

  /** Entries dropped because a newer revision of the same document was
   * cached; see {@link cacheDocumentForRevision}. */
  superseded: number;

  /** Rebuilds that started from a revision the cache still held, replaying
   * only the rows after it rather than the chain since the base or snapshot.
   * The lookup that finds that revision is not a read, so it moves this
   * rather than `hits`. Against `patchReplays` it separates how many
   * rebuilds resumed from how far back they had to start. */
  resumes: number;

  /** Stored patch rows replayed to rebuild a patched document, each row
   * counted once whatever the length of the patch list it holds. A rebuild
   * starts at the newest of the document's base, its newest snapshot, and
   * the newest revision after those that the cache still holds, and replays
   * the rows after that, so what this counts is how far back the rebuild had
   * to start.
   *
   * Every rebuild counts, whichever caller asked for it: a read the cache
   * did not serve; the commit-time check that the pre-state a patch lands on
   * carries no reserved schema reference, which reads only in a space whose
   * commits or stored rows carry such a reference and resumes from the same
   * cache; and {@link readRevision}, whose rebuild of a row that is not its
   * commit's last operation on the document starts from a snapshot below the
   * row's seq rather than at it, so counts the rows from there. */
  patchReplays: number;
};

/** A peek at one engine's document cache. */
export type DocumentCacheDiagnostics = DocumentCacheStats & {
  entries: number;
  bytes: number;
  budgetBytes: number;
  maxEntries: number;

  /** Entries in {@link Engine.heldDocuments}: decoded revisions some reader
   * may still hold, cached or not. */
  held: number;
};

export type Engine = {
  url: URL;
  database: Database;
  snapshotInterval: number;
  snapshotRetention: number;
  operationCheckpointInterval: number;
  legacyCommitMetadataRefsRequired: boolean;
  operationCodecs: OperationCodecRegistry;

  /** Whether admission stores a commit's reads as a digest where nothing
   * reads them afterward ({@link OpenOptions.storeReadsDigest}). */
  storeReadsDigest: boolean;

  /** Returns the statement {@link STATEMENTS} names, from `prepare()`. */
  statement: (name: StatementName) => PreparedStatement;

  /**
   * Returns the statement for `sql`, preparing it on its first use. Every
   * caller with the same SQL shares the statement, which lasts until the
   * database closes.
   */
  prepare: (sql: string) => PreparedStatement;

  /** The lease map derived-class admission checks (serving-loop.md §2). */
  executionLeases: ExecutionLeases;

  /**
   * Documents already decoded, by the revision each one is.
   *
   * The revision table is only ever appended to, and the snapshots that get
   * pruned are derived from it rather than authoritative, so the document a
   * revision decodes to does not change while the process runs. That is what
   * makes an entry servable without asking whether anything has happened
   * since. It is a property of how the engine writes rather than a rule the
   * engine enforces, which is why the key carries the stored row's shape as
   * well as its address — see {@link documentCacheKey}.
   *
   * What it removes is re-decoding. A read reaches a revision by identity and
   * would otherwise parse its stored text and deep-freeze the result every
   * time, and a runtime reads the same revision far more often than it writes
   * a new one. Reconstructed documents go in too, which is the larger saving:
   * a patched revision costs a base document plus every patch over it.
   *
   * It does not keep a document's history: caching a revision drops every
   * older revision of the same document, and a read at an older seq adds an
   * older revision beside the newest only while it fits without evicting
   * anything, until a newer revision supersedes both (see
   * {@link cacheDocumentForRevision}). A document that grows with every
   * commit, such as a board that lists everything on it, would otherwise be
   * kept once per commit until the budget evicted it.
   *
   * Insertion order is the eviction order: a lookup that finds an entry
   * re-inserts it, so the least
   * recently read entry goes first, against the byte budget and entry cap
   * below (see DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES for the sizing).
   */
  documentCache: Map<string, CachedDocument>;

  /**
   * The revisions {@link Engine.documentCache} holds, by the document each is
   * a revision of ({@link DocumentRevision.address}). Every entry the cache
   * holds is here and nothing else is, so caching a revision finds the older
   * revisions it supersedes without walking the cache.
   */
  documentCacheRevisions: Map<string, Set<DocumentRevision>>;

  /** Sum of the live entries' weights. */
  documentCacheBytes: number;

  /** The bounds the cache evicts against (open options). */
  documentCacheBudgetBytes: number;
  documentCacheMaxEntries: number;

  documentCacheStats: DocumentCacheStats;

  /**
   * The decoded copy of each durable revision that a reader still holds,
   * whether or not {@link Engine.documentCache} still caches it. A read the
   * cache does not serve takes the held copy in place of decoding the
   * revision, so readers that hold the same revision, such as the memory
   * server's sessions watching the same documents, hold one copy between
   * them, and a walk over documents a session holds decodes none of them.
   */
  heldDocuments: HeldDocuments<EntityDocument>;

  /** The coordinator this engine's cache reports to for the bound across
   * engines (the open option of the same name), if it has one. */
  documentCacheCoordinator?: DocumentCacheCoordinator;

  /** The observer of this engine's commit decisions (the open option of
   * the same name), if it has one. */
  commitObserver?: CommitObserver;

  /**
   * Where {@link cacheDocumentForRevision} puts entries while a commit is
   * open, so they reach {@link Engine.documentCache} only once its rows are
   * durable. Absent outside {@link applyCommit}.
   */
  stagedDocumentCache?: Map<string, CachedDocument>;

  /**
   * What is known of each branch whose row was read outside a transaction,
   * by branch name.
   *
   * Every read resolves its branch's existence and fork point, which a row
   * keeps for as long as it exists, so an entry is served without asking
   * SQLite, whichever connection to the store wrote since: the serving
   * loop's worker beside the memory server's connection, or the other way
   * round. An entry is recorded only outside a transaction, so nothing a
   * transaction wrote is remembered before it commits or left behind when it
   * rolls back. A name with no row is never recorded, so the map is bounded
   * by the branches that exist rather than by the names readers ask for.
   */
  branchLineages: Map<BranchName, BranchLineage>;

  /**
   * The value objects `revision.data` and `snapshot.value` cells name by vid:
   * every value is written through it and every cell read through it.
   */
  values: ValueStore;

  /** The compact `commit` rows: every commit is written and read through it. */
  commits: CommitRecords;

  /**
   * The decoded form of each value object, shared by vid: every vid cell is
   * decoded through it.
   */
  shared: SharedValues;

  /**
   * Set by {@link close}. Work that runs between event-loop turns on this
   * engine, such as the store migration (store-migration.ts), stops when it
   * finds the flag set.
   */
  closed: boolean;
};

/** What {@link Engine.branchLineages} records of one branch. */
type BranchLineage = Readonly<
  Pick<BranchState, "parentBranch" | "forkSeq" | "createdSeq"> & {
    /**
     * A head the branch had reached when its row was read. A branch's head
     * only moves forward, so every seq up to this one is in its history.
     */
    reachedSeq: number;
  }
>;

/** The first stale confirmed read of an entity on a branch in a declared scope. */
export type ConfirmedReadConflict = {
  of: string;
  scope: CellScope;
  /** Absent for the default branch. */
  branch?: BranchName;
  seq: number;
  conflictSeq: number;
};

export class ConflictError extends Error {
  /** Entity whose confirmed read went stale (stale-read conflicts only). */
  readonly of?: string;

  /** Scope of the entity whose confirmed read went stale, when one is named. */
  readonly scope?: CellScope;
  readonly branch?: BranchName;

  readonly seq?: number;
  readonly conflictSeq?: number;
  readonly conflicts?: readonly ConfirmedReadConflict[];
  constructor(
    message: string,
    conflicts?: readonly ConfirmedReadConflict[],
  ) {
    super(message);
    this.name = "ConflictError";
    if (conflicts !== undefined && conflicts.length > 0) {
      this.conflicts = [...conflicts];
      this.of = conflicts[0].of;
      this.scope = conflicts[0].scope;
      this.branch = conflicts[0].branch;
      this.seq = conflicts[0].seq;
      this.conflictSeq = conflicts[0].conflictSeq;
    }
  }
}

export class PreconditionFailedError extends Error {
  readonly precondition: "origin-committed" | "receipt-exists";

  constructor(
    precondition: PreconditionFailedError["precondition"],
    message: string,
  ) {
    super(message);
    this.name = "PreconditionFailedError";
    this.precondition = precondition;
  }
}

/**
 * An `entity-value-hash` commit precondition failed: the pinned document no
 * longer holds the value the pin was taken over. It is a `ConflictError` on
 * the wire, name and message alike, so a client re-runs the transaction that
 * took the pin against fresh state. The subclass exists for the wave commit
 * pre-check, which names a failing pin by index as it names a failed
 * create-only mark.
 */
export class EntityValueHashConflictError extends ConflictError {
  /** Constructs an instance naming the pinned entity `id`. */
  constructor(id: string) {
    super(`entity-value-hash precondition target changed: ${id}`);
  }
}

// ProtocolError moved to the wire-shape module (../v2.ts) with the shared
// scope-key vocabulary that throws it; re-exported near the imports above.

export class UnsupportedOpCodecError extends ProtocolError {
  override name = "UnsupportedOpCodecError";
}

export class OpFieldBaselineMismatchError extends ProtocolError {
  override name = "OpFieldBaselineMismatchError";
}

export class OpCursorMismatchError extends ProtocolError {
  override name = "OpCursorMismatchError";
}

export class OpHistoryUnavailableError extends ProtocolError {
  override name = "OpHistoryUnavailableError";
}

export class OpSubmissionMismatchError extends ProtocolError {
  override name = "OpSubmissionMismatchError";
}

export class OpFieldWriteConflictError extends ProtocolError {
  override name = "OpFieldWriteConflictError";
}

export class OpCodecError extends ProtocolError {
  override name = "OpCodecError";
}

/**
 * One commit the engine decided, as reported to the engine's
 * {@link CommitObserver}: what every path that applies a commit names,
 * whichever path it was.
 */
export type CommitDecision = {
  /** The space the committing caller named, where it named one. An engine
   * serves one space, so whoever opened it knows which. */
  space?: string;

  /** The session the commit was recorded under. */
  sessionId: SessionId;

  /** The principal the caller named for the commit, where it named one. */
  principal?: string;

  /** Whether the commit is durable, or was rolled back. */
  accepted: boolean;

  /** The operations the commit carried, accepted or not. */
  operations: number;
};

/**
 * Called once per commit the engine decides, after an accepted commit is
 * durable or a rejected one has rolled back. An error it throws is
 * reported and does not undo the decision.
 */
export type CommitObserver = (decision: CommitDecision) => void;

export type OpenOptions = {
  url: URL;
  snapshotInterval?: number;
  snapshotRetention?: number;
  operationCheckpointInterval?: number;
  operationCodecs?: OperationCodecRegistry;

  /**
   * Whether admission stores an admitted commit's reads as a digest of the
   * whole submission where nothing reads them afterward (02-storage.md §3.3).
   * On by default. Every engine reads both forms whatever this says. A store
   * that must keep its read sets passes `false`: a test whose stale-read
   * audit replays them, or a deployment about to roll back to a version that
   * predates digest-form rows, which refuses a retry of a commit stored with
   * a digest as a replay mismatch.
   */
  storeReadsDigest?: boolean;

  /** Byte budget for the decoded-document cache, in encoded UTF-8 bytes of
   * the documents as stored (default DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES;
   * what an entry weighs is under DocumentCacheEntry). */
  documentCacheBudgetBytes?: number;

  /** Entry cap for the same cache (default
   * DEFAULT_DOCUMENT_CACHE_MAX_ENTRIES). */
  documentCacheMaxEntries?: number;

  /**
   * The {@link DocumentCacheCoordinator} bounding decoded documents across
   * the engines that share it (a Server's spaces). The cache reports to it
   * on every access — a lookup that finds an entry refreshes this engine's
   * recency; an insertion
   * also grows the total and trims least-recently-used engines first — so
   * the bound holds at every return whichever path reached the engine, a
   * retained engine's direct reads included.
   */
  documentCacheCoordinator?: DocumentCacheCoordinator;

  /** The observer every commit decision is reported to; see
   * {@link CommitObserver}. */
  commitObserver?: CommitObserver;

  /**
   * The lease map derived-class admission checks: the opening `Server`'s, which
   * all its spaces share. An engine opened without one starts a map of its own.
   */
  executionLeases?: ExecutionLeases;
};

export type InvocationRecord = {
  iss: string;
  aud?: string | null;
  cmd: string;
  sub: string;
  args?: FabricValue;
  [key: string]: FabricValue;
};

export type AuthorizationRecord = FabricValue;

export type ApplyCommitOptions = {
  sessionId: SessionId;
  space?: string;
  principal?: string;
  invocation?: InvocationRecord;
  invocationPayload?: FabricValue;
  authorization?: AuthorizationRecord;
  commit: ClientCommit;

  /** Map of cell-db id -> attach alias for `sqlite` ops in this commit. The
   *  server attaches these BEFORE applyCommit (ATTACH can't run in a txn); the
   *  apply loop executes the SQL inside the commit's transaction against the
   *  alias. (docs/specs/sqlite-builtin/plans/atomic-writes.md) */
  sqliteAttachments?: ReadonlyMap<string, string>;

  /**
   * The committing session's client advertised `elidedVerdicts`: its replica
   * promotes a layer the verdict elides to the document its transaction
   * computed rather than folding the layer's ops over its confirmed base,
   * so the identity proof holds the commit to its first condition alone: a
   * write that reaches the stored document from the reader's view is an
   * identity even where replaying it on the stored document would change
   * it, as a positional `splice` does. Absent, both conditions apply.
   */
  elidedVerdicts?: boolean;

  /** The commit's class (docs/specs/server-side-execution/protocol.md §1),
   *  determined by the ADMISSION PATH that processed the commit — the
   *  session-facing transact path is `authored` (the default here, since
   *  `applyCommit` is that path's admission core), the memory server's own
   *  direct writes pass `system`, and only a lease-holding SpaceServer will
   *  pass `derived` (Phase 1 stage B). Never populated from any
   *  client-supplied value: `ClientCommit` cannot express a class, so a field
   *  smuggled into the payload is inert. */
  commitClass?: CommitClass;

  /** The producing lease holder of a `derived`-class commit — the DR1
   *  per-process identity the SpaceServer minted at process start
   *  (serving-loop.md §2). Admission compares it against the holder the
   *  memory server's lease map names for the space: one equality check.
   *  Server-internal like `commitClass`: `ClientCommit` cannot express
   *  a holder, and no session-facing path supplies one. Meaningless (and
   *  ignored) on other classes. */
  holder?: string;

  /** Per-write identity annotations of a `derived`-class commit
   *  (protocol.md §1): the explicit `scope_key` on scoped writes
   *  (ADDRESSING — consumed here to key rows, since the service envelope
   *  has no session to derive keys from) and the acting identity per
   *  action run (ATTRIBUTION — stored, never read by admission).
   *  Server-internal like `commitClass`; rejected on any other class
   *  (protocol.md §7's closed list). */
  annotations?: readonly DerivedWriteAnnotation[];

  /** Server-internal (the wave path only — applyWaveCommit sets it when
   *  the wave carries outbound append rows): permit a commit with zero
   *  operations. An appends-only wave MUST still commit — its durable
   *  rows ride this very transaction (FP1, serving-loop.md §5), and a
   *  refusal would lose the appends with nothing to re-emit them. Never
   *  reachable from any session-facing path. */
  allowEmptyOperations?: boolean;

  /** The eventIds whose handler consequences this `derived`-class commit
   *  carries (protocol.md §7 — `consequenceOf`, derived only; bounded by
   *  the wave's input, never graph-scaled). Stored on the commit row;
   *  rejected on any other class. */
  consequenceOf?: readonly string[];

  /** The watermark this `derived`-class commit is current through
   *  (protocol.md §4, §7 — `derivedThrough`, derived only; every split of
   *  one wave repeats the same value). Stored on the commit row; rejected
   *  on any other class. Optional even on derived commits: a wave produced
   *  outside a serving loop (tests driving the accumulator directly) has
   *  no watermark to carry, and the column stays NULL. */
  derivedThrough?: number;

  /** Server-produced AUTHORED admission (protocol.md §2's delegated row,
   *  §2b — outbox event appends, `.inSpace` provisioning): the commit's
   *  metadata carries the ORIGINATING chain actor + the capability grant,
   *  and admission validates the grant against the target — a
   *  delegated-capability check, NEVER session-identity impersonation.
   *  Scoped writes key from the validated CARRIED identity (scopes.md §5:
   *  consequences land in the actor's instances). Only meaningful with
   *  the (default) authored class; refused elsewhere. Like the other
   *  server-internal carriage, `ClientCommit` cannot express it. */
  delegated?: {
    actingPrincipal: string;
    actingSession?: string;
    capabilityRef: string;

    /** The Phase-3 floor carve-out for sessionless space-scope emissions
     *  (SHAPE RULED 2026-08-05, protocol.md §2; implemented with Phase
     *  3's events): the completeness floor admits an ABSENT acting
     *  principal iff the entry is DECLARED sessionless-space-scope —
     *  `firedAt` stamps `{ session: "server" }` with NO user key, and
     *  grant presence stays mandatory. Userless WITHOUT the declaration
     *  is still refused (the floor negative both ways). A declaration
     *  alongside a present acting identity is a contradiction and is
     *  refused too — the declaration names a chain with NO actor. */
    sessionlessSpaceScope?: boolean;
  };

  /**
   * The root issuer of the proof chain the committing session presented,
   * whose capability the session acts under: a creator record may name it as
   * well as the session's own principal.
   */
  capabilityPrincipal?: string;

  /** Server-owned OW54 Retry admission. The commit retains a distinct
   *  server transaction identity while the new event is attributed to the
   *  authenticated user's current session. Only valid on `system` commits,
   *  and only for declared appends carrying `retryOf`. */
  systemEventActor?: {
    principal: string;
    sessionId: SessionId;
  };

  /**
   * The scope instance each scoped write of a `system`-class commit lands
   * in, by operation index: how the server's restore of a branch names
   * every instance it rewrites, having no session to resolve one from.
   * Refused on any other class.
   */
  scopeKeys?: ReadonlyMap<number, string>;

  /**
   * Makes each `set` of a `system`-class commit end the collaborative fields
   * of the document it writes, as a `delete` does, where a `set` otherwise
   * may not change an active field's value: how the server's restore of a
   * branch rewrites a document some session is editing. An editor finds the
   * field inactive and starts it again from the restored value. Refused on
   * any other class.
   */
  releasesOperationFields?: boolean;
};

export type AppliedRevision = {
  id: EntityId;
  scope?: CellScope;
  scopeKey: string;
  branch: BranchName;
  seq: number;
  opIndex: number;
  commitSeq: number;
  op: SetOperation["op"] | PatchOperation["op"] | DeleteOperation["op"];
  document?: EntityDocument;
  patches?: PatchOp[];

  /**
   * Present when the engine wrote the revision from another of the commit's
   * operations, as it rewrites a field's anchors document for an edit to the
   * field and stores the schema document that document's envelope names,
   * rather than applying an operation that names the document. The
   * committing session supplied nothing of such a write.
   */
  derived?: true;
};

export type CommitReadDropReason =
  | "stale-confirmed-read"
  | "stale-pending-read"
  | "pending-read-missing";

export type AppliedCommit = {
  seq: number;
  branch: BranchName;
  revisions: AppliedRevision[];

  /** True when the commit was an exact REPLAY of one this session
   * already applied — the stored result was returned and NOTHING was
   * inserted. Side-effect carriage riding the apply (the wave commit's
   * outbox rows, FP1) keys off this: a replay must not re-run inserts
   * whose originals rode the first application (the rows may since
   * have been delivered and retired — re-inserting resurrects
   * delivered appends as duplicate delivery work). */
  replayed?: true;

  /**
   * Operation indexes that applied as a no-op: a `cid:` set that matched
   * the stored content exactly, or every operation of an identity commit
   * (03-commit-model.md §3.6.1). An elided operation produced no revision,
   * advanced no head, and marked nothing dirty. The commit itself still
   * records and advances the space log, and a replica that advertised
   * `elidedVerdicts` promotes a pending layer every operation of which is
   * listed here to the document its transaction computed where the commit
   * read the document, which is when the identity proof established that
   * document is the stored one.
   */
  elidedOpIndexes?: number[];

  operationResolutions?: ApplyOpResolution[];
};

export type ReadOptions = {
  id: EntityId;
  scope?: CellScope;
  principal?: string;
  sessionId?: SessionId;
  branch?: BranchName;
  seq?: number;

  /** The explicit scope INSTANCE to read (protocol.md §2's read row —
   *  the read half of the transaction identity model). When present it
   *  bypasses the session-identity resolution: the caller (a lease
   *  holder — admission enforced at the server layer, not here) names
   *  the instance directly. When absent, the scope resolves from
   *  (principal, sessionId) as today. */
  scopeKey?: string;
};

export type EntityState = {
  id: EntityId;
  scope: CellScope;
  scopeKey: string;
  branch: BranchName;
  seq: number;
  opIndex: number;
  op: AppliedRevision["op"];
  document: EntityDocument | null;
};

export type PutBlobOptions = {
  value: Uint8Array;
  contentType: string;
};

export type BranchState = BranchInfo;

type HeadRow = {
  seq: number;
  op_index: number;
};

type CommitRow = {
  seq: number;
  branch: string;
  session_id: string;
  original: string | Uint8Array;
  resolution: string | Uint8Array;
  digest: Uint8Array | null;
  reads: Uint8Array | null;
  class: string;
  holder: string | null;
};

type RevisionRow = {
  branch: string;
  id: string;
  scope_key: string;
  seq: number;
  op_index: number;
  op: AppliedRevision["op"];
  data: ValueCell;
  commit_seq: number;
};

type ReadRow = {
  seq: number;
  op_index: number;
  op: AppliedRevision["op"];
  data: ValueCell;
};

type SnapshotRow = {
  seq: number;
  value: string | number;
};

type BlobRow = {
  data: Uint8Array;
  content_type: string;
  size: number;
};

type BranchRow = {
  name: string;
  parent_branch: string | null;
  fork_seq: number | null;
  created_seq: number;
  head_seq: number;
  status: "active" | "deleted";
};

export const DEFAULT_SNAPSHOT_INTERVAL = 10;
export const DEFAULT_SNAPSHOT_RETENTION = 2;
export const DEFAULT_OPERATION_CHECKPOINT_INTERVAL = 100;

/**
 * Defaults for the decoded-document cache ({@link Engine.documentCache}).
 *
 * Sized to keep one active corpus's working set resident, measured on a copy
 * of the production Topics board (129 topics, 2026-09-02): a full board page
 * load reads ~13,300 documents whose retained encoded size is 17.7 MB (135
 * topic piece docs at ~55 KB, ~800 computed cells at ~10 KB, every topic's
 * internals, mostly tiny). Under the earlier bound
 * (256 entries, cleared wholesale when full) no walk over that set ever found
 * a document cached, and every walk paid decode plus deep-freeze for every
 * document: about a second of server time per walk, most of it in the
 * freeze. With the set resident the same walk is under 100 ms and a board
 * load's server time fell from 4.1 s to 0.8 s.
 *
 * The byte budget is the retention bound — encoded UTF-8 bytes of the
 * document as stored, a proxy for the decoded graph kept alive (expect a few
 * times that in heap) — and the entry cap is the cardinality backstop, set
 * well above any real working set (a cap of 8,192 against that ~13,300-entry
 * load evicted 6,542 entries under 13 MB and served nothing).
 * Least-recently-read eviction under a budget SMALLER than a corpus's working
 * set serves nothing (each miss displaces what the next read wants), so the
 * per-space default errs on the side of fitting; the Server bounds the total
 * across spaces (its `documentCacheTotalBudgetBytes`), and a host lowers
 * either through the toolshed's MEMORY_DOCUMENT_CACHE_* variables.
 * `documentCaches` on /api/health/stats shows `evictions` when a space does
 * not fit. The budget is spent on current revisions: a revision leaves the
 * cache as soon as a newer revision of its document is cached, and is counted
 * in `superseded` rather than `evictions`, and a read at an older seq is
 * retained only where it fits without evicting anything.
 */
export const DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES = 128 * 1024 * 1024;
export const DEFAULT_DOCUMENT_CACHE_MAX_ENTRIES = 65_536;

/**
 * Rejects, by name, a document-cache bound that is not a positive safe
 * integer; an absent one means the default and passes. Shared by `open`
 * and the Server's constructor, so a bad bound fails where it is configured
 * rather than at the first request that opens a space.
 */
export const validateDocumentCacheBounds = (
  bounds: Partial<
    Record<
      | "documentCacheBudgetBytes"
      | "documentCacheMaxEntries"
      | "documentCacheTotalBudgetBytes",
      number
    >
  >,
): void => {
  for (const [name, value] of Object.entries(bounds)) {
    if (value === undefined) continue;
    if (!Number.isSafeInteger(value) || value <= 0) {
      throw new TypeError(`${name} must be a positive safe integer`);
    }
  }
};

/**
 * The bound on decoded documents retained across the engines that share it:
 * a Server's spaces, under its `documentCacheTotalBudgetBytes`.
 *
 * Every cache access reports here, so both facts the bound rests on are
 * exact at every return whichever path reached the engine — a retained
 * engine handed to the runner as much as a request through the Server. The
 * total in bytes is kept incrementally (an insertion adds, an eviction of
 * any kind subtracts, a closed engine leaves), and recency is a set of
 * engines in access order that a lookup finding an entry, or an insertion,
 * re-inserts into. The
 * common under-budget insertion is therefore O(1), and over budget the trim
 * walks only its victims: least recently used engine first, oldest entries
 * first within it.
 *
 * Engine code only. The class is closed — a private field keeps duck-typed
 * substitutes out — so nothing a host wrote runs inside a cache access; in
 * particular nothing foreign runs after a commit is durable, when the
 * entries the commit staged reach the cache.
 */
export class DocumentCacheCoordinator {
  #budgetBytes: number;
  #bytes = 0;
  #evictions = 0;
  /** Least recently used first. */
  #engines = new Set<Engine>();

  constructor(budgetBytes: number) {
    validateDocumentCacheBounds({ documentCacheTotalBudgetBytes: budgetBytes });
    this.#budgetBytes = budgetBytes;
  }

  /** The bound, in encoded UTF-8 bytes. */
  get budgetBytes(): number {
    return this.#budgetBytes;
  }

  /** Bytes retained across every engine reporting here. */
  get bytes(): number {
    return this.#bytes;
  }

  /** Entries evicted to hold the total budget, lifetime. An engine's own
   * budget or cap evicts on its own account and is not counted here. */
  get evictions(): number {
    return this.#evictions;
  }

  /** Engines that have reported an access and not closed. */
  get engines(): number {
    return this.#engines.size;
  }

  /** A lookup found an entry in `engine`: it is now the most recently
   * used. */
  touched(engine: Engine): void {
    this.#engines.delete(engine);
    this.#engines.add(engine);
  }

  /** An entry of `weight` bytes left some engine's cache — on the engine's
   * own account (its budget or cap) or in a coordinator trim. */
  released(weight: number): void {
    this.#bytes -= weight;
  }

  /** `engine` retained an entry of `weight` bytes: it is the most recently
   * used, and if the total is now over budget the least recently used
   * engines give up their oldest entries until it fits again. The engine
   * that just inserted is the last to be asked. */
  admitted(engine: Engine, weight: number): void {
    this.#bytes += weight;
    this.touched(engine);
    if (this.#bytes <= this.#budgetBytes) return;
    for (const victim of this.#engines) {
      if (this.#bytes <= this.#budgetBytes) return;
      const before = victim.documentCacheStats.evictions;
      evictDocumentCacheEntries(victim, this.#bytes - this.#budgetBytes);
      this.#evictions += victim.documentCacheStats.evictions - before;
    }
  }

  /** `engine` closed: what it retained is gone. */
  removed(engine: Engine): void {
    if (this.#engines.delete(engine)) {
      this.#bytes -= engine.documentCacheBytes;
    }
  }
}

/** The SQL of each statement the engine names, by its name. */
const STATEMENTS = {
  insertAuthorization: INSERT_AUTHORIZATION,
  insertBlob: INSERT_BLOB,
  insertBranch: INSERT_BRANCH,
  insertCommit: INSERT_COMMIT,
  insertInstanceNameMark: INSERT_INSTANCE_NAME_MARK,
  insertInvocation: INSERT_INVOCATION,
  insertRevision: INSERT_REVISION,
  insertSnapshot: INSERT_SNAPSHOT,
  selectActiveOperationFields: SELECT_ACTIVE_OPERATION_FIELDS,
  selectAtSeqLocal: SELECT_AT_SEQ_LOCAL,
  selectPrecedingRevisionSeq: SELECT_PRECEDING_REVISION_SEQ,
  selectAuthoredSeqThrough: SELECT_AUTHORED_SEQ_THROUGH,
  selectBlob: SELECT_BLOB,
  selectBranch: SELECT_BRANCH,
  selectBranches: SELECT_BRANCHES,
  selectCommitRevisions: SELECT_COMMIT_REVISIONS,
  selectCurrentLocal: SELECT_CURRENT_LOCAL,
  selectDataVersion: SELECT_DATA_VERSION,
  selectCurrentEntityId: SELECT_CURRENT_ENTITY_ID,
  selectCurrentEntityIds: SELECT_CURRENT_ENTITY_IDS,
  selectCurrentEntityIdPage: SELECT_CURRENT_ENTITY_ID_PAGE,
  selectCurrentEntityIdPageAfter: SELECT_CURRENT_ENTITY_ID_PAGE_AFTER,
  selectExistingCommit: SELECT_EXISTING_COMMIT,
  selectOldestRevisionAttribution: SELECT_OLDEST_REVISION_ATTRIBUTION,
  selectHead: SELECT_HEAD,
  selectInstanceNameMark: SELECT_INSTANCE_NAME_MARK,
  selectLatestBase: SELECT_LATEST_BASE,
  selectLatestSnapshot: SELECT_LATEST_SNAPSHOT,
  selectLatestSnapshotBelow: SELECT_LATEST_SNAPSHOT_BELOW,
  selectRevisionRow: SELECT_REVISION_ROW,
  selectNextSeq: SELECT_NEXT_SEQ,
  selectPatchConflicts: SELECT_PATCH_CONFLICTS,
  selectPatchConflictsExcludingSession:
    SELECT_PATCH_CONFLICTS_EXCLUDING_SESSION,
  selectPatchCount: SELECT_PATCH_COUNT,
  selectPatches: SELECT_PATCHES,
  selectPendingResolution: SELECT_PENDING_RESOLUTION,
  selectServerSeq: SELECT_SERVER_SEQ,
  selectSetDeleteConflict: SELECT_SET_DELETE_CONFLICT,
  selectSetDeleteConflictExcludingSession:
    SELECT_SET_DELETE_CONFLICT_EXCLUDING_SESSION,
  upsertHead: UPSERT_HEAD,
  updateCommitResolution: UPDATE_COMMIT_RESOLUTION,
  updateBranchHead: UPDATE_BRANCH_HEAD,
  deleteBranch: DELETE_BRANCH,
  deleteOldSnapshots: DELETE_OLD_SNAPSHOTS,
};

/** The name of a statement in {@link STATEMENTS}. */
type StatementName = keyof typeof STATEMENTS;

/** Returns {@link Engine.prepare} for `database`. */
const preparedOnFirstUse = (
  database: Database,
): (sql: string) => PreparedStatement => {
  const prepared = new Map<string, PreparedStatement>();
  return (sql) => {
    let statement = prepared.get(sql);
    if (statement === undefined) {
      statement = prepare(database, sql);
      prepared.set(sql, statement);
    }
    return statement;
  };
};

const hasColumn = (
  database: Database,
  table: string,
  column: string,
): boolean => {
  const rows = database.prepare(`PRAGMA table_info("${table}")`).all() as Array<
    { name: string }
  >;
  return rows.some((row) => row.name === column);
};

const columnDefault = (
  database: Database,
  table: string,
  column: string,
): string | null | undefined => {
  const rows = database.prepare(`PRAGMA table_info("${table}")`).all() as Array<
    { name: string; dflt_value: string | null }
  >;
  return rows.find((row) => row.name === column)?.dflt_value;
};

const hasTable = (database: Database, table: string): boolean =>
  database.prepare(`
    SELECT 1 AS present
    FROM sqlite_master
    WHERE type = 'table' AND name = :table
  `).get({ table }) !== undefined;

const migrateIntegratedOperationIds = (database: Database): void => {
  if (
    !hasTable(database, "op_integrated") ||
    hasColumn(database, "op_integrated", "op_id")
  ) {
    return;
  }

  database.transaction(() => {
    database.exec(`
      ALTER TABLE op_integrated RENAME TO op_integrated_id_migration;

      CREATE TABLE op_integrated (
        branch         TEXT    NOT NULL DEFAULT '',
        id             TEXT    NOT NULL,
        scope_key      TEXT    NOT NULL DEFAULT 'space',
        path           JSON    NOT NULL,
        epoch          INTEGER NOT NULL,
        version        INTEGER NOT NULL,
        op_id          TEXT    NOT NULL UNIQUE,
        submission_id  TEXT    NOT NULL,
        payload        JSON    NOT NULL,
        commit_seq     INTEGER NOT NULL,
        PRIMARY KEY (branch, id, scope_key, path, epoch, version),
        FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
      );
    `);

    const rows = database.prepare(`
      SELECT branch, id, scope_key, path, epoch, version,
             submission_id, payload, commit_seq
      FROM op_integrated_id_migration
      ORDER BY branch, id, scope_key, path, epoch, version
    `).all() as Array<{
      branch: BranchName;
      id: EntityId;
      scope_key: string;
      path: string;
      epoch: number;
      version: number;
      submission_id: string;
      payload: string;
      commit_seq: number;
    }>;
    const insert = database.prepare(`
      INSERT INTO op_integrated (
        branch, id, scope_key, path, epoch, version, op_id,
        submission_id, payload, commit_seq
      ) VALUES (
        :branch, :id, :scope_key, :path, :epoch, :version, :op_id,
        :submission_id, :payload, :commit_seq
      )
    `);
    for (const row of rows) {
      insert.run({
        ...row,
        op_id: integratedOperationId(
          {
            branch: row.branch,
            id: row.id,
            scopeKey: row.scope_key,
            path: parsePointer(row.path),
          },
          row.epoch,
          row.version,
        ),
      });
    }
    database.exec("DROP TABLE op_integrated_id_migration");
  }).immediate();
};

type ForeignKeyShape = {
  table: string;
  from: string[];
  to: string[];
};

const migrateScopedEntityTables = (database: Database): void => {
  if (hasColumn(database, "revision", "scope_key")) {
    return;
  }

  database.exec(`
BEGIN IMMEDIATE TRANSACTION;

DROP INDEX IF EXISTS idx_revision_branch_id_seq;
DROP INDEX IF EXISTS idx_revision_commit;
DROP INDEX IF EXISTS idx_revision_branch;
DROP INDEX IF EXISTS idx_head_branch;
DROP INDEX IF EXISTS idx_snapshot_lookup;

ALTER TABLE revision RENAME TO revision_unscoped_migration;
ALTER TABLE head RENAME TO head_unscoped_migration;
ALTER TABLE snapshot RENAME TO snapshot_unscoped_migration;

CREATE TABLE revision (
  branch      TEXT    NOT NULL DEFAULT '',
  id          TEXT    NOT NULL,
  scope_key   TEXT    NOT NULL DEFAULT 'space',
  seq         INTEGER NOT NULL,
  op_index    INTEGER NOT NULL,
  op          TEXT    NOT NULL,
  data        JSON,
  commit_seq  INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq, op_index),
  FOREIGN KEY (commit_seq) REFERENCES "commit"(seq)
);
CREATE INDEX idx_revision_branch_id_seq
  ON revision (branch, id, scope_key, seq, op_index);
CREATE INDEX idx_revision_commit
  ON revision (commit_seq);
CREATE INDEX idx_revision_branch
  ON revision (branch, seq);

CREATE TABLE head (
  branch    TEXT    NOT NULL,
  id        TEXT    NOT NULL,
  scope_key TEXT    NOT NULL DEFAULT 'space',
  seq       INTEGER NOT NULL,
  op_index  INTEGER NOT NULL,
  op        TEXT    NOT NULL CHECK (op IN ('set', 'patch', 'delete')),
  PRIMARY KEY (branch, id, scope_key)
);
CREATE INDEX idx_head_branch ON head (branch);

CREATE TABLE snapshot (
  branch    TEXT    NOT NULL DEFAULT '',
  id        TEXT    NOT NULL,
  scope_key TEXT    NOT NULL DEFAULT 'space',
  seq       INTEGER NOT NULL,
  value     JSON    NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq)
);
CREATE INDEX idx_snapshot_lookup
  ON snapshot (branch, id, scope_key, seq);

INSERT INTO revision (branch, id, scope_key, seq, op_index, op, data, commit_seq)
SELECT branch, id, 'space', seq, op_index, op, data, commit_seq
FROM revision_unscoped_migration;

INSERT INTO head (branch, id, scope_key, seq, op_index, op)
SELECT h.branch, h.id, 'space', h.seq, h.op_index, r.op
FROM head_unscoped_migration h
JOIN revision r
  ON r.branch = h.branch
  AND r.id = h.id
  AND r.scope_key = 'space'
  AND r.seq = h.seq
  AND r.op_index = h.op_index;

INSERT INTO snapshot (branch, id, scope_key, seq, value)
SELECT branch, id, 'space', seq, value
FROM snapshot_unscoped_migration;

DROP TABLE revision_unscoped_migration;
DROP TABLE head_unscoped_migration;
DROP TABLE snapshot_unscoped_migration;

COMMIT;
`);
};

const migrateHeadCurrentOp = (database: Database): void => {
  if (
    !hasColumn(database, "head", "op") ||
    columnDefault(database, "head", "op") !== null
  ) {
    database.exec(`
BEGIN IMMEDIATE TRANSACTION;

DROP INDEX IF EXISTS idx_head_branch;
DROP INDEX IF EXISTS idx_head_live_entity_ids;

ALTER TABLE head RENAME TO head_current_op_migration;

CREATE TABLE head (
  branch    TEXT    NOT NULL,
  id        TEXT    NOT NULL,
  scope_key TEXT    NOT NULL DEFAULT 'space',
  seq       INTEGER NOT NULL,
  op_index  INTEGER NOT NULL,
  op        TEXT    NOT NULL CHECK (op IN ('set', 'patch', 'delete')),
  PRIMARY KEY (branch, id, scope_key)
);
CREATE INDEX idx_head_branch ON head (branch);

INSERT INTO head (branch, id, scope_key, seq, op_index, op)
SELECT
  h.branch,
  h.id,
  h.scope_key,
  h.seq,
  h.op_index,
  (
  SELECT r.op
  FROM revision r
  WHERE r.branch = h.branch
    AND r.id = h.id
    AND r.scope_key = h.scope_key
    AND r.seq = h.seq
    AND r.op_index = h.op_index
  )
FROM head_current_op_migration h;

DROP TABLE head_current_op_migration;

COMMIT;
`);
  }

  database.exec(`
CREATE INDEX IF NOT EXISTS idx_head_live_entity_ids
  ON head (branch, scope_key, id, op)
  WHERE op <> 'delete';
`);
};

// Server-execution v2 stage A: every commit row carries its `class`
// (docs/specs/server-side-execution/protocol.md §1). Pre-class rows backfill
// as 'authored' via the column default — on main every historical commit came
// through client-session admission, and the distinction the class exists for
// (`derived` vs the rest) has no historical instances to preserve.
const migrateCommitClass = (database: Database): void => {
  if (hasColumn(database, "commit", "class")) {
    return;
  }

  database.exec(`
ALTER TABLE "commit"
ADD COLUMN class TEXT NOT NULL DEFAULT 'authored';
`);
};

// Server-execution v2 stage B: derived-class commits carry their producing
// lease holder (protocol.md §7 — `holder`, derived only). Historical rows
// stay NULL: no derived commit could exist before the lease admission check
// this column lands with, so there is nothing to backfill. Runs after
// migrateCommitClass so migrated stores and fresh stores agree on column
// order (class, then holder).
const migrateCommitHolder = (database: Database): void => {
  if (hasColumn(database, "commit", "holder")) {
    return;
  }

  database.exec(`
ALTER TABLE "commit"
ADD COLUMN holder TEXT;
`);
};

// Server-execution v2 stage D: derived-class commits carry their per-write
// identity annotations and consequenceOf inside the commit row (protocol.md
// §1, §7). Historical rows stay NULL — both fields are derived-only and no
// derived commit predates them. Runs after migrateCommitHolder so migrated
// stores and fresh stores agree on column order (class, holder, annotations,
// consequence_of).
const migrateCommitWaveCarriage = (database: Database): void => {
  // One guard per column, matching the prior migrations' shape: ALTERs
  // are not transactional as a pair, and migrations run on every store
  // open — a single first-column guard would turn a crash between the
  // two ALTERs into a store with `annotations` present and
  // `consequence_of` missing FOREVER (the guard forever satisfied, the
  // second ALTER forever skipped, every commit INSERT failing).
  if (!hasColumn(database, "commit", "annotations")) {
    database.exec(`
ALTER TABLE "commit"
ADD COLUMN annotations JSON;
`);
  }
  if (!hasColumn(database, "commit", "consequence_of")) {
    database.exec(`
ALTER TABLE "commit"
ADD COLUMN consequence_of JSON;
`);
  }
};

// Server-execution v2 stage F: derived-class commits carry the watermark
// they are current through (protocol.md §4, §7 — `derivedThrough`, derived
// only). Historical rows stay NULL: no serving loop existed to advance a
// watermark before this column. Runs after migrateCommitWaveCarriage so
// migrated stores and fresh stores agree on column order.
const migrateCommitDerivedThrough = (database: Database): void => {
  if (hasColumn(database, "commit", "derived_through")) {
    return;
  }

  database.exec(`
ALTER TABLE "commit"
ADD COLUMN derived_through INTEGER;
`);
};

// Server-execution v2 stage F: server-produced authored commits carry the
// delegated acting identity + capability grant they were admitted under
// (protocol.md §2's delegated row, §2b). Historical rows stay NULL — no
// delegated producer predates this column trio. One guard per column
// (the migrateCommitWaveCarriage crash-window rationale).
const migrateCommitDelegation = (database: Database): void => {
  for (
    const column of ["acting_principal", "acting_session", "capability_ref"]
  ) {
    if (!hasColumn(database, "commit", column)) {
      database.exec(`
ALTER TABLE "commit"
ADD COLUMN ${column} TEXT;
`);
    }
  }
};

// Server-execution v2 Phase 3 (events-down): the outbox rows gain the
// stream link carriage (the delivered entry's self-describing `stream`
// field) and the OW15 sessionless-space-scope declaration. Stage-G-era
// rows predate both: their NULL link falls back to a path-less stream at
// the sidecar id, and NULL declaration means "not declared" — exactly the
// fail-closed reading the carve-out requires.
const migrateExecutionOutboxEventCarriage = (database: Database): void => {
  if (!hasColumn(database, "execution_outbox", "target_stream_link")) {
    database.exec(`
ALTER TABLE execution_outbox
ADD COLUMN target_stream_link TEXT;
`);
  }
  if (!hasColumn(database, "execution_outbox", "sessionless_space_scope")) {
    database.exec(`
ALTER TABLE execution_outbox
ADD COLUMN sessionless_space_scope INTEGER;
`);
  }
  if (!hasColumn(database, "execution_outbox", "source_event")) {
    database.exec(`
ALTER TABLE execution_outbox
ADD COLUMN source_event TEXT;
`);
  }
};

// An outbox row's payload is stored in the memory boundary's encoding, which
// keeps a property holding `undefined`. A row whose payload is plain JSON
// text is rewritten to that encoding; plain JSON holds nothing the encoding
// cannot, so the value is unchanged. Undelivered rows are few, as delivery
// deletes them, so the scan is short.
const migrateExecutionOutboxPayloadEncoding = (database: Database): void => {
  const plain = database.prepare(`
SELECT id, payload FROM execution_outbox
WHERE substr(payload, 1, 5) <> 'fvj1:'
`).all() as Array<{ id: number; payload: string }>;
  if (plain.length === 0) return;
  const update = database.prepare(
    `UPDATE execution_outbox SET payload = :payload WHERE id = :id`,
  );
  database.transaction(() => {
    for (const row of plain) {
      update.run({
        id: row.id,
        payload: encodeMemoryBoundary(JSON.parse(row.payload)),
      });
    }
  }).immediate();
};

// Server-execution v2 Phase 1 stage C.2: the observation-payload tables are
// REPLACED by the scheduler_basis index (serving-loop.md §3b). The drop list
// is §3b's SEVEN tables, deliberately not a constant enumerating six (D6 —
// scheduler_context_floor was created and dropped through separate statements
// and is easy to leave behind). Satellites drop before the scheduler_
// observation spine they FK into; scheduler_basis itself is created by INIT.
// NO BACKFILL (D10): rows keyed by process_generation history cannot be
// reinterpreted as overwrite-in-place basis state, so a store that had opted
// into persistentSchedulerState loses warm start once — the first activation
// re-marks everything dirty and recomputes, exactly what an absent index
// means.
const migrateSchedulerObservationTablesToBasis = (database: Database): void => {
  database.transaction(() => {
    database.exec(`
      DROP TABLE IF EXISTS scheduler_observation_replay;
      DROP TABLE IF EXISTS scheduler_read_index;
      DROP TABLE IF EXISTS scheduler_write_index;
      DROP TABLE IF EXISTS scheduler_action_state;
      DROP TABLE IF EXISTS scheduler_action_snapshot;
      DROP TABLE IF EXISTS scheduler_observation;
      DROP TABLE IF EXISTS scheduler_context_floor;
    `);
  }).immediate();
};

// A compact `commit` row (commit-record.ts) adds two columns, one guarded
// statement per column (the migrateCommitWaveCarriage crash-window
// rationale). Runs after every other `commit` migration so migrated stores
// and fresh stores agree on column order.
const migrateCommitDigestColumns = (database: Database): void => {
  for (const column of ["digest", "reads"]) {
    if (!hasColumn(database, "commit", column)) {
      database.exec(`
ALTER TABLE "commit"
ADD COLUMN ${column} BLOB;
`);
    }
  }
};

/**
 * Indexes no statement reads through: each repeats a primary key's prefix, or
 * serves a lookup the primary key already serves. The schema above declares
 * none of them; a store that holds one loses it at every open, after the
 * migrations above, which re-create some of them when they rebuild a table.
 */
const REDUNDANT_INDEXES = [
  "idx_revision_branch_id_seq",
  "idx_head_branch",
  "idx_commit_branch",
  "idx_snapshot_lookup",
];

/**
 * Drops `idx_commit_invocation_ref`, the index over every row's
 * `invocation_ref` that a store from before the compact form holds. It serves
 * the same lookups as the partial index {@link createInvocationRefIndex}
 * creates, which is what lets a store keep it until its `commit` table is
 * compact.
 */
export const dropFullInvocationRefIndex = (database: Database): void => {
  database.exec(`DROP INDEX IF EXISTS idx_commit_invocation_ref`);
};

/**
 * Creates the index the foreign-key checks of `invocation_ref` read through,
 * over the rows that hold one. Creating it reads the whole `commit` table.
 */
export const createInvocationRefIndex = (database: Database): void => {
  database.exec(`
CREATE INDEX IF NOT EXISTS idx_commit_invocation_ref_present
  ON "commit" (invocation_ref) WHERE invocation_ref IS NOT NULL
`);
};

/**
 * Gives the store its partial `invocation_ref` index, unless it holds the full
 * one and its store migration is not complete: building the partial index
 * reads the whole `commit` table, which takes seconds on a large store in
 * text form, so the migration's `vacuum` phase builds it once the table is
 * compact.
 */
const settleInvocationRefIndex = (database: Database): void => {
  const holdsFull = database.prepare(
    `SELECT 1 FROM sqlite_master
     WHERE type = 'index' AND name = 'idx_commit_invocation_ref'`,
  ).get() !== undefined;
  const pending = database.prepare(
    `SELECT 1 FROM mem_store_migration WHERE state != 'done' LIMIT 1`,
  ).get() !== undefined;
  if (holdsFull && pending) return;
  dropFullInvocationRefIndex(database);
  createInvocationRefIndex(database);
};

const dropRedundantIndexes = (database: Database): void => {
  database.exec(
    REDUNDANT_INDEXES.map((name) => `DROP INDEX IF EXISTS ${name};`).join("\n"),
  );
};

/** The columns of each `mem_` table, in order, as the schema declares them. */
const MEM_TABLE_COLUMNS: ReadonlyArray<readonly [string, readonly string[]]> = [
  ["mem_value_object", ["vid", "body"]],
  ["mem_value_hash", ["hash", "vid"]],
  ["mem_entity", ["eid", "id"]],
  ["mem_read_shape", ["shid", "shape"]],
  ["mem_read_chunk", ["cid", "hash", "body"]],
  ["mem_store_format", ["singleton", "version"]],
  ["mem_store_migration", ["phase", "state", "cursor", "detail"]],
];

/**
 * Throws, naming the table, when a `mem_` table has columns other than the
 * schema's: `CREATE TABLE IF NOT EXISTS` keeps a table a pattern created
 * under the same name, and the engine would read it as its own.
 */
const checkMemTables = (database: Database): void => {
  for (const [table, declared] of MEM_TABLE_COLUMNS) {
    const columns = (database.prepare(`PRAGMA table_info("${table}")`)
      .all() as Array<{ name: string }>).map((row) => row.name);
    if (columns.join(",") !== declared.join(",")) {
      throw new Error(
        `The table ${table} has the columns (${
          columns.join(", ")
        }) where the engine declares (${
          declared.join(", ")
        }); something other than the engine created it.`,
      );
    }
  }
};

/** The store format this engine writes and reads: rows may be compact. */
export const STORE_FORMAT_VERSION = 1;

/** The phases of the conversion of a store's text rows to the compact form. */
export const STORE_MIGRATION_PHASES = [
  "basis",
  "values",
  "snapshots",
  "commits",
  "vacuum",
] as const;

/**
 * Writes the format mark, refusing a store marked with a later format, and,
 * on the first open by an engine that writes the compact form, one
 * `mem_store_migration` row per phase: `done` when the store holds no commit,
 * so nothing is in text form, and `pending` otherwise.
 *
 * @throws Error when the store's format is later than this engine's.
 */
const markStoreFormat = (database: Database): void => {
  database.transaction(() => {
    database.prepare(
      `INSERT OR IGNORE INTO mem_store_format (singleton, version) VALUES (1, ?)`,
    ).run(STORE_FORMAT_VERSION);
    const { version } = database.prepare(
      `SELECT version FROM mem_store_format WHERE singleton = 1`,
    ).get() as { version: number };
    if (version > STORE_FORMAT_VERSION) {
      throw new Error(
        `The store is in format ${version}, and this engine reads formats up to ${STORE_FORMAT_VERSION}.`,
      );
    }
    if (
      database.prepare(`SELECT 1 FROM mem_store_migration LIMIT 1`).get() !==
        undefined
    ) {
      return;
    }
    const state =
      database.prepare(`SELECT 1 FROM "commit" LIMIT 1`).get() === undefined
        ? "done"
        : "pending";
    const insert = database.prepare(
      `INSERT OR IGNORE INTO mem_store_migration (phase, state) VALUES (?, ?)`,
    );
    for (const phase of STORE_MIGRATION_PHASES) insert.run(phase, state);
  }).immediate();
};

/**
 * Drops the currency index of a store that holds it laid out one row per
 * piece, ahead of the schema that creates it laid out per slice. The index
 * holds nothing a serving loop does not record again, so such a store loses
 * its records once and every piece of it starts on its next demand.
 */
const dropUnslicedCurrencyTables = (database: Database): void => {
  if (!hasTable(database, "currency_piece")) return;
  database.transaction(() => {
    database.exec(`
      DROP TABLE IF EXISTS currency_piece;
      DROP TABLE IF EXISTS currency_under;
      DROP TABLE IF EXISTS currency_read;
      DROP TABLE IF EXISTS currency_write;
      DROP TABLE IF EXISTS currency_vouch;
      DROP TABLE IF EXISTS currency_cursor;
    `);
  }).immediate();
};

/**
 * Drops the records of a currency index laid out before a slice answered
 * for the slots its runs wrote at another key (`currency_decide`), ahead of
 * the schema that creates the tables as they are now. Such records file a
 * redirect under the slice at the redirect's own key, and hold no row that
 * says whether a slice was stored not vouched for. The index holds nothing a
 * serving loop does not record again, so such a store loses its records once
 * and every piece of it starts on its next demand. What the store tells the
 * spaces that read it stays, as does what it heard from the spaces it reads:
 * a space that kept its records goes on hearing of a change here, and the
 * index brings each row it tells up to date the first time it is changed
 * with no cursor (`advance()` in `currency-index.ts`).
 */
const dropCurrencyRecordsBeforeDecides = (database: Database): void => {
  if (
    !hasTable(database, "currency_slice") ||
    hasTable(database, "currency_decide")
  ) return;
  database.transaction(() => {
    database.exec(`
      DROP TABLE IF EXISTS currency_slice;
      DROP TABLE IF EXISTS currency_under;
      DROP TABLE IF EXISTS currency_read;
      DROP TABLE IF EXISTS currency_write;
      DROP TABLE IF EXISTS currency_vouch;
      DROP TABLE IF EXISTS currency_expiry;
      DROP TABLE IF EXISTS currency_slice_source;
      DROP TABLE IF EXISTS currency_cursor;
    `);
  }).immediate();
};

/**
 * Gives the tables of a currency index laid out before its rows held paths
 * the columns for them: the paths of a read and of a vouch row, and for a
 * reading space's registration its paths, its own seq and position, the
 * position of an instance's staleness and the readers' second cursor. A row
 * without them covers the whole document, or is told as a registration of
 * the whole document is, which is what every row of such an index means, so
 * no record is dropped. One guard per column, as
 * `migrateCommitWaveCarriage()` keeps one.
 */
const migrateCurrencyRowPaths = (database: Database): void => {
  const columns: Array<[table: string, column: string, type: string]> = [
    ["currency_read", "paths", "TEXT"],
    ["currency_vouch", "paths", "TEXT"],
    ["currency_reader", "paths", "TEXT"],
    ["currency_reader", "seq", "INTEGER"],
    ["currency_reader", "position", "INTEGER"],
    ["currency_export", "stale_position", "INTEGER"],
    ["currency_export", "known_position", "INTEGER"],
    ["currency_cursor", "readers_seq", "INTEGER"],
  ];
  for (const [table, column, type] of columns) {
    if (!hasColumn(database, table, column)) {
      database.exec(`ALTER TABLE ${table} ADD COLUMN ${column} ${type};`);
    }
  }
  database.exec(`
CREATE INDEX IF NOT EXISTS idx_currency_reader_position
  ON currency_reader (branch, position);
`);
};

/**
 * Brings a store's tables to the current schema: drops the layouts the schema
 * replaces, creates whatever it lacks, and migrates what remains. It then
 * writes the store's format mark and settles its `invocation_ref` index.
 *
 * @throws Error when a `mem_` table is not the engine's, or the store's
 *   format is later than this engine's.
 */
const prepareSchema = (database: Database): void => {
  dropUnslicedCurrencyTables(database);
  dropCurrencyRecordsBeforeDecides(database);
  database.exec(INIT);
  migrateScopedEntityTables(database);
  migrateHeadCurrentOp(database);
  migrateCommitClass(database);
  migrateCommitHolder(database);
  migrateCommitWaveCarriage(database);
  migrateCommitDerivedThrough(database);
  migrateCommitDelegation(database);
  migrateExecutionOutboxEventCarriage(database);
  migrateExecutionOutboxPayloadEncoding(database);
  migrateSchedulerObservationTablesToBasis(database);
  migrateIntegratedOperationIds(database);
  migrateCurrencyRowPaths(database);
  migrateCommitDigestColumns(database);
  dropRedundantIndexes(database);
  checkMemTables(database);
  markStoreFormat(database);
  settleInvocationRefIndex(database);
};

/**
 * The in-memory database holding the current schema and, of its rows, only
 * the format mark of a store with nothing to convert, which `open()` copies
 * into every in-memory store with SQLite's backup API before seeding the
 * store's default branch. It depends on nothing but this module's schema and
 * is never written once prepared, so each isolate keeps one for as long as it
 * runs.
 */
let memorySchema: Database | undefined;

/** Returns `memorySchema`, preparing it on first use. */
const memorySchemaTemplate = (): Database => {
  if (memorySchema === undefined) {
    const database = new Database(":memory:");
    database.exec(NEW_DB_PRAGMAS);
    prepareSchema(database);
    database.exec("DELETE FROM branch");
    memorySchema = database;
  }
  return memorySchema;
};

export const open = async (
  {
    url,
    snapshotInterval = DEFAULT_SNAPSHOT_INTERVAL,
    snapshotRetention = DEFAULT_SNAPSHOT_RETENTION,
    operationCheckpointInterval = DEFAULT_OPERATION_CHECKPOINT_INTERVAL,
    operationCodecs = createDefaultOperationCodecRegistry(),
    storeReadsDigest = true,
    documentCacheBudgetBytes = DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES,
    documentCacheMaxEntries = DEFAULT_DOCUMENT_CACHE_MAX_ENTRIES,
    documentCacheCoordinator,
    commitObserver,
    executionLeases = new ExecutionLeases(),
  }: OpenOptions,
): Promise<Engine> => {
  if (
    !Number.isSafeInteger(operationCheckpointInterval) ||
    operationCheckpointInterval <= 0
  ) {
    throw new TypeError(
      "operationCheckpointInterval must be a positive safe integer",
    );
  }
  validateDocumentCacheBounds({
    documentCacheBudgetBytes,
    documentCacheMaxEntries,
  });
  const inFile = url.protocol === "file:";
  const database = await new Database(inFile ? url : ":memory:", {
    create: true,
  });
  database.exec(NEW_DB_PRAGMAS);
  database.exec(PRAGMAS);
  try {
    if (inFile) {
      prepareSchema(database);
    } else {
      memorySchemaTemplate().backup(database);
      database.exec(SEED_DEFAULT_BRANCH);
    }
  } catch (error) {
    database.close();
    throw error;
  }
  const prepared = preparedOnFirstUse(database);
  const values = new ValueStore(database);
  const commits = new CommitRecords(database, values);
  const shared = new SharedValues(values);
  return {
    url,
    database,
    snapshotInterval,
    snapshotRetention,
    operationCheckpointInterval,
    legacyCommitMetadataRefsRequired: commitMetadataRefsRequired(database),
    operationCodecs,
    storeReadsDigest,
    statement: (name) => prepared(STATEMENTS[name]),
    prepare: prepared,
    executionLeases,
    documentCache: new Map(),
    documentCacheRevisions: new Map(),
    documentCacheBytes: 0,
    documentCacheBudgetBytes,
    documentCacheMaxEntries,
    documentCacheStats: {
      hits: 0,
      heldHits: 0,
      misses: 0,
      evictions: 0,
      superseded: 0,
      patchReplays: 0,
      resumes: 0,
    },
    heldDocuments: new HeldDocuments(),
    ...(documentCacheCoordinator === undefined
      ? {}
      : { documentCacheCoordinator }),
    ...(commitObserver === undefined ? {} : { commitObserver }),
    branchLineages: new Map(),
    values,
    commits,
    shared,
    closed: false,
  };
};

/** A peek at the engine's document cache: counters and current occupancy. */
export const documentCacheDiagnostics = (
  engine: Engine,
): DocumentCacheDiagnostics => ({
  ...engine.documentCacheStats,
  entries: engine.documentCache.size,
  bytes: engine.documentCacheBytes,
  budgetBytes: engine.documentCacheBudgetBytes,
  maxEntries: engine.documentCacheMaxEntries,
  held: engine.heldDocuments.size,
});

/**
 * Evict the least recently read entries until at least `bytes` have been
 * freed or the cache is empty; returns what was freed. The coordinator's
 * cross-engine budget drains engines through this, least recently used
 * engine first.
 */
export const evictDocumentCacheEntries = (
  engine: Engine,
  bytes: number,
): number => {
  let freed = 0;
  while (freed < bytes && engine.documentCache.size > 0) {
    freed += dropOldestDocumentCacheEntry(engine);
  }
  return freed;
};

/** Drop the least recently read entry and return its weight. */
const dropOldestDocumentCacheEntry = (engine: Engine): number => {
  const oldest = engine.documentCache.values().next().value!;
  removeDocumentCacheEntry(engine, oldest);
  engine.documentCacheStats.evictions++;
  return oldest.weight;
};

/** Removes `entry` from the cache. Every removal but `close()` passes here,
 * so the engine's byte count, its coordinator's total and
 * {@link Engine.documentCacheRevisions} move together. */
const removeDocumentCacheEntry = (
  engine: Engine,
  entry: CachedDocument,
): void => {
  const { key, address } = entry.revision;
  engine.documentCache.delete(key);
  const revisions = engine.documentCacheRevisions.get(address)!;
  revisions.delete(entry.revision);
  if (revisions.size === 0) engine.documentCacheRevisions.delete(address);
  engine.documentCacheBytes -= entry.weight;
  engine.documentCacheCoordinator?.released(entry.weight);
};

const utf8Encoder = new TextEncoder();

/** Encoded UTF-8 bytes of stored text — the unit every document-cache bound
 * is stated in. `String.length` counts UTF-16 code units, which undercounts
 * anything outside ASCII. */
const storedByteLength = (text: string | null | undefined): number =>
  text ? utf8Encoder.encode(text).byteLength : 0;

export const close = (engine: Engine): void => {
  engine.closed = true;
  // The cache goes with the engine, and its coordinator stops counting it.
  engine.documentCacheCoordinator?.removed(engine);
  engine.documentCache.clear();
  engine.documentCacheRevisions.clear();
  engine.documentCacheBytes = 0;
  engine.heldDocuments.clear();
  engine.commits.close();
  engine.values.close();
  engine.database.close();
};

/** The longest name a branch may carry. */
export const MAX_BRANCH_NAME_LENGTH = 128;

/**
 * The seq below which the store's history is closed: that of the newest
 * commit `cf space compact` inserted, or 0 for a store never compacted.
 * Compaction deletes revisions below a cut it chooses per document, so a
 * point of history below its commit can hold a document as absent that the
 * space held then. A fork or a restore of such a point would take that
 * absence for the state, so neither reaches below this seq.
 */
export const compactionFloor = (engine: Engine): number =>
  (engine.prepare(`
SELECT COALESCE(MAX(seq), 0) AS seq FROM "commit"
WHERE class = 'system' AND session_id LIKE :prefix
`).get({ prefix: `${COMPACTION_SESSION_PREFIX}%` }) as { seq: number }).seq;

/**
 * Creates the branch `name`, forked from `options.parentBranch` (the default
 * branch when absent) as of `options.forkSeq` (the parent's head when
 * absent), and returns it. The branch holds what its parent held at the fork
 * point, shares the parent's revisions up to there, and diverges from its
 * first own commit. Creating a branch that already exists and is active
 * returns it unchanged, provided it has the same parent and, where
 * `options.forkSeq` is given, that fork point. Creating the default branch
 * returns it.
 *
 * @throws When `name` is longer than {@link MAX_BRANCH_NAME_LENGTH}, when the
 * parent does not exist or is deleted, when the fork point lies outside the
 * parent's history or below the store's {@link compactionFloor}, or when
 * `name` is taken by a deleted branch or by one with another parent or fork
 * point.
 */
export const createBranch = (
  engine: Engine,
  name: BranchName,
  options: {
    parentBranch?: BranchName;
    forkSeq?: number;
  } = {},
): BranchState =>
  engine.database.transaction((txEngine: Engine) => {
    if (name === DEFAULT_BRANCH) {
      return requireBranch(txEngine, DEFAULT_BRANCH);
    }
    const parentBranch = options.parentBranch ?? DEFAULT_BRANCH;
    const existing = getBranch(txEngine, name);
    if (existing !== null) {
      if (
        existing.status !== "active" ||
        existing.parentBranch !== parentBranch ||
        (options.forkSeq !== undefined && existing.forkSeq !== options.forkSeq)
      ) {
        throw new Error(`branch name is taken: ${name}`);
      }
      return existing;
    }
    if (name.length > MAX_BRANCH_NAME_LENGTH) {
      throw new Error("branch name is too long");
    }
    const parent = requireBranch(txEngine, parentBranch);
    if (parent.status !== "active") {
      throw new Error(`branch is not active: ${parentBranch}`);
    }
    const forkSeq = options.forkSeq ?? parent.headSeq;
    const firstSeq = parentBranch === DEFAULT_BRANCH ? 0 : parent.createdSeq;
    if (
      !Number.isSafeInteger(forkSeq) || forkSeq < firstSeq ||
      forkSeq > parent.headSeq
    ) {
      throw new Error(
        `seq ${forkSeq} is out of range for branch ${parentBranch}`,
      );
    }
    assertAboveCompactionFloor(txEngine, forkSeq);
    txEngine.statement("insertBranch").run({
      name,
      parent_branch: parentBranch,
      fork_seq: forkSeq,
      created_seq: forkSeq,
      head_seq: forkSeq,
    });
    return requireBranch(txEngine, name);
  }).immediate(engine);

/**
 * Throws when `seq` names a point of history below the store's
 * {@link compactionFloor}.
 */
export const assertAboveCompactionFloor = (
  engine: Engine,
  seq: number,
): void => {
  const floor = compactionFloor(engine);
  if (seq < floor) {
    throw new Error(
      `history below seq ${floor} was compacted, and seq ${seq} names no ` +
        "state of the space",
    );
  }
};

/**
 * Deletes `branch`: it takes no further commit and
 * {@link listBranches} reports it as deleted, while its name stays taken and
 * its history stays readable. Deleting the default branch does nothing.
 *
 * @throws When the branch does not exist.
 */
export const deleteBranch = (
  engine: Engine,
  branch: BranchName,
): void => {
  requireBranch(engine, branch);
  engine.statement("deleteBranch").run({ branch });
};

/**
 * Returns `branch` as the store holds it now, or `null` when there is no
 * such branch.
 */
export const branchState = (
  engine: Engine,
  branch: BranchName,
): BranchState | null => getBranch(engine, branch);

export const listBranches = (engine: Engine): BranchState[] => {
  return (engine.statement("selectBranches").all() as BranchRow[]).map(
    toBranchState,
  );
};

export const listEntityIds = (
  engine: Engine,
): EntityId[] => {
  return (engine.statement("selectCurrentEntityIds").all({
    branch: DEFAULT_BRANCH,
    scope_key: DEFAULT_SCOPE_KEY,
  }) as { id: EntityId }[]).map(({ id }) => id);
};

export type EntityIdPageOptions = {
  after?: EntityId;
  limit: number;
};

export const listEntityIdPage = (
  engine: Engine,
  { after, limit }: EntityIdPageOptions,
): EntityId[] => {
  const statement = after === undefined
    ? engine.statement("selectCurrentEntityIdPage")
    : engine.statement("selectCurrentEntityIdPageAfter");
  return (statement.all({
    branch: DEFAULT_BRANCH,
    scope_key: DEFAULT_SCOPE_KEY,
    limit,
    ...(after === undefined ? {} : { after }),
  }) as { id: EntityId }[]).map(({ id }) => id);
};

export const entityIdExists = (
  engine: Engine,
  id: EntityId,
): boolean => {
  return engine.statement("selectCurrentEntityId").get({
    branch: DEFAULT_BRANCH,
    scope_key: DEFAULT_SCOPE_KEY,
    id,
  }) !== undefined;
};

export const read = (
  engine: Engine,
  { id, branch = DEFAULT_BRANCH, seq, scope, principal, sessionId, scopeKey }:
    ReadOptions,
): EntityDocument | null => {
  return readState(engine, {
    id,
    branch,
    seq,
    scope,
    principal,
    sessionId,
    // Forward the explicit instance (protocol.md §2's read row): dropping
    // it here would silently resolve the scope from (principal,
    // sessionId) and read the WRONG document.
    ...(scopeKey === undefined ? {} : { scopeKey }),
  })?.document ?? null;
};

export const queryOperationField = (
  engine: Engine,
  {
    id,
    path,
    scope,
    principal,
    sessionId,
    branch = DEFAULT_BRANCH,
    after,
  }: OperationFieldQuery,
): OperationFieldSnapshot => {
  validateOperationPath(path);
  if (typeof id !== "string" || id.length === 0) {
    throw new ProtocolError("operation field id is malformed");
  }
  if (after !== undefined && !validateCursor(after)) {
    throw new OpCursorMismatchError(
      "operation field query cursor is malformed",
    );
  }
  const declaredScope = normalizeScope(scope);
  const scopeKey = resolveScopeKey(scope, { principal, sessionId });
  const params = operationFieldParams(branch, id, scopeKey, path);
  const field = selectOperationField(engine, params);
  const document = readStateForScopeKey(engine, {
    id,
    branch,
    scope: declaredScope,
    scopeKey,
  })?.document ?? null;
  const active = field?.active === 1;
  let currentMaterialized: FabricValue;
  try {
    currentMaterialized = valueAtOperationPath(document, path);
  } catch (error) {
    if (active) throw error;
    // An inactive watch remains meaningful after its field or owning entity is
    // deleted. Null is the ordinary projection for that absent value; a later
    // activation still requires the field to exist and pass codec validation.
    currentMaterialized = null;
  }
  const epoch = active ? field.epoch : null;
  const retainedVersion = active
    ? retainedOperationVersion(engine, params, field)
    : 0;
  if (
    active && after?.epoch === epoch && after.version > field.version
  ) {
    throw new OpCursorMismatchError(
      "operation field query cursor is in the future",
    );
  }
  const reset = active && (
    (after === undefined && retainedVersion > 0) ||
    (after !== undefined && after.epoch !== epoch) ||
    (after?.epoch === epoch && after.version < retainedVersion)
  );
  const afterVersion = active && !reset && after?.epoch === epoch
    ? after.version
    : reset
    ? field.version
    : 0;
  return {
    id,
    ...(declaredScope === DEFAULT_SCOPE ? {} : { scope: declaredScope }),
    path,
    branch,
    scopeKey,
    active,
    codec: active ? field.codec : null,
    cursor: active ? { epoch: field.epoch, version: field.version } : null,
    baselineHash: active
      ? field.baseline_hash
      : operationBaselineHash(currentMaterialized),
    materialized: active
      ? decodeTrustedMemoryBoundary(field.materialized)
      : currentMaterialized,
    anchors: readFieldAnchors(engine, {
      branch,
      field: { id, scope: declaredScope, path },
      scopeKey,
    }),
    ...(active
      ? {
        retainedFrom: { epoch: field.epoch, version: retainedVersion },
        ...(reset ? { reset: true } : {}),
      }
      : {}),
    operations: active
      ? decodedIntegratedOperations(
        field.epoch,
        selectIntegratedOperations(engine, {
          ...params,
          epoch: field.epoch,
          after_version: afterVersion,
        }),
      )
      : [],
  };
};

export type OperationHistoryPruneResult = {
  cursor: OpCursor;
  prunedOperations: number;
};

/**
 * Prunes replay rows only when the active head has a storage-owned checkpoint
 * that exactly matches both collaborative and ordinary materialized state.
 * Submitted rows remain available for audit and duplicate detection.
 */
export const pruneOperationFieldHistory = (
  engine: Engine,
  {
    id,
    path,
    scope,
    principal,
    sessionId,
    branch = DEFAULT_BRANCH,
  }: OperationFieldQuery,
): OperationHistoryPruneResult =>
  engine.database.transaction((txEngine: Engine) => {
    validateOperationPath(path);
    if (typeof id !== "string" || id.length === 0) {
      throw new ProtocolError("operation field id is malformed");
    }
    const declaredScope = normalizeScope(scope);
    const scopeKey = resolveScopeKey(scope, { principal, sessionId });
    const params = operationFieldParams(branch, id, scopeKey, path);
    const field = selectOperationField(txEngine, params);
    if (!field || field.active !== 1) {
      throw new OpHistoryUnavailableError(
        "only active operation field history can be pruned",
      );
    }
    const checkpoint = txEngine.prepare(`
      SELECT version, materialized, commit_seq
      FROM op_checkpoint
      WHERE branch = :branch AND id = :id AND scope_key = :scope_key
        AND path = :path AND epoch = :epoch AND version <= :version
      ORDER BY version DESC
      LIMIT 1
    `).get({
      ...params,
      epoch: field.epoch,
      version: field.version,
    }) as
      | {
        version: number;
        materialized: string;
        commit_seq: number;
      }
      | undefined;
    if (!checkpoint || checkpoint.version === 0) {
      throw new OpHistoryUnavailableError(
        "operation field has no compacting checkpoint",
      );
    }
    const replayRows = selectIntegratedOperations(txEngine, {
      ...params,
      epoch: field.epoch,
      after_version: checkpoint.version,
    });
    if (
      replayRows.length !== field.version - checkpoint.version ||
      replayRows.some((row, index) =>
        row.version !== checkpoint.version + index + 1
      )
    ) {
      throw new ProtocolError(
        "operation history after checkpoint is not contiguous",
      );
    }
    let replayed = decodeTrustedMemoryBoundary(checkpoint.materialized);
    const codec = txEngine.operationCodecs.require(field.codec);
    for (const row of replayRows) {
      const result = codec.integrate({
        materialized: replayed,
        submitted: decodeTrustedMemoryBoundary(row.payload),
        intervening: [],
      });
      if (
        result.operations.length !== 1 ||
        encodeMemoryBoundary(result.operations[0]) !== row.payload
      ) {
        throw new ProtocolError(
          "operation codec did not reproduce integrated history",
        );
      }
      replayed = result.materialized;
    }
    const document = readStateForScopeKey(txEngine, {
      id,
      branch,
      scope: declaredScope,
      scopeKey,
    })?.document ?? null;
    const ordinaryMaterialized = encodeMemoryBoundary(
      valueAtOperationPath(document, path),
    );
    if (
      encodeMemoryBoundary(replayed) !== field.materialized ||
      field.materialized !== ordinaryMaterialized
    ) {
      throw new ProtocolError(
        "operation checkpoint diverged from materialized field state",
      );
    }
    const prunedOperations = txEngine.prepare(`
      DELETE FROM op_integrated
      WHERE branch = :branch AND id = :id AND scope_key = :scope_key
        AND path = :path AND epoch = :epoch AND version <= :version
    `).run({
      ...params,
      epoch: field.epoch,
      version: checkpoint.version,
    });
    return {
      cursor: { epoch: field.epoch, version: checkpoint.version },
      prunedOperations,
    };
  }).immediate(engine);

export const readState = (
  engine: Engine,
  {
    id,
    branch = DEFAULT_BRANCH,
    seq,
    scope,
    principal,
    sessionId,
    scopeKey: explicitScopeKey,
  }: ReadOptions,
): EntityState | null => {
  const declaredScope = explicitScopeKey !== undefined
    ? scopeOfScopeKey(explicitScopeKey)
    : normalizeScope(scope);
  const scopeKey = explicitScopeKey ??
    resolveScopeKey(scope, { principal, sessionId });
  return readStateForScopeKey(engine, {
    id,
    branch,
    seq,
    scope: declaredScope,
    scopeKey,
  });
};

const readStateForScopeKey = (
  engine: Engine,
  {
    id,
    scopeKey,
    branch = DEFAULT_BRANCH,
    seq,
    scope,
  }: {
    id: EntityId;
    scope?: CellScope;
    scopeKey: string;
    branch?: BranchName;
    seq?: number;
  },
): EntityState | null => {
  const declaredScope = scope ?? scopeOfScopeKey(scopeKey);
  const resolved = readRowForBranch(engine, { id, scopeKey, branch, seq });
  if (resolved === null) {
    return null;
  }

  const { row, branch: resolvedBranch } = resolved;
  // The revision this read resolved to. What it decodes to cannot change, so
  // a hit here is the same answer the work below would produce.
  const cacheKey = documentCacheKey(
    resolvedBranch,
    id,
    scopeKey,
    row.seq,
    row.op_index,
    row.op,
    cellKey(row.data),
  );
  let document: EntityDocument | null;
  const cached = cachedDocumentForRevision(engine, cacheKey);
  // A copy is recorded only of a durable revision
  // (`cacheDocumentForRevision()`), so a row a commit or an external
  // transaction has yet to make durable finds none here.
  const held = cached === undefined
    ? engine.heldDocuments.get(cacheKey)
    : undefined;
  if (cached !== undefined) {
    engine.documentCacheStats.hits++;
    document = cached.document;
  } else if (held !== undefined) {
    engine.documentCacheStats.heldHits++;
    document = held;
  } else {
    engine.documentCacheStats.misses++;
    let weight = engine.values.rowByteLength(row.data);
    let shared: true | undefined;
    switch (row.op) {
      case "set":
        document = decodeStoredDocument(engine, row.data);
        if (typeof row.data === "number") shared = true;
        break;
      case "delete":
        document = null;
        break;
      case "patch": {
        const reconstructed = reconstructPatchedDocument(engine, {
          id,
          scopeKey,
          branch: resolvedBranch,
          seq: row.seq,
          opIndex: row.op_index,
        });
        document = reconstructed.document;
        weight = reconstructed.encodedBytes;
        break;
      }
      default:
        // `sqlite` ops are never stored as revisions; unreachable.
        throw new Error(`unexpected stored revision op: ${row.op}`);
    }
    document = cacheDocumentForRevision(engine, {
      key: cacheKey,
      address: revisionKey(resolvedBranch, id, scopeKey),
      seq: row.seq,
      opIndex: row.op_index,
    }, { document, weight, ...(shared === undefined ? {} : { shared }) });
  }

  return {
    id,
    scope: declaredScope,
    scopeKey,
    branch: resolvedBranch,
    seq: row.seq,
    opIndex: row.op_index,
    op: row.op,
    document,
  };
};

/** One stream sidecar doc holding UNDELIVERED events (entries above the
 * stream's `eventWatermark` — or seq-less — and not yet consequenced):
 * the activation/boot discovery input (serving-loop.md §1's "stream head
 * past `eventWatermark` means undelivered events" and §6 step 4's
 * reprocess scan). */
export type PendingStreamEventDoc = {
  id: EntityId;
  scopeKey: string;
  entries: StreamEventEntry[];
  eventWatermark: number;
};

/** The ids of the stream sidecar docs, as a range of the `head` table's key. */
const STREAM_ENTRIES_DOC_ID_RANGE = prefixRange(STREAM_ENTRIES_DOC_PREFIX);

/**
 * Scan the space's stream sidecar docs for undelivered events (Phase 3;
 * serving-loop.md §6 step 4). The head query reads the range of ids the
 * `of:stream-events:` prefix selects off the `(branch, id, scope_key)`
 * primary key, so its cost is bounded by the number of sidecar heads, with
 * a state read per sidecar on top, and not by the branch's head count. That
 * matters because it is not activation-only: the SpaceServer calls it at
 * activation, per drain, at park evaluation, and at wave-close. Entries at
 * or below the watermark — and consequenced entries above it, which a
 * budget-exhausted wave left durable but processed — are excluded by
 * the idempotency rule (events.md §4).
 */
export const selectPendingStreamEventDocs = (
  engine: Engine,
  options: { branch?: BranchName } = {},
): PendingStreamEventDoc[] => {
  const branch = options.branch ?? DEFAULT_BRANCH;
  const heads = engine.prepare(`
SELECT id, scope_key
FROM head
WHERE branch = :branch AND id >= :lo AND id < :hi AND op != 'delete'
`).all({
      branch,
      ...STREAM_ENTRIES_DOC_ID_RANGE,
    }) as Array<{ id: string; scope_key: string }>;
  const pending: PendingStreamEventDoc[] = [];
  for (const head of heads) {
    const state = readState(engine, {
      id: head.id,
      branch,
      scopeKey: head.scope_key,
    });
    const undelivered = undeliveredStreamEntries(state?.document?.value);
    if (undelivered.entries.length === 0) continue;
    pending.push({ id: head.id, scopeKey: head.scope_key, ...undelivered });
  }
  return pending;
};

/**
 * The undelivered entries of the stream sidecar doc value `value`, in the
 * order the log holds them, with the stream's `eventWatermark`: entries
 * above the watermark, or seq-less, and not yet consequenced (events.md §4).
 * A value that holds no log object, as an authored creation storing `null`
 * does, holds none.
 */
export const undeliveredStreamEntries = (
  value: unknown,
): { entries: StreamEventEntry[]; eventWatermark: number } => {
  if (!isObjectOrArray(value)) return { entries: [], eventWatermark: 0 };
  const log = value as StreamEventsDocValue;
  const eventWatermark = typeof log.eventWatermark === "number"
    ? log.eventWatermark
    : 0;
  // Defensive (M1/m4, review 2026-08-11): admission refuses authored
  // non-array logs, but a derived writer is trusted — a malformed log
  // must SKIP, never TypeError-wedge activate/park/drain/wave-close.
  const storedEntries = Array.isArray(log.entries) ? log.entries : [];
  const entries = storedEntries.filter((entry) =>
    isObjectOrArray(entry) &&
    typeof entry.eventId === "string" &&
    entry.consequenced !== true &&
    (typeof entry.seq === "number" ? entry.seq > eventWatermark : true)
  );
  return { entries, eventWatermark };
};

/** One retirable effects instance (server-execution v2 Phase 4;
 * protocol.md §5's "the next wave retires acked entries"): the pruned
 * value the SpaceServer's bookkeeping write lands — acked entries
 * removed, their marks with them, stale marks (an ack naming no stored
 * entry) pruned too. */
export type RetirableEffectsInstance = {
  scopeKey: string;

  /** Entries surviving retirement (unacked intents persist — a reload
   * re-reads and may re-enact them, LT8). */
  remainingEntries: EffectIntentEntry[];

  /** The acked nonces this retirement consumes (diagnostics). */
  retiredNonces: string[];
};

/**
 * The retirement scan (Phase 4, protocol.md §5): session-keyed
 * instances of the well-known effects doc whose value holds acked
 * entries — or stale ack marks — to prune. The
 * `selectPendingStreamEventDocs` shape one function up: heads by the
 * exact doc id, `readState` per instance, defensive against malformed
 * values (the ack half is AUTHORED client state — a garbage `acks` or
 * `entries` must skip, never wedge the wave cycle). Non-session
 * instances are skipped: the effects doc is a session-scoped instance
 * by definition (T9), and the retirement writer stamps a session
 * identity parsed from the key.
 */
export const selectRetirableEffectsInstances = (
  engine: Engine,
  options: { branch?: BranchName } = {},
): RetirableEffectsInstance[] => {
  const branch = options.branch ?? DEFAULT_BRANCH;
  // A deletion is left out here rather than in SQL: `op <> 'delete'` would
  // let the planner pick the covering `idx_head_live_entity_ids`, which
  // cannot seek by id and so walks every live head of the branch.
  const heads = (engine.prepare(`
SELECT id, scope_key, op
FROM head
WHERE branch = :branch AND id = :id
`).all({
      branch,
      id: SERVER_EXECUTION_EFFECTS_DOC_ID,
    }) as Array<{ id: string; scope_key: string; op: string }>).filter((head) =>
      head.op !== "delete"
    );
  const retirable: RetirableEffectsInstance[] = [];
  for (const head of heads) {
    if (scopeOfScopeKey(head.scope_key) !== "session") continue;
    const state = readState(engine, {
      id: head.id,
      branch,
      scopeKey: head.scope_key,
    });
    const value = state?.document?.value as SessionEffectsDocValue | undefined;
    if (!isObjectOrArray(value)) {
      continue;
    }
    const storedEntries = Array.isArray(value.entries) ? value.entries : [];
    const acks = isObjectNotArray(value.acks)
      ? value.acks as Record<string, unknown>
      : {};
    const ackedNonces = new Set(
      Object.entries(acks)
        .filter(([, marked]) => marked === true)
        .map(([nonce]) => nonce),
    );
    const remainingEntries = storedEntries.filter((entry) =>
      isObjectOrArray(entry) &&
      typeof entry.nonce === "string" && !ackedNonces.has(entry.nonce)
    );
    const retiredNonces: string[] = [];
    let staleMarks = false;
    for (const nonce of Object.keys(acks)) {
      if (acks[nonce] !== true) {
        // A malformed mark (not `true`) is pruned as hygiene.
        staleMarks = true;
        continue;
      }
      if (storedEntries.some((entry) => entry?.nonce === nonce)) {
        retiredNonces.push(nonce);
      } else {
        // An ack naming no stored entry (already retired, or never
        // issued): pruned so marks never accumulate.
        staleMarks = true;
      }
    }
    if (retiredNonces.length === 0 && !staleMarks) continue;
    retirable.push({
      scopeKey: head.scope_key,
      remainingEntries,
      retiredNonces,
    });
  }
  return retirable;
};

export const headSeq = (
  engine: Engine,
  branch: BranchName = DEFAULT_BRANCH,
): number => getBranch(engine, branch)?.headSeq ?? 0;

/**
 * Returns the seq of the newest revision of the instance `scopeKey` of
 * document `id` that `branch` itself holds below `seq`, or `undefined` when
 * it holds none there. A revision the branch reads through its parent is not
 * one it holds, and neither is one that compaction removed, so `undefined`
 * does not say the instance had no earlier state.
 */
export const precedingRevisionSeq = (
  engine: Engine,
  revision: {
    branch: BranchName;
    id: EntityId;
    scopeKey: string;
    seq: number;
  },
): number | undefined =>
  (engine.statement("selectPrecedingRevisionSeq").get({
    branch: revision.branch,
    id: revision.id,
    scope_key: revision.scopeKey,
    seq: revision.seq,
  }) as { seq: number } | undefined)?.seq;

export const serverSeq = (engine: Engine): number => {
  return (engine.statement("selectServerSeq").get() as { seq: number }).seq;
};

/**
 * Whether the store holds the instance-naming mark (INV-16): whether a commit
 * from a session that names instances has been admitted to the space.
 */
export const hasInstanceNameMark = (engine: Engine): boolean =>
  engine.statement("selectInstanceNameMark").get() !== undefined;

/**
 * Records the instance-naming mark (INV-16) as set by the commit at
 * `commitSeq`, unless the store already holds it. The mark belongs to the
 * transaction of that commit, so this throws outside a transaction; a
 * transaction that rolls back takes the mark with it.
 *
 * @returns Whether this call recorded the mark.
 */
export const recordInstanceNameMark = (
  engine: Engine,
  commitSeq: number,
): boolean => {
  if (!engine.database.inTransaction) {
    throw new Error(
      "The instance-naming mark is recorded only inside its commit's " +
        "transaction",
    );
  }
  return engine.statement("insertInstanceNameMark").run({
    commit_seq: commitSeq,
  }) > 0;
};

/** Highest authored commit through a captured head, excluding bookkeeping. */
export const authoredSeqThrough = (
  engine: Engine,
  throughSeq: number,
  branch: BranchName = DEFAULT_BRANCH,
): number => {
  if (!Number.isSafeInteger(throughSeq) || throughSeq < 0) {
    throw new Error("Authored commit boundary must be a nonnegative integer");
  }
  const row = engine.statement("selectAuthoredSeqThrough").get({
    seq: throughSeq,
    branch,
  }) as { seq: number };
  return row.seq;
};

/**
 * SQLite's `PRAGMA data_version` on this engine's connection. It differs
 * between two readings when another connection committed to the store in
 * between, and never for this connection's own commits, so two equal
 * readings mean that what was read from the store between them has not been
 * changed by another connection. A reading that differs may also follow a
 * commit that changed nothing the caller read, which costs it one re-read.
 * The reading comes from the connection's current snapshot, so inside a
 * transaction it describes what that transaction sees, and it is one
 * prepared pragma step.
 */
export const dataVersion = (engine: Engine): number =>
  (engine.statement("selectDataVersion").get() as { data_version: number })
    .data_version;

// Event-append admission (server-execution v2 Phase 3, D-v2-1;
// events.md §1, §4; protocol.md §2's event-append rows). ONE stamping
// site with three identity sources — the authenticated envelope for plain
// authored commits, the validated carried actor for delegated ones, and
// (LT1) the already-written inherited actor for derived wave carriage,
// where producer and admitter are one trust environment and only the
// entry's stream `seq` needs stamping.

/** Where one declared appended entry sits inside its operation, plus the
 * `firedAt` admission resolved for it. */
type EventAppendStamp = {
  /** Index into the op's `patches` array; absent for a whole-doc `set`. */
  patchIndex?: number;

  /** Index into the patch's `values` array (append/add-unique) or the
   * written array value (add/replace/set). */
  valueIndex: number;

  firedAt: StreamEventFiredAt;
};

/** One operation's stamp plan: the `set` or `patch` of a stream sidecar doc
 * and where each of its declared appended entries sits. The stamp step
 * copies the operation (the caller's operation objects are shared with
 * replica overlays — wave batches hold the sealed commits' own arrays) and
 * writes `seq` + `firedAt` into the copy only. */
export type EventAppendPlan = {
  operation: SetOperation | PatchOperation;
  stamps: EventAppendStamp[];
};

const isStreamEntriesDocId = (id: string): boolean =>
  id.startsWith(STREAM_ENTRIES_DOC_PREFIX);

const STREAM_ENTRIES_POINTER = "/value/entries";

/** The entry arrays a patch WRITES into `/value/entries`, with locations.
 * Returns null when the patch touches the sidecar doc some OTHER way —
 * the caller refuses those for non-derived classes. */
const appendedEntriesOfPatch = (
  patch: PatchOp,
): { values: unknown[]; creation: boolean } | null => {
  if (patch.op === "append" || patch.op === "add-unique") {
    if (patch.path !== STREAM_ENTRIES_POINTER) return null;
    return { values: patch.values as unknown[], creation: false };
  }
  if (patch.op === "add" || patch.op === "replace") {
    if (patch.path !== STREAM_ENTRIES_POINTER) return null;
    return {
      values: Array.isArray(patch.value) ? (patch.value as unknown[]) : [],
      creation: true,
    };
  }
  return null;
};

const entryFiredAtMatches = (
  supplied: StreamEventFiredAt,
  stamp: StreamEventFiredAt,
): boolean =>
  (supplied.user === undefined || supplied.user === stamp.user) &&
  (supplied.session === undefined || supplied.session === stamp.session);

/**
 * The prefix-keyed sidecar SHAPE guard (independent review 2026-08-11,
 * M1+m4). Runs for AUTHORED commits REGARDLESS of the server-execution
 * flag, before the flag early-return:
 *
 * - Flag ON: a non-array write at `/value/entries` of a stream sidecar
 *   doc is REFUSED in BOTH admission arms. Pre-guard, the arms coerced
 *   a non-array to `[]` for validation while the write applied
 *   verbatim — the commit ADMITTED with zero located entries, then
 *   `selectPendingStreamEventDocs` TypeErrored over the non-array in
 *   activate/park/drain/wave-close (wedging the space) and every
 *   honest append hit the garbage in its dedupe read.
 * - Flag OFF (m4): authored writes into `of:stream-events:`-prefixed
 *   docs are refused OUTRIGHT. The OFF arm has no event-append
 *   admission at all, so OFF-written garbage — a non-array log, or a
 *   well-formed entry carrying a forged `firedAt` actor no admission
 *   ever validated — would sit durable and poison the FIRST ON
 *   activation. This is a recorded OFF-arm acceptance (writes that
 *   formerly succeeded now refuse): defect-flavored freedom removed;
 *   see verification-coverage.md's recorded-acceptance row (RATIFIED
 *   2026-08-13, both deltas — coordinator-adjudicated 2026-08-11).
 *
 * Derived commits stay exempt (one trust environment — the
 * SpaceServer's own serialization); the pending scan and the watermark
 * recompute carry defensive `Array.isArray` guards so even a
 * derived-written malformed log can never wedge the engine.
 */
const refuseMalformedAuthoredStreamWrites = (
  commit: ClientCommit,
  commitClass: CommitClass,
  flagOn: boolean,
): void => {
  if (commitClass !== "authored") return;
  const nonArray = (id: string): ProtocolError =>
    new ProtocolError(
      `authored write into stream doc "${id}" carries a non-array ` +
        `"${STREAM_ENTRIES_POINTER}" value — the entries log is an ` +
        "ARRAY of entries; a non-array log would wedge the pending " +
        "scan (events.md §1, §4)",
    );
  for (const operation of commit.operations) {
    if (operation.op === "sqlite") continue;
    if (!isStreamEntriesDocId(operation.id)) continue;
    if (!flagOn) {
      throw new ProtocolError(
        `authored write into stream doc "${operation.id}" refused: ` +
          "stream sidecar docs require EXPERIMENTAL_SERVER_EXECUTION — " +
          "the OFF arm has no event-append admission, and OFF-written " +
          "state (unvalidated shapes, unstamped firedAt actors) would " +
          "poison the first ON activation (events.md §1, §4)",
      );
    }
    if (operation.op === "delete") continue;
    if (operation.op === "set") {
      const value = operation.value?.value;
      if (
        isObjectOrArray(value) &&
        "entries" in (value as Record<string, unknown>) &&
        !Array.isArray((value as { entries?: unknown }).entries)
      ) {
        throw nonArray(operation.id);
      }
      continue;
    }
    if (operation.op !== "patch") continue;
    for (const patch of operation.patches) {
      if (patch.path !== STREAM_ENTRIES_POINTER) continue;
      if (
        (patch.op === "add" || patch.op === "replace") &&
        !Array.isArray(patch.value)
      ) {
        throw nonArray(operation.id);
      }
      if (
        (patch.op === "append" || patch.op === "add-unique") &&
        !Array.isArray(patch.values)
      ) {
        throw nonArray(operation.id);
      }
    }
  }
};

/**
 * Refuses authored-class mutations of the server-owned attention index.
 * Terminal-cover commits and resolution transactions maintain this discovery
 * hint together with the authoritative stream entry.
 */
const refuseAuthoredAttentionIndexWrites = (
  commit: ClientCommit,
  commitClass: CommitClass,
): void => {
  if (commitClass !== "authored") return;
  for (const operation of commit.operations) {
    if (
      operation.op !== "sqlite" &&
      operation.id === SERVER_EXECUTION_ATTENTION_DOC_ID
    ) {
      throw new ProtocolError(
        `authored write to server-owned attention index ` +
          `"${SERVER_EXECUTION_ATTENTION_DOC_ID}" refused`,
      );
    }
  }
};

/**
 * Refuses a write to the invitation service's revision document
 * (`SPACE_INVITES_REVISION_DOC_ID`) in any commit but a system one. The
 * document is the service's word that its private ledger moved, written in the
 * transaction that moves the ledger. A write from anyone else would say the
 * ledger moved when it had not, and send every client watching the document to
 * read the ledger for nothing.
 */
const refuseInviteRevisionWritesOutsideTheService = (
  commit: ClientCommit,
  commitClass: CommitClass,
): void => {
  if (commitClass === "system") return;
  for (const operation of commit.operations) {
    if (
      operation.op !== "sqlite" &&
      operation.id === SPACE_INVITES_REVISION_DOC_ID
    ) {
      throw new ProtocolError(
        `write to the invitation service's revision document ` +
          `\`${SPACE_INVITES_REVISION_DOC_ID}\` refused: only the invitation ` +
          `service writes it`,
      );
    }
  }
};

/**
 * Validate the commit's declared event appends against events.md §1/§4 and
 * resolve the stamp plan. Runs INSIDE the apply transaction, before the
 * commit seq is allocated; the returned plan is applied per-op in the
 * write loop (each stamped op is a CLONE — caller-shared operation objects
 * are never mutated). Throws {@link ProtocolError} on shape/identity
 * violations and {@link EventAppendDuplicateError} on the dedupe-horizon
 * CAS (events.md §4: uniqueness among entries above the stream's
 * `eventWatermark`; the stage-G seq-less interim arm dedupes only while
 * un-consequenced, so it retires as processing marks entries).
 */
const validateEventAppends = (
  engine: Engine,
  args: {
    commit: ClientCommit;
    commitClass: CommitClass;
    branch: BranchName;
    principal?: string;
    sessionId: SessionId;
    delegated?: NonNullable<ApplyCommitOptions["delegated"]>;
    systemEventActor?: NonNullable<ApplyCommitOptions["systemEventActor"]>;

    /** Derived-class scoped-op keys (the annotation ADDRESSING), for the
     * dedupe read of scoped sidecars. */
    scopeKeyByOpIndex: ReadonlyMap<number, string>;
  },
): Map<number, EventAppendPlan> => {
  const {
    commit,
    commitClass,
    branch,
    principal,
    sessionId,
    delegated,
    systemEventActor,
  } = args;
  const decls = commit.eventAppends ?? [];
  const plan = new Map<number, EventAppendPlan>();
  const flagOn = getServerExecutionConfig();
  if (decls.length > 0 && !flagOn) {
    throw new ProtocolError(
      "event appends require EXPERIMENTAL_SERVER_EXECUTION " +
        "(events.md §1; the OFF arm has no event-append admission)",
    );
  }
  // The prefix-keyed shape guard runs in BOTH flag arms (M1+m4,
  // review 2026-08-11) — see its doc comment.
  refuseMalformedAuthoredStreamWrites(commit, commitClass, flagOn);
  refuseAuthoredAttentionIndexWrites(commit, commitClass);
  if (!flagOn) return plan;

  // Declarations index — one per (doc-instance, eventId); duplicates in
  // one commit are a self-collision, refused before any store read.
  const declKey = (id: string, scope: CellScope | undefined, eventId: string) =>
    `${id}\0${normalizeScope(scope)}\0${eventId}`;
  const unmatched = new Map<string, EventAppendDecl>();
  for (const decl of decls) {
    if (!isStreamEntriesDocId(decl.id)) {
      throw new ProtocolError(
        `event-append declaration targets a non-stream doc "${decl.id}" ` +
          "(events.md §1: an event is an append to a stream document — " +
          `the "${STREAM_ENTRIES_DOC_PREFIX}" sidecar)`,
      );
    }
    const key = declKey(decl.id, decl.scope, decl.eventId);
    if (unmatched.has(key)) {
      throw new ProtocolError(
        `duplicate event-append declaration for eventId ${decl.eventId} ` +
          "in one commit (events.md §4)",
      );
    }
    unmatched.set(key, decl);
  }

  for (const [opIndex, operation] of commit.operations.entries()) {
    if (operation.op === "sqlite") continue;
    if (!isStreamEntriesDocId(operation.id)) continue;

    // The sidecar-doc write guard (the stamping claim's other half —
    // events.md §1's "a forged actor is UNREPRESENTABLE"): processing
    // fields (`consequenced`/`error`/`withheld`/`status`/`reason` plus OW54's delivery
    // checkpoint, attention, resolution, and retry provenance), the per-stream
    // `eventWatermark`, and stored entries are SERVER-written state.
    // Authored traffic (delegated included) may reach a sidecar doc ONLY
    // as declared tail appends; anything else — deeper patches, watermark
    // writes, whole-array rewrites of an existing log, deletes — is
    // refused. Derived commits are exempt from the SHAPE restriction (one
    // trust environment: the SpaceServer writes consequences and the
    // watermark) but their appended entries must still be DECLARED, so
    // seq stamping cannot be skipped by a plumbing bug. System commits are
    // likewise trusted for OW54's atomic resolution and Retry append.
    const authoredShape = commitClass === "authored";

    // One current-state read per op: the derived REWRITE check and the
    // dedupe-horizon CAS below both judge against the stored log.
    const currentState = readState(engine, {
      id: operation.id,
      branch,
      scope: operation.scope,
      principal: delegated?.actingPrincipal ?? principal,
      sessionId: delegated?.actingSession ?? sessionId,
      scopeKey: args.scopeKeyByOpIndex.get(opIndex),
    });
    const currentValue = currentState?.document?.value as
      | StreamEventsDocValue
      | undefined;
    // Defensive Array.isArray (M1/m4, review 2026-08-11): an honest
    // append judged against a malformed stored log must refuse/skip
    // cleanly, never TypeError into the transient-retry-forever class.
    const storedEntries = Array.isArray(currentValue?.entries)
      ? currentValue!.entries!
      : [];

    // A terminal notice is the only durable recovery handle on its stream.
    // A derived compaction or server-owned rewrite may remove it only after a
    // resolution is already recorded. Judge the final operation value, not
    // the patch vocabulary, so whole-document, whole-array, splice, and
    // element-level rewrites all share one retention rule.
    const unresolvedAttentionEntries = storedEntries.filter((entry) =>
      entry?.status === "needs-attention" &&
      entry.attention !== undefined && entry.resolution === undefined
    );
    if (commitClass !== "authored" && unresolvedAttentionEntries.length > 0) {
      if (operation.op === "delete") {
        throw new ProtocolError(
          `stream doc "${operation.id}" cannot remove unresolved ` +
            "needs-attention entries (events.md §4)",
        );
      }
      if (operation.op !== "set" && operation.op !== "patch") {
        throw new ProtocolError(
          `stream doc "${operation.id}" cannot apply or release operation ` +
            "fields while it holds unresolved needs-attention entries " +
            "(events.md §4)",
        );
      }
      const resultingDocument = operation.op === "set"
        ? operation.value
        : applyPatchToDocument(
          currentState?.document ?? undefined,
          operation.patches,
        );
      const resultingValue = resultingDocument?.value as
        | StreamEventsDocValue
        | undefined;
      const resultingEntries = Array.isArray(resultingValue?.entries)
        ? resultingValue.entries
        : [];
      for (const unresolved of unresolvedAttentionEntries) {
        const resulting = resultingEntries.find((entry) =>
          entry?.eventId === unresolved.eventId && entry.seq === unresolved.seq
        );
        const retained = resulting !== undefined &&
          sameEventEntryExceptResolution(unresolved, resulting) &&
          (resulting.resolution === undefined ||
            (commitClass === "system" &&
              isEventAttentionResolution(resulting.resolution)));
        if (!retained) {
          throw new ProtocolError(
            `stream doc "${operation.id}" cannot alter or compact unresolved ` +
              `needs-attention event ${unresolved.eventId} ` +
              "(events.md §4)",
          );
        }
      }
    }

    const located: Array<{
      entry: StreamEventEntry;
      stamp: Omit<EventAppendStamp, "firedAt">;
    }> = [];
    if (operation.op === "delete") {
      if (authoredShape) {
        throw new ProtocolError(
          `authored deletion of stream doc "${operation.id}" refused ` +
            "(events.md §4: compaction is the serving side's, below the " +
            "watermark only)",
        );
      }
      continue;
    }
    if (operation.op === "set") {
      const value = (operation.value?.value ?? {}) as StreamEventsDocValue;
      const entries = Array.isArray(value.entries) ? value.entries : [];
      if (authoredShape) {
        if (currentState !== null && currentState.document !== null) {
          throw new ProtocolError(
            `authored whole-doc set of existing stream doc ` +
              `"${operation.id}" refused — append entries with a ` +
              "declared tail append (events.md §1)",
          );
        }
        const extraKeys = Object.keys(operation.value?.value ?? {}).filter(
          (key) => key !== "entries",
        );
        if (extraKeys.length > 0) {
          throw new ProtocolError(
            `authored stream-doc creation carries non-entry fields ` +
              `(${extraKeys.join(", ")}) — the watermark and processing ` +
              "state are server-written (events.md §4, §5)",
          );
        }
      }
      for (const [valueIndex, entry] of entries.entries()) {
        located.push({
          entry: entry as StreamEventEntry,
          stamp: { valueIndex },
        });
      }
    } else {
      if (operation.op !== "patch") continue;
      for (const [patchIndex, patch] of operation.patches.entries()) {
        const appended = appendedEntriesOfPatch(patch);
        if (appended === null) {
          if (authoredShape) {
            throw new ProtocolError(
              `authored write into stream doc "${operation.id}" at ` +
                `"${patch.path}" refused — entries, the watermark, and ` +
                "processing fields are server-written; events append " +
                "via declared tail appends only (events.md §1, §4, §5)",
            );
          }
          continue;
        }
        if (appended.creation && authoredShape) {
          if (storedEntries.length > 0) {
            throw new ProtocolError(
              `authored whole-array write of stream doc ` +
                `"${operation.id}" entries refused — the log already ` +
                "holds entries; append via tail appends (events.md §1)",
            );
          }
        }
        for (const [valueIndex, entry] of appended.values.entries()) {
          located.push({
            entry: entry as StreamEventEntry,
            stamp: { patchIndex, valueIndex },
          });
        }
      }
    }

    for (const { entry, stamp } of located) {
      if (!isObjectOrArray(entry)) {
        throw new ProtocolError(
          `stream doc "${operation.id}" appended a non-entry value ` +
            "(events.md §1)",
        );
      }
      if (typeof entry.eventId !== "string" || entry.eventId === "") {
        throw new ProtocolError(
          `stream doc "${operation.id}" appended an entry without an ` +
            "eventId (events.md §1)",
        );
      }
      // The derived REWRITE arm: the SpaceServer's consequence marking,
      // per-stream `eventWatermark` companion writes, and §4 compaction
      // all re-write ALREADY-STAMPED entries (a wave's final-value set
      // of a sidecar doc necessarily carries the whole log). An entry
      // whose (eventId, seq) matches a STORED entry is such a rewrite —
      // no declaration, no stamping, no CAS (its admission happened when
      // it was appended). A seq-BEARING entry matching nothing stored is
      // a forgery and is refused: seqs are engine-stamped, never minted
      // by any producer (events.md §4).
      if (commitClass === "derived" && entry.seq !== undefined) {
        const matches = storedEntries.some((stored) =>
          stored?.eventId === entry.eventId && stored.seq === entry.seq
        );
        if (!matches) {
          throw new ProtocolError(
            `derived rewrite of stream entry ${entry.eventId} names a ` +
              `seq (${entry.seq}) no stored entry holds — entry seqs ` +
              "are engine-stamped, never producer-minted (events.md §4)",
          );
        }
        continue;
      }
      const key = declKey(operation.id, operation.scope, entry.eventId);
      const decl = unmatched.get(key);
      if (decl === undefined) {
        throw new ProtocolError(
          `undeclared event append (eventId ${entry.eventId}) into ` +
            `stream doc "${operation.id}" — every appended entry needs ` +
            "its declaration for admission to stamp (events.md §1; " +
            "protocol.md §2)",
        );
      }
      unmatched.delete(key);
      // Processing-side and engine-stamped fields must arrive ABSENT on
      // authored traffic: a pre-supplied seq forges ordering, a
      // pre-supplied consequenced/error/withheld/status forges the processing
      // outcome. DERIVED new appends are exempt from the processing-field
      // half: a same-wave-processed emitted event legitimately commits
      // its entry together with its consequences — already
      // `consequenced` (or errored) at birth (events.md §2's LT1
      // carriage, §5) — and one trust environment writes both.
      if (entry.seq !== undefined) {
        throw new ProtocolError(
          `event append ${entry.eventId} pre-supplies the stream seq — ` +
            "engine-stamped at apply (events.md §4)",
        );
      }
      if (
        commitClass === "authored" &&
        (entry.consequenced !== undefined || entry.error !== undefined ||
          entry.withheld !== undefined ||
          entry.status !== undefined || entry.reason !== undefined ||
          entry.deliveryDeferral !== undefined ||
          entry.attention !== undefined || entry.resolution !== undefined ||
          entry.retryOf !== undefined ||
          entry.deliveryFailures !== undefined)
      ) {
        throw new ProtocolError(
          `event append ${entry.eventId} pre-supplies processing fields ` +
            "— the SpaceServer writes consequences (events.md §5)",
        );
      }
      if (
        !isObjectOrArray(entry.stream) ||
        typeof entry.stream.id !== "string" ||
        !Array.isArray(entry.stream.path)
      ) {
        throw new ProtocolError(
          `event append ${entry.eventId} carries no stream link — ` +
            "entries are self-describing (events.md §1)",
        );
      }
      // The link must DERIVE the sidecar being written (events.md §1:
      // the sidecar id is the hash every party derives from the stream
      // link with no coordination). Without this binding, an append
      // into a FRESH sidecar id can name ANOTHER stream in its
      // self-describing link: the drain executes the named stream's
      // handler while the eventId only ever met the fresh doc's empty
      // dedupe horizon — a per-stream exactly-once bypass (verdict
      // blocker, 2026-08-12). Derived REWRITES of already-stamped
      // entries never reach here (their admission happened at append).
      if (streamEntriesDocId(entry.stream as StreamLinkRef) !== operation.id) {
        throw new ProtocolError(
          `event append ${entry.eventId} carries a stream link that ` +
            `does not derive the sidecar doc being written ` +
            `("${operation.id}") — the self-describing link and the ` +
            "sidecar id are one derivation (events.md §1)",
        );
      }
      // A PRESENT runtimeInjectedEventKeys must be a string array
      // (verdict blocker, 2026-08-12): the drain re-mints the carried
      // keys per entry, and a persisted malformed value would throw
      // there on EVERY scan pass — perpetual serving churn from one
      // poisoned entry. Refused at the door instead.
      if (
        entry.runtimeInjectedEventKeys !== undefined &&
        (!Array.isArray(entry.runtimeInjectedEventKeys) ||
          entry.runtimeInjectedEventKeys.some((key) => typeof key !== "string"))
      ) {
        throw new ProtocolError(
          `event append ${entry.eventId} carries malformed ` +
            "runtimeInjectedEventKeys — a present value must be an " +
            "array of strings (events.md §1's entry shape)",
        );
      }
      // The renderer-trust attestation (fan-out stage B, the sister of
      // the keys above): a present value must be exactly `true` — the
      // drain re-marks on it, and a malformed value would be judged on
      // every scan pass. Refused at the door instead.
      if (
        (entry as { rendererTrusted?: unknown }).rendererTrusted !==
          undefined &&
        (entry as { rendererTrusted?: unknown }).rendererTrusted !== true
      ) {
        throw new ProtocolError(
          `event append ${entry.eventId} carries malformed ` +
            "rendererTrusted — a present value must be true (events.md " +
            "§1's entry shape)",
        );
      }

      // The firedAt stamp, per admitting class (protocol.md §2).
      let firedAt: StreamEventFiredAt;
      if (commitClass === "derived") {
        // LT1 same-space carriage: the SpaceServer wrote the inherited
        // actor; producer and admitter are one trust environment, so the
        // stamp needs no validation (events.md §2) — but it must EXIST,
        // and it never carries a clientSeq (LT7).
        const supplied = entry.firedAt;
        if (
          supplied === undefined || typeof supplied.session !== "string" ||
          supplied.session === ""
        ) {
          throw new ProtocolError(
            `derived-carried event append ${entry.eventId} carries no ` +
              "inherited firedAt (events.md §2, LT1)",
          );
        }
        if (supplied.clientSeq !== undefined) {
          throw new ProtocolError(
            `server-originated event append ${entry.eventId} carries a ` +
              "clientSeq — client-minted only (events.md §2, LT7)",
          );
        }
        firedAt = supplied;
      } else if (systemEventActor !== undefined) {
        if (entry.retryOf === undefined || entry.retryOf === "") {
          throw new ProtocolError(
            `system-attributed event append ${entry.eventId} carries no ` +
              "retryOf provenance (events.md §5)",
          );
        }
        firedAt = {
          user: systemEventActor.principal,
          session: systemEventActor.sessionId,
        };
        if (entry.firedAt?.clientSeq !== undefined) {
          throw new ProtocolError(
            `system-attributed event append ${entry.eventId} carries a ` +
              "clientSeq — client-minted only (events.md §2, LT7)",
          );
        }
        if (
          entry.firedAt !== undefined &&
          !entryFiredAtMatches(entry.firedAt, firedAt)
        ) {
          throw new ProtocolError(
            `event append ${entry.eventId} supplies a firedAt that ` +
              "disagrees with the authenticated Retry actor — REJECTED, " +
              "never corrected (events.md §5)",
          );
        }
      } else if (delegated !== undefined) {
        const userless = delegated.actingPrincipal === undefined ||
          delegated.actingPrincipal === "";
        firedAt = {
          ...(userless ? {} : { user: delegated.actingPrincipal }),
          session: delegated.actingSession === undefined ||
              delegated.actingSession === ""
            ? "server"
            : delegated.actingSession,
        };
        if (entry.firedAt?.clientSeq !== undefined) {
          throw new ProtocolError(
            `delegated event append ${entry.eventId} carries a ` +
              "clientSeq — client-minted only (events.md §2, LT7)",
          );
        }
        if (
          entry.firedAt !== undefined &&
          !entryFiredAtMatches(entry.firedAt, firedAt)
        ) {
          throw new ProtocolError(
            `event append ${entry.eventId} supplies a firedAt that ` +
              "disagrees with the validated carried actor — REJECTED, " +
              "never corrected (events.md §1, protocol.md §2)",
          );
        }
      } else {
        if (principal === undefined || principal === "") {
          throw new ProtocolError(
            `event append ${entry.eventId} requires an authenticated ` +
              "principal to stamp firedAt from (events.md §1)",
          );
        }
        firedAt = {
          user: principal,
          session: sessionId,
          ...(entry.firedAt?.clientSeq !== undefined
            ? { clientSeq: entry.firedAt.clientSeq }
            : {}),
        };
        if (
          entry.firedAt !== undefined &&
          !entryFiredAtMatches(entry.firedAt, firedAt)
        ) {
          throw new ProtocolError(
            `event append ${entry.eventId} supplies a firedAt that ` +
              "disagrees with the authenticated envelope — REJECTED, " +
              "never corrected (events.md §1, protocol.md §2)",
          );
        }
      }

      // The dedupe-horizon CAS (events.md §4): eventId unique among
      // entries above the stream's eventWatermark. A seq-less entry (the
      // stage-G interim arm) dedupes only while un-consequenced — it
      // retires as processing marks it, never forever (the stage-G
      // obligation comment in server.ts, discharged here). Judged
      // against the per-op current-state read above.
      const horizon = typeof currentValue?.eventWatermark === "number"
        ? currentValue.eventWatermark
        : 0;
      const duplicate = storedEntries.some((existing) =>
        existing?.eventId === entry.eventId &&
        (typeof existing.seq === "number"
          ? existing.seq > horizon
          : existing.consequenced !== true)
      );
      if (duplicate) {
        throw new EventAppendDuplicateError(
          `event append ${entry.eventId} duplicates a stream entry ` +
            "above the dedupe horizon (events.md §4)",
        );
      }

      const planned = plan.get(opIndex) ?? { operation, stamps: [] };
      planned.stamps.push({ ...stamp, firedAt });
      plan.set(opIndex, planned);
    }
  }

  if (unmatched.size > 0) {
    const missing = [...unmatched.values()].map((decl) => decl.eventId);
    throw new ProtocolError(
      `event-append declaration(s) without a matching appended entry: ` +
        `${missing.join(", ")} (events.md §1)`,
    );
  }
  return plan;
};

/** A copy of the planned operation whose declared appended entries carry
 * this commit's `seq` and their admitted `firedAt`. The input operation is
 * shared with replica overlays and is never mutated. The copy is fresh
 * along the spine the stamping writes: the operation object, the
 * containers down to `/value/entries`, the entry lists, and each entry
 * object. Every deeper value, payloads included, is shared with the input
 * by reference, never `structuredClone`d: the co-hosted wave sink hands
 * this path the runner's own op objects, whose FabricValue payloads can
 * carry registry symbols that `structuredClone` cannot copy. Throws when a
 * stamp names an entry the operation does not hold, since its entry would
 * otherwise be stored without a `seq`. */
export const stampEventAppendOperation = (
  { operation, stamps }: EventAppendPlan,
  seq: number,
): SetOperation | PatchOperation => {
  const positionOf = (valueIndex: number, patchIndex?: number) =>
    `${patchIndex ?? "set"}/${valueIndex}`;
  const unclaimed = new Map(
    stamps.map((stamp) => [
      positionOf(stamp.valueIndex, stamp.patchIndex),
      stamp.firedAt,
    ]),
  );
  const stampEntries = (
    entries: readonly unknown[],
    patchIndex?: number,
  ): never[] =>
    entries.map((entry, valueIndex) => {
      const position = positionOf(valueIndex, patchIndex);
      const firedAt = unclaimed.get(position);
      unclaimed.delete(position);
      return {
        ...(entry as StreamEventEntry),
        ...(firedAt === undefined ? {} : { seq, firedAt }),
      } as never;
    });
  const stamped = stampPlannedEntries(operation, stampEntries);
  if (unclaimed.size > 0) {
    throw new ProtocolError(
      "event-append stamp plan does not match the operation shape " +
        `(engine bug — no entry at ${[...unclaimed.keys()].join(", ")})`,
    );
  }
  return stamped;
};

/** A copy of `operation` with each entry list it writes at `/value/entries`
 * replaced by `stampEntries`'s copy of it. */
const stampPlannedEntries = (
  operation: SetOperation | PatchOperation,
  stampEntries: (entries: readonly unknown[], patchIndex?: number) => never[],
): SetOperation | PatchOperation => {
  if (operation.op === "set") {
    const value = operation.value.value as StreamEventsDocValue;
    return {
      ...operation,
      value: {
        ...operation.value,
        value: { ...value, entries: stampEntries(value.entries ?? []) },
      },
    };
  }
  return {
    ...operation,
    patches: operation.patches.map((patch, patchIndex) => {
      if (
        (patch.op === "append" || patch.op === "add-unique") &&
        patch.path === STREAM_ENTRIES_POINTER
      ) {
        return { ...patch, values: stampEntries(patch.values, patchIndex) };
      }
      if (
        (patch.op === "add" || patch.op === "replace") &&
        patch.path === STREAM_ENTRIES_POINTER &&
        Array.isArray(patch.value)
      ) {
        return { ...patch, value: stampEntries(patch.value, patchIndex) };
      }
      return patch;
    }),
  };
};

/** An effect-intent-shaped entry (protocol.md §5's `{nonce, kind, args,
 * issuedIn}`). */
const isEffectIntentShaped = (
  value: unknown,
): value is EffectIntentEntry =>
  isObjectOrArray(value) &&
  typeof (value as EffectIntentEntry).nonce === "string" &&
  (value as EffectIntentEntry).kind === "navigate";

/** An intent entry awaiting its `issuedIn` stamp (the `null` sentinel —
 * protocol.md §5's `issuedIn: <derived commit seq>`, written by the
 * producer before the wave's seq exists). */
const isUnstampedEffectIntent = (
  value: unknown,
): value is EffectIntentEntry & { issuedIn: null } =>
  isEffectIntentShaped(value) && value.issuedIn === null;

/**
 * Transform a DERIVED-class write of the well-known effects doc at apply
 * time (server-execution v2 Phase 4; protocol.md §5). Two duties, both
 * on a CLONE (the input operation object is shared with replica overlays
 * and must never be mutated):
 *
 * - **`issuedIn` stamping** — the stream-entry `seq` precedent one
 *   function up: the producing wave writes the `null` sentinel (the
 *   commit seq is allocated only here) and the engine stamps it. Keyed
 *   by the WELL-KNOWN doc id (the id is the declaration — a producer
 *   cannot forget it); derived-class only — an authored write carrying
 *   the sentinel (a client authoring into its own instance,
 *   protocol.md §1's intrusion class) is stored as-is.
 *
 * - **nonce dedupe on APPEND-shaped patches** — an appended intent whose
 *   nonce already exists in the STORED instance value is dropped from
 *   the append: the nonce is deterministic per (event × navigateTo
 *   instance), so a re-run of the producing action (a wave retry, an
 *   event requeue, a server restart re-demand) re-appends the same
 *   nonce, and the store — not the serving replica's scope-name-keyed
 *   local view, which collapses instances at cardinality > 1 (the OW17
 *   residual) — is the idempotency authority. Whole-value SETs are
 *   deliberately EXEMPT from dedupe: the retirement write (the
 *   bookkeeping-stamped prune, serving-loop.md §3d) rewrites surviving
 *   entries as a whole value, and deduping those against themselves
 *   would empty every retirement.
 */
const transformEffectsDocOperation = <
  Op extends Exclude<Operation, SqliteOperation>,
>(
  engine: Engine,
  operation: Op,
  seq: number,
  keys: { branch: BranchName; scopeKey: string | undefined },
): Op => {
  const hasIntent = (value: unknown, depth: number): boolean => {
    if (depth > 8 || !isObjectOrArray(value)) return false;
    if (isEffectIntentShaped(value)) return true;
    if (Array.isArray(value)) {
      return value.some((item) => hasIntent(item, depth + 1));
    }
    return Object.values(value).some((item) => hasIntent(item, depth + 1));
  };
  const probe = operation.op === "set"
    ? hasIntent(operation.value?.value, 0)
    : operation.op === "patch"
    ? operation.patches.some((patch) =>
      hasIntent((patch as { value?: unknown }).value, 0) ||
      hasIntent((patch as { values?: unknown }).values, 0)
    )
    : false;
  if (!probe) return operation;

  // The stored instance's nonce set — the dedupe basis. Read per
  // instance via the annotation-supplied scope key (the same override
  // writeOperation applies below). Derived admission has already refused
  // a scoped write that carries no annotated key, so the key resolves.
  const storedNonces = new Set<string>();
  const storedValue = readState(engine, {
    id: operation.id,
    branch: keys.branch,
    scope: operation.scope,
    scopeKey: keys.scopeKey,
  })?.document?.value as SessionEffectsDocValue | undefined;
  if (isObjectOrArray(storedValue)) {
    const entries = Array.isArray(storedValue?.entries)
      ? storedValue.entries
      : [];
    for (const entry of entries) {
      if (isEffectIntentShaped(entry)) storedNonces.add(entry.nonce);
    }
  }

  const cloned = structuredClone(operation) as Op;
  const stamp = (value: unknown, depth: number): void => {
    if (depth > 8 || !isObjectOrArray(value)) return;
    if (isUnstampedEffectIntent(value)) {
      (value as { issuedIn: number | null }).issuedIn = seq;
      return;
    }
    if (Array.isArray(value)) {
      for (const item of value) stamp(item, depth + 1);
      return;
    }
    for (const item of Object.values(value)) stamp(item, depth + 1);
  };
  if (cloned.op === "set") {
    stamp(cloned.value?.value, 0);
  } else if (cloned.op === "patch") {
    for (const patch of cloned.patches) {
      if (
        (patch.op === "append" || patch.op === "add-unique") &&
        Array.isArray(patch.values)
      ) {
        // Dedupe the APPEND against the stored instance, then stamp the
        // survivors.
        patch.values = patch.values.filter((item) =>
          !(isEffectIntentShaped(item) && storedNonces.has(item.nonce))
        );
        stamp(patch.values, 0);
        continue;
      }
      stamp((patch as { value?: unknown }).value, 0);
      stamp((patch as { values?: unknown }).values, 0);
    }
  }
  return cloned;
};

/**
 * Helper for the commit entry points, which takes down what the observer
 * will be told about a commit at the moment it is applied, so a caller that
 * reuses or edits its options afterwards changes nothing already recorded.
 * The operation count is the submitted array length, including for rejected
 * commits; malformed non-array operations count as zero.
 */
const decisionOf = (
  options: ApplyCommitOptions,
  accepted: boolean,
): CommitDecision => {
  const operations = options.commit.operations;
  return {
    ...(options.space === undefined ? {} : { space: options.space }),
    sessionId: options.sessionId,
    ...(options.principal === undefined
      ? {}
      : { principal: options.principal }),
    accepted,
    operations: Array.isArray(operations) ? operations.length : 0,
  };
};

/**
 * Helper for the commit entry points, which reports one decision to the
 * engine's observer. It runs after the decision is settled, so an error
 * the observer throws cannot undo a durable commit: it is reported and
 * otherwise ignored.
 */
const observeCommit = (engine: Engine, decision: CommitDecision): void => {
  const observer = engine.commitObserver;
  if (observer === undefined) return;
  try {
    observer(decision);
  } catch (error) {
    console.error("memory v2: commit observer threw", error);
  }
};

export const applyCommit = (
  engine: Engine,
  options: ApplyCommitOptions,
): AppliedCommit => runAtomicCommit(engine, (apply) => apply(options));

/**
 * Serializes private service metadata with ordinary engine commits. The callback
 * reads the latest store under the write lock; decoded revisions become visible
 * in the cache only after the entire transaction commits durably.
 */
export const runAtomicCommit = <T>(
  engine: Engine,
  operation: (apply: (options: ApplyCommitOptions) => AppliedCommit) => T,
  options: { durable?: boolean } = {},
): T => {
  if (engine.database.inTransaction) {
    throw new ProtocolError(
      "atomic service operations cannot nest transactions",
    );
  }
  // A commit reads its own uncommitted rows — snapshot materialization asks
  // for the state it has just written — and those reads are worth keeping,
  // being of the revisions everything is about to ask for. They are held aside
  // until the rows behind them are durable: a transaction that throws rolls
  // SQLite back, and an entry recorded from what it wrote would describe a
  // revision that never happened. A retry then writes its own revision at the
  // sequence and operation index the rolled-back one had.
  const previousSync = options.durable
    ? (engine.prepare("PRAGMA synchronous").get() as { synchronous: number })
      .synchronous
    : undefined;
  if (previousSync !== undefined) {
    engine.database.exec("PRAGMA synchronous = FULL");
  }
  const staged = new Map<string, CachedDocument>();
  engine.stagedDocumentCache = staged;
  // The value and commit stores keep what the transaction teaches them about
  // ids aside on the same terms.
  stageStores(engine);
  let storesSettled = false;
  // Every commit the operation applied, as the observer will be told of it
  // once the transaction has settled: one that threw is rejected either
  // way, and one that applied is accepted only if the transaction then
  // commits, since an operation may catch a failed apply and carry on.
  const decided: CommitDecision[] = [];
  try {
    let applied: T;
    try {
      applied = engine.database.transaction(() =>
        operation((options) => {
          try {
            const result = applyCommitTransaction(engine, options);
            decided.push(decisionOf(options, true));
            return result;
          } catch (error) {
            decided.push(decisionOf(options, false));
            throw error;
          }
        })
      ).immediate();
      settleStores(engine, true);
      storesSettled = true;
    } catch (error) {
      for (const decision of decided) {
        observeCommit(engine, { ...decision, accepted: false });
      }
      throw error;
    }
    for (const decision of decided) observeCommit(engine, decision);
    // Durable now, so what was read from those rows can be remembered. A
    // revision the cache already holds was served from it rather than
    // staged, so a present key here is not expected; skipping it keeps the
    // byte accounting exact if that ever changes.
    engine.stagedDocumentCache = undefined;
    for (const [key, entry] of staged) {
      if (!engine.documentCache.has(key)) {
        cacheDocumentForRevision(engine, entry.revision, entry);
      }
    }
    return applied;
  } finally {
    // Also the rollback path, where `staged` is dropped unread.
    engine.stagedDocumentCache = undefined;
    if (!storesSettled) settleStores(engine, false);
    if (previousSync !== undefined) {
      engine.database.exec(`PRAGMA synchronous = ${previousSync}`);
    }
  }
};

/**
 * A wave commit's per-doc CAS re-verification failed: some doc the batch
 * writes has a head past the wave's basis, or a rebased doc's head moved
 * past the head the rebase decision observed. The wave commit step folds
 * `conflictedDocs` into its conflict resolution and re-attempts —
 * whole-wave CAS failure is forbidden (serving-loop.md §3d), so this
 * error NAMES what moved.
 */
export class WaveCommitConflictError extends Error {
  override readonly name = "WaveCommitConflictError";
  readonly conflictedDocs: readonly string[];
  constructor(conflictedDocs: readonly string[]) {
    super(
      `wave commit re-verification: doc head(s) advanced past the wave ` +
        `basis: ${conflictedDocs.join(", ")}`,
    );
    this.conflictedDocs = conflictedDocs;
  }
}

/**
 * A wave commit's precondition pre-check failed. Unlike the shared
 * validator's first-failure throw, this NAMES every failing precondition
 * by index into the batch's preconditions array, so the wave commit step
 * can resolve each failure to its owning contribution per write class
 * (serving-loop.md §3d — one contribution's violated create-only mark or
 * value pin must not abort every other contribution's work).
 */
export class WavePreconditionError extends Error {
  override readonly name = "WavePreconditionError";
  readonly failedPreconditions: readonly number[];
  constructor(failedPreconditions: readonly number[], detail: string) {
    super(
      `wave commit precondition(s) failed at index(es) ` +
        `${failedPreconditions.join(", ")}: ${detail}`,
    );
    this.failedPreconditions = failedPreconditions;
  }
}

/**
 * A wave commit's re-verification of a served handler's recorded reads
 * failed: a commit after a read's seq wrote the read's path, and the holder's
 * own derived commits do not account for it (serving-loop.md §3d). Names each
 * stale read by its contribution and its position in that contribution's
 * reads, with the seq of the newest such commit, so the wave commit step
 * requeues the owning event alone and re-attempts — whole-wave CAS failure is
 * forbidden.
 */
export class WaveStaleReadError extends Error {
  override readonly name = "WaveStaleReadError";
  readonly staleReads: ReadonlyArray<{
    contribution: number;
    read: number;
    seq: number;
  }>;
  constructor(
    staleReads: ReadonlyArray<
      { contribution: number; read: number; seq: number }
    >,
  ) {
    super(
      `wave commit re-verification: handler read(s) went stale: ` +
        staleReads.map((stale) =>
          `contribution ${stale.contribution} read ${stale.read} at seq ` +
          `${stale.seq}`
        ).join(", "),
    );
    this.staleReads = staleReads;
  }
}

/**
 * A fresh commit refused because its space is deleted: the space's ACL
 * document holds a deletion tombstone, and no commit to a deleted space is
 * admitted on any write path (INV-15 in
 * `docs/specs/memory-v2/09-invariants.md`). It is the `ProtocolError` naming
 * the deletion that a `derived` or a delegated commit is refused with; the
 * memory server gives a session's transact the deleted `AuthorizationError`
 * in its place.
 */
export class SpaceDeletedError extends ProtocolError {
  readonly #space: string;
  readonly #aclRevision: number;

  /**
   * Constructs an instance for `space`, whose deletion tombstone is stored at
   * `aclRevision`.
   */
  constructor(space: string, aclRevision: number) {
    super(`Space ${space} is deleted`);
    this.#space = space;
    this.#aclRevision = aclRevision;
  }

  /** The deleted space. */
  get space(): string {
    return this.#space;
  }

  /** The `seq` at which the space's deletion tombstone is stored. */
  get aclRevision(): number {
    return this.#aclRevision;
  }
}

/**
 * The deletion `engine`'s store records, when its ACL document holds a
 * deletion tombstone, or `undefined` when it does not: the ACL document of
 * `space` where the caller names it, else the one ACL document the store
 * holds, an engine serving one space. `aclRevision` is the `seq` at which the
 * deletion tombstone is stored (INV-15).
 */
export const findSpaceDeletion = (
  engine: Engine,
  space?: string,
): { space: string; aclRevision: number } | undefined => {
  if (space !== undefined) {
    const state = readState(engine, { id: aclDocId(space) });
    return state !== null && isDeletionTombstone(state.document?.value)
      ? { space, aclRevision: state.seq }
      : undefined;
  }
  for (const head of readAclHeads(engine.database)) {
    if (deletionTombstoneOf(head) !== undefined) {
      return { space: head.id.slice("of:".length), aclRevision: head.seq };
    }
  }
  return undefined;
};

/**
 * Throws {@link SpaceDeletedError} when {@link findSpaceDeletion} finds a
 * deletion in `engine`'s store, for `space` where the caller names it. Read
 * inside a commit's write transaction, it sees a deletion another connection
 * committed after the memory server's own check (INV-15).
 */
export const refuseDeletedSpace = (engine: Engine, space?: string): void => {
  const deletion = findSpaceDeletion(engine, space);
  if (deletion !== undefined) {
    throw new SpaceDeletedError(deletion.space, deletion.aclRevision);
  }
};

/**
 * A derived commit carries an operation on its space's ACL document.
 * No derived producer may write that document, in any memory ACL mode: the
 * derived admission checks the lease and nothing of INV-12's shape or of any
 * user's level (`docs/specs/memory-v2/09-invariants.md`). `operationIndex`
 * names the first such operation, so that the wave commit step can attribute
 * the refusal to the contribution that wrote it.
 */
export class DerivedAclDocumentWriteError extends ProtocolError {
  readonly #operationIndex: number;

  /**
   * Constructs an instance naming operation `operationIndex` of a commit to
   * `space`.
   */
  constructor(space: string, operationIndex: number) {
    super(
      `derived-class commit rejected: operation ${operationIndex} writes ` +
        `${aclDocId(space)}, the space ACL document, which no derived ` +
        "commit may write (INV-12)",
    );
    this.name = "DerivedAclDocumentWriteError";
    this.#operationIndex = operationIndex;
  }

  /** Index into the commit's operations of the first write to the document. */
  get operationIndex(): number {
    return this.#operationIndex;
  }
}

/** Current head seq of one doc instance (0 when never written). */
export const selectDocHead = (
  engine: Engine,
  options: { branch?: BranchName; id: EntityId; scopeKey: string },
): number => {
  const row = engine.prepare(`
SELECT seq FROM head
WHERE branch = :branch AND id = :id AND scope_key = :scope_key
`).get({
      branch: options.branch ?? DEFAULT_BRANCH,
      id: options.id,
      scope_key: options.scopeKey,
    }) as { seq: number } | undefined;
  return row?.seq ?? 0;
};

/**
 * The value paths written to one doc instance by revisions after
 * `sinceSeq` — the field-level merge input for the wave commit step's
 * rebase of non-re-derivable writes (serving-loop.md §3d). A `set` or
 * `delete` revision reports the root path (it rewrites the whole doc);
 * a `patch` revision reports its patches' pointer paths.
 */
export const selectWritePathsSince = (
  engine: Engine,
  options: {
    branch?: BranchName;
    id: EntityId;
    scopeKey: string;
    sinceSeq: number;
  },
): Array<readonly string[]> => {
  const rows = engine.prepare(`
SELECT op, data FROM revision
WHERE branch = :branch AND id = :id AND scope_key = :scope_key
  AND seq > :since_seq
ORDER BY seq, op_index
`).all({
      branch: options.branch ?? DEFAULT_BRANCH,
      id: options.id,
      scope_key: options.scopeKey,
      since_seq: options.sinceSeq,
    }) as Array<{ op: string; data: ValueCell }>;
  const paths: Array<readonly string[]> = [];
  for (const row of rows) {
    if (row.op === "patch" && row.data !== null) {
      const patches = decodeStoredPatchList(engine, row.data);
      for (const patch of patches) {
        paths.push(parsePointer(patch.path));
      }
    } else {
      paths.push([]);
    }
  }
  return paths;
};

/**
 * Where a session's write overwrote a document: a value path, standing for
 * the value there and everything beneath it, or `{ array, fromIndex,
 * toIndex }`, standing for the elements of the array at `array` from index
 * `fromIndex` up to `toIndex`, or every one from `fromIndex` on where
 * `toIndex` is absent, and everything beneath them.
 */
export type SessionOverwrite =
  | readonly string[]
  | {
    readonly array: readonly string[];
    readonly fromIndex: number;
    readonly toIndex?: number;
  };

/**
 * Where one session's authored commits overwrote one doc instance after
 * `sinceSeq`, the session being `sessionId` opened by `principal`. This is
 * the input to the wave commit step's supersession of an event consequence
 * by a later write of the session that fired the event (serving-loop.md
 * §3d). Only writes that replace what sits at their path count: a `set` or
 * `delete` revision reports the root path, and a `patch` revision reports
 * the paths of its `replace`, `add` and `remove` patches and both paths of a
 * `move`. The marked splices a revision makes to one array (`PatchOp`'s
 * `pinned`) report, as ranges (`SessionOverwrite`), the indices both before
 * and after it whose value differs, from the first splice's index on: the
 * indices the per-index form of the same change replaces
 * (`overwrittenArrayElements()`). An element a splice only appends past the
 * old end, and one it only drops off the new end, is overwritten by nothing.
 * An unmarked splice, such as the tail splice of the per-index form, merges
 * into existing content, as an append or an increment does: it overwrites
 * nothing and is left out.
 */
export const selectSessionOverwritePathsSince = (
  engine: Engine,
  options: {
    branch?: BranchName;
    id: EntityId;
    scopeKey: string;
    sinceSeq: number;
    principal: string;
    sessionId: SessionId;
  },
): Array<SessionOverwrite> => {
  const branch = options.branch ?? DEFAULT_BRANCH;
  const rows = engine.prepare(`
SELECT r.seq, r.op_index, r.op, r.data FROM revision r
JOIN "commit" c ON c.seq = r.commit_seq
WHERE r.branch = :branch AND r.id = :id AND r.scope_key = :scope_key
  AND r.seq > :since_seq
  AND c.class = 'authored' AND c.session_id = :session_id
ORDER BY r.seq, r.op_index
`).all({
      branch,
      id: options.id,
      scope_key: options.scopeKey,
      since_seq: options.sinceSeq,
      session_id: resolveCommitSessionKey(options.sessionId, options.principal),
    }) as Array<
      { seq: number; op_index: number; op: string; data: ValueCell }
    >;
  const paths: Array<SessionOverwrite> = [];
  for (const row of rows) {
    if (row.op === "patch" && row.data !== null) {
      const patches = decodeStoredPatchList(engine, row.data);
      const splicedArrays = new Map<string, SplicedArray>();
      for (const patch of patches) {
        if (
          patch.op === "replace" || patch.op === "add" || patch.op === "remove"
        ) {
          paths.push(parsePointer(patch.path));
        } else if (patch.op === "move") {
          paths.push(parsePointer(patch.from));
          paths.push(parsePointer(patch.path));
        } else if (patch.op === "splice" && patch.pinned === true) {
          const spliced = splicedArrays.get(patch.path) ??
            { fromIndex: Infinity, shrinkBound: 0 };
          // As the store applied it (`spliceAll()`): `Array.prototype.splice`
          // takes the index and the count as whole numbers, truncating any
          // fraction and reading `NaN` as 0, in a row an older server stored
          // before such commits were refused.
          spliced.fromIndex = Math.min(
            spliced.fromIndex,
            Math.trunc(patch.index) || 0,
          );
          spliced.shrinkBound += (Math.trunc(patch.remove) || 0) -
            patch.add.length;
          splicedArrays.set(patch.path, spliced);
        }
      }
      if (splicedArrays.size === 0) continue;
      const documents = revisionDocuments(engine, {
        branch,
        id: options.id,
        scopeKey: options.scopeKey,
        seq: row.seq,
        opIndex: row.op_index,
      });
      for (const [pointer, spliced] of splicedArrays) {
        for (
          const overwrite of overwrittenArrayElements(
            parsePointer(pointer),
            spliced,
            documents,
          )
        ) {
          paths.push(overwrite);
        }
      }
    } else if (row.op === "set" || row.op === "delete") {
      paths.push([]);
    }
  }
  return paths;
};

/**
 * The documents one revision row's overwrites are worked out from, each read
 * at most once, on first use, and shared by every array the row splices: the
 * document as the row left it, and as it stood before the row.
 */
type RevisionDocuments = {
  after(): EntityDocument | null;
  before(): EntityDocument | null;
};

/**
 * Helper for {@link selectSessionOverwritePathsSince}, which returns the
 * {@link RevisionDocuments} of the revision row `revision`.
 */
const revisionDocuments = (
  engine: Engine,
  revision: {
    branch: BranchName;
    id: EntityId;
    scopeKey: string;
    seq: number;
    opIndex: number;
  },
): RevisionDocuments => {
  let after: { document: EntityDocument | null } | undefined;
  let before: { document: EntityDocument | null } | undefined;
  return {
    after: () =>
      (after ??= { document: readRevision(engine, revision) }).document,
    before: () =>
      (before ??= { document: previousRevisionDocument(engine, revision) })
        .document,
  };
};

/**
 * What one revision's splices of one array say of it: the lowest index they
 * splice at, and the most the array's length before the revision can exceed
 * its length after, which is what they can remove less what they add.
 */
type SplicedArray = { fromIndex: number; shrinkBound: number };

/**
 * Helper for {@link selectSessionOverwritePathsSince}, which returns the
 * elements of the array at `array` that one revision's splices of it,
 * `spliced`, overwrote: as ranges, the indices from the first splice's index
 * up to the shorter of the array's lengths before and after the revision
 * whose value differs between the two. That is what the per-index form of the
 * same change writes: a `replace` at each index whose value it changed, and a
 * splice at the tail for the length. An index below the first splice's is
 * one no splice reaches. A first splice at or past the array's prior length,
 * as a tail append's is, changes no index both sides hold, and the earlier
 * document is not read.
 *
 * That is exact because the splices are marked: the store admitted them only
 * under a read that pins the array, so they landed on the array they were
 * diffed from, and alone on their array in the commit, so nothing else in it
 * changed the array from their first index on (`refuseUnfoundedMarkedSplices()`).
 */
const overwrittenArrayElements = (
  array: readonly string[],
  spliced: SplicedArray,
  documents: RevisionDocuments,
): SessionOverwrite[] => {
  const after = arrayAtPath(documents.after(), array) ?? [];
  if (spliced.fromIndex >= after.length + spliced.shrinkBound) return [];
  const before = arrayAtPath(documents.before(), array) ?? [];

  const overwritten: SessionOverwrite[] = [];
  const bound = Math.min(before.length, after.length);
  for (let index = spliced.fromIndex; index < bound; index += 1) {
    if (valueEqual(before[index]!, after[index]!)) continue;
    const start = index;
    while (index < bound && !valueEqual(before[index]!, after[index]!)) {
      index += 1;
    }
    overwritten.push({ array, fromIndex: start, toIndex: index });
  }
  return overwritten;
};

/**
 * Throws a {@link ProtocolError} where `patches`, one patch operation's on the
 * document `id`, hold a splice whose index or count of removals is not a
 * whole number at or above zero. The store would apply one with the number
 * truncated (`spliceAll()`), so the index its patch names would not be the
 * one it changed.
 */
const refuseFractionalSplices = (
  id: string,
  patches: readonly PatchOp[],
): void => {
  for (const patch of patches) {
    if (patch.op !== "splice") continue;
    if (
      Number.isInteger(patch.index) && patch.index >= 0 &&
      Number.isInteger(patch.remove) && patch.remove >= 0
    ) {
      continue;
    }
    throw new ProtocolError(
      `memory v2 commit splices ${patch.path} in document ${id} at index ` +
        `${patch.index}, removing ${patch.remove}: a splice's index and count ` +
        "must be whole numbers at or above zero",
    );
  }
};

/**
 * Throws a {@link ProtocolError} where a marked splice in `commit`
 * (`PatchOp`'s `pinned`) does not stand as its mark says, which is what lets
 * the indices it overwrote be read back exactly (`overwrittenArrayElements()`):
 *
 * - The commit must carry a recursive read of the array or of a path above
 *   it, on the branch the commit writes, so that the store refuses the
 *   commit where the array moved since the read, and the splice lands on the
 *   array it was diffed from. The read is confirmed, or pending and naming
 *   its confirmed basis (`PendingRead`'s `basisSeq`), from which the store
 *   checks it over the whole interval since.
 * - Its document instance must have no other operation in the commit, where
 *   a second one could change the array around it.
 * - Every splice of its array must be marked, and nothing else in its patch
 *   operation may touch the array at or past the lowest index the splices
 *   name, add, remove or move an element of the array, or touch the array
 *   itself or a value above it, save a splice of an array above it past the
 *   element the array is in. Nor may it add, remove or move an element of an
 *   array above the array at or before the element the array is in, which
 *   would move the array; whether a container above it is an array is read
 *   from the document as the store holds it.
 *
 * `principal` and `sessionId` are the identity the commit writes as, a
 * delegated commit's acting one, so each operation's instance resolves as
 * its write does.
 *
 * The runner sends nothing else: it marks only splices it diffed under such a
 * read, sends one operation per document, drops what a splice would cover,
 * sends no add, remove or move at an element, and diffs an array a mergeable
 * op reaches index by index. An unmarked splice is left to the rules every
 * patch meets.
 */
const refuseUnfoundedMarkedSplices = (
  engine: Engine,
  options: {
    commit: ClientCommit;
    branch: BranchName;
    principal?: string;
    sessionId: SessionId;
    scopeKeyByOpIndex: ReadonlyMap<number, string>;
  },
): void => {
  const { commit, branch, principal, sessionId, scopeKeyByOpIndex } = options;
  if (!carriesMarkedSplice(commit)) return;
  // The instance each operation writes, keyed as the write keys it
  // (`writeOperation()`): an annotated scope key, or the scope resolved for
  // the identity the commit writes as, which `principal` and `sessionId` are.
  const scopeKeyOf = (
    operation: { scope?: CellScope },
    opIndex: number,
  ): string =>
    scopeKeyByOpIndex.get(opIndex) ??
      resolveScopeKey(operation.scope, { principal, sessionId });
  const instanceOf = (
    operation: { id: string; scope?: CellScope },
    opIndex: number,
  ) => `${operation.id}\0${scopeKeyOf(operation, opIndex)}`;
  const operationsByInstance = new Map<string, number>();
  commit.operations.forEach((operation, opIndex) => {
    if (operation.op !== "sqlite") {
      const instance = instanceOf(operation, opIndex);
      operationsByInstance.set(
        instance,
        (operationsByInstance.get(instance) ?? 0) + 1,
      );
    }
  });
  // Only a read of the branch the commit writes pins what it writes, and a
  // pending read only where it names its confirmed basis (`basisSeq`): one
  // that does not is checked for staleness from its highest dependency's
  // resolution on, which misses a peer's write landing before that (INV-1's
  // CT-1910 deviation, docs/specs/memory-v2/09-invariants.md). The pointers
  // each document's recursive reads cover, keyed by document and scope.
  const pins = new Map<string, Set<string>>();
  for (
    const read of [
      ...commit.reads.confirmed,
      ...commit.reads.pending.filter((read) => read.basisSeq !== undefined),
    ]
  ) {
    if (
      read.nonRecursive === true ||
      (("branch" in read ? read.branch : undefined) ?? branch) !== branch
    ) {
      continue;
    }
    const key = `${read.id}\0${normalizeScope(read.scope)}`;
    const covered = pins.get(key) ?? new Set<string>();
    covered.add(encodePointer(read.path));
    pins.set(key, covered);
  }
  const structural = (patch: PatchOp): boolean =>
    patch.op === "add" || patch.op === "remove" || patch.op === "move";

  commit.operations.forEach((operation, opIndex) => {
    if (operation.op !== "patch") return;
    const firstMarked = new Map<string, number>();
    for (const patch of operation.patches) {
      if (patch.op !== "splice" || patch.pinned !== true) continue;
      firstMarked.set(
        patch.path,
        Math.min(firstMarked.get(patch.path) ?? Infinity, patch.index),
      );
    }
    if (firstMarked.size === 0) return;
    const scope = normalizeScope(operation.scope);
    const refuse = (array: string, why: string): never => {
      throw new ProtocolError(
        `memory v2 commit marks a splice of ${array} in document ` +
          `${operation.id} ${why}: a marked splice must stand under a read ` +
          "that pins its array, alone on the array in its commit",
      );
    };
    let current: { document: EntityDocument | null | undefined } | undefined;
    const currentDocument = (): EntityDocument | null | undefined =>
      (current ??= {
        document: readStateForScopeKey(engine, {
          branch,
          id: operation.id,
          scope,
          scopeKey: scopeKeyOf(operation, opIndex),
        })?.document,
      }).document;

    // Every pointer the operation's patches name (a move names two), summed
    // up once, so that each marked array looks up only the paths from the
    // root down to it, one lookup per path:
    // - `at`, by the pointer itself: its first op other than a splice, whether
    //   any splice there is unmarked, and the lowest index a splice names;
    // - `beneath`, by each pointer above it: the ops themselves;
    // - `shifting`, by the pointer of its parent, for an add, remove or move
    //   at an element: the one at the lowest index.
    type Named = { patch: PatchOp; pointer: string; path: string[] };
    type At = { other?: Named; unmarked: boolean; lowestSplice: number };
    const at = new Map<string, At>();
    const beneath = new Map<string, Named[]>();
    const shifting = new Map<string, { lowest: number; named: Named }>();
    for (const patch of operation.patches) {
      const pointers = patch.op === "move"
        ? [patch.from, patch.path]
        : [patch.path];
      for (const pointer of pointers) {
        const path = parsePointer(pointer);
        const named = { patch, pointer, path };
        const key = encodePointer(path);
        const here = at.get(key) ??
          { unmarked: false, lowestSplice: Infinity };
        if (patch.op === "splice") {
          here.unmarked ||= patch.pinned !== true;
          here.lowestSplice = Math.min(here.lowestSplice, patch.index);
        } else {
          here.other ??= named;
        }
        at.set(key, here);
        for (let depth = 0; depth < path.length; depth++) {
          const above = encodePointer(path.slice(0, depth));
          const entries = beneath.get(above);
          if (entries === undefined) beneath.set(above, [named]);
          else entries.push(named);
        }
        const segment = path[path.length - 1];
        if (
          structural(patch) && segment !== undefined &&
          isArrayIndexPropertyName(segment)
        ) {
          const parent = encodePointer(path.slice(0, -1));
          const lowest = shifting.get(parent);
          if (lowest === undefined || Number(segment) < lowest.lowest) {
            shifting.set(parent, { lowest: Number(segment), named });
          }
        }
      }
    }
    const reads = pins.get(`${operation.id}\0${scope}`);
    // Whether the container at each pointer above a marked array is an array
    // in the document as the store holds it, read once per pointer.
    const arrays = new Map<string, boolean>();
    const isArrayAt = (pointer: string, path: readonly string[]): boolean => {
      let known = arrays.get(pointer);
      if (known === undefined) {
        known = arrayAtPath(currentDocument(), path) !== undefined;
        arrays.set(pointer, known);
      }
      return known;
    };

    for (const [array, first] of firstMarked) {
      if ((operationsByInstance.get(instanceOf(operation, opIndex)) ?? 0) > 1) {
        refuse(array, "beside another operation on the document");
      }
      const arrayPath = parsePointer(array);
      // The pointer of each path from the root down to the array, the array's
      // own last.
      const above = Array.from(
        { length: arrayPath.length + 1 },
        (_, depth) => encodePointer(arrayPath.slice(0, depth)),
      );
      if (!above.some((pointer) => reads?.has(pointer) === true)) {
        refuse(array, "without a recursive read of the array or above it");
      }
      for (let depth = 0; depth <= arrayPath.length; depth++) {
        const here = at.get(above[depth]);
        if (here === undefined) continue;
        // At the array or above it, nothing but splices: every one of the
        // array's own marked, and one of an array above it only past the
        // element the array is in.
        if (here.other !== undefined) {
          refuse(
            array,
            `beside a ${here.other.patch.op} at ${here.other.pointer}`,
          );
        }
        if (depth === arrayPath.length) {
          if (here.unmarked) refuse(array, "beside an unmarked one");
          continue;
        }
        const ours = arrayPath[depth]!;
        if (
          here.lowestSplice !== Infinity &&
          !(isArrayIndexPropertyName(ours) && here.lowestSplice > Number(ours))
        ) {
          refuse(array, `beside a splice at ${above[depth]}`);
        }
      }
      // Beneath the array: below the first index, and no element added,
      // removed or moved.
      for (const named of beneath.get(above[arrayPath.length]) ?? []) {
        const segment = named.path[arrayPath.length]!;
        if (
          !isArrayIndexPropertyName(segment) || Number(segment) >= first ||
          (named.path.length === arrayPath.length + 1 &&
            structural(named.patch))
        ) {
          refuse(array, `beside a ${named.patch.op} at ${named.pointer}`);
        }
      }
      // An element of an array above it, added, removed or moved at or
      // before the element the array is in, moves the array.
      for (let depth = 0; depth < arrayPath.length; depth++) {
        const shift = shifting.get(above[depth]);
        const ours = arrayPath[depth]!;
        if (
          shift !== undefined && isArrayIndexPropertyName(ours) &&
          shift.lowest <= Number(ours) &&
          isArrayAt(above[depth], arrayPath.slice(0, depth))
        ) {
          refuse(
            array,
            `beside a ${shift.named.patch.op} at ${shift.named.pointer} ` +
              "that moves it",
          );
        }
      }
    }
  });
};

/** The array at `path` of `document`, or `undefined` where there is none. */
const arrayAtPath = (
  document: EntityDocument | null | undefined,
  path: readonly string[],
): readonly FabricValue[] | undefined => {
  let node: unknown = document;
  for (const segment of path) {
    node = isObjectOrArray(node)
      ? (node as Record<string, unknown>)[segment]
      : undefined;
  }
  return Array.isArray(node) ? node : undefined;
};

/**
 * The document as it stood before the revision row of `revision`: as the
 * document's previous row on the branch left it, or, where the row is the
 * branch's first of the document, as the branch inherited it at its fork
 * point; `null` where there was none.
 */
const previousRevisionDocument = (
  engine: Engine,
  revision: {
    branch: BranchName;
    id: EntityId;
    scopeKey: string;
    seq: number;
    opIndex: number;
  },
): EntityDocument | null => {
  const previous = engine.prepare(`
SELECT seq, op_index FROM revision
WHERE branch = :branch AND id = :id AND scope_key = :scope_key
  AND (seq < :seq OR (seq = :seq AND op_index < :op_index))
ORDER BY seq DESC, op_index DESC
LIMIT 1
`).get({
      branch: revision.branch,
      id: revision.id,
      scope_key: revision.scopeKey,
      seq: revision.seq,
      op_index: revision.opIndex,
    }) as { seq: number; op_index: number } | undefined;
  if (previous !== undefined) {
    return readRevision(engine, {
      branch: revision.branch,
      id: revision.id,
      scopeKey: revision.scopeKey,
      seq: previous.seq,
      opIndex: previous.op_index,
    });
  }
  // The branch's first row of the document: a read of the branch just
  // before it resolves the document the branch inherited at its fork point.
  return read(engine, {
    id: revision.id,
    branch: revision.branch,
    scopeKey: revision.scopeKey,
    seq: revision.seq - 1,
  });
};

/**
 * The SQL that keeps a revision row `r`, joined to its commit row `c`,
 * unless the commit is one of `:holder`'s own derived commits: the
 * exemption serving-loop.md §3d grants a serving tenure on the documents
 * it derives into and the reads its handlers record, which
 * {@link hasIntrusionSince} and {@link findStaleReadSeq} share. A client's
 * authored write is kept; so is another holder's derived write, and a
 * system commit. The tenure's own derived commits are dropped, which is
 * what separates a document another writer moved under a run from one the
 * tenure itself advanced while that run was in flight.
 *
 * `:holder` NULL (a wave driven outside a lease) keeps every write:
 * nothing identifies a commit as this tenure's. So does a derived row
 * carrying no holder, which the class is not supposed to produce. Both are
 * the exemption failing CLOSED, and the predicate says so in SQL rather
 * than leaning on three-valued logic to arrive there: `=` against a NULL
 * yields UNKNOWN, and a `NOT (...)` over UNKNOWN drops the row — exempting
 * exactly the writes these two cases must not exempt.
 */
const NOT_HOLDERS_OWN_DERIVED_COMMIT_SQL =
  "NOT (:holder IS NOT NULL AND c.class = 'derived' AND c.holder IS :holder)";

/**
 * Whether a commit after `sinceSeq` wrote this document instance that
 * `holder`'s own derived commits do not account for — serving-loop.md
 * §3d's INTRUSION on a document a serving tenure derives into, under the
 * exemption {@link NOT_HOLDERS_OWN_DERIVED_COMMIT_SQL} states.
 */
export const hasIntrusionSince = (
  engine: Engine,
  options: {
    branch?: BranchName;
    id: EntityId;
    scopeKey: string;
    sinceSeq: number;
    holder?: string;
  },
): boolean =>
  engine.prepare(`
SELECT 1 FROM revision r JOIN "commit" c ON c.seq = r.commit_seq
WHERE r.branch = :branch AND r.id = :id AND r.scope_key = :scope_key
  AND r.seq > :since_seq
  AND ${NOT_HOLDERS_OWN_DERIVED_COMMIT_SQL}
LIMIT 1
`).get({
      branch: options.branch ?? DEFAULT_BRANCH,
      id: options.id,
      scope_key: options.scopeKey,
      since_seq: options.sinceSeq,
      holder: options.holder ?? null,
    }) !== undefined;

/** The revisions a handler read must check, newest first. */
const handlerRevisions = (
  engine: Engine,
  options: {
    id: EntityId;
    scopeKey: string;
    afterSeq: number;
    throughSeq?: number;
    branch?: BranchName;
    holder?: string;
  },
) =>
  engine.prepare(`
SELECT r.seq, r.op, r.data
FROM revision r JOIN "commit" c ON c.seq = r.commit_seq
WHERE r.branch = :branch AND r.id = :id AND r.scope_key = :scope_key
  AND r.seq > :after_seq AND r.seq <= :through_seq
  AND ${NOT_HOLDERS_OWN_DERIVED_COMMIT_SQL}
ORDER BY r.seq DESC, r.op_index DESC
`).all({
      branch: options.branch ?? DEFAULT_BRANCH,
      id: options.id,
      scope_key: options.scopeKey,
      after_seq: options.afterSeq,
      through_seq: options.throughSeq ?? Number.MAX_SAFE_INTEGER,
      holder: options.holder ?? null,
    }) as Array<{ seq: number; op: string; data: ValueCell }>;

/**
 * Returns the `seq` of the newest write after `afterSeq` that a read at `path`
 * of this document instance conflicts with, or `null` when none does: the
 * check a wave commit holds a served handler's recorded reads to
 * (serving-loop.md §3d). A write other than a `patch` conflicts whatever the
 * read's path, as it does for a client commit's reads; a `patch` conflicts
 * when `patchOverlapsRead()`, or `patchOverlapsNonRecursiveRead()` for a
 * shallow read, matches one of its patches that `commutes` does not except.
 * A write by `holder`'s own derived commits is no conflict, under the
 * exemption {@link NOT_HOLDERS_OWN_DERIVED_COMMIT_SQL} states, so an absent
 * `holder` exempts nothing.
 */
export const findStaleReadSeq = (
  engine: Engine,
  options: {
    branch?: BranchName;
    id: EntityId;
    scopeKey: string;
    afterSeq: number;
    path: readonly string[];
    nonRecursive?: boolean;
    holder?: string;

    /** A patch the read is held not to conflict with. */
    commutes?: (patch: PatchOp) => boolean;
  },
): number | null => {
  const rows = handlerRevisions(engine, options);
  for (const row of rows) {
    if (row.op !== "patch") return row.seq;
    const patches = decodeStoredPatchList(engine, row.data).filter((patch) =>
      options.commutes?.(patch) !== true
    );
    const overlaps = options.nonRecursive === true
      ? patchOverlapsNonRecursiveRead(patches, options.path)
      : patchOverlapsRead(patches, options.path);
    if (overlaps) return row.seq;
  }
  return null;
};

/**
 * Whether `patch` is a tail append to a stream sidecar's entries: an `append`
 * or `add-unique` at `/value/entries`, which creates only new indices.
 */
export const isStreamTailAppend = (patch: PatchOp): boolean => {
  if (patch.op !== "append" && patch.op !== "add-unique") return false;
  const path = parsePointer(patch.path);
  return path.length === 2 && path[0] === "value" && path[1] === "entries";
};

/**
 * One recorded read of a served handler run, held to the store at a wave
 * commit (serving-loop.md §3d).
 */
export type WaveHandlerRead = {
  id: EntityId;
  scopeKey: string;
  path: readonly string[];
  seq: number;
  nonRecursive?: boolean;
};

/**
 * Helper for `findHandlerStaleReadSeq()`, which returns the entry index a
 * read of a stream sidecar names — a path at or below `/value/entries/<i>`
 * on a sidecar document — or `undefined` for any other read.
 */
const streamEntryIndexOf = (read: WaveHandlerRead): number | undefined => {
  if (!String(read.id).startsWith(STREAM_ENTRIES_DOC_PREFIX)) return undefined;
  if (
    read.path.length <= 2 || read.path[0] !== "value" ||
    read.path[1] !== "entries"
  ) {
    return undefined;
  }
  const index = Number(read.path[2]);
  return Number.isInteger(index) && index >= 0 &&
      String(index) === read.path[2]
    ? index
    : undefined;
};

/**
 * Helper for `findHandlerStaleReadSeq()`, which returns whether the sidecar
 * `read` names held an entry at `index` as of the read's seq.
 */
const sidecarHeldEntryAt = (
  engine: Engine,
  read: WaveHandlerRead,
  index: number,
  branch: BranchName | undefined,
): boolean => {
  const value = readState(engine, {
    id: read.id,
    scopeKey: read.scopeKey,
    seq: read.seq,
    ...(branch === undefined ? {} : { branch }),
  })?.document?.value;
  return isObjectOrArray(value) && Array.isArray(value.entries) &&
    index < value.entries.length;
};

/**
 * Checks a pass of handler reads against a fixed store view. A document's
 * reads share its head and the revisions after their basis. Kept entries
 * and reads of absent stream entries differ only on tail appends, which
 * are indexed apart. The next pass, including the one inside the wave
 * transaction, opens its own view.
 */
export const createHandlerReadCheck = (
  engine: Engine,
  holder?: string,
  branch?: BranchName,
  heads?: Map<string, number>,
): (read: WaveHandlerRead) => number | null => {
  const cachedHeads = heads ?? new Map<string, number>();
  const scans = new Map<string, {
    basis: number;
    index: TouchedPathIndex;
    tails: TouchedPathIndex;
    whole: number;
    rows: ReturnType<typeof handlerRevisions>;
  }>();
  return (read) => {
    const key = JSON.stringify([read.id, read.scopeKey]);
    // A caller-supplied map uses the document and scope separated by a space.
    const headKey = heads === undefined ? key : `${read.id} ${read.scopeKey}`;
    let head = cachedHeads.get(headKey);
    if (head === undefined) {
      head = selectDocHead(engine, {
        branch,
        id: read.id,
        scopeKey: read.scopeKey,
      });
      cachedHeads.set(headKey, head);
    }
    if (head <= read.seq) return null;
    let scan = scans.get(key);
    if (scan === undefined) {
      scan = {
        basis: head,
        index: new TouchedPathIndex(),
        tails: new TouchedPathIndex(),
        whole: -1,
        rows: [],
      };
      scans.set(key, scan);
    }
    const shallow = read.nonRecursive === true;
    let exemptsTail: boolean | undefined;
    for (;;) {
      let newest = Math.max(
        scan.whole,
        scan.index.newestMatching(read.path, shallow) ?? -1,
      );
      const tail = scan.tails.newestMatching(read.path, shallow);
      if (tail !== undefined && tail > newest && tail > read.seq) {
        if (exemptsTail === undefined) {
          const entry = streamEntryIndexOf(read);
          exemptsTail = entry !== undefined &&
            sidecarHeldEntryAt(engine, read, entry, branch);
        }
        if (!exemptsTail) newest = tail;
      }
      if (newest > read.seq) return newest;
      // Rows are consumed newest first. An earlier basis opens only the
      // unscanned interval once the current interval has been exhausted.
      if (scan.rows.length === 0 && read.seq < scan.basis && scan.whole < 0) {
        scan.rows = handlerRevisions(engine, {
          branch,
          holder,
          id: read.id,
          scopeKey: read.scopeKey,
          afterSeq: read.seq,
          throughSeq: scan.basis,
        }).reverse();
        scan.basis = read.seq;
      }
      const row = scan.rows.at(-1);
      if (row === undefined || row.seq <= read.seq) return null;
      scan.rows.pop();
      if (row.op !== "patch") {
        scan.whole = row.seq;
        scan.rows = [];
        continue;
      }
      for (const patch of decodeStoredPatchList(engine, row.data)) {
        const index = isStreamTailAppend(patch) ? scan.tails : scan.index;
        const changesKeys = patchOpChangesParentKeySet(patch);
        for (const path of touchedPointerPaths(patch)) {
          index.add(path, row.seq, changesKeys);
        }
      }
    }
  };
};

/** Returns the newest revision that stales one handler read. */
export const findHandlerStaleReadSeq = (
  engine: Engine,
  read: WaveHandlerRead,
  holder: string | undefined,
  branch?: BranchName,
  heads?: Map<string, number>,
): number | null => createHandlerReadCheck(engine, holder, branch, heads)(read);

/**
 * One admitted commit as the serving loop's subscription sees it
 * (serving-loop.md §1 plane (d), §3): class + holder for the self-echo
 * skip, and the written doc INSTANCES for dirtiness marking. Assembled
 * from the commit row and its revision rows — ids and scope keys only,
 * never payloads (values travel on the ordinary session-sync path).
 */
export type CommitFeedRecord = {
  seq: number;
  branch: BranchName;
  class: CommitClass;
  holder: string | null;
  sessionId: string;
  writes: Array<{ id: EntityId; scopeKey: string }>;
};

// Per-engine memo of `commit.seq -> commit.class`. A commit's class is
// immutable once admitted, so an entry never invalidates; bounded — on
// overflow the memo clears and repopulates from live lookups.
export const COMMIT_CLASS_MEMO_MAX_ENTRIES = 65_536;
const commitClassMemos = new WeakMap<Engine, Map<number, CommitClass>>();

/**
 * The class of the commit at `seq` (`commit.seq` is unique across the
 * whole store — one seq names exactly one commit, on whatever branch),
 * or undefined when no such commit exists (a seq-0 "absent doc" marker,
 * or a store older than the seq). The snapshot read that annotates
 * session frames with the covering commit's class (speculation.md §4's
 * arrival-witness predicate, RULED 2026-08-22) resolves through this:
 * every revision's `seq` IS its producing commit's seq, so the covering
 * class of a doc snapshot is the class of the commit at the snapshot's
 * seq. Deliberately no branch predicate: a snapshot can resolve to a
 * parent branch's revision, and commit seqs are global.
 */
export const commitClassOfSeq = (
  engine: Engine,
  seq: number,
): CommitClass | undefined => {
  if (seq <= 0) return undefined;
  let memo = commitClassMemos.get(engine);
  if (memo === undefined) {
    memo = new Map();
    commitClassMemos.set(engine, memo);
  }
  const cached = memo.get(seq);
  if (cached !== undefined) return cached;
  const row = engine.prepare(
    `SELECT class FROM "commit" WHERE seq = :seq`,
  ).get({ seq }) as { class: CommitClass } | undefined;
  if (row === undefined) return undefined;
  // "Immutable once admitted" holds for DURABLE rows only: inside a
  // transaction the same connection reads the staged, rollback-able
  // commit row, and a rolled-back seq is re-minted by the retry —
  // possibly under another class (the wave path is exactly that
  // re-mint). Same discipline as {@link cacheDocumentForRevision}'s
  // in-transaction backstop, and for the same reason it is the
  // connection state and not a caller marker: it holds for every
  // transaction-wrapped caller — `applyCommit` AND `applyWaveCommit`,
  // which opens its own transaction without staging — rather than for
  // the one that remembered to set a flag. The mid-transaction read is
  // still SERVED, just never memoized.
  if (!engine.database.inTransaction) {
    if (memo.size >= COMMIT_CLASS_MEMO_MAX_ENTRIES) memo.clear();
    memo.set(seq, row.class);
  }
  return row.class;
};

/**
 * The accepted-commit feed's catch-up read (protocol.md §3: "the
 * SpaceServer subscribes to the whole space's accepted-commit feed from a
 * seq"; serving-loop.md §6 step 2: "subscribe from the head the index scan
 * ran against; later commits arrive as ordinary input"). Returns commits
 * with seq > fromSeq in seq order. Direct-engine read on the co-hosted
 * plane — never wire, never pushed to clients.
 */
export const selectCommitsSince = (
  engine: Engine,
  options: { fromSeq: number; branch?: BranchName; limit?: number },
): CommitFeedRecord[] => {
  const branch = options.branch ?? DEFAULT_BRANCH;
  const commits = engine.prepare(`
SELECT seq, branch, class, holder, session_id
FROM "commit"
WHERE seq > :from_seq AND branch = :branch
ORDER BY seq
LIMIT :limit
`).all({
      from_seq: options.fromSeq,
      branch,
      limit: options.limit ?? Number.MAX_SAFE_INTEGER,
    }) as Array<{
      seq: number;
      branch: string;
      class: CommitClass;
      holder: string | null;
      session_id: string;
    }>;
  const writesFor = engine.prepare(`
SELECT DISTINCT id, scope_key FROM revision
WHERE commit_seq = :commit_seq
`);
  return commits.map((row) => ({
    seq: row.seq,
    branch: row.branch,
    class: row.class,
    holder: row.holder,
    sessionId: row.session_id,
    writes: (writesFor.all({ commit_seq: row.seq }) as Array<
      { id: string; scope_key: string }
    >).map((write) => ({ id: write.id, scopeKey: write.scope_key })),
  }));
};

/** One basis-row overwrite unit of a wave commit (serving-loop.md §3b):
 * `seq: null` marks an in-wave read, filled with the wave's own commit
 * seq at write time. */
export type WaveBasisInstance = {
  action: string;
  actionScopeKey: string;
  rows: ReadonlyArray<{
    entitySpace: string;
    entity: string;
    entityScopeKey: string;
    seq: number | null;
  }>;
};

/**
 * The wave commit's store transaction (server-execution v2 stage D,
 * serving-loop.md §3b–§3d): per-doc CAS re-verification against the
 * wave's basis, the commit apply (admission included — the derived-class
 * lease check, annotation keying, consequenceOf carriage), and the basis-
 * index overwrites, all in ONE engine transaction. This is what makes the
 * accumulator's sink contract implementable: between the wave's own head
 * query and this call the engine may admit concurrent commits, and the
 * re-verification here — inside the transaction — is the load-bearing
 * concurrency check (§3d forbids blind derived writes). On conflict it
 * throws {@link WaveCommitConflictError} naming the moved docs, or
 * {@link WaveStaleReadError} naming the served handler reads
 * `waveBasis.handlerReads` carries that a commit staled, and nothing is
 * applied.
 */
export const applyWaveCommit = (
  engine: Engine,
  options: ApplyCommitOptions & {
    /**
     * The fixed transaction identity whose instances a direct derived commit
     * read or guarded. Addressing only: admission and acting annotations keep
     * the serving envelope. Scoped writes must address these same instances.
     * Retries of one commit retain this identity, as they retain annotations.
     */
    dependencyScopeIdentity?: ScopeKeyIdentity;
    waveBasis: {
      /** The wave's input snapshot seq (per-doc CAS basis). */
      basisSeq: number;

      /** Per doc-instance key (`${id} ${scopeKey}`): the head the wave's
       * rebase decision observed. Re-verification requires these docs to
       * sit at EXACTLY that head — §3d's re-CAS against the new head; a
       * further move invalidates the field-level merge. */
      rebasedHeads: ReadonlyArray<{ doc: string; head: number }>;

      /** Per contribution: the recorded reads of a served handler run the
       * batch commits, each held to the store's head at its path inside
       * this transaction (§3d), so that a commit admitted after the wave's
       * own check cannot land a write computed from what it replaced. */
      handlerReads?: ReadonlyArray<{
        contribution: number;
        reads: ReadonlyArray<WaveHandlerRead>;
      }>;
    };
    basisInstances?: readonly WaveBasisInstance[];

    /** The wave's outbound cross-space appends (serving-loop.md §5,
     * FP1): durable rows written INSIDE this very transaction — the
     * basis-row carriage pattern. Deleted later, on delivery-ack, by
     * the serving loop's outbox (execution-outbox.ts). */
    outboxAppends?: readonly OutboxAppendRow[];
  },
): AppliedCommit => {
  const applyUnderTransaction = engine.database.transaction(
    (txEngine: Engine, txOptions: typeof options) => {
      const {
        waveBasis,
        basisInstances,
        outboxAppends,
        dependencyScopeIdentity,
        ...restOptions
      } = txOptions;
      if (dependencyScopeIdentity !== undefined) {
        if (restOptions.commitClass !== "derived") {
          throw new ProtocolError(
            "dependency scope identity requires a derived commit",
          );
        }
        if (restOptions.commit.reads.pending.length > 0) {
          throw new ProtocolError(
            "dependency scope identity cannot resolve pending reads",
          );
        }
      }
      // Basis rows are ADDRESSING (recovery's re-mark scan matches
      // storage rows against these instance values), so their keys meet
      // the same admission bar as annotated scope keys: a non-canonical
      // key would store rows no canonical key ever matches — a silent
      // liveness hole rather than a loud one. Refused up front, before
      // any head query runs.
      for (const instance of basisInstances ?? []) {
        if (!isScopeKey(instance.actionScopeKey)) {
          throw new ProtocolError(
            `wave commit rejected: basis action instance key ` +
              `"${instance.actionScopeKey}" is not a canonical scope_key ` +
              "(key-vocabulary.md §3)",
          );
        }
        for (const row of instance.rows) {
          if (!isScopeKey(row.entityScopeKey)) {
            throw new ProtocolError(
              `wave commit rejected: basis row entity instance key ` +
                `"${row.entityScopeKey}" is not a canonical scope_key ` +
                "(key-vocabulary.md §3)",
            );
          }
        }
      }
      // An appends-only wave commits with zero operations: the durable
      // rows ride this transaction (FP1), so the emptiness guard below
      // must not refuse it.
      const applyOptions = {
        ...restOptions,
        ...(outboxAppends !== undefined && outboxAppends.length > 0
          ? { allowEmptyOperations: true }
          : {}),
      };
      const rebasedHeads = new Map(
        waveBasis.rebasedHeads.map(({ doc, head }) => [doc, head]),
      );
      const scopeKeyByOp = new Map<number, string>();
      for (const annotation of applyOptions.annotations ?? []) {
        if (annotation.scopeKey !== undefined) {
          scopeKeyByOp.set(annotation.op, annotation.scopeKey);
        }
      }
      const conflicted = new Set<string>();
      const checked = new Set<string>();
      for (
        const [opIndex, operation] of applyOptions.commit.operations.entries()
      ) {
        if (operation.op === "sqlite") continue;
        // A space-declared op never takes an annotated key: the apply
        // below refuses such an annotation as a ProtocolError, and keying
        // this pre-check by the DECLARED scope keeps that refusal — not a
        // phantom, resolvable-looking conflict — the error the wave sees.
        const annotated = normalizeScope(operation.scope) === "space"
          ? undefined
          : scopeKeyByOp.get(opIndex);
        if (
          dependencyScopeIdentity !== undefined &&
          normalizeScope(operation.scope) !== "space" &&
          annotated !==
            resolveScopeKey(operation.scope, dependencyScopeIdentity)
        ) {
          throw new ProtocolError(
            "scoped write annotation does not match dependency scope identity",
          );
        }
        const scopeKey = annotated ??
          resolveScopeKey(operation.scope, {
            principal: applyOptions.principal,
            sessionId: applyOptions.sessionId,
          });
        const key = `${operation.id} ${scopeKey}`;
        if (checked.has(key)) continue;
        checked.add(key);
        const head = selectDocHead(txEngine, {
          branch: applyOptions.commit.branch,
          id: operation.id,
          scopeKey,
        });
        const rebasedAt = rebasedHeads.get(key);
        if (rebasedAt !== undefined) {
          // A rebased write: sound only against the exact head its
          // field-level merge was decided at.
          if (head !== rebasedAt) conflicted.add(key);
        } else if (head > waveBasis.basisSeq) {
          conflicted.add(key);
        }
      }
      if (conflicted.size > 0) {
        throw new WaveCommitConflictError([...conflicted]);
      }
      // A served handler's recorded reads, re-verified here as the written
      // docs are: the wave's own check ran before this transaction, and a
      // commit admitted since can have staled a read of a doc the batch
      // does not write (§3d).
      const staleReads: Array<
        { contribution: number; read: number; seq: number }
      > = [];
      const checkRead = createHandlerReadCheck(
        txEngine,
        applyOptions.holder,
        applyOptions.commit.branch,
      );
      for (const { contribution, reads } of waveBasis.handlerReads ?? []) {
        for (const [index, read] of reads.entries()) {
          const seq = checkRead(read);
          if (seq !== null) staleReads.push({ contribution, read: index, seq });
        }
      }
      if (staleReads.length > 0) {
        throw new WaveStaleReadError(staleReads);
      }
      // Preconditions pre-checked ONE BY ONE so a failure names its
      // index: the shared validator throws on the first failure without
      // saying which, and the wave commit step needs per-owner
      // resolution (WavePreconditionError above). The synthetic
      // single-precondition commit reuses the validator unchanged; the
      // apply below re-runs the full set inside this same transaction,
      // which — having passed here — cannot fail there.
      const failedPreconditions: number[] = [];
      let firstDetail = "";
      const sessionKey = resolveCommitSessionKey(
        applyOptions.sessionId,
        applyOptions.principal,
      );
      const branch = applyOptions.commit.branch ?? DEFAULT_BRANCH;
      for (
        const [index, precondition] of (
          applyOptions.commit.preconditions ?? []
        ).entries()
      ) {
        try {
          validateCommitPreconditions(
            txEngine,
            sessionKey,
            branch,
            {
              ...applyOptions.commit,
              preconditions: [precondition],
            },
            dependencyScopeIdentity ?? {
              principal: applyOptions.principal,
              sessionId: applyOptions.sessionId,
            },
          );
        } catch (error) {
          if (
            error instanceof PreconditionFailedError ||
            error instanceof EntityValueHashConflictError
          ) {
            failedPreconditions.push(index);
            if (firstDetail === "") {
              firstDetail = error.message;
            }
          } else {
            throw error;
          }
        }
      }
      if (failedPreconditions.length > 0) {
        throw new WavePreconditionError(failedPreconditions, firstDetail);
      }
      let applied: AppliedCommit;
      try {
        applied = applyCommitTransaction(
          txEngine,
          applyOptions,
          dependencyScopeIdentity,
        );
      } catch (error) {
        // A stale edit is a conflict on its document, so that the wave
        // requeues the contributions writing it rather than all of them.
        if (error instanceof StaleOperationBaselineError) {
          throw new WaveCommitConflictError([error.doc]);
        }
        throw error;
      }
      for (const instance of basisInstances ?? []) {
        replaceSchedulerBasisRows(txEngine, {
          branch,
          action: instance.action,
          actionScopeKey: instance.actionScopeKey,
          rows: instance.rows.map((row) => ({
            entitySpace: row.entitySpace,
            entity: row.entity,
            entityScopeKey: row.entityScopeKey,
            seq: row.seq ?? applied.seq,
          })),
        });
      }
      // FP1 (serving-loop.md §5): the wave's outbound append rows land
      // inside this same transaction — atomically with the wave commit,
      // so a crash either has both (rows re-sent, deduped at the
      // target's eventId horizon) or neither (the wave never happened).
      // Gated on a NEWLY INSERTED commit: an exact replay returns the
      // stored result without applying anything, and its original
      // application already carried these rows — re-inserting would
      // resurrect rows the drain may have delivered and retired,
      // producing duplicate durable delivery work (the target's
      // eventId horizon dedupes the duplicates, but each one costs a
      // delegated-append round trip and a dedupe pass).
      if (
        applied.replayed !== true &&
        outboxAppends !== undefined && outboxAppends.length > 0
      ) {
        insertExecutionOutboxRows(txEngine, {
          branch,
          createdSeq: applied.seq,
          rows: outboxAppends,
        });
      }
      return applied;
    },
  );
  const decision = decisionOf(options, true);
  let applied: AppliedCommit;
  stageStores(engine);
  try {
    applied = applyUnderTransaction.immediate(engine, options);
  } catch (error) {
    settleStores(engine, false);
    observeCommit(engine, { ...decision, accepted: false });
    throw error;
  }
  settleStores(engine, true);
  observeCommit(engine, decision);
  return applied;
};

/**
 * Opens a staging scope on the engine's value and commit stores around a
 * write transaction, so that what the transaction reads or writes by id is
 * cached only once it commits (value-store.ts, `stage`). Each call is
 * closed by one {@link settleStores}.
 */
export const stageStores = (engine: Engine): void => {
  engine.values.stage();
  engine.commits.stage();
  engine.shared.stage();
};

/** Closes the scope {@link stageStores} opened: publishes on commit, drops on rollback. */
export const settleStores = (engine: Engine, committed: boolean): void => {
  engine.shared.settle(committed);
  engine.commits.settle(committed);
  engine.values.settle(committed);
};

// Per-version record of stored schema documents whose content verified
// during commit-time closure validation, held as the interned schema, so a
// writer re-referencing the same closure pays map lookups, not re-hashes.
// Bounded; wholesale eviction on overflow.
const SCHEMA_DOC_CACHE_MAX_ENTRIES = 4096;
const schemaDocCaches = new WeakMap<
  Engine,
  Map<string, { seq: number; schema: JSONSchema }>
>();
const schemaDocCache = (
  engine: Engine,
): Map<string, { seq: number; schema: JSONSchema }> => {
  let cache = schemaDocCaches.get(engine);
  if (cache === undefined) {
    cache = new Map();
    schemaDocCaches.set(engine, cache);
  }
  return cache;
};

type OperationFieldRow = {
  epoch: number;
  codec: string;
  version: number;
  baseline_hash: string;
  materialized: string;
  active: number;
};

type OperationSubmissionRow = {
  epoch: number;
  submission_id: string;
  codec: string;
  base_version: number;
  submitted_payload: string;
  integrated_from: number;
  integrated_to: number;
  integrated_payload: string;
};

type IntegratedOperationRow = {
  version: number;
  op_id: string;
  submission_id: string;
  payload: string;
};

const encodedOperationPath = (path: readonly string[]): string =>
  encodePointer(path);

const operationFieldParams = (
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
  path: readonly string[],
) => ({ branch, id, scope_key: scopeKey, path: encodedOperationPath(path) });

const valueAtOperationPath = (
  document: EntityDocument | null,
  path: readonly string[],
): FabricValue => {
  let value: FabricValue = document?.value ?? null;
  for (const part of path) {
    if (Array.isArray(value)) {
      const index = Number(part);
      if (!Number.isInteger(index) || index < 0 || index >= value.length) {
        throw new ProtocolError(
          `operation field path is missing: ${path.join(".")}`,
        );
      }
      value = value[index];
    } else if (
      isObjectOrArray(value) &&
      Object.hasOwn(value, part)
    ) {
      value = (value as Record<string, FabricValue>)[part];
    } else {
      throw new ProtocolError(
        `operation field path is missing: ${path.join(".")}`,
      );
    }
  }
  return value;
};

const selectOperationField = (
  engine: Engine,
  params: ReturnType<typeof operationFieldParams>,
): OperationFieldRow | undefined =>
  engine.prepare(`
    SELECT epoch, codec, version, baseline_hash, materialized, active
    FROM op_field_epoch
    WHERE branch = :branch AND id = :id AND scope_key = :scope_key
      AND path = :path
  `).get(params) as OperationFieldRow | undefined;

const selectIntegratedOperations = (
  engine: Engine,
  params: ReturnType<typeof operationFieldParams> & {
    epoch: number;
    after_version: number;
  },
): IntegratedOperationRow[] =>
  engine.prepare(`
    SELECT version, op_id, submission_id, payload
    FROM op_integrated
    WHERE branch = :branch AND id = :id AND scope_key = :scope_key
      AND path = :path AND epoch = :epoch AND version > :after_version
    ORDER BY version
  `).all(params) as IntegratedOperationRow[];

const retainedOperationVersion = (
  engine: Engine,
  params: ReturnType<typeof operationFieldParams>,
  field: OperationFieldRow,
): number => {
  const row = engine.prepare(`
    SELECT MIN(version) AS version
    FROM op_integrated
    WHERE branch = :branch AND id = :id AND scope_key = :scope_key
      AND path = :path AND epoch = :epoch
  `).get({ ...params, epoch: field.epoch }) as { version: number | null };
  return row.version === null ? field.version : row.version - 1;
};

const decodedIntegratedOperations = (
  epoch: number,
  rows: readonly IntegratedOperationRow[],
): IntegratedOperation[] =>
  rows.map((row) => ({
    opId: row.op_id,
    cursor: { epoch, version: row.version },
    submissionId: row.submission_id,
    payload: decodeTrustedMemoryBoundary(row.payload),
  }));

const MAX_OPERATION_PAYLOAD_BYTES = 1_000_000;
const MAX_OPERATION_BATCH_UPDATES = 256;

const requireOperationCodec = (engine: Engine, id: string): OperationCodec => {
  try {
    return engine.operationCodecs.require(id);
  } catch {
    throw new UnsupportedOpCodecError(`unknown operation codec: ${id}`);
  }
};

/**
 * What the codec `codecId` returned for the anchors `prior`, checked before
 * the engine stores it: anchors, under the ids `prior` holds and no others.
 * The next edit to the field reads what is stored here, so a codec's mistake
 * is refused with the edit that exposed it. The type is what a codec
 * promises; the check is for one that breaks the promise, since what it
 * returns is stored and every later edit of the field reads it.
 *
 * @throws OpCodecError when `mapped` is anything else.
 */
const mappedAnchors = (
  codecId: string,
  prior: FieldAnchors,
  mapped: FieldAnchors,
): FieldAnchors => {
  const parsed = parseFieldAnchors(mapped);
  if ("fault" in parsed) {
    throw new OpCodecError(
      `operation codec ${codecId} did not map the field's anchors to anchors: the result ${parsed.fault}`,
    );
  }
  const { anchors } = parsed;
  const ids = Object.keys(prior);
  if (
    ids.length !== Object.keys(anchors).length ||
    ids.some((id) => !Object.hasOwn(anchors, id))
  ) {
    throw new OpCodecError(
      `operation codec ${codecId} mapped the field's anchors to other ids`,
    );
  }
  return anchors;
};

/**
 * The anchors of `field` that an edit maps and a snapshot carries: what its
 * anchors document holds now. A stored document that does not hold anchors
 * counts as holding none, and is left as it is. Every write the engine admits
 * leaves a document that passes ({@link assertAnchorsDocument},
 * {@link mappedAnchors}), so one that fails was not written through this
 * engine's checks, and refusing here would refuse every later edit and query
 * of the field over a document that a write of valid anchors can still
 * replace.
 */
const readFieldAnchors = (
  engine: Engine,
  options: {
    branch: BranchName;
    field: OperationFieldAddress;
    scopeKey: string;
  },
): FieldAnchors => {
  const document = readAnchorsDocument(engine, options);
  if (document === null || document.value === undefined) return {};
  const parsed = parseFieldAnchors(document.value);
  return "fault" in parsed ? {} : parsed.anchors;
};

/** The anchors document of `field` as the store holds it, or `null`. */
const readAnchorsDocument = (
  engine: Engine,
  options: {
    branch: BranchName;
    field: OperationFieldAddress;
    scopeKey: string;
  },
): EntityDocument | null =>
  readStateForScopeKey(engine, {
    branch: options.branch,
    id: operationAnchorsDocId(options.field),
    scope: normalizeScope(options.field.scope),
    scopeKey: options.scopeKey,
  })?.document ?? null;

/**
 * The scope instances of a document broader than the instance `scopeKey`
 * names (`broaderCellScopes()`), as scope keys, nearest first.
 */
const broaderScopeKeys = (scopeKey: string): ScopeKey[] => {
  // A session key that names no principal has no user instance to resolve,
  // which `resolveScopeKey()` refuses.
  const identity = identityOfScopeKey(scopeKey) ?? {};
  return broaderCellScopes(scopeOfScopeKey(scopeKey)).map((scope) =>
    resolveScopeKey(scope, identity)
  );
};

/**
 * Helper for {@link fieldConfidentiality} and {@link fieldIntegrity}, which
 * returns the stored CFC envelope of the instance of the document `id` that
 * `scopeKey` names, or `undefined` where that instance stores none.
 */
const storedEnvelopeOf = (
  engine: Engine,
  options: { branch: BranchName; id: EntityId; scopeKey: string },
): FabricValue | undefined =>
  readStateForScopeKey(engine, options)?.document?.cfc;

/**
 * The confidentiality the anchors of `field` take on when an edit to the
 * field integrates (§7.7.4): what a reader of the field answers to over the
 * field's path, from the CFC envelope of the field's own scope instance of
 * its document and of each broader one.
 *
 * @throws AnchorsLabelError for an envelope the engine cannot read.
 */
const fieldConfidentiality = (
  engine: Engine,
  options: {
    branch: BranchName;
    field: OperationFieldAddress;
    scopeKey: string;
  },
): FabricValue[] => {
  const { branch, field, scopeKey } = options;
  return confidentialityOver(
    storedEnvelopeOf(engine, { branch, id: field.id, scopeKey }),
    broaderScopeKeys(scopeKey).map((key) =>
      storedEnvelopeOf(engine, { branch, id: field.id, scopeKey: key })
    ),
    field.path,
    `the document ${field.id}`,
    labelDocumentOf(engine, branch),
  );
};

/**
 * The integrity a read of the field `field` carries, from the stored CFC
 * envelope of the field's own scope instance of its document, and of no
 * broader one.
 *
 * @throws AnchorsLabelError for an envelope the engine cannot read.
 */
const fieldIntegrity = (
  engine: Engine,
  options: {
    branch: BranchName;
    field: OperationFieldAddress;
    scopeKey: string;
  },
): FabricValue[] => {
  const { branch, field, scopeKey } = options;
  return integrityOver(
    storedEnvelopeOf(engine, { branch, id: field.id, scopeKey }),
    field.path,
    `the document ${field.id}`,
    labelDocumentOf(engine, branch),
  );
};

/**
 * Reads the value of the label document stored under a hash, in `branch`,
 * or `undefined` where the store holds none. A label document is
 * content-addressed and lives at space scope.
 */
const labelDocumentOf =
  (engine: Engine, branch: BranchName) =>
  (hash: string): FabricValue | undefined =>
    readStateForScopeKey(engine, {
      branch,
      id: `cid:${hash}`,
      scopeKey: DEFAULT_SCOPE_KEY,
    })?.document?.value;

const operationValueByteLength = (value: FabricValue): number =>
  new TextEncoder().encode(encodeMemoryBoundary(value)).byteLength;

function validateOperationPath(path: unknown): asserts path is ValuePath {
  if (
    !Array.isArray(path) || path.length > 256 ||
    path.some((part) => typeof part !== "string" || part.length > 1024)
  ) {
    throw new ProtocolError("operation field path is malformed or too large");
  }
}

const validateCursor = (cursor: unknown): cursor is OpCursor =>
  isObjectOrArray(cursor) &&
  Number.isSafeInteger((cursor as { epoch?: unknown }).epoch) &&
  (cursor as { epoch: number }).epoch > 0 &&
  Number.isSafeInteger((cursor as { version?: unknown }).version) &&
  (cursor as { version: number }).version >= 0;

const validateApplyOperation = (operation: BasedApplyOpOperation): void => {
  validateOperationPath(operation.path);
  if (
    typeof operation.id !== "string" || operation.id.length === 0 ||
    typeof operation.codec !== "string" ||
    !/@[1-9][0-9]*$/.test(operation.codec) ||
    typeof operation.submissionId !== "string" ||
    operation.submissionId.length === 0 || operation.submissionId.length > 256
  ) {
    throw new ProtocolError("apply-op identity fields are malformed");
  }
  if (operation.base !== null && !validateCursor(operation.base)) {
    throw new OpCursorMismatchError("apply-op cursor is malformed");
  }
  if (
    operation.base === null
      ? typeof operation.baselineHash !== "string" ||
        operation.baselineHash.length === 0
      : operation.baselineHash !== undefined
  ) {
    throw new OpFieldBaselineMismatchError(
      "baselineHash is required exactly when apply-op base is null",
    );
  }
  if (
    operationValueByteLength(operation.payload) > MAX_OPERATION_PAYLOAD_BYTES
  ) {
    throw new OpCodecError("operation payload exceeds the byte limit");
  }
  const updates = isObjectNotArray(operation.payload)
    ? (operation.payload as { updates?: unknown }).updates
    : undefined;
  if (Array.isArray(updates) && updates.length > MAX_OPERATION_BATCH_UPDATES) {
    throw new OpCodecError("operation payload exceeds the update-count limit");
  }
};

/** An `apply-op` whose base is stated, as the engine applies one. */
type BasedApplyOpOperation = ApplyOpOperation & { base: OpCursor | null };

/**
 * An `apply-op` without a base whose `baselineHash` names a value the field no
 * longer holds. `doc` is the document's instance key, `${id} ${scopeKey}`, so
 * that a wave commit can name the conflict (`WaveCommitConflictError`).
 */
class StaleOperationBaselineError extends OpFieldBaselineMismatchError {
  readonly doc: string;

  /** Constructs an instance naming the document instance `doc`. */
  constructor(doc: string) {
    super("operation field value no longer matches its baseline hash");
    this.doc = doc;
  }
}

/**
 * Returns `operation` with its base stated. One that names none applies at the
 * field's current version with nothing to rebase over: its base is the current
 * cursor, or, for a field with no active epoch, `null` with the hash of the
 * value the field holds. Its `baselineHash`, when it carries one, names the
 * value it was computed from, and it applies only while the field holds that
 * value. Without one it is a blind write, as a `set` or `patch` is, and what
 * guards it is whatever reads its commit carries, which are validated before
 * any operation applies.
 *
 * @throws StaleOperationBaselineError when the field no longer holds the value
 *   the hash names.
 */
const withStatedBase = (
  engine: Engine,
  options: {
    branch: BranchName;
    operation: ApplyOpOperation;
    scopeKey: string;
  },
): BasedApplyOpOperation => {
  const { branch, operation, scopeKey } = options;
  if (operation.base !== undefined) {
    return { ...operation, base: operation.base };
  }
  validateOperationPath(operation.path);
  const { baselineHash, ...unhashed } = operation;
  const document = readStateForScopeKey(engine, {
    branch,
    id: operation.id,
    scope: normalizeScope(operation.scope),
    scopeKey,
  })?.document ?? null;
  const currentHash = operationBaselineHash(
    valueAtOperationPath(document, operation.path),
  );
  // TODO(ubik2): Drop the hash form once a served handler's reads reach its
  // wave commit, so that the commit's read guards the edit on every path. A
  // wave drops the reads of what it seals, and the hash is what still says
  // which value the edit was computed from.
  if (baselineHash !== undefined) {
    if (typeof baselineHash !== "string" || baselineHash.length === 0) {
      throw new OpFieldBaselineMismatchError(
        `${operation.op} baselineHash is malformed`,
      );
    }
    if (baselineHash !== currentHash) {
      throw new StaleOperationBaselineError(`${operation.id} ${scopeKey}`);
    }
  }
  const field = selectOperationField(
    engine,
    operationFieldParams(branch, operation.id, scopeKey, operation.path),
  );
  return field?.active === 1
    ? { ...unhashed, base: { epoch: field.epoch, version: field.version } }
    : { ...unhashed, base: null, baselineHash: currentHash };
};

const storedOperationResolution = (
  operationIndex: number,
  address: ApplyOpResolution["address"],
  row: OperationSubmissionRow,
  duplicate: boolean,
): ApplyOpResolution => {
  const payloads = decodeTrustedMemoryBoundary<FabricValue[]>(
    row.integrated_payload,
  );
  return {
    operationIndex,
    address,
    codec: row.codec,
    submissionId: row.submission_id,
    from: { epoch: row.epoch, version: row.integrated_from },
    to: { epoch: row.epoch, version: row.integrated_to },
    operations: payloads.map((payload, index) => ({
      opId: integratedOperationId(
        address,
        row.epoch,
        row.integrated_from + index + 1,
      ),
      cursor: { epoch: row.epoch, version: row.integrated_from + index + 1 },
      submissionId: row.submission_id,
      payload,
    })),
    duplicate,
  };
};

const applyOperation = (
  engine: Engine,
  options: {
    branch: BranchName;
    seq: number;
    opIndex: number;
    operation: BasedApplyOpOperation;
    principal?: string;
    sessionId: SessionId;
    scopeKeyOverride?: string;
  },
): { resolution: ApplyOpResolution; revisions: AppliedRevision[] } => {
  const { branch, seq, opIndex, operation, principal, sessionId } = options;
  validateApplyOperation(operation);
  if (isStreamEntriesDocId(operation.id)) {
    throw new ProtocolError(
      "apply-op cannot mutate a stream sidecar document",
    );
  }
  if (isOperationAnchorsDocId(operation.id)) {
    // An operation's result is not checked as a write of the document is,
    // and anchors are not a codec's field to edit.
    throw new ProtocolError("apply-op cannot mutate an anchors document");
  }
  const scope = normalizeScope(operation.scope);
  const scopeKey = options.scopeKeyOverride ??
    resolveScopeKey(operation.scope, { principal, sessionId });
  const params = operationFieldParams(
    branch,
    operation.id,
    scopeKey,
    operation.path,
  );
  const address: ApplyOpResolution["address"] = {
    branch,
    id: operation.id,
    ...(scope === DEFAULT_SCOPE ? {} : { scope }),
    scopeKey,
    path: operation.path,
  };
  const priorField = selectOperationField(engine, params);
  const submissionEpoch = priorField?.active === 1
    ? priorField.epoch
    : (priorField?.epoch ?? 0) + 1;

  const duplicate = engine.prepare(`
    SELECT epoch, submission_id, codec, base_version, submitted_payload,
           integrated_from, integrated_to, integrated_payload
    FROM op_submission
    WHERE branch = :branch AND id = :id AND scope_key = :scope_key
      AND path = :path AND epoch = :epoch
      AND submission_id = :submission_id
  `).get({
    ...params,
    epoch: submissionEpoch,
    submission_id: operation.submissionId,
  }) as
    | OperationSubmissionRow
    | undefined;
  if (duplicate) {
    if (
      duplicate.codec !== operation.codec ||
      (operation.base !== null && operation.base.epoch !== duplicate.epoch) ||
      duplicate.base_version !== (operation.base?.version ?? 0) ||
      (operation.base === null &&
        operation.baselineHash !== priorField?.baseline_hash) ||
      duplicate.submitted_payload !== encodeMemoryBoundary(operation.payload)
    ) {
      throw new OpSubmissionMismatchError(
        `operation submission replay mismatch: ${operation.submissionId}`,
      );
    }
    return {
      resolution: storedOperationResolution(opIndex, address, duplicate, true),
      revisions: [],
    };
  }

  const currentDocument = readStateForScopeKey(engine, {
    branch,
    id: operation.id,
    scope,
    scopeKey,
  })?.document ?? null;
  const currentMaterialized = valueAtOperationPath(
    currentDocument,
    operation.path,
  );
  const activeField = priorField?.active === 1 ? priorField : undefined;
  let epoch: number;
  let currentVersion: number;
  let baselineHash: string;
  let intervening: FabricValue[];
  if (!activeField) {
    if (operation.base !== null) {
      throw new OpCursorMismatchError(
        "inactive operation fields require a null base",
      );
    }
    const currentHash = operationBaselineHash(currentMaterialized);
    if (operation.baselineHash !== currentHash) {
      throw new OpFieldBaselineMismatchError(
        "operation field baseline hash mismatch",
      );
    }
    epoch = (priorField?.epoch ?? 0) + 1;
    currentVersion = 0;
    baselineHash = currentHash;
    intervening = [];
    engine.prepare(`
      INSERT INTO op_checkpoint (
        branch, id, scope_key, path, epoch, version, materialized, commit_seq
      ) VALUES (
        :branch, :id, :scope_key, :path, :epoch, 0, :materialized, :commit_seq
      )
    `).run({
      ...params,
      epoch,
      materialized: encodeMemoryBoundary(currentMaterialized),
      commit_seq: seq,
    });
  } else {
    if (operation.codec !== activeField.codec) {
      throw new OpCodecError(
        "operation field codec cannot change within an epoch",
      );
    }
    let baseVersion: number;
    if (operation.base === null) {
      if (operation.baselineHash !== activeField.baseline_hash) {
        throw new OpFieldBaselineMismatchError(
          "operation field baseline hash mismatch",
        );
      }
      baseVersion = 0;
    } else {
      if (operation.base.epoch !== activeField.epoch) {
        throw new OpCursorMismatchError("operation field epoch mismatch");
      }
      if (operation.base.version > activeField.version) {
        throw new OpCursorMismatchError(
          "operation field base version is in the future",
        );
      }
      baseVersion = operation.base.version;
    }
    epoch = activeField.epoch;
    currentVersion = activeField.version;
    baselineHash = activeField.baseline_hash;
    const retainedVersion = retainedOperationVersion(
      engine,
      params,
      activeField,
    );
    if (baseVersion < retainedVersion) {
      throw new OpHistoryUnavailableError(
        `operation field history before version ${retainedVersion} is unavailable`,
      );
    }
    intervening = selectIntegratedOperations(engine, {
      ...params,
      epoch,
      after_version: baseVersion,
    }).map((row) => decodeTrustedMemoryBoundary(row.payload));
    if (
      operationBaselineHash(currentMaterialized) !==
        operationBaselineHash(
          decodeTrustedMemoryBoundary(activeField.materialized),
        )
    ) {
      throw new ProtocolError(
        "operation field materialization diverged from the entity value",
      );
    }
  }

  const codec = requireOperationCodec(engine, operation.codec);
  let result;
  try {
    result = codec.integrate({
      materialized: currentMaterialized,
      submitted: operation.payload,
      intervening,
    });
  } catch (cause) {
    if (cause instanceof ProtocolError) throw cause;
    throw new OpCodecError(
      `operation codec ${operation.codec} rejected the payload: ${
        describeFailure(cause)
      }`,
    );
  }
  if (result.operations.length > MAX_OPERATION_BATCH_UPDATES) {
    throw new OpCodecError("operation codec produced too many operations");
  }
  try {
    if (
      operationValueByteLength(result.materialized) >
        MAX_OPERATION_PAYLOAD_BYTES
    ) {
      throw new OpCodecError(
        "operation materialized value exceeds the byte limit",
      );
    }
    for (const payload of result.operations) {
      if (operationValueByteLength(payload) > MAX_OPERATION_PAYLOAD_BYTES) {
        throw new OpCodecError(
          "integrated operation exceeds the byte limit",
        );
      }
    }
  } catch (cause) {
    if (cause instanceof ProtocolError) throw cause;
    throw new OpCodecError(
      `operation codec produced an invalid Fabric value: ${
        describeFailure(cause)
      }`,
    );
  }
  if (
    result.operations.length === 0 &&
    !valueEqual(result.materialized, currentMaterialized)
  ) {
    throw new OpCodecError(
      "operation codec changed the materialized value without producing an operation",
    );
  }

  // The field's anchors move with the text, in this transaction: the codec
  // maps what the anchors document holds through the operations it produced
  // (§7.15).
  const priorAnchors = readFieldAnchors(engine, {
    branch,
    field: operation,
    scopeKey,
  });
  let nextAnchors = priorAnchors;
  if (
    Object.keys(priorAnchors).length > 0 && result.operations.length > 0
  ) {
    let mapped: FieldAnchors;
    try {
      mapped = codec.mapAnchors({
        anchors: priorAnchors,
        operations: result.operations,
      });
    } catch (cause) {
      if (cause instanceof ProtocolError) throw cause;
      throw new OpCodecError(
        `operation codec ${operation.codec} could not map the field's anchors: ${
          describeFailure(cause)
        }`,
      );
    }
    nextAnchors = mappedAnchors(operation.codec, priorAnchors, mapped);
  }

  const nextVersion = currentVersion + result.operations.length;
  upsertOperationFieldHead(engine, {
    ...params,
    epoch,
    codec: operation.codec,
    version: nextVersion,
    baseline_hash: baselineHash,
    materialized: encodeMemoryBoundary(result.materialized),
    commit_seq: seq,
  });

  for (const [index, payload] of result.operations.entries()) {
    engine.prepare(`
      INSERT INTO op_integrated (
        branch, id, scope_key, path, epoch, version, op_id,
        submission_id, payload, commit_seq
      ) VALUES (
        :branch, :id, :scope_key, :path, :epoch, :version, :op_id,
        :submission_id, :payload, :commit_seq
      )
    `).run({
      ...params,
      epoch,
      version: currentVersion + index + 1,
      op_id: integratedOperationId(
        address,
        epoch,
        currentVersion + index + 1,
      ),
      submission_id: operation.submissionId,
      payload: encodeMemoryBoundary(payload),
      commit_seq: seq,
    });
  }
  if (
    result.operations.length !== 0 &&
    Math.floor(nextVersion / engine.operationCheckpointInterval) >
      Math.floor(currentVersion / engine.operationCheckpointInterval)
  ) {
    engine.prepare(`
      INSERT INTO op_checkpoint (
        branch, id, scope_key, path, epoch, version, materialized, commit_seq
      ) VALUES (
        :branch, :id, :scope_key, :path, :epoch, :version,
        :materialized, :commit_seq
      )
    `).run({
      ...params,
      epoch,
      version: nextVersion,
      materialized: encodeMemoryBoundary(result.materialized),
      commit_seq: seq,
    });
    const priorCheckpoint = engine.prepare(`
      SELECT version
      FROM op_checkpoint
      WHERE branch = :branch AND id = :id AND scope_key = :scope_key
        AND path = :path AND epoch = :epoch AND version < :version
      ORDER BY version DESC
      LIMIT 1
    `).get({ ...params, epoch, version: nextVersion }) as
      | { version: number }
      | undefined;
    if (priorCheckpoint !== undefined && priorCheckpoint.version > 0) {
      engine.prepare(`
        DELETE FROM op_integrated
        WHERE branch = :branch AND id = :id AND scope_key = :scope_key
          AND path = :path AND epoch = :epoch AND version <= :version
      `).run({
        ...params,
        epoch,
        version: priorCheckpoint.version,
      });
    }
  }
  const submissionRow: OperationSubmissionRow = {
    epoch,
    submission_id: operation.submissionId,
    codec: operation.codec,
    base_version: operation.base?.version ?? 0,
    submitted_payload: encodeMemoryBoundary(operation.payload),
    integrated_from: currentVersion,
    integrated_to: nextVersion,
    integrated_payload: encodeMemoryBoundary(result.operations),
  };
  engine.prepare(`
    INSERT INTO op_submission (
      branch, id, scope_key, path, epoch, submission_id, codec,
      base_version, submitted_payload, integrated_from, integrated_to,
      integrated_payload, commit_seq, op_index
    ) VALUES (
      :branch, :id, :scope_key, :path, :epoch, :submission_id, :codec,
      :base_version, :submitted_payload, :integrated_from, :integrated_to,
      :integrated_payload, :commit_seq, :op_index
    )
  `).run({ ...params, ...submissionRow, commit_seq: seq, op_index: opIndex });

  const resolution = storedOperationResolution(
    opIndex,
    address,
    submissionRow,
    false,
  );
  const revisions: AppliedRevision[] = [];
  if (result.operations.length > 0) {
    revisions.push(writeOperation(engine, {
      branch,
      seq,
      opIndex,
      principal,
      sessionId,
      scopeKeyOverride: options.scopeKeyOverride,
      operation: {
        op: "patch",
        id: operation.id,
        ...(operation.scope === undefined ? {} : { scope: operation.scope }),
        patches: [{
          op: "replace",
          path: encodePointer(["value", ...operation.path]),
          value: result.materialized,
        }],
      },
    }));
  }
  // Every anchor is labeled on every edit that integrates, moved or not, so
  // which anchors carry the field's label does not show where the edit fell
  // (§7.7.4).
  if (
    Object.keys(priorAnchors).length > 0 && result.operations.length > 0
  ) {
    for (
      const revision of writeAnchorsDocument(engine, {
        ...options,
        field: operation,
        scopeKey,
        anchors: nextAnchors,
        moved: !sameAnchors(priorAnchors, nextAnchors),
      })
    ) {
      revisions.push(revision);
    }
  }
  return { resolution, revisions };
};

const upsertOperationFieldHead = (
  engine: Engine,
  row: ReturnType<typeof operationFieldParams> & {
    epoch: number;
    codec: string;
    version: number;
    baseline_hash: string;
    materialized: string;
    commit_seq: number;
  },
): void => {
  engine.prepare(`
    INSERT INTO op_field_epoch (
      branch, id, scope_key, path, epoch, codec, version,
      baseline_hash, materialized, active, commit_seq
    ) VALUES (
      :branch, :id, :scope_key, :path, :epoch, :codec, :version,
      :baseline_hash, :materialized, 1, :commit_seq
    )
    ON CONFLICT (branch, id, scope_key, path) DO UPDATE SET
      epoch = excluded.epoch,
      codec = excluded.codec,
      version = excluded.version,
      baseline_hash = excluded.baseline_hash,
      materialized = excluded.materialized,
      active = 1,
      commit_seq = excluded.commit_seq
  `).run(row);
};

/**
 * Rewrites the field's anchors document (§7.15) for an edit to the field that
 * integrated, in the field's own scope, beside the field's materializing
 * patch. Where `moved` says the edit moved an anchor, the patch replaces the
 * document's value with `anchors`. Where the field's document holds a
 * confidentiality over the field that some anchor does not yet carry, the
 * patch also replaces the document's CFC envelope with one that labels every
 * anchor of `anchors` with it, moved or not (§7.7.4): a moved offset was
 * computed from the field, whoever wrote the anchor, and labeling only the
 * moved ones would show where the edit fell. Whatever else the envelope holds
 * stays as its writer left it. Where neither holds, nothing is written.
 *
 * Returns the revisions written: the document's, and ahead of it, where a
 * label is added and the store does not hold the schema document
 * {@link anchorsSchemaHash} names, that schema document's. It is written
 * whether or not the document's envelope names it.
 *
 * @throws ProtocolError where the confidentiality cannot be read off the
 *   field's envelope or joined onto the document's, so that no offset is
 *   stored that is less confidential than the field it was computed from.
 */
const writeAnchorsDocument = (
  engine: Engine,
  options: {
    branch: BranchName;
    seq: number;
    opIndex: number;
    principal?: string;
    sessionId: SessionId;
    scopeKeyOverride?: string;
    scopeKey: string;
    field: OperationFieldAddress;
    anchors: FieldAnchors;
    moved: boolean;
  },
): AppliedRevision[] => {
  const { field, anchors, moved, scopeKey, ...write } = options;
  const id = operationAnchorsDocId(field);
  let envelope: FabricValue | undefined;
  try {
    envelope = anchorsEnvelopeWith(
      readAnchorsDocument(engine, { branch: write.branch, field, scopeKey })
        ?.cfc,
      fieldConfidentiality(engine, { branch: write.branch, field, scopeKey }),
      fieldIntegrity(engine, { branch: write.branch, field, scopeKey }),
      Object.keys(anchors),
      `the anchors document ${id}`,
      labelDocumentOf(engine, write.branch),
    );
  } catch (cause) {
    throw cause instanceof AnchorsLabelError
      ? new ProtocolError(
        `commit operation ${write.opIndex}: the anchors of ${field.id} cannot be labeled for its edit: ${cause.message}`,
      )
      : cause;
  }
  if (!moved && envelope === undefined) return [];
  const revisions: AppliedRevision[] = [];
  const schemaDocument = `cid:${anchorsSchemaHash()}`;
  if (
    envelope !== undefined &&
    readStateForScopeKey(engine, {
        branch: write.branch,
        id: schemaDocument,
        scopeKey: DEFAULT_SCOPE_KEY,
      }) === null
  ) {
    revisions.push({
      ...writeOperation(engine, {
        ...write,
        scopeKeyOverride: undefined,
        operation: {
          op: "set",
          id: schemaDocument,
          value: anchorsSchemaDocument(),
        },
      }),
      derived: true,
    });
  }
  revisions.push({
    ...writeOperation(engine, {
      ...write,
      operation: {
        op: "patch",
        id,
        ...(field.scope === undefined ? {} : { scope: field.scope }),
        patches: [
          ...(moved
            ? [{
              op: "replace" as const,
              path: encodePointer(["value"]),
              value: anchors,
            }]
            : []),
          ...(envelope === undefined ? [] : [{
            op: "replace" as const,
            path: encodePointer(["cfc"]),
            value: envelope,
          }]),
        ],
      },
    }),
    derived: true,
  });
  return revisions;
};

/**
 * Checks the anchors document a commit's operation just wrote (§7.8): a
 * client writes it as it writes any entity, and what it leaves there is what
 * the next edit to the field maps, so the write is refused unless the
 * document then holds anchors and nothing else ({@link parseFieldAnchors}).
 * A deleted document, and one written with no value, hold none.
 *
 * @throws ProtocolError naming the operation and what the document holds.
 */
const assertAnchorsDocument = (
  engine: Engine,
  options: {
    branch: BranchName;
    opIndex: number;
    revision: AppliedRevision;
  },
): void => {
  const { branch, opIndex, revision } = options;
  const document = readStateForScopeKey(engine, {
    branch,
    id: revision.id,
    scope: revision.scope,
    scopeKey: revision.scopeKey,
  })?.document ?? null;
  if (document === null || document.value === undefined) return;
  const parsed = parseFieldAnchors(document.value);
  if ("fault" in parsed) {
    throw new ProtocolError(
      `commit operation ${opIndex}: anchors document ${revision.id} ${parsed.fault}`,
    );
  }
};

const releaseOperationField = (
  engine: Engine,
  options: {
    branch: BranchName;
    seq: number;
    opIndex: number;
    operation: ReleaseOpFieldOperation;
    principal?: string;
    sessionId: SessionId;
    scopeKeyOverride?: string;
  },
): void => {
  const { branch, operation, principal, sessionId } = options;
  validateOperationPath(operation.path);
  if (!validateCursor(operation.cursor)) {
    throw new OpCursorMismatchError(
      "operation field release cursor is malformed",
    );
  }
  if (typeof operation.codec !== "string") {
    throw new OpCodecError("operation field release codec is malformed");
  }
  const scopeKey = options.scopeKeyOverride ??
    resolveScopeKey(operation.scope, { principal, sessionId });
  const params = operationFieldParams(
    branch,
    operation.id,
    scopeKey,
    operation.path,
  );
  const field = selectOperationField(engine, params);
  if (
    !field || field.active !== 1 || field.epoch !== operation.cursor.epoch ||
    field.version !== operation.cursor.version
  ) {
    throw new OpCursorMismatchError("operation field release cursor mismatch");
  }
  if (field.codec !== operation.codec) {
    throw new OpCodecError("operation field release codec mismatch");
  }
  // The field's anchors stay: a release leaves the value as it is, so they
  // still say where its text is, and whoever replaces the value next reads
  // them to move them (§7.7.4).
  engine.prepare(`
    UPDATE op_field_epoch SET active = 0
    WHERE branch = :branch AND id = :id AND scope_key = :scope_key
      AND path = :path
  `).run(params);
};

/**
 * Verifies every release record (`cfc-owner-release-by-intent.ts`, §8.12.7
 * route 2d) `operations` create, and returns the releases they verify, by the
 * document released at. A record is created by one `set` at space scope; any
 * other write to an id under the record scheme, a record the judgment
 * refuses, and a second release of one document in one commit are refused,
 * which refuses the commit whole. `documentEnvelope` returns the envelope the
 * commit leaves a document with at space scope and the one the store holds,
 * or `undefined` when the commit writes none or deletes the document.
 *
 * @throws A {@link ProtocolError} naming the refusal.
 */
const verifyOwnerReleasesByIntent = (input: {
  readonly engine: Engine;
  readonly branch: BranchName;
  readonly space: string | undefined;
  readonly operations: readonly Operation[];
  readonly elidedOpIndexes: ReadonlySet<number>;
  readonly storedLabel: (ref: string) => unknown;
  readonly documentEnvelope: (
    id: string,
  ) => { readonly stored: unknown; readonly proposed: unknown } | undefined;
}): ReadonlyMap<string, readonly VerifiedOwnerReleaseByIntent[]> => {
  const records = new Map<string, { value: unknown; cfc: unknown }>();
  const committedLabels = new Map<string, unknown>();
  for (const [opIndex, operation] of input.operations.entries()) {
    if (operation.op === "sqlite") continue;
    if (operation.id.startsWith("cid:")) {
      if (operation.op === "set" && isEntityDocument(operation.value)) {
        committedLabels.set(operation.id, operation.value.value);
      }
      continue;
    }
    if (!operation.id.startsWith(OWNER_RELEASE_BY_INTENT_RECORD_PREFIX)) {
      continue;
    }
    // An elided record is one of an identity commit, whose every operation
    // leaves the store as it is: the record is already stored with this
    // content, and the document's envelope is already what the commit
    // proposes. Such a commit releases nothing, so it uses no request again,
    // and it is judged as the no-op it is. A commit that would change
    // anything is not an identity commit, and its record is judged below.
    if (input.elidedOpIndexes.has(opIndex)) continue;
    if (
      operation.op !== "set" || records.has(operation.id) ||
      normalizeScope(operation.scope) !== DEFAULT_SCOPE ||
      !isEntityDocument(operation.value)
    ) {
      throw new ProtocolError(
        `memory v2 commit writes release record ${operation.id} other than ` +
          "by creating it once, at space scope, with one `set`",
      );
    }
    records.set(operation.id, {
      value: operation.value.value,
      cfc: operation.value.cfc,
    });
  }
  const verified = new Map<string, VerifiedOwnerReleaseByIntent[]>();
  if (records.size === 0) return verified;
  const space = input.space;
  if (space === undefined) {
    throw new ProtocolError(
      "memory v2 commit names no space, and creates a release record",
    );
  }
  const aclState = readState(input.engine, { id: aclDocId(space) });
  const acl = aclState === null
    ? { stored: false as const }
    : { stored: true as const, value: aclState.document?.value };
  for (const [recordId, { value: record, cfc: recordCfc }] of records) {
    const document = parseOwnerReleaseByIntentRecord(record)?.document;
    const judged = judgeOwnerReleaseByIntent({
      space,
      recordId,
      record,
      recordCfc,
      recordStored:
        readState(input.engine, { id: recordId, branch: input.branch }) !==
          null,
      acl,
      document: document === undefined
        ? undefined
        : input.documentEnvelope(document),
      resolveStoredLabel: input.storedLabel,
      resolveProposedLabel: (ref) =>
        committedLabels.has(ref)
          ? committedLabels.get(ref)
          : input.storedLabel(ref),
    });
    if ("refused" in judged) {
      throw new ProtocolError(
        `memory v2 commit creates release record ${recordId}, which the ` +
          `store refuses: ${judged.refused}`,
      );
    }
    const release = judged.verified;
    if (verified.has(release.document)) {
      throw new ProtocolError(
        `memory v2 commit releases document ${release.document} by more ` +
          "than one request",
      );
    }
    verified.set(release.document, [release]);
  }
  return verified;
};

/**
 * Releases every active operation field of an entity being deleted. Their
 * anchors documents stay, as a release of one field leaves its anchors (§7.8):
 * a writer that deletes the entity and wants them gone deletes them in the
 * same commit.
 */
const releaseEntityOperationFields = (
  engine: Engine,
  options: {
    branch: BranchName;
    operation: DeleteOperation | SetOperation;
    principal?: string;
    sessionId: SessionId;
    scopeKeyOverride?: string;
  },
): void => {
  const { branch, operation, principal, sessionId } = options;
  const scopeKey = options.scopeKeyOverride ??
    resolveScopeKey(operation.scope, { principal, sessionId });
  engine.prepare(`
    UPDATE op_field_epoch SET active = 0
    WHERE branch = :branch AND id = :id AND scope_key = :scope_key
  `).run({ branch, id: operation.id, scope_key: scopeKey });
};

const assertOperationFieldsPreserved = (
  engine: Engine,
  options: {
    branch: BranchName;
    operation: SetOperation | PatchOperation;
    principal?: string;
    sessionId: SessionId;
    scopeKeyOverride?: string;
  },
): void => {
  const { branch, operation, principal, sessionId } = options;
  const scopeKey = options.scopeKeyOverride ??
    resolveScopeKey(operation.scope, { principal, sessionId });
  const activeFields = engine.statement("selectActiveOperationFields").all({
    branch,
    id: operation.id,
    scope_key: scopeKey,
  }) as Array<{
    path: string;
    materialized: string;
  }>;
  if (activeFields.length === 0) return;

  const currentDocument = readStateForScopeKey(engine, {
    branch,
    id: operation.id,
    scope: normalizeScope(operation.scope),
    scopeKey,
  })?.document;
  const nextDocument = operation.op === "set"
    ? operation.value
    : applyPatchToDocument(currentDocument ?? undefined, operation.patches);
  for (const field of activeFields) {
    const path = parsePointer(field.path);
    let nextValue: FabricValue;
    try {
      nextValue = valueAtOperationPath(nextDocument, path);
    } catch {
      throw new OpFieldWriteConflictError(
        `ordinary write removes active operation field: ${path.join(".")}`,
      );
    }
    const materialized = decodeTrustedMemoryBoundary(field.materialized);
    if (
      operationBaselineHash(nextValue) !== operationBaselineHash(materialized)
    ) {
      throw new OpFieldWriteConflictError(
        `ordinary write changes active operation field: ${path.join(".")}`,
      );
    }
  }
};

const applyCommitTransaction = (
  engine: Engine,
  {
    sessionId,
    space,
    principal,
    commit,
    sqliteAttachments,
    commitClass = "authored",
    holder,
    annotations,
    consequenceOf,
    derivedThrough,
    delegated,
    capabilityPrincipal,
    systemEventActor,
    scopeKeys,
    releasesOperationFields = false,
    allowEmptyOperations,
    elidedVerdicts = false,
  }: ApplyCommitOptions,
  dependencyScopeIdentity?: ScopeKeyIdentity,
): AppliedCommit => {
  // The derived-class posture gate (protocol.md §1): off the flag NOTHING
  // may claim the class — retries included — because `derived` names the
  // single-deriver posture and nothing outside EXPERIMENTAL_SERVER_EXECUTION
  // may claim it. Only this gate precedes replay detection; the lease
  // equality check sits after it below, on the fresh-commit path.
  if (commitClass === "derived" && !getServerExecutionConfig()) {
    throw new ProtocolError(
      "derived-class commits are unclaimable while " +
        "EXPERIMENTAL_SERVER_EXECUTION is off (protocol.md §1)",
    );
  }
  const sessionKey = resolveCommitSessionKey(sessionId, principal);
  // Replay detection FIRST — ahead of every current-authority admission
  // check, the lease equality check included (owner review on #5349,
  // 2026-08-12): a commit this session already applied returns its stored
  // result without re-validating preconditions — re-checking entity-absent
  // against the state the original application created would wrongly reject
  // the replay — and without consulting the lease map: the lease authorizes
  // NEW derived commits, and a network retry of an already-ACCEPTED one must
  // keep its stored answer after the producing lease was released or
  // succeeded by a new holder. The stored
  // identity spans the payload (`someStoredForm()`) AND the admission
  // envelope (class; for derived, the producing holder): a same-key
  // resubmission differing in either is a DIFFERENT submission and is
  // refused, never answered.
  const existing = engine.statement("selectExistingCommit").get({
    session_id: sessionKey,
    local_seq: commit.localSeq,
  }) as CommitRow | undefined;
  if (existing) {
    if (
      !someStoredForm(
        commit,
        (form) => engine.commits.matchesStored(existing, form),
      )
    ) {
      throw new ProtocolError(
        `commit replay mismatch for session ${sessionId} localSeq ${commit.localSeq}`,
      );
    }
    // Envelope identity, normalized exactly as the insert below persists
    // it: a holder sticks to derived commits only, so a stray holder that
    // was inert on the original stays inert on the retry.
    const incomingHolder = commitClass === "derived" ? holder ?? null : null;
    if (existing.class !== commitClass || existing.holder !== incomingHolder) {
      throw new ProtocolError(
        `commit replay mismatch for session ${sessionId} localSeq ` +
          `${commit.localSeq}: stored class/holder differ from the resubmission`,
      );
    }
    const replayedRevisions = selectCommitRevisions(
      engine,
      existing.seq,
      commit.operations,
    );
    // Re-derive the elision report: an elided operation persisted no
    // revision, so a replayed verdict must name it again or the accept
    // path would classify the unchanged document as dirty.
    const revisionOpIndexes = new Set(
      replayedRevisions.map((revision) => revision.opIndex),
    );
    const replayedElided = commit.operations.flatMap((operation, opIndex) =>
      operation.op !== "sqlite" && !revisionOpIndexes.has(opIndex)
        ? [opIndex]
        : []
    );
    const storedResolution = decodeTrustedMemoryBoundary(
      resolutionText(existing.resolution, existing.seq),
    ) as
      & FabricValue
      & {
        operationResolutions?: ApplyOpResolution[];
      };
    return {
      seq: existing.seq,
      branch: existing.branch,
      revisions: replayedRevisions,
      ...(storedResolution.operationResolutions
        ? { operationResolutions: storedResolution.operationResolutions }
        : {}),
      ...(replayedElided.length > 0 ? { elidedOpIndexes: replayedElided } : {}),
      replayed: true,
    };
  }

  // No fresh commit is admitted to a deleted space, whatever its class or
  // path (INV-15). The memory server checks before the write transaction
  // starts; this repeats the check inside it, where a deletion committed
  // through another connection in between is visible. An exact replay
  // already answered from the store above.
  refuseDeletedSpace(engine, space);

  // A splice names its index and its count of removals in whole numbers
  // (`refuseFractionalSplices()`). Fresh commits only: an exact replay
  // already answered from the store above.
  for (const operation of commit.operations) {
    if (operation.op === "patch") {
      refuseFractionalSplices(operation.id, operation.patches);
    }
  }

  // The derived-class admission rule (serving-loop.md §2, protocol.md §2's
  // `derived` row): the producer holds the space's lease — ONE equality check
  // against the holder the memory server's map names, not admission
  // machinery. Fresh commits only: an exact replay already answered from the
  // store above.
  if (commitClass === "derived") {
    const leaseHolder = space === undefined
      ? undefined
      : engine.executionLeases.holderOf(space);
    if (holder === undefined || leaseHolder !== holder) {
      throw new ProtocolError(
        "derived-class commit rejected: producer does not hold the " +
          "execution lease for the space (serving-loop.md §2)",
      );
    }
    // Derived-envelope defense-in-depth (protocol.md §2, RULED 2026-08-05):
    // the commit's producing SESSION must be the lease holder's OWN service
    // session. The engine-side operand mapping (stage F design): the
    // holder's service session is the engine session whose resolved commit
    // session key EQUALS the holder identity — the wave sink commits with
    // `sessionId === holder` and no principal, so the envelope principal IS
    // the lease holder, read literally (protocol.md §1). A derived commit
    // arriving under a user session — or any session other than the
    // declared holder's — is REFUSED even though it named the right holder,
    // closing the "single honest internal caller" gap before stage F
    // multiplies the callers of the co-hosted engine plane. This mirrors
    // the executable model's `admitDerived`, which compares the envelope
    // principal to `holderId`.
    if (resolveCommitSessionKey(sessionId, principal) !== holder) {
      throw new ProtocolError(
        "derived-class commit rejected: producing session is not the " +
          "lease holder's own service session (protocol.md §2, RULED " +
          "2026-08-05)",
      );
    }
    if (delegated !== undefined) {
      throw new ProtocolError(
        "delegated-identity carriage is server-produced AUTHORED " +
          "admission only (protocol.md §2's delegated row); a derived " +
          "commit's identity rides its per-write annotations",
      );
    }
    // No derived commit writes the space's ACL document, in any memory ACL
    // mode (INV-12). The lease check above has refused a commit naming no
    // space.
    const aclSpace = space!;
    const aclOperationIndex = commit.operations.findIndex((operation) =>
      operation.op !== "sqlite" && operation.id === aclDocId(aclSpace)
    );
    if (aclOperationIndex !== -1) {
      throw new DerivedAclDocumentWriteError(aclSpace, aclOperationIndex);
    }
  } else if (
    annotations !== undefined || consequenceOf !== undefined ||
    derivedThrough !== undefined
  ) {
    // protocol.md §7's closed metadata list: the annotation pair,
    // consequenceOf, and derivedThrough are DERIVED-only carriage. No
    // session-facing path can supply them (`ClientCommit` cannot express
    // any of the three), so reaching here on another class is a
    // server-side plumbing bug, refused loudly.
    throw new ProtocolError(
      "write annotations, consequenceOf, and derivedThrough are " +
        "derived-commit carriage only (protocol.md §1, §7)",
    );
  }
  if (systemEventActor !== undefined) {
    if (commitClass !== "system") {
      throw new ProtocolError(
        "system event actor carriage is system-commit admission only " +
          "(events.md §5)",
      );
    }
    if (
      systemEventActor.principal === "" || systemEventActor.sessionId === "" ||
      principal !== systemEventActor.principal
    ) {
      throw new ProtocolError(
        "system event actor carriage requires the authenticated principal " +
          "and current session (events.md §5)",
      );
    }
    if ((commit.eventAppends?.length ?? 0) === 0) {
      throw new ProtocolError(
        "system event actor carriage requires a declared Retry append " +
          "(events.md §5)",
      );
    }
  }
  // The delegated row (protocol.md §2, §2b): server-produced AUTHORED
  // commits carry the originating chain actor + capabilityRef, and
  // admission validates the grant — delegation, never session-identity
  // impersonation. The Phase-1 validation floor: the carriage must be
  // COMPLETE (an actor with no grant, or a grant with no actor, is
  // refused loudly), the class must be authored, and scoped writes key
  // from the CARRIED identity below. Resolving the grant against a
  // per-doc capability store is future hardening the row names
  // (protocol.md §2's anticipated grant-scoped checks); today's ACL
  // model has no per-doc grants to resolve against, so presence +
  // completeness is the whole check — deliberately stated, not implied.
  if (delegated !== undefined) {
    if (commitClass !== "authored") {
      throw new ProtocolError(
        "delegated-identity carriage is authored-class admission only " +
          "(protocol.md §2's delegated row)",
      );
    }
    if (
      delegated.capabilityRef === undefined || delegated.capabilityRef === ""
    ) {
      // Grant presence is MANDATORY on every delegated batch — the
      // sessionless-space-scope carve-out below lifts only the acting
      // PRINCIPAL, never the grant (protocol.md §2, SHAPE RULED
      // 2026-08-05; verification-coverage OW15).
      throw new ProtocolError(
        "delegated admission requires the capability grant " +
          "(protocol.md §2's server-produced authored row) — partial " +
          "carriage is refused, never defaulted",
      );
    }
    if (
      delegated.actingPrincipal === undefined ||
      delegated.actingPrincipal === ""
    ) {
      // The Phase-3 floor carve-out (SHAPE RULED 2026-08-05, protocol.md
      // §2; implemented here with Phase 3's events — OW15): an ABSENT
      // acting principal is admissible IFF the batch is DECLARED
      // sessionless-space-scope — a chain with NO actor anywhere
      // (events.md §2: a space-scope derivation's emission, a timer),
      // whose entries stamp `firedAt = { session: "server" }` with no
      // user key. Userless WITHOUT the declaration stays refused — the
      // floor negative both ways.
      if (delegated.sessionlessSpaceScope !== true) {
        throw new ProtocolError(
          "delegated admission requires the acting principal " +
            "(protocol.md §2's server-produced authored row) — a " +
            "userless batch admits only under the declared " +
            "sessionless-space-scope carve-out (SHAPE RULED 2026-08-05)",
        );
      }
      if (
        delegated.actingSession !== undefined &&
        delegated.actingSession !== ""
      ) {
        throw new ProtocolError(
          "delegated admission rejected: a sessionless-space-scope " +
            "declaration alongside an acting session is a contradiction " +
            "— the declaration names a chain with NO actor (events.md " +
            "§2, protocol.md §2)",
        );
      }
    } else if (delegated.sessionlessSpaceScope === true) {
      throw new ProtocolError(
        "delegated admission rejected: a sessionless-space-scope " +
          "declaration alongside an acting principal is a contradiction " +
          "— the declaration names a chain with NO actor (events.md §2, " +
          "protocol.md §2)",
      );
    }
    // NOTE: the sessionless/userless scoped-write refusals (session-scope
    // chimera + the OW15 user-scope twin) moved BELOW the exact-replay
    // return per the stage-B replay-ordering rule — see the combined
    // block after the replay check.
  }

  // Derived commits key scoped writes by their EXPLICIT annotation
  // scopeKey (protocol.md §1's ADDRESSING): the wave's envelope is the
  // SpaceServer's service identity — no user principal, no session — so
  // deriving keys from it would silently resolve `user:<serviceDID>`, the
  // empty-instance trap protocol.md §2 exists to prevent. Fail closed: a
  // scoped write with no annotated key is rejected, never defaulted.
  const scopeKeyByOpIndex = new Map<number, string>();
  if (commitClass === "derived") {
    for (const annotation of annotations ?? []) {
      if (annotation.scopeKey !== undefined) {
        scopeKeyByOpIndex.set(annotation.op, annotation.scopeKey);
      }
    }
    for (const [opIndex, operation] of commit.operations.entries()) {
      if (operation.op === "sqlite") continue;
      const declared = normalizeScope(operation.scope);
      const annotated = scopeKeyByOpIndex.get(opIndex);
      if (declared === "space") {
        // protocol.md §1's ADDRESSING is one per SCOPED write, and §7's
        // closed list sanctions nothing else: an annotation aimed at a
        // space-scoped op would otherwise be silently APPLIED as the
        // row's key (writeOperation's scopeKeyOverride below), re-keying
        // a space-visible doc into a scoped instance nothing declared.
        // Fail closed, like the missing-annotation branch.
        if (annotated !== undefined) {
          throw new ProtocolError(
            `derived-class commit rejected: scope_key annotation ` +
              `"${annotated}" targets a space-scoped write ` +
              `(op ${opIndex}); addressing is one per SCOPED write ` +
              "(protocol.md §1, §7)",
          );
        }
        continue;
      }
      if (annotated === undefined) {
        throw new ProtocolError(
          `derived-class commit rejected: scoped write (op ${opIndex}, ` +
            `scope "${declared}") carries no explicit scope_key ` +
            "annotation (protocol.md §1)",
        );
      }
      // The annotated key becomes the row's key VERBATIM (writeOperation's
      // scopeKeyOverride below), so admission requires the canonical
      // grammar, not just the scope prefix: a raw delimiter or malformed
      // escape here would store a row that corrupts delimited composite
      // addressing or throws when a serving surface percent-decodes it.
      if (!isScopeKey(annotated)) {
        throw new ProtocolError(
          `derived-class commit rejected: annotated scope_key ` +
            `"${annotated}" (op ${opIndex}) is not a canonical scope_key ` +
            "(key-vocabulary.md §3)",
        );
      }
      if (scopeOfScopeKey(annotated) !== declared) {
        throw new ProtocolError(
          `derived-class commit rejected: annotated scope_key ` +
            `"${annotated}" does not match the write's declared scope ` +
            `"${declared}" (op ${opIndex})`,
        );
      }
    }
  }
  if (releasesOperationFields && commitClass !== "system") {
    throw new ProtocolError(
      "releasing a written document's operation fields is system-commit " +
        "admission only",
    );
  }
  if (scopeKeys !== undefined) {
    if (commitClass !== "system") {
      throw new ProtocolError(
        "explicit scope keys are system-commit admission only",
      );
    }
    for (const [opIndex, scopeKey] of scopeKeys) {
      const operation = commit.operations[opIndex];
      if (
        operation === undefined || operation.op === "sqlite" ||
        !isScopeKey(scopeKey) ||
        scopeOfScopeKey(scopeKey) !== normalizeScope(operation.scope)
      ) {
        throw new ProtocolError(
          `system commit rejected: scope_key "${scopeKey}" does not name ` +
            `an instance of the scope operation ${opIndex} writes`,
        );
      }
      scopeKeyByOpIndex.set(opIndex, scopeKey);
    }
  }
  const hasPreconditions = (commit.preconditions?.length ?? 0) > 0;
  const hasReads = commit.reads.confirmed.length > 0 ||
    commit.reads.pending.length > 0;
  if (
    commit.operations.length === 0 && !hasPreconditions && !hasReads &&
    allowEmptyOperations !== true
  ) {
    throw new Error(
      "memory v2 commit requires operations, reads, or preconditions",
    );
  }

  const branch = commit.branch ?? DEFAULT_BRANCH;
  if (requireBranch(engine, branch).status !== "active") {
    throw new Error(`branch is not active: ${branch}`);
  }
  // A pattern's SQLite database is one file per space and scope, with no
  // branches: a write to it from a fork would land in the space itself.
  if (
    branch !== DEFAULT_BRANCH &&
    commit.operations.some((operation) => operation.op === "sqlite")
  ) {
    throw new ProtocolError(
      "a commit on a branch other than the default cannot write a SQLite " +
        "database, which no branch holds a copy of",
    );
  }

  // A sessionless delegated chain has NO session instance (scopes.md
  // §5: a sessionless actor's session-scoped write is an ERROR —
  // neither falling back to another identity nor minting a session is
  // permitted). Without this refusal the writeOperation fallback
  // below would key such a write from the DELEGATING envelope's
  // session — `session:<actingPrincipal>:<sink session>`, a chimera
  // instance no party ever acted as. Refused at admission, loudly.
  // Placed AFTER the replay return (the stage-B ordering rule): the
  // check is payload-pure, so a first attempt refuses identically, and
  // a replay of a commit the store already admitted returns its stored
  // result rather than being re-adjudicated.
  if (
    delegated !== undefined &&
    (delegated.actingSession === undefined || delegated.actingSession === "")
  ) {
    // The user-scope twin under the OW15 carve-out: a USERLESS batch
    // (declared sessionless-space-scope) carrying a user-scoped write
    // would key it from the DELEGATING envelope's principal below —
    // the same chimera trap, user edition (events.md §2: user-scoped
    // writes under a sessionless event are equally an error unless
    // the event carries an acting user).
    const userless = delegated.actingPrincipal === undefined ||
      delegated.actingPrincipal === "";
    for (const operation of commit.operations) {
      if (operation.op === "sqlite") {
        // The same rule for folded SQLite writes: a session-scoped
        // cell-db resolves its on-disk file from a session identity a
        // sessionless actor does not have — admitting it would key the
        // file from the delegating ENVELOPE's session, the same
        // chimera instance the entity-write refusal below prevents.
        if (operation.db.scope === "session") {
          throw new ProtocolError(
            "delegated admission rejected: a sessionless delegated " +
              "batch (no actingSession) carries a session-scoped " +
              "SQLite write — a sessionless actor has no session " +
              "instance (scopes.md §5, protocol.md §2's delegated row)",
          );
        }
        if (userless && operation.db.scope === "user") {
          throw new ProtocolError(
            "delegated admission rejected: a userless delegated batch " +
              "carries a user-scoped SQLite write — a " +
              "sessionless-space-scope chain has no user instance " +
              "(events.md §2, scopes.md §5)",
          );
        }
        continue;
      }
      const declared = normalizeScope(operation.scope);
      if (declared === "session") {
        throw new ProtocolError(
          "delegated admission rejected: a sessionless delegated " +
            "batch (no actingSession) carries a session-scoped write " +
            "— a sessionless actor has no session instance " +
            "(scopes.md §5, protocol.md §2's delegated row)",
        );
      }
      if (userless && declared === "user") {
        throw new ProtocolError(
          "delegated admission rejected: a userless delegated batch " +
            "carries a user-scoped write — a sessionless-space-scope " +
            "chain has no user instance (events.md §2, scopes.md §5)",
        );
      }
    }
  }

  validateCommitPreconditions(
    engine,
    sessionKey,
    branch,
    commit,
    dependencyScopeIdentity ?? {
      principal,
      sessionId,
    },
  );

  // Content-addressed documents are immutable: the content under a `cid:`
  // id can never change, so `set` is the only operation admitted against
  // one regardless of document class — a deleted or altered dependency
  // would invalidate every document referencing it — and that `set` must
  // be the first installation or content-identical to what is stored (an
  // idempotent re-`set` is how writers install closures). Admitting one
  // operation rather than refusing a named list is what holds an
  // operation added to the protocol to this rule by default.
  // Equality is `valueEqual`, canonical content-hash equality: a special
  // object's state lives in private fields a structural walk cannot see.
  // Conflicting sets of one id within a single commit are equally
  // rejected. `SessionSync.removes` are watch-result removals, not
  // deletions, and are unaffected.
  //
  // The same pass collects every schema reference the commit's content
  // introduces — a link schema anywhere in a set's document, a patch's
  // own values, a document's reserved `schema` metadata member, and an
  // installed schema document's own refs — for the closure validation
  // below. Known gap: a patch that edits INSIDE an existing link's schema
  // (replacing a `$ref` string at a sub-path, say) introduces a reference
  // no patch value carries as a whole link, so only a scan of the
  // post-patch document would see it — a cost this validation
  // deliberately does not pay. The gap closes when links become opaque
  // FabricPrimitive Link objects instead of patchable plain JSON; until
  // then such a reference escapes commit-time validation and read-side
  // assembly catches it. The scan is also
  // conservative the other way: a reference in an operand that does not
  // survive to the final document (a remove-by-value operand, an
  // add-then-remove within one commit) is still validated.
  let cidSetsInCommit: Map<string, EntityDocument> | null = null;
  // Content-identical re-sets apply as no-ops: the comparison below already
  // proves nothing changes, and writing a fresh revision anyway would
  // advance the head and fan the unchanged document out to every watcher —
  // the cost that makes blind closure re-installs expensive. The commit
  // still records (the space log advances; a client basis at its seq is
  // legal and truthful), only the per-document machinery goes quiet. The
  // set holds the content-addressed elisions this pass proves and, below
  // it, every operation of an identity commit.
  const elidedOpIndexes = new Set<number>();
  const elidableCidIds = new Set<string>();
  const requiredSchemaRefs = new Set<string>();
  // `$alias` records are NOT scanned: they are Pattern-binding vocabulary
  // only by context, and to the storage layer an `$alias`-shaped record is
  // plain data — treating its `schema` member as a schema position would
  // let a data document that merely looks like a binding reject a commit.
  // A reference a binding carries is therefore outside this boundary's
  // guarantee; readers resolve it through the realm registry and fail
  // closed when they cannot.
  const collectLinkSchemaRefs = (content: unknown): void => {
    if (!isObjectOrArray(content)) return;
    mapLinkSchemas(content as FabricValue, (schema) => {
      for (
        const hash of collectExternalSchemaRefHashes(schema as JSONSchema)
      ) {
        requiredSchemaRefs.add(hash);
      }
      return schema;
    });
  };
  const requiredLabelDocs = new Set<string>();
  // A stored CFC envelope's `schemaHash` is a schema-document reference in
  // everything but spelling: the read side assembles the label envelope
  // through `cid:<schemaHash>`, so a commit that lands metadata without
  // its document creates the same broken closure a dangling link `$ref`
  // would. Only the reserved root `cfc` member is a metadata position —
  // user data lives under `value` — and ANY non-empty string there is
  // the reference: which spellings a runner mints is not this boundary's
  // domain, so it polices backing, not format. A spelling no content can
  // verify against is simply unbackable, and a commit naming it refuses
  // here rather than reading as unreadable later.
  //
  // A version-2 envelope names labels by document as well: an entry whose
  // `label` is a single-member `{ "$ref": "cid:<hash>" }` record reads its
  // label out of that document, so the commit must back it too — by a
  // set in this commit, whose content the `cid:` rule below has already
  // verified, or by a stored document whose value hashes to the id. The
  // same policy as the schema reference, with the document's own content
  // hash as the identity check, since a label is not a schema and has no
  // closure of its own. Those hashes collect into `requiredLabelDocs`,
  // declared above the schema-reference collector so the two stay one
  // scan.
  const collectCfcEnvelopeRef = (metadata: unknown): void => {
    if (!isObjectOrArray(metadata)) return;
    const schemaHash = (metadata as { schemaHash?: unknown }).schemaHash;
    if (typeof schemaHash === "string" && schemaHash.length > 0) {
      requiredSchemaRefs.add(schemaHash);
    }
    const entries = (metadata as { labelMap?: { entries?: unknown } })
      .labelMap?.entries;
    if (!Array.isArray(entries)) return;
    for (const entry of entries) {
      const label = (entry as { label?: unknown } | null)?.label;
      if (!isObjectOrArray(label)) continue;
      const keys = Object.keys(label);
      const ref = (label as { $ref?: unknown }).$ref;
      if (keys.length !== 1 || typeof ref !== "string") continue;
      if (!ref.startsWith("cid:") || ref.length === "cid:".length) {
        throw new ProtocolError(
          `memory v2 commit writes a CFC label reference \`${ref}\` outside the cid: namespace`,
        );
      }
      requiredLabelDocs.add(ref.slice("cid:".length));
    }
  };
  // A number at a whole-field label or path of the CFC label map is a
  // transport dictionary reference in a negotiated envelope and nothing
  // anywhere else: no dictionary is stored with a document, so a stored
  // number can never be resolved, and the sync sender cannot compress an
  // envelope carrying one without changing its meaning. Request parsing
  // sees the number a set or a value-bearing patch carries, but a `move`
  // or an `increment` can produce one from application data, so the
  // post-patch document is checked here for every form alike. A document
  // stored before this check may already hold such a number: a write that
  // leaves its label map exactly as stored (an unchanged set, a value edit,
  // a metadata patch beside the map) is admitted, so the document stays
  // writable, and `stored` is read only when a number is found.
  const labelMapOf = (document: unknown): unknown => {
    const cfc = (document as { cfc?: unknown } | null | undefined)?.cfc;
    return (cfc as { labelMap?: unknown } | null | undefined)?.labelMap;
  };
  const requireInlineLabelMetadata = (
    id: string,
    document: unknown,
    stored: () => unknown,
  ): void => {
    const field = findNumericLabelField(document);
    if (field === undefined) return;
    const labelMap = labelMapOf(document);
    const storedMap = labelMapOf(stored());
    if (
      storedMap === undefined ||
      !valueEqual(labelMap as FabricValue, storedMap as FabricValue)
    ) {
      throw new ProtocolError(
        `memory v2 commit writes document ${id} with a numeric CFC label-map ${field}, which only a transport dictionary could resolve`,
      );
    }
  };
  // A document's reserved `schema` metadata member is a schema position
  // in the link spelling — a self-contained inline schema, or a single
  // `{ "$ref": "cid:…" }` root — and its refs are collected exactly as a
  // link schema's are. The member's grammar has no third form: a `cid:`
  // reference nested inside an inline schema, or a root reference with
  // sibling keywords, is refused here, so no reader ever has to merge
  // two schema-resource scopes. Every document class carries the member
  // the same way, `cid:` documents included: content addressing hashes
  // `.value` alone, so the member is immutable and first-writer-wins
  // under the `cid:` rule below without being hash-bound, and nothing
  // distinguishes a schema document from a blob whose value happens to
  // be schema-shaped — so nothing here treats one differently.
  const collectSchemaMetaRefs = (id: string, document: unknown): void => {
    const form = classifySchemaMeta(document);
    if (form.kind === "malformed") {
      throw new ProtocolError(
        `memory v2 commit writes document ${id} with malformed schema metadata: ${form.reason}`,
      );
    }
    for (const hash of schemaMetaRefHashes(form)) requiredSchemaRefs.add(hash);
  };
  // The metadata positions a patch sequence can land a reference at —
  // directly (`/cfc`, `/cfc/schemaHash`, `/schema`), through a root-level
  // value, or by MOVING document content into a reserved member. The
  // forms compose in sequence AND across a commit's operations, so the
  // only complete answer is the post-patch document at the operation's
  // own address: replayed over what earlier operations in this commit
  // left (a set can stage the base a later patch rewrites), else over the
  // STORED document at the operation's own scope — a scoped patch never
  // lands on the space-scoped instance. Only documents some patch can
  // reach a metadata member on carry staged state, so a commit without
  // such patches pays nothing. A sequence that cannot apply is skipped
  // here — the commit's own application refuses it. A pointer BELOW
  // `/schema` edits inside a stored schema, the same shape as the
  // inside-a-link gap above, and is left to read-side assembly the same
  // way.
  const metadataPointer = (pointer: string | undefined): boolean =>
    pointer !== undefined &&
    (pointer === "" || pointer === "/cfc" || pointer.startsWith("/cfc/") ||
      pointer === `/${SCHEMA_META_MEMBER}`);
  const patchTouchesMetadata = (patches: PatchOp[] | undefined): boolean =>
    (patches ?? []).some((patch) =>
      metadataPointer(patch.path) ||
      metadataPointer("from" in patch ? patch.from : undefined)
    );
  // A patch can land a piece's creator record the same ways, and the record
  // is judged on the document the patch leaves (`creatorRecordRefusal()`).
  const creatorPointer = (pointer: string | undefined): boolean =>
    pointer !== undefined &&
    (pointer === `/${CREATOR_RECORD_MEMBER}` ||
      pointer.startsWith(`/${CREATOR_RECORD_MEMBER}/`));
  const patchTouchesCreator = (patches: PatchOp[] | undefined): boolean =>
    (patches ?? []).some((patch) =>
      creatorPointer(patch.path) ||
      creatorPointer("from" in patch ? patch.from : undefined)
    );
  // Scoped rows key exactly as the write loop below keys them: a
  // delegated commit's scoped writes carry the validated acting identity,
  // and a derived commit's annotation supplies the row key outright.
  const scanPrincipal = delegated?.actingPrincipal ?? principal;
  const scanSession = delegated?.actingSession ?? sessionId;
  const opDocKey = (
    opIndex: number,
    operation: { id: string; scope?: unknown },
  ): string =>
    `${operation.id}|${
      scopeKeyByOpIndex.get(opIndex) ??
        resolveScopeKey(
          operation.scope as Parameters<typeof resolveScopeKey>[0],
          {
            principal: scanPrincipal,
            sessionId: scanSession,
          },
        )
    }`;
  const metadataPatchDocKeys = new Set<string>();
  for (const [opIndex, operation] of commit.operations.entries()) {
    if (operation.op !== "patch" || operation.id.startsWith("cid:")) continue;
    if (
      patchTouchesMetadata(operation.patches) ||
      patchTouchesCreator(operation.patches)
    ) {
      metadataPatchDocKeys.add(opDocKey(opIndex, operation));
    }
  }
  const stagedMetadataDocs = new Map<string, unknown>();
  // The document an operation applies to: what an earlier operation of this
  // commit staged for it, or else what is stored.
  const priorDocument = (
    opIndex: number,
    operation: { id: string; scope?: unknown },
    docKey = opDocKey(opIndex, operation),
  ): unknown => {
    return stagedMetadataDocs.has(docKey)
      ? stagedMetadataDocs.get(docKey)
      : readState(engine, {
        id: operation.id,
        branch,
        scope: operation.scope as Parameters<typeof readState>[1]["scope"],
        principal: scanPrincipal,
        sessionId: scanSession,
        scopeKey: scopeKeyByOpIndex.get(opIndex),
      })?.document ?? undefined;
  };
  // The `cfc` member each envelope-replacing operation leaves its document
  // with, the last one per document winning, and the operation that first
  // reached the document, whose address reads what is stored. A commit that
  // leaves the document deleted leaves no member to judge; one that deletes
  // and then writes it again is judged by what it writes. Judged below by
  // `droppedDeclaredPaths()`.
  const envelopeWrites = new Map<
    string,
    {
      readonly opIndex: number;
      readonly operation: { id: string; scope?: unknown };
      lastOpIndex: number;
      cfc: unknown;
      creator: unknown;
      deleted: boolean;
    }
  >();
  const noteEnvelopeWrite = (
    opIndex: number,
    operation: { id: string; scope?: unknown },
    document: unknown,
    deleted: boolean,
  ): void => {
    const docKey = opDocKey(opIndex, operation);
    const cfc = (document as { cfc?: unknown } | null | undefined)?.cfc;
    const creator = (document as Record<string, unknown> | null | undefined)
      ?.[CREATOR_RECORD_MEMBER];
    const known = envelopeWrites.get(docKey);
    if (known === undefined) {
      envelopeWrites.set(docKey, {
        opIndex,
        operation,
        lastOpIndex: opIndex,
        cfc,
        creator,
        deleted,
      });
    } else {
      known.lastOpIndex = opIndex;
      known.cfc = cfc;
      known.creator = creator;
      known.deleted = deleted;
    }
  };
  for (const [opIndex, operation] of commit.operations.entries()) {
    if (operation.op === "sqlite") continue;
    if (operation.op === "patch") {
      for (const patch of operation.patches ?? []) {
        if ("value" in patch) collectLinkSchemaRefs(patch.value);
        if ("add" in patch) collectLinkSchemaRefs(patch.add);
        if ("values" in patch) collectLinkSchemaRefs(patch.values);
      }
      if (metadataPatchDocKeys.size > 0) {
        const docKey = opDocKey(opIndex, operation);
        if (metadataPatchDocKeys.has(docKey)) {
          const base = priorDocument(opIndex, operation, docKey);
          try {
            const patched = applyPatchToDocument(
              base as Parameters<typeof applyPatchToDocument>[0] | undefined,
              operation.patches ?? [],
            );
            stagedMetadataDocs.set(docKey, patched);
            if (!operation.id.startsWith("cid:")) {
              noteEnvelopeWrite(opIndex, operation, patched, false);
            }
            if (patchTouchesMetadata(operation.patches)) {
              requireInlineLabelMetadata(operation.id, patched, () => base);
              collectCfcEnvelopeRef((patched as { cfc?: unknown }).cfc);
              collectSchemaMetaRefs(operation.id, patched);
            }
          } catch (error) {
            if (!(error instanceof PatchApplyError)) throw error;
          }
        }
      }
    }
    if (!operation.id.startsWith("cid:")) {
      // A patch that touches no metadata leaves the `cfc` and `creator`
      // members as it found them, which after a delete in this commit is no
      // member at all.
      if (operation.op === "patch") {
        const known = envelopeWrites.get(opDocKey(opIndex, operation));
        if (
          known?.deleted === true &&
          !metadataPatchDocKeys.has(opDocKey(opIndex, operation))
        ) {
          known.lastOpIndex = opIndex;
          known.cfc = undefined;
          known.creator = undefined;
          known.deleted = false;
        }
      }
      if (operation.op === "set") {
        requireInlineLabelMetadata(
          operation.id,
          operation.value,
          () => priorDocument(opIndex, operation),
        );
        collectLinkSchemaRefs(operation.value);
        collectCfcEnvelopeRef(
          (operation.value as { cfc?: unknown } | null)?.cfc,
        );
        collectSchemaMetaRefs(operation.id, operation.value);
        noteEnvelopeWrite(opIndex, operation, operation.value, false);
        if (metadataPatchDocKeys.size > 0) {
          const docKey = opDocKey(opIndex, operation);
          if (metadataPatchDocKeys.has(docKey)) {
            stagedMetadataDocs.set(docKey, operation.value);
          }
        }
      }
      if (operation.op === "delete") {
        noteEnvelopeWrite(opIndex, operation, undefined, true);
      }
      if (operation.op === "delete" && metadataPatchDocKeys.size > 0) {
        const docKey = opDocKey(opIndex, operation);
        if (metadataPatchDocKeys.has(docKey)) {
          stagedMetadataDocs.set(docKey, undefined);
        }
      }
      continue;
    }
    if (operation.op !== "set") {
      throw new ProtocolError(
        `memory v2 commit cannot ${operation.op} content-addressed document ${operation.id}`,
      );
    }
    // Content-addressed documents live at space scope only: a scoped
    // partition could hold a divergent copy under the same id (the
    // immutability check reads at the operation's scope, so a scoped set
    // reads an empty partition and passes as a first installation), and
    // every reader resolves `cid:` documents at space scope. One id, one
    // content, one partition.
    if (normalizeScope(operation.scope) !== DEFAULT_SCOPE) {
      throw new ProtocolError(
        `memory v2 commit cannot write content-addressed document ${operation.id} at ${operation.scope} scope`,
      );
    }
    // A set's value must be a document object, as applying the set also
    // checks. It is checked here first because the identity check below reads
    // its `value` member, which on a non-document can be anything: a
    // `FabricEpochDay`'s, for one, is a `bigint`.
    if (!isEntityDocument(operation.value)) {
      throw new ProtocolError(
        `memory v2 commit sets content-addressed document ${operation.id} to something other than a document`,
      );
    }
    // A `cid:` set must be the content its id names: the general content
    // hash of its value, which is the identity of a code document's
    // string, of any other content, and of a schema document alike (a
    // schema's interned hash is this same hash over the deep-frozen
    // schema, so nothing is interned here). Content that does not hash to
    // its id is refused below, after the two comparisons that name a more
    // specific fault, so the namespace holds nothing a reader cannot
    // verify. A schema-shaped document contributes its own refs and is
    // never link-scanned, since keywords such as `default` may carry
    // link-shaped DATA; other content is scanned like an ordinary
    // document.
    const installedInner = operation.value.value;
    const installedHash = operation.id.slice("cid:".length);
    const installsSchemaShape = isSubschema(installedInner);
    const installsVerifiedContent =
      taggedHashStringOf(installedInner) === installedHash;
    if (installsVerifiedContent && installsSchemaShape) {
      for (const hash of collectExternalSchemaRefHashes(installedInner)) {
        requiredSchemaRefs.add(hash);
      }
    } else if (installsVerifiedContent) {
      collectLinkSchemaRefs(operation.value);
    }
    // The envelope's `schema` metadata member is validated for every
    // `cid:` document alike (see collectSchemaMetaRefs): the identity
    // check above covers `.value` and nothing beside it.
    if (installsVerifiedContent) {
      requireInlineLabelMetadata(
        operation.id,
        operation.value,
        () => readState(engine, { id: operation.id, branch })?.document,
      );
      collectSchemaMetaRefs(operation.id, operation.value);
    }
    const earlierSet = cidSetsInCommit?.get(operation.id);
    if (earlierSet !== undefined) {
      if (!valueEqual(earlierSet, operation.value)) {
        throw new ProtocolError(
          `memory v2 commit carries conflicting sets of content-addressed document ${operation.id}`,
        );
      }
      // A duplicate of a stored-identical set elides with it; a duplicate
      // within a first install keeps today's write-both behavior.
      if (elidableCidIds.has(operation.id)) {
        elidedOpIndexes.add(opIndex);
      }
      continue;
    }
    const stored = read(engine, {
      id: operation.id,
      branch,
      scope: operation.scope,
      principal,
      sessionId,
    });
    if (stored !== null) {
      if (!valueEqual(stored, operation.value)) {
        throw new ProtocolError(
          `memory v2 commit cannot change content-addressed document ${operation.id}`,
        );
      }
      elidedOpIndexes.add(opIndex);
      elidableCidIds.add(operation.id);
    }
    if (!installsVerifiedContent) {
      throw new ProtocolError(
        `memory v2 commit installs content-addressed document ${operation.id} whose content does not hash to its id`,
      );
    }
    (cidSetsInCommit ??= new Map()).set(operation.id, operation.value);
  }

  // Commit-time closure validation: every schema reference the scan
  // above collects must be backed by a VERIFIED schema document —
  // installed by this same commit or already stored in the space — and
  // so must the whole closure behind it. With this, the commit API
  // cannot create a broken or forged closure for any reference the scan
  // sees: an assembly failure downstream means the patch gap documented
  // above, out-of-band tampering, or a store that predates this
  // validation.
  if (requiredSchemaRefs.size > 0) {
    const cache = schemaDocCache(engine);
    // The hashes this commit's own sets backed, for the refusal's wording,
    // and the seq each stored document was read at, for the cache.
    const included = new Set<string>();
    const storedSeqs = new Map<string, number>();
    walkSchemaDocumentClosure({
      roots: requiredSchemaRefs,
      load: (hash) => {
        const id = `cid:${hash}`;
        const installed = cidSetsInCommit?.get(id)?.value;
        if (installed !== undefined) {
          included.add(hash);
          // The set already verified its content against its id; what a
          // schema reference additionally requires is that the content be
          // a schema at all — a code document's string, say, is not, and
          // handing it over as stored content is what refuses it.
          return isSubschema(installed)
            ? { kind: "verified", schema: installed }
            : { kind: "stored", value: installed };
        }
        const state = readState(engine, { id, branch });
        const cached = cache.get(id);
        if (cached !== undefined && cached.seq === state?.seq) {
          return { kind: "verified", schema: cached.schema };
        }
        const storedInner =
          state?.document === null || state?.document === undefined
            ? undefined
            : (state.document as { value?: unknown }).value;
        if (storedInner === undefined) return undefined;
        storedSeqs.set(hash, state!.seq);
        return { kind: "stored", value: storedInner };
      },
      onVerified: (hash, schema) => {
        const seq = storedSeqs.get(hash);
        if (seq === undefined) return;
        if (cache.size >= SCHEMA_DOC_CACHE_MAX_ENTRIES) {
          cache.clear();
        }
        cache.set(`cid:${hash}`, { seq, schema });
      },
      onMissing: (hash, miss) => {
        const id = `cid:${hash}`;
        if (miss === "absent") {
          throw new ProtocolError(
            `memory v2 commit references schema document ${id} that is neither included in the commit nor stored in the space`,
          );
        }
        throw new ProtocolError(
          included.has(hash)
            ? `memory v2 commit references schema document ${id} whose included content does not verify`
            : `memory v2 commit references schema document ${id} whose stored content does not verify`,
        );
      },
    });
  }

  // A label document's content is held to `isCfcLabelDocumentContent()`.
  // The hash alone cannot tell a label from a record that merely verifies,
  // and a reader resolving a malformed one would fail closed on every read
  // of the envelope, so the shape is refused here, where the writer can act
  // on it.
  for (const hash of requiredLabelDocs) {
    const id = `cid:${hash}`;
    // A set in this commit reached here with its content verified against
    // its id, so what remains to check of it is the shape.
    const installed = cidSetsInCommit?.get(id)?.value;
    const state = installed === undefined
      ? readState(engine, { id, branch })
      : undefined;
    const storedInner = state?.document === null ||
        state?.document === undefined
      ? undefined
      : state.document.value;
    const content = installed ?? storedInner;
    if (content === undefined) {
      throw new ProtocolError(
        `memory v2 commit references CFC label document ${id} that is neither included in the commit nor stored in the space`,
      );
    }
    if (installed === undefined && taggedHashStringOf(storedInner) !== hash) {
      throw new ProtocolError(
        `memory v2 commit references CFC label document ${id} whose stored content does not verify`,
      );
    }
    if (!isCfcLabelDocumentContent(content)) {
      throw new ProtocolError(
        `memory v2 commit references CFC label document ${id} whose content does not hold a label`,
      );
    }
  }

  // An identity commit leaves every document it writes as the space
  // already holds it, so applying the commit changes nothing. A commit that
  // changes nothing cannot have observed anything wrongly in a way that
  // matters, so its reads' staleness is not checked (03-commit-model.md
  // §3.6.1) and every operation elides like a content-addressed re-set.
  // Only the staleness scan is waived: a pending read naming an unresolved
  // or rejected layer still refuses the commit, which is what keeps the
  // client's cascade and the server's verdict in agreement (09-invariants.md,
  // INV-4 and INV-6). Every comparison reads the stored document under the
  // same identity the write would apply under, so a scoped instance
  // compares against its own partition.
  //
  // The proof is per document, over the commit's `set` and `patch`
  // operations on it in order: replayed on the document as the commit's
  // read of it saw it, the sequence yields the stored document, and
  // replayed on the stored document it leaves that unchanged. The second
  // condition is for a writer's replica that re-folds the operations over
  // whatever confirmed base it holds when the accept arrives: a sequence
  // idempotent on the durable value lands on that value from any base
  // between the read and the head, where a positional splice replayed over
  // a base already carrying its elements would duplicate them. A replica
  // that promotes an elided layer to the document its transaction computed
  // (`elidedVerdicts`) needs no such guarantee, and its commits are held to
  // the first condition alone.
  type DocumentOps = Array<
    Extract<typeof commit.operations[number], { op: "set" | "patch" }>
  >;
  const replay = (
    base: EntityDocument | undefined,
    operations: DocumentOps,
  ): EntityDocument | undefined => {
    let document = base;
    for (const operation of operations) {
      document = operation.op === "set"
        ? operation.value as EntityDocument
        : applyPatchToDocument(document, operation.patches);
    }
    return document;
  };
  // The document as the commit's read of it saw it, on the commit's branch
  // under the write's scope. A pending read is the view the value came
  // through: the document at the read's declared confirmed basis with
  // exactly the own layers the read names replayed on it in local order.
  // The layers' resolution seqs would not do: the durable document at the
  // highest one carries every foreign write on other paths that landed
  // before it, which the reader had not integrated, so a patch judged from
  // there could pass as an identity while the reader's own view would not
  // have produced the stored document. A pending read that declares no
  // basis (a legacy client) leaves the view unreconstructable, and such a
  // commit gets no exemption. Where a commit also carries a confirmed read
  // of the same document (a shape-only read that names the non-speculative
  // stack), the pending read decides. A confirmed read's view is the
  // document at its seq. A read names its branch only when that differs
  // from the commit's, exactly as the staleness check reads it; a read
  // that names another branch says nothing about this one and is passed
  // over. A basis below the branch's creation seq is not a state of this
  // branch (06-branching.md §6.10.1), so such a read leaves the view
  // unreconstructable as well, and so does a basis below the point to which
  // compaction truncated the instance's history: what the reader saw there
  // is gone, and an absent document would stand in for it (see
  // historyCompactedBelow). With no read of the document at all the
  // sequence is an identity only where it is idempotent, so the stored
  // document is the basis.
  type Basis =
    | { known: true; document: EntityDocument | undefined }
    | { known: false };
  const REPLAYABLE_LAYER_OPS = new Set(["set", "patch", "delete"]);
  const branchCreatedSeq = branch === DEFAULT_BRANCH
    ? 0
    : getLineage(engine, branch)?.createdSeq ?? Number.POSITIVE_INFINITY;
  const basisOf = (
    first: DocumentOps[number],
    stored: EntityDocument,
    at: (seq: number) => EntityDocument | null,
    scopeKey: string,
  ): Basis => {
    const compactedBelow = (basisSeq: number): boolean =>
      historyCompactedBelow(engine, {
        branch,
        id: first.id,
        scopeKey,
        basisSeq,
      });
    const sameDocument = (candidate: { id: string; scope?: unknown }) =>
      candidate.id === first.id &&
      normalizeScope(
          candidate.scope as Parameters<typeof normalizeScope>[0],
        ) ===
        normalizeScope(first.scope);
    const documentAt = (seq: number): EntityDocument | undefined =>
      seq === 0 ? undefined : at(seq) ?? undefined;
    const pending = commit.reads.pending.find(sameDocument);
    if (pending !== undefined) {
      if (
        pending.basisSeq === undefined || pending.basisSeq < branchCreatedSeq
      ) {
        return { known: false };
      }
      if (compactedBelow(pending.basisSeq)) return { known: false };
      let document = documentAt(pending.basisSeq);
      const layers = [...pendingReadLayers(pending)].sort((a, b) => a - b);
      for (const localSeq of layers) {
        const row = engine.statement("selectExistingCommit").get({
          session_id: sessionKey,
          local_seq: localSeq,
        }) as CommitRow | undefined;
        if (row === undefined || (row.branch || DEFAULT_BRANCH) !== branch) {
          return { known: false };
        }
        const layer = decodeTrustedMemoryBoundary(
          engine.commits.originalText(row),
        ) as StoredClientCommit;
        for (const operation of layer.operations) {
          if (operation.op === "sqlite" || !sameDocument(operation)) continue;
          // An op-field operation on the document is not replayable here.
          if (!REPLAYABLE_LAYER_OPS.has(operation.op)) return { known: false };
          document = operation.op === "delete"
            ? undefined
            : replay(document, [operation as DocumentOps[number]]);
        }
      }
      return { known: true, document };
    }
    const confirmed = commit.reads.confirmed.find((candidate) =>
      sameDocument(candidate) && (candidate.branch ?? branch) === branch
    );
    if (confirmed === undefined) return { known: true, document: stored };
    if (confirmed.seq < branchCreatedSeq) return { known: false };
    if (compactedBelow(confirmed.seq)) return { known: false };
    return { known: true, document: documentAt(confirmed.seq) };
  };
  // Proving the identity reads the stored document and, for a patch, the
  // document at the reader's basis, so it runs only once a staleness check
  // has refused the commit: the cost lands on the refusal path alone, and
  // a commit that validates never materializes a revision it did not need.
  // The proof is per document, over every operation the commit applies to
  // it in order: a commit that creates a document with a `set` and then
  // patches it is one write of the final value, and only the replay of the
  // whole sequence can compare with what is stored.
  const isIdentityCommit = (): boolean => {
    if (commit.operations.length === 0) return false;
    type DocOps = { opIndex: number; operations: DocumentOps };
    const byDocument = new Map<string, DocOps>();
    for (const [opIndex, operation] of commit.operations.entries()) {
      if (operation.op !== "set" && operation.op !== "patch") return false;
      // A space's ACL document, the one entity named by a DID, has its own
      // admission (09-invariants.md, INV-12 and INV-13): a genesis that
      // loses its race is refused so that one commit is the genesis, and an
      // identical re-seal recorded as a no-op would be a second.
      if (operation.id.startsWith("of:did:")) return false;
      if (operation.id.startsWith("cid:")) {
        if (!elidedOpIndexes.has(opIndex)) return false;
        continue;
      }
      const key = opDocKey(opIndex, operation);
      const group = byDocument.get(key);
      if (group === undefined) {
        byDocument.set(key, { opIndex, operations: [operation] });
      } else {
        group.operations.push(operation);
      }
    }
    for (const { opIndex, operations } of byDocument.values()) {
      const first = operations[0];
      const scopeKey = scopeKeyByOpIndex.get(opIndex) ??
        resolveScopeKey(first.scope, {
          principal: scanPrincipal,
          sessionId: scanSession,
        });
      const at = (seq?: number) =>
        read(engine, {
          id: first.id,
          branch,
          seq,
          scope: first.scope,
          principal: scanPrincipal,
          sessionId: scanSession,
          scopeKey,
        });
      const stored = at();
      if (stored === null) return false;
      // A view that cannot be reconstructed, or a patch that cannot be
      // applied to one of the two bases, proves no identity, and the
      // staleness refusal the commit arrived with stands; the ordinary
      // apply path reports a patch's own failure on the retry.
      try {
        const basis = basisOf(first, stored, at, scopeKey);
        if (!basis.known) return false;
        const fromBasis = replay(basis.document, operations);
        if (!valueEqual(fromBasis as FabricValue, stored as FabricValue)) {
          return false;
        }
        if (!elidedVerdicts) {
          const onStored = replay(stored, operations);
          if (!valueEqual(onStored as FabricValue, stored as FabricValue)) {
            return false;
          }
        }
      } catch {
        return false;
      }
    }
    return true;
  };
  // Every read is checked before any read's staleness is, so that a malformed
  // read is refused as such whatever the commit's other reads hold: its path,
  // and a confirmed read's seq or a pending read's layers and basis.
  for (const read of commit.reads.confirmed) {
    requireReadPath(read);
    requireConfirmedReadSeq(read);
  }
  for (const read of commit.reads.pending) {
    requireReadPath(read);
    pendingReadLayers(read);
    requirePendingReadBasisSeq(engine, read);
  }
  let resolvedPendingReads: Array<{ localSeq: number; seq: number }>;
  const conflictScans: ConflictScans = new Map();
  try {
    validateConfirmedReads(
      engine,
      conflictScans,
      branch,
      commit,
      dependencyScopeIdentity ?? {
        principal,
        sessionId,
      },
    );
    resolvedPendingReads = resolvePendingReads(
      engine,
      conflictScans,
      sessionKey,
      sessionId,
      principal,
      branch,
      commit,
    );
  } catch (error) {
    // Only a staleness refusal has an identity escape. A refusal for an
    // unresolved or rejected dependency carries no conflict seq and stands.
    if (
      !(error instanceof ConflictError) || error.conflictSeq === undefined ||
      !isIdentityCommit()
    ) {
      throw error;
    }
    for (const opIndex of commit.operations.keys()) {
      elidedOpIndexes.add(opIndex);
    }
    resolvedPendingReads = resolvePendingReads(
      engine,
      conflictScans,
      sessionKey,
      sessionId,
      principal,
      branch,
      commit,
      { checkStaleness: false },
    );
  }

  // A commit may not leave a path whose stored declared CFC label holds a
  // confidentiality clause with no declared entry, unless it is the owner
  // release that `admitsDroppedDeclaredPaths()` recognizes
  // (`envelope-admission.ts`). The stored envelope's label documents were
  // backed when it was stored, so a reference resolves against the space.
  // It runs after the read validation, so a commit made against a stale view
  // of the document is refused as the conflict it is, which its writer
  // retries, and an operation the validation elided is not judged.
  const actor = delegated?.actingPrincipal ?? principal;
  const storedLabel = (ref: string): unknown => {
    const document = readState(engine, { id: ref, branch })?.document;
    return document === null || document === undefined
      ? undefined
      : document.value;
  };
  // The document a write's address holds before the commit, at the scope
  // instance the write lands in.
  const storedDocumentOf = (
    write: {
      readonly opIndex: number;
      readonly operation: { id: string; scope?: unknown };
    },
  ): Record<string, unknown> | null | undefined =>
    readState(engine, {
      id: write.operation.id,
      branch,
      scope: write.operation.scope as Parameters<typeof readState>[1]["scope"],
      principal: scanPrincipal,
      sessionId: scanSession,
      scopeKey: scopeKeyByOpIndex.get(write.opIndex),
    })?.document as Record<string, unknown> | null | undefined;
  const storedCfcOf = (
    write: {
      readonly opIndex: number;
      readonly operation: { id: string; scope?: unknown };
    },
  ): unknown => storedDocumentOf(write)?.cfc;
  const releasesByIntent = verifyOwnerReleasesByIntent({
    engine,
    branch,
    space,
    operations: commit.operations,
    elidedOpIndexes,
    storedLabel,
    // The envelope a commit leaves the request's document with at space
    // scope, as the drop check below judges it, and what the store holds.
    documentEnvelope: (id) => {
      for (const write of envelopeWrites.values()) {
        if (
          write.operation.id !== id ||
          normalizeScope(write.operation.scope as CellScope | undefined) !==
            DEFAULT_SCOPE
        ) continue;
        if (write.deleted || elidedOpIndexes.has(write.lastOpIndex)) {
          return undefined;
        }
        return { stored: storedCfcOf(write), proposed: write.cfc };
      }
      return undefined;
    },
  });
  for (const write of envelopeWrites.values()) {
    if (write.deleted || elidedOpIndexes.has(write.lastOpIndex)) continue;
    const storedCfc = storedCfcOf(write);
    if (
      storedCfc === undefined ||
      valueEqual(storedCfc as FabricValue, write.cfc as FabricValue)
    ) continue;
    const dropped = droppedDeclaredPaths(storedCfc, write.cfc, storedLabel);
    const releases = normalizeScope(
        write.operation.scope as CellScope | undefined,
      ) === DEFAULT_SCOPE
      ? releasesByIntent.get(write.operation.id) ?? []
      : [];
    if (!admitsDroppedDeclaredPaths(dropped, space, actor, releases)) {
      throw new ProtocolError(
        `memory v2 commit leaves document ${write.operation.id} with no declared CFC label at ${
          dropped.map((drop) => JSON.stringify(drop.path)).join(", ")
        }, where it stores one; only the space's owner, releasing clauses that are theirs alone, may drop a declared label`,
      );
    }
  }

  // A session's commit may record a piece's creator only as the principal
  // the session authenticated, and may not change or remove a stored record
  // (`cfc-creator-record.ts`). A `derived`, `system` or delegated commit is
  // not judged: the server makes each itself, and a serving runtime's writes
  // reach the store as `derived` commits. A content-addressed document is never a
  // piece, so a session's commit writes no record on one.
  if (commitClass === "authored" && delegated === undefined) {
    const recorders = [principal, capabilityPrincipal].filter(
      (each): each is string => each !== undefined,
    );
    // A session's stale whole-document `set` that omits a record stored
    // since it read the document is refused with the rest, as a forged
    // removal would be; only a legacy record a serving runtime writes lands
    // on a document that already exists, so the race is narrow.
    for (const write of envelopeWrites.values()) {
      if (write.deleted || elidedOpIndexes.has(write.lastOpIndex)) continue;
      const stored = storedDocumentOf(write)?.[CREATOR_RECORD_MEMBER];
      const refusal = creatorRecordRefusal(stored, write.creator, recorders);
      if (refusal !== undefined) {
        throw new ProtocolError(
          `memory v2 commit writes the creator record of document ${write.operation.id}: ${refusal}`,
        );
      }
    }
    for (const [opIndex, operation] of commit.operations.entries()) {
      if (
        operation.op !== "set" || !operation.id.startsWith("cid:") ||
        elidedOpIndexes.has(opIndex)
      ) continue;
      if (
        (operation.value as Record<string, unknown> | null | undefined)?.[
          CREATOR_RECORD_MEMBER
        ] !== undefined
      ) {
        throw new ProtocolError(
          `memory v2 commit writes a creator record on content-addressed document ${operation.id}, which is never a piece`,
        );
      }
    }
  }

  // Event-append admission (Phase 3, events.md §1/§4): the dedupe-horizon
  // CAS, the firedAt validation-or-stamp, and the sidecar write guard.
  // AFTER the replay short-circuit (a replayed append returns its stored
  // result — the original admission stamped it; re-running the CAS here
  // would wrongly reject the replay as its own duplicate) and before the
  // seq allocation; the stamps apply per-op in the write loop below.
  // A marked splice stands as its mark says (`refuseUnfoundedMarkedSplices()`).
  // Its document is read as the write keys it: a delegated commit's scoped
  // writes key from the carried acting identity (see the write loop below).
  refuseUnfoundedMarkedSplices(engine, {
    commit,
    branch,
    principal: delegated?.actingPrincipal ?? principal,
    sessionId: delegated?.actingSession ?? sessionId,
    scopeKeyByOpIndex,
  });

  refuseInviteRevisionWritesOutsideTheService(commit, commitClass);
  const eventAppendPlan = validateEventAppends(engine, {
    commit,
    commitClass,
    branch,
    principal,
    sessionId,
    delegated,
    systemEventActor,
    scopeKeyByOpIndex,
  });

  const seq = (engine.statement("selectNextSeq").get() as { seq: number }).seq;
  const invocationRef = engine.legacyCommitMetadataRefsRequired
    ? LEGACY_EMPTY_INVOCATION_REF
    : null;
  const authorizationRef = engine.legacyCommitMetadataRefsRequired
    ? LEGACY_EMPTY_AUTHORIZATION_REF
    : null;
  // An engine opened to store digests keeps the reads only where something
  // reads them after this admission. `identityLayerBasis()` reads a layer's
  // reads of a document whose operations in it went unwritten, and needs them
  // only when the first of those is a `patch`; only an identity commit leaves
  // a `patch` unwritten. The genesis receipt keeps its reads because
  // `readGenesisReceipt()` requires them.
  const keepsReads = !engine.storeReadsDigest || seq === 1 ||
    [...elidedOpIndexes].some((opIndex) =>
      commit.operations[opIndex].op === "patch"
    );
  const original = encodeStoredCommit(commit, keepsReads);
  const resolution = encodeMemoryBoundary(
    resolvedPendingReads.length > 0 ? { seq, resolvedPendingReads } : { seq },
  );

  if (engine.legacyCommitMetadataRefsRequired) {
    engine.statement("insertAuthorization").run({
      ref: LEGACY_EMPTY_AUTHORIZATION_REF,
      authorization: encodeMemoryBoundary(LEGACY_EMPTY_AUTHORIZATION),
    });
    engine.statement("insertInvocation").run({
      ref: LEGACY_EMPTY_INVOCATION_REF,
      iss: LEGACY_EMPTY_INVOCATION.iss,
      aud: LEGACY_EMPTY_INVOCATION.aud ?? null,
      cmd: LEGACY_EMPTY_INVOCATION.cmd,
      sub: LEGACY_EMPTY_INVOCATION.sub,
      invocation: encodeMemoryBoundary(LEGACY_EMPTY_INVOCATION),
    });
  }
  // The row's cells in the compact form where it reads back as `original`;
  // the text itself otherwise. `original` stays the text every check below
  // reads.
  const record = engine.commits.encode(original, {
    seq,
    sessionId: sessionKey,
  });
  engine.statement("insertCommit").run({
    seq,
    branch,
    session_id: sessionKey,
    local_seq: commit.localSeq,
    invocation_ref: invocationRef,
    authorization_ref: authorizationRef,
    original: record.original,
    resolution: encodeResolution(resolution, seq),
    digest: record.digest,
    reads: record.reads,
    class: commitClass,
    holder: commitClass === "derived" ? holder ?? null : null,
    annotations: commitClass === "derived" && annotations !== undefined &&
        annotations.length > 0
      ? encodeMemoryBoundary(annotations)
      : null,
    consequence_of: commitClass === "derived" && consequenceOf !== undefined &&
        consequenceOf.length > 0
      ? encodeMemoryBoundary(consequenceOf)
      : null,
    derived_through: commitClass === "derived" && derivedThrough !== undefined
      ? derivedThrough
      : null,
    // `|| null`, not `?? null`: a declared sessionless-space-scope batch
    // arrives with an EMPTY acting principal (the delivery path's
    // carriage normalization) and stores NULL — "no actor", never "".
    acting_principal: delegated?.actingPrincipal || null,
    acting_session: delegated?.actingSession || null,
    capability_ref: delegated?.capabilityRef ?? null,
  });

  const revisions: AppliedRevision[] = [];
  const operationResolutions: ApplyOpResolution[] = [];
  for (const [opIndex, operation] of commit.operations.entries()) {
    if (operation.op === "sqlite") {
      // Execute the SQL inside this commit's transaction (atomic with the cell
      // ops). It is NOT an entity revision — do not push to `revisions[]` so the
      // revision/head/snapshot/dirty machinery never sees it.
      try {
        applySqliteOperation(engine, operation, sqliteAttachments, {
          principal,
          sessionId,
        });
      } catch (error) {
        if (
          error instanceof RowLabelCommitError &&
          error.operationIndex === undefined
        ) {
          error.operationIndex = opIndex;
        }
        throw error;
      }
      continue;
    }
    if (operation.op === "apply-op") {
      const scopeKeyOverride = scopeKeyByOpIndex.get(opIndex);
      const applied = applyOperation(engine, {
        branch,
        seq,
        opIndex,
        operation: withStatedBase(engine, {
          branch,
          operation,
          scopeKey: scopeKeyOverride ??
            resolveScopeKey(operation.scope, {
              principal: scanPrincipal,
              sessionId: scanSession,
            }),
        }),
        principal: scanPrincipal,
        sessionId: scanSession,
        scopeKeyOverride,
      });
      operationResolutions.push(applied.resolution);
      for (const revision of applied.revisions) revisions.push(revision);
      continue;
    }
    if (operation.op === "release-op-field") {
      releaseOperationField(engine, {
        branch,
        seq,
        opIndex,
        operation,
        principal: scanPrincipal,
        sessionId: scanSession,
        scopeKeyOverride: scopeKeyByOpIndex.get(opIndex),
      });
      continue;
    }
    if (
      operation.op === "delete" ||
      (releasesOperationFields && operation.op === "set")
    ) {
      releaseEntityOperationFields(engine, {
        branch,
        operation,
        principal: scanPrincipal,
        sessionId: scanSession,
        scopeKeyOverride: scopeKeyByOpIndex.get(opIndex),
      });
    } else {
      assertOperationFieldsPreserved(engine, {
        branch,
        operation,
        principal: scanPrincipal,
        sessionId: scanSession,
        scopeKeyOverride: scopeKeyByOpIndex.get(opIndex),
      });
    }
    if (elidedOpIndexes.has(opIndex)) continue;
    // Event-append stamping (Phase 3): a declared append's entry gets its
    // stream `seq` (this commit's) and admission-resolved `firedAt`
    // written into a CLONE of the op — the caller's operation objects are
    // shared with replica overlays and stay pristine; `original` (encoded
    // above, pre-stamp) records the as-received payload so replay
    // comparison stays stable.
    const planned = eventAppendPlan.get(opIndex);
    const appendStamped = planned === undefined
      ? operation
      : stampEventAppendOperation(planned, seq);
    // The effects-doc transform (Phase 4, protocol.md §5): a
    // derived-class write of the well-known effects doc gets its intent
    // entries' `issuedIn` sentinels stamped with this commit's seq and
    // its APPENDS deduped by stored nonce — see
    // transformEffectsDocOperation.
    const effectiveOperation = commitClass === "derived" &&
        appendStamped.id === SERVER_EXECUTION_EFFECTS_DOC_ID
      ? transformEffectsDocOperation(engine, appendStamped, seq, {
        branch,
        scopeKey: scopeKeyByOpIndex.get(opIndex),
      })
      : appendStamped;
    const revision = writeOperation(engine, {
      branch,
      seq,
      opIndex,
      operation: effectiveOperation,
      // A delegated commit's scoped writes key from the validated CARRIED
      // identity (protocol.md §2's delegated row; scopes.md §5 —
      // consequences land in the ACTOR's instances, never the delegating
      // envelope's; stamping from the envelope would be the
      // silent-empty-instance trap, cross-space edition). The
      // `?? sessionId` fallback is safe ONLY because admission above
      // refuses a sessionless delegated batch carrying a session-scoped
      // op: for the ops that reach here under a sessionless delegation,
      // no session component enters the key.
      principal: delegated?.actingPrincipal ?? principal,
      sessionId: delegated?.actingSession ?? sessionId,
      scopeKeyOverride: scopeKeyByOpIndex.get(opIndex),
    });
    revisions.push(revision);
    if (isOperationAnchorsDocId(revision.id)) {
      assertAnchorsDocument(engine, { branch, opIndex, revision });
    }
  }

  if (operationResolutions.length > 0) {
    engine.statement("updateCommitResolution").run({
      seq,
      resolution: encodeMemoryBoundary({
        seq,
        ...(resolvedPendingReads.length > 0 ? { resolvedPendingReads } : {}),
        ...(operationResolutions.length > 0 ? { operationResolutions } : {}),
      }),
    });
  }

  validateStoredSyncSchemaRefs(engine, branch, revisions, original);

  // Per-stream `eventWatermark` maintenance (Phase 3; events.md §4): a
  // DERIVED commit that touched a stream sidecar has its watermark
  // recomputed HERE, inside the commit's own transaction — the
  // consequence marks and the advance are atomic by construction, and a
  // requeued entry (whose mark rolled back with its contribution) holds
  // the frontier. The frontier is the model's rule verbatim: ADVANCE
  // the stored value to the highest seq S such that every entry above
  // the stored value and at or below S is consequenced; entries
  // sharing one commit seq advance only together. Seq-less entries
  // (the stage-G interim arm) hold no frontier position — their dedupe
  // rides the consequenced flag alone. The STORED value is the floor,
  // exactly as in the model (`commitWave`'s `let wm =
  // st.eventWatermark`): the recompute never lowers it, so a derived
  // producer that wrote a too-high watermark is trusted. This is the derived
  // twin of the watermark forgery that protocol.md §1's threat model records
  // as an open problem.
  if (commitClass === "derived") {
    maintainStreamEventWatermarks(engine, branch, seq, sessionId, revisions);
  }

  engine.statement("updateBranchHead").run({ branch, seq });
  materializeSnapshots(engine, branch, revisions);

  return {
    seq,
    branch,
    revisions,
    ...(operationResolutions.length > 0 ? { operationResolutions } : {}),
    ...(elidedOpIndexes.size > 0
      ? {
        elidedOpIndexes: [...elidedOpIndexes].toSorted((a, b) => a - b),
      }
      : {}),
  };
};

/** The events.md §4 frontier recompute (see the call site above): runs
 * once per touched sidecar doc, reading the post-apply state within the
 * same transaction. */
const maintainStreamEventWatermarks = (
  engine: Engine,
  branch: BranchName,
  seq: number,
  sessionId: SessionId,
  revisions: AppliedRevision[],
): void => {
  const touched = new Map<string, AppliedRevision>();
  for (const revision of revisions) {
    if (isStreamEntriesDocId(revision.id)) {
      touched.set(`${revision.id}\0${revision.scopeKey}`, revision);
    }
  }
  // Synthetic ops slot BEYOND the commit's own highest revision opIndex
  // — NOT `revisions.length` (verdict blocker, 2026-08-12): sqlite ops
  // consume operation indices without pushing revisions, so for
  // `[sqlite, sidecar]` the length re-uses the sidecar revision's own
  // index and the (seq, op_index) primary key collides, rolling back
  // the whole wave. Max+1 is collision-free: entity revisions occupy
  // exactly their operation indices, and sqlite slots write no
  // revision rows.
  let nextSyntheticOpIndex =
    revisions.reduce((max, r) => Math.max(max, r.opIndex), -1) + 1;
  for (const revision of touched.values()) {
    const state = readStateForScopeKey(engine, {
      id: revision.id,
      branch,
      scope: normalizeScope(revision.scope),
      scopeKey: revision.scopeKey,
    });
    const value = state?.document?.value as StreamEventsDocValue | undefined;
    if (!isObjectOrArray(value)) continue;
    // Defensive (M1/m4, review 2026-08-11): a malformed (non-array)
    // log must not TypeError the recompute — and with it the whole
    // derived commit's apply transaction.
    const entries = (Array.isArray(value.entries) ? value.entries : [])
      .filter(
        (entry): entry is StreamEventEntry => isObjectOrArray(entry),
      );
    const stored = typeof value.eventWatermark === "number"
      ? value.eventWatermark
      : 0;
    const seqs = [
      ...new Set(
        entries
          .map((entry) => entry.seq)
          .filter((entrySeq): entrySeq is number =>
            typeof entrySeq === "number"
          ),
      ),
    ].sort((a, b) => a - b);
    let frontier = stored;
    for (const entrySeq of seqs) {
      if (entrySeq <= frontier) continue;
      if (
        entries
          .filter((entry) => entry.seq === entrySeq)
          .every((entry) => entry.consequenced === true)
      ) {
        frontier = entrySeq;
      } else {
        break;
      }
    }
    if (
      frontier ===
        (typeof value.eventWatermark === "number"
          ? value.eventWatermark
          : undefined)
    ) {
      continue;
    }
    // A synthetic op BEYOND the commit's own operations (op_index is
    // unique per (seq, opIndex); see nextSyntheticOpIndex above). The
    // returned revision JOINS the commit's revision list: snapshot
    // materialization, head maintenance, and subscriber push all ride
    // it.
    revisions.push(writeOperation(engine, {
      branch,
      seq,
      opIndex: nextSyntheticOpIndex++,
      operation: {
        op: "patch",
        id: revision.id as never,
        ...(revision.scope !== undefined ? { scope: revision.scope } : {}),
        patches: [{
          op: "replace",
          path: "/value/eventWatermark",
          value: frontier as never,
        }],
      },
      sessionId,
      scopeKeyOverride: revision.scopeKey,
    }));
  }
};

/**
 * Apply a folded `sqlite` op inside the commit transaction. The target cell-db
 * must already be ATTACHed by the caller (server, before applyCommit) under the
 * alias in `attachments`; unqualified names in the SQL resolve to it. Throwing
 * here (e.g. the guard rejecting DDL, or a commit-time row-label violation)
 * rolls back the whole commit.
 */
const applySqliteOperation = (
  engine: Engine,
  op: SqliteOperation,
  attachments: ReadonlyMap<string, string> | undefined,
  commitScope: { principal?: string; sessionId: SessionId },
): void => {
  // The server attaches exactly one cell-db (under an alias) before applyCommit;
  // assert it's present, then run the statement UNQUALIFIED. Unqualified table
  // names resolve to that single attached db — the ≤1-cell-db-per-commit rule
  // (#attachCommitSqliteDbs) plus the core-table guard prevent ambiguity, so the
  // alias is not used to qualify the SQL here (only the presence matters).
  if (!attachments?.has(op.db.id)) {
    throw new ProtocolError(
      `sqlite op for db ${op.db.id} has no attachment (server must attach before applyCommit)`,
    );
  }
  // Plain guarded write — except when the db declares a per-row label rule, in
  // which case the affected rows are read back and re-derived through the
  // shared evaluator, rolling back the commit on any violation (CFC Phase 3.c;
  // see sqlite/commit-eval.ts).
  applySqliteCommitWrite(
    engine.database,
    resolveSqliteOpOwner(engine, op, commitScope),
  );
};

/**
 * Backfill `db.owner` (the `dbOwner()` evaluation input) for a rule-bearing
 * sqlite op that arrived without it — a pre-3.c client's `db.exec` never sent
 * the field, and its writes must not start failing on `dbOwner()` rules under
 * a server-first rolling upgrade. The db handle CELL (`op.db.id`) carries the
 * owner stamped at creation — the same value the read side resolves — so a
 * value read of the committed handle doc recovers it. The handle doc lives at
 * the db's DECLARED scope (`op.db.scope`), so the read is resolved with that
 * scope plus the commit's principal / session — a `user`/`session`-scoped
 * handle is missed by a default-scope read. Best-effort and fail-closed: a
 * missing doc / owner (or a scoped handle whose scope key can't be resolved,
 * e.g. an anonymous commit lacking a principal) leaves the op unchanged, and a
 * `dbOwner()` rule then refuses as before.
 */
const resolveSqliteOpOwner = (
  engine: Engine,
  op: SqliteOperation,
  commitScope: { principal?: string; sessionId: SessionId },
): SqliteOperation => {
  if (
    op.db.owner !== undefined || op.db.tables === undefined ||
    !Object.values(op.db.tables).some(tableDeclaresRowLabel)
  ) {
    return op;
  }
  // `resolveScopeKey` (inside `read`) throws for a user/session scope missing a
  // principal/session — a best-effort backfill must not abort the commit, so
  // fail closed to the unchanged op instead.
  let doc: EntityDocument | null;
  try {
    doc = read(engine, {
      id: op.db.id,
      scope: op.db.scope,
      principal: commitScope.principal,
      sessionId: commitScope.sessionId,
    });
  } catch {
    return op;
  }
  const owner = (doc?.value as { owner?: unknown } | undefined)?.owner;
  return typeof owner === "string" ? { ...op, db: { ...op.db, owner } } : op;
};

const writeOperation = (
  engine: Engine,
  options: {
    branch: BranchName;
    seq: number;
    opIndex: number;
    operation: SetOperation | PatchOperation | DeleteOperation;
    principal?: string;
    sessionId: SessionId;

    /** The explicit scope_key of a derived commit's scoped write
     * (protocol.md §1's ADDRESSING): admission validated it against the
     * declared scope; when present it keys the row instead of a
     * session-derived resolution — the service envelope has no session to
     * resolve from. */
    scopeKeyOverride?: string;
  },
): AppliedRevision => {
  const { branch, seq, opIndex, operation, principal, sessionId } = options;
  const scope = normalizeScope(operation.scope);
  const scopeKey = options.scopeKeyOverride ??
    resolveScopeKey(operation.scope, { principal, sessionId });
  const revisionScopeFields = scope === DEFAULT_SCOPE
    ? { scopeKey }
    : { scope, scopeKey };
  switch (operation.op) {
    case "set": {
      if (!isEntityDocument(operation.value)) {
        throw new Error(
          "memory v2 set operations require explicit document objects",
        );
      }
      engine.statement("insertRevision").run({
        branch,
        id: operation.id,
        scope_key: scopeKey,
        seq,
        op_index: opIndex,
        op: "set",
        data: engine.values.storeRowText(encodeMemoryBoundary(operation.value)),
        commit_seq: seq,
      });
      engine.statement("upsertHead").run({
        branch,
        id: operation.id,
        scope_key: scopeKey,
        seq,
        op_index: opIndex,
        op: "set",
      });
      return {
        id: operation.id,
        ...revisionScopeFields,
        branch,
        seq,
        opIndex,
        commitSeq: seq,
        op: "set",
        document: operation.value,
      };
    }
    case "patch": {
      engine.statement("insertRevision").run({
        branch,
        id: operation.id,
        scope_key: scopeKey,
        seq,
        op_index: opIndex,
        op: "patch",
        data: engine.values.storeRowText(
          encodeMemoryBoundary(operation.patches),
        ),
        commit_seq: seq,
      });
      engine.statement("upsertHead").run({
        branch,
        id: operation.id,
        scope_key: scopeKey,
        seq,
        op_index: opIndex,
        op: "patch",
      });
      return {
        id: operation.id,
        ...revisionScopeFields,
        branch,
        seq,
        opIndex,
        commitSeq: seq,
        op: "patch",
        patches: operation.patches,
      };
    }
    case "delete": {
      engine.statement("insertRevision").run({
        branch,
        id: operation.id,
        scope_key: scopeKey,
        seq,
        op_index: opIndex,
        op: "delete",
        data: null,
        commit_seq: seq,
      });
      engine.statement("upsertHead").run({
        branch,
        id: operation.id,
        scope_key: scopeKey,
        seq,
        op_index: opIndex,
        op: "delete",
      });
      return {
        id: operation.id,
        ...revisionScopeFields,
        branch,
        seq,
        opIndex,
        commitSeq: seq,
        op: "delete",
      };
    }
  }
};

const validateCommitPreconditions = (
  engine: Engine,
  sessionKey: string,
  branch: BranchName,
  commit: ClientCommit,
  scopeContext: ScopeKeyIdentity,
): void => {
  for (const precondition of commit.preconditions ?? []) {
    // Wire input: validate the shape deterministically so malformed entries
    // surface as ProtocolError instead of a TypeError-turned-TransactionError.
    if (!isObjectNotArray(precondition)) {
      throw new ProtocolError("malformed commit precondition: not an object");
    }
    switch (precondition.kind) {
      case "origin-committed": {
        if (!Number.isInteger(precondition.originLocalSeq)) {
          throw new ProtocolError(
            "malformed origin-committed precondition: originLocalSeq must be an integer",
          );
        }
        // Same-session commits are applied in order, so the origin's fate is
        // decided when the follow-up arrives; an absent origin means rejection.
        const row = engine.statement("selectPendingResolution").get({
          session_id: sessionKey,
          local_seq: precondition.originLocalSeq,
        }) as { seq: number } | undefined;
        if (!row) {
          throw new PreconditionFailedError(
            "origin-committed",
            `origin commit not committed: localSeq ${precondition.originLocalSeq}`,
          );
        }
        break;
      }
      case "entity-absent": {
        const scopeKey = resolveScopeKey(precondition.scope, scopeContext);
        if (hasSetOrDelete(engine, branch, precondition.id, scopeKey)) {
          throw new PreconditionFailedError(
            "receipt-exists",
            `entity-absent precondition target already exists: ${precondition.id}`,
          );
        }
        break;
      }
      case "entity-value-hash": {
        if (
          precondition.valueHash !== null &&
          typeof precondition.valueHash !== "string"
        ) {
          throw new ProtocolError(
            "malformed entity-value-hash precondition: valueHash must be a string or null",
          );
        }
        const state = readState(engine, {
          branch,
          id: precondition.id,
          scope: precondition.scope,
          principal: scopeContext.principal,
          sessionId: scopeContext.sessionId,
        });
        const currentHash = state?.document === null ||
            state?.document === undefined ||
            !Object.hasOwn(state.document, "value")
          ? null
          : commitPreconditionValueHash(state.document.value);
        if (currentHash !== precondition.valueHash) {
          throw new EntityValueHashConflictError(precondition.id);
        }
        break;
      }
      default:
        throw new ProtocolError(
          `unsupported commit precondition: ${
            String((precondition as { kind?: unknown }).kind)
          }`,
        );
    }
  }
};

const validateConfirmedReads = (
  engine: Engine,
  scans: ConflictScans,
  branch: BranchName,
  commit: ClientCommit,
  scopeContext: ScopeKeyIdentity,
): void => {
  // A client commit resolves reads against its connection identity. A direct
  // derived commit supplies the transaction's fixed addressing identity,
  // independently of its actorless serving envelope. Cross-branch reads use
  // that same identity.
  const conflicts: ConfirmedReadConflict[] = [];
  const staleInstances = new Map<BranchName, Map<ScopeKey, Set<EntityId>>>();
  for (const read of commit.reads.confirmed) {
    const readBranch = read.branch ?? branch;
    requireLineage(engine, readBranch);
    const scopeKey = resolveScopeKey(read.scope, scopeContext);
    const scope = read.scope ?? DEFAULT_SCOPE;
    let staleScopes = staleInstances.get(readBranch);
    let staleIds = staleScopes?.get(scopeKey);
    // Further path scans cannot change a known-stale entity's recovery address.
    // Every read still validates its branch and scope before skipping the scan,
    // so invalid addresses take precedence over stale-read conflicts.
    if (staleIds?.has(read.id)) continue;
    const conflictSeq = findConflictSeq(
      engine,
      scans,
      readBranch,
      read.id,
      scopeKey,
      read.seq,
      read.path,
      read.nonRecursive ?? false,
    );
    if (conflictSeq !== null) {
      if (staleScopes === undefined) {
        staleScopes = new Map();
        staleInstances.set(readBranch, staleScopes);
      }
      if (staleIds === undefined) {
        staleIds = new Set();
        staleScopes.set(scopeKey, staleIds);
      }
      staleIds.add(read.id);
      conflicts.push({
        of: read.id,
        scope,
        ...(readBranch === DEFAULT_BRANCH ? {} : { branch: readBranch }),
        seq: read.seq,
        conflictSeq,
      });
    }
  }
  if (conflicts.length > 0) {
    // Message-only clients recover by entity ID. Multiple scopes or branches
    // of one entity must not crowd other entities out of the bounded preview.
    // The array carries every stale instance and its diagnostic sequences.
    const messages = new Map<EntityId, string>();
    for (const { of, seq, conflictSeq } of conflicts) {
      if (!messages.has(of)) {
        messages.set(
          of,
          `stale confirmed read: ${of} at seq ${seq} conflicted with seq ${conflictSeq}`,
        );
      }
    }
    const preview = [...messages.values()].slice(0, 3);
    if (messages.size > preview.length) {
      const remaining = messages.size - preview.length;
      preview.push(`${remaining} more conflict${remaining === 1 ? "" : "s"}`);
    }
    throw new ConflictError(preview.join("; "), conflicts);
  }
};

/**
 * Helper for `applyCommitTransaction()`, which throws `ProtocolError` unless
 * `read` names the path its type declares: an array holding a string at every
 * index. The conflict check matches a read's path against touched paths
 * segment by segment, and a path of any other shape — a hole, a segment that
 * is not a string, no array at all — matches by no rule it states.
 */
const requireReadPath = (
  read: { id: string; path: readonly string[] },
): void => {
  const { path } = read;
  if (!Array.isArray(path)) {
    throw new ProtocolError(
      debugStr`read of $quote${read.id} names a path that is not an array: $quote${path}`,
    );
  }
  for (let index = 0; index < path.length; index++) {
    if (typeof path[index] !== "string") {
      throw new ProtocolError(
        debugStr`read of $quote${read.id} names a path whose segment ${index} is not a string: $quote${path}`,
      );
    }
  }
};

/**
 * Returns whether `seq` has the shape of a position in the space's commit log:
 * a safe integer of zero or more. It does not check that the log has reached
 * that position. Negative zero is not one: it compares equal to `0`, but the
 * SQLite binding throws on it rather than binding it as `0`.
 */
export const isLogSeq = (seq: unknown): boolean =>
  Number.isSafeInteger(seq) && ((seq as number) > 0 || Object.is(seq, 0));

/**
 * Helper for `applyCommitTransaction()`, which throws `ProtocolError` unless
 * the `seq` of confirmed read `read` has the shape of a position in the log,
 * as `isLogSeq()` decides. The conflict check holds the read stale by the
 * revisions it finds after that `seq`, and a value of any other kind decides
 * that by accident: `NaN` or a missing `seq` finds no revision, so the read is
 * never stale, and `-0` throws from the SQLite binding.
 */
const requireConfirmedReadSeq = (
  read: { id: string; seq: number },
): void => {
  if (!isLogSeq(read.seq)) {
    throw new ProtocolError(
      debugStr`confirmed read of $quote${read.id} names a malformed seq: $quote${read.seq}`,
    );
  }
};

/**
 * Helper for `applyCommitTransaction()`, which throws `ProtocolError` unless a
 * pending read's `basisSeq` — the CT-1910 true-basis shape, absent in the
 * legacy one — has the shape of a position in the log, as `isLogSeq()`
 * decides, and is not past its head. It is in the SERVER's space-log seq
 * space (an accepted-commit `seq`, NOT the session's localSeq space); see
 * {@link PendingRead.basisSeq}. A basis ahead of the log claims knowledge
 * the server never produced. (A basis AT head is legal and yields an empty
 * scan — the same client-trusted claim a confirmed read at head makes.)
 */
const requirePendingReadBasisSeq = (
  engine: Engine,
  read: { id: string; basisSeq?: number },
): void => {
  const { basisSeq } = read;
  if (basisSeq === undefined) {
    return;
  }
  if (!isLogSeq(basisSeq)) {
    throw new ProtocolError(
      debugStr`pending read on $quote${read.id} names a malformed basisSeq: $quote${basisSeq}`,
    );
  }
  if (basisSeq > serverSeq(engine)) {
    throw new ProtocolError(
      debugStr`pending read on $quote${read.id} claims a basisSeq ahead of the log: $quote${basisSeq}`,
    );
  }
};

/**
 * Returns the layers a pending read's `localSeq` names, as an array, and throws
 * `ProtocolError` unless it names at least one and each is an integer other
 * than `-0`, which the SQLite binding throws on.
 */
const pendingReadLayers = (
  read: { id: string; localSeq: number | number[] },
): number[] => {
  const layers = Array.isArray(read.localSeq) ? read.localSeq : [read.localSeq];
  if (layers.length === 0) {
    throw new ProtocolError(
      debugStr`pending read on $quote${read.id} names no localSeq`,
    );
  }
  for (const layer of layers) {
    if (!Number.isInteger(layer) || Object.is(layer, -0)) {
      throw new ProtocolError(
        debugStr`pending read on $quote${read.id} names a malformed localSeq: $quote${layer}`,
      );
    }
  }
  return layers;
};

const resolvePendingReads = (
  engine: Engine,
  scans: ConflictScans,
  sessionKey: string,
  sessionId: SessionId,
  principal: string | undefined,
  branch: BranchName,
  commit: ClientCommit,
  // An identity commit resolves its dependencies but skips the staleness
  // scan: it changes nothing, so a stale basis decides nothing.
  options: { checkStaleness: boolean } = { checkStaleness: true },
): Array<{ localSeq: number; seq: number }> => {
  const resolutions = new Map<number, { localSeq: number; seq: number }>();

  for (const read of commit.reads.pending) {
    // An array localSeq names EVERY pending layer the read's view sat on:
    // each element must have resolved to an accepted commit, and staleness
    // is checked exactly once, from the basis §3.6.3 selects — the declared
    // `basisSeq` when present, else the resolution of the HIGHEST element —
    // the document's top-of-stack layer below the reader, which the array
    // MUST include (03-commit-model.md §3.5). A scalar is the single-layer
    // form.
    const layers = pendingReadLayers(read);
    let basis: { localSeq: number; seq: number } | undefined;
    for (const localSeq of layers) {
      let resolution = resolutions.get(localSeq);
      if (!resolution) {
        const row = engine.statement("selectPendingResolution").get({
          session_id: sessionKey,
          local_seq: localSeq,
        }) as { seq: number } | undefined;
        if (!row) {
          throw new ConflictError(
            `pending dependency not resolved: ${localSeq}`,
          );
        }
        resolution = { localSeq, seq: row.seq };
        resolutions.set(localSeq, resolution);
      }
      if (basis === undefined || localSeq > basis.localSeq) {
        basis = resolution;
      }
    }

    // CT-1910 repair: a reader that names its true confirmed basis is
    // scanned over the FULL interval (basisSeq, head], excluding only the
    // own-session layers its dependency array NAMES — the accepted layers
    // its materialized view included, per its own attestation. An own
    // write the array omits conflicts like a foreign one, so the scan
    // verifies that basisSeq plus the named layers fully account for the
    // doc's durable history at the read path. A legacy reader (no
    // basisSeq) keeps the max-dependency basis, so the over-advance
    // deviation persists for it alone
    // (docs/specs/memory-v2/09-invariants.md, INV-1).
    // `applyCommitTransaction()` has validated the declared basis, whether
    // or not this scan runs: an identity commit's reads are exempt from
    // staleness, not from the protocol.
    const trueBasis = read.basisSeq;
    if (!options.checkStaleness) continue;
    const scanTrueBasis = (afterSeq: number) =>
      findConflictSeq(
        engine,
        scans,
        branch,
        read.id,
        resolveScopeKey(read.scope, { principal, sessionId }),
        afterSeq,
        read.path,
        read.nonRecursive ?? false,
        { sessionKey, namedLocalSeqs: layers },
      );
    let conflictSeq = trueBasis !== undefined
      ? scanTrueBasis(trueBasis)
      : findConflictSeq(
        engine,
        scans,
        branch,
        read.id,
        resolveScopeKey(read.scope, { principal, sessionId }),
        basis!.seq,
        read.path,
        read.nonRecursive ?? false,
      );
    // A named layer the store accepted as an identity wrote nothing, so the
    // foreign write its proof matched stands in the interval as though the
    // reader had not seen it. Where the reader's view of the document is the
    // one that proof was made against, the scan starts at that layer's seq
    // instead (03-commit-model.md §3.6.3). It is looked for only once the
    // declared basis has found a conflict, so a read that validates pays
    // nothing for it.
    if (conflictSeq !== null && trueBasis !== undefined) {
      const identityBasis = identityLayerBasis(
        engine,
        sessionKey,
        branch,
        read,
        layers,
      );
      if (identityBasis > trueBasis) {
        conflictSeq = scanTrueBasis(identityBasis);
      }
    }
    if (conflictSeq !== null) {
      throw new ConflictError(
        `stale pending read: ${read.id} via localSeq ${
          basis!.localSeq
        } conflicted with seq ${conflictSeq}`,
        [{
          of: read.id,
          scope: normalizeScope(read.scope),
          ...(branch === DEFAULT_BRANCH ? {} : { branch }),
          seq: trueBasis ?? basis!.seq,
          conflictSeq,
        }],
      );
    }
  }

  return [...resolutions.values()].sort((a, b) => a.localSeq - b.localSeq);
};

/**
 * Helper for `resolvePendingReads()`, which returns the highest seq at which
 * one of the own-session `layers` a true-basis pending read names was
 * accepted as an identity commit for the read's document, where the reader's
 * view of the document through that layer is the view the identity was proved
 * against, or the read's declared `basisSeq` when no named layer qualifies
 * (03-commit-model.md §3.6.3).
 *
 * An identity commit elides every operation (§3.6.1), so the layer leaves no
 * revision for the staleness scan to exclude, while the write its proof
 * matched is a foreign revision inside the read's interval. The proof
 * established that the stored document at the layer's seq is the one the
 * layer's transaction computed from its own view, and the reader's view
 * through the layer is that document when the layer's operations on it begin
 * with a `set`, whose value is independent of any base, or when the read of
 * the document the proof reconstructed the layer's view from sat on the basis
 * the reader declares, through no own layer the reader does not name. Below
 * that seq the document holds exactly what the reader saw, so nothing there
 * can make the read stale.
 */
const identityLayerBasis = (
  engine: Engine,
  sessionKey: string,
  branch: BranchName,
  read: ClientCommit["reads"]["pending"][number],
  layers: readonly number[],
): number => {
  const basisSeq = read.basisSeq!;
  const scope = normalizeScope(read.scope);
  const sameDocument = (candidate: { id: string; scope?: CellScope }) =>
    candidate.id === read.id && normalizeScope(candidate.scope) === scope;
  let identityBasis = basisSeq;
  for (const localSeq of layers) {
    const row = engine.statement("selectExistingCommit").get({
      session_id: sessionKey,
      local_seq: localSeq,
    }) as CommitRow | undefined;
    if (row === undefined || row.seq <= identityBasis) continue;
    if ((row.branch || DEFAULT_BRANCH) !== branch) continue;
    const layer = decodeTrustedMemoryBoundary(
      engine.commits.originalText(row),
    ) as StoredClientCommit;
    const opIndexes: number[] = [];
    let replayable = true;
    for (const [opIndex, operation] of layer.operations.entries()) {
      if (operation.op === "sqlite" || !sameDocument(operation)) continue;
      if (operation.op !== "set" && operation.op !== "patch") {
        replayable = false;
        break;
      }
      opIndexes.push(opIndex);
    }
    if (!replayable || opIndexes.length === 0) continue;
    const written = new Set(
      (engine.statement("selectCommitRevisions").all({
        commit_seq: row.seq,
      }) as RevisionRow[]).map((revision) => revision.op_index),
    );
    if (opIndexes.some((opIndex) => written.has(opIndex))) continue;
    // The read the identity proof reconstructed the layer's view from, chosen
    // as `applyCommitTransaction()`'s `basisOf()` chooses it: the first
    // pending read of the document, else its first confirmed read on the
    // branch. Another read of the document beside it proved nothing. A layer
    // whose reads the log holds only as a digest elided no `patch`
    // (`applyCommitTransaction()` keeps the reads of every one that did), so
    // its first operation on the document is a `set`, which proves the view
    // without them.
    const provedPending = layer.reads?.pending.find(sameDocument);
    const provedConfirmed = provedPending === undefined
      ? layer.reads?.confirmed.find((candidate) =>
        sameDocument(candidate) && (candidate.branch ?? branch) === branch
      )
      : undefined;
    const viewIsProved = layer.operations[opIndexes[0]].op === "set" ||
      (provedPending !== undefined &&
        provedPending.basisSeq === basisSeq &&
        pendingReadLayers(provedPending).every((named) =>
          layers.includes(named)
        )) ||
      provedConfirmed?.seq === basisSeq;
    if (viewIsProved) identityBasis = row.seq;
  }
  return identityBasis;
};

/** A true-basis read's exclusion of the own-session layers it names. */
type ConflictExclusion = {
  /** The session whose layers the read names. */
  readonly sessionKey: string;

  /** The `localSeq` of each layer the read names. */
  readonly namedLocalSeqs: readonly number[];
};

/**
 * The row {@link SELECT_SET_DELETE_CONFLICT} returns: the newest `set` or
 * `delete` after a basis, or `null` when there is none, and whether a patch
 * follows the basis.
 */
type SetDeleteConflictRow = { seq: number | null; patched: 0 | 1 };

/**
 * What one commit's read validation has learned of the writes to one
 * document, less those one exclusion removes.
 */
type DocumentConflicts = {
  /** What follows each basis a read has named. */
  readonly writesAfter: Map<number, SetDeleteConflictRow>;

  /**
   * Every patch after `basis`, indexed, once a read at `basis` has reached
   * the last of them. It decides a read at `basis` or any later one, which
   * conflicts with the newest patch it matches exactly when that patch is
   * newer than its basis. A read at an earlier basis replaces it with the
   * patches after its own.
   */
  patches?: { readonly basis: number; readonly index: TouchedPathIndex };
};

/**
 * What one commit's read validation has learned, by document and exclusion:
 * one entry per basis for the writes after it, and at most one patch index
 * however many bases the reads name. Valid only while the
 * `revision` table is unchanged, which holds from the first read validated to
 * the commit's first write.
 */
type ConflictScans = Map<string, DocumentConflicts>;

/**
 * Helper for `findConflictSeq()`, which returns the key what it learns of one
 * document and exclusion is kept under, or `undefined` for a read whose branch
 * or entity is not a string. A key built from any other value could join two
 * reads the statements tell apart, so such a read is decided on its own. The
 * layers an exclusion names are keyed as a set, since the statements test
 * membership in them.
 */
const conflictScanKey = (
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
  exclude: ConflictExclusion | undefined,
): string | undefined =>
  typeof branch === "string" && typeof id === "string"
    ? JSON.stringify([
      branch,
      id,
      scopeKey,
      exclude?.sessionKey ?? null,
      exclude === undefined
        ? null
        : [...new Set(exclude.namedLocalSeqs)].sort((a, b) => a - b),
    ])
    : undefined;

/**
 * Returns the `seq` of the write a read at `readPath` on one document
 * conflicts with, or `null` when none does: the newest `set` or `delete` after
 * `afterSeq` when there is one, whatever the read's path, and otherwise the
 * newest patch after `afterSeq` whose touched paths `patchOverlapsRead()` —
 * or, for a shallow read, `patchOverlapsNonRecursiveRead()` — matches against
 * the read.
 *
 * Patches are read newest first and indexed an op at a time, so a read stops
 * at the op it conflicts with and fetches no older row. The cursor is released
 * even on an early return or a decoding error, before the surrounding
 * transaction ends. A scan error and a simultaneous cleanup error are reported
 * together. A read that reaches the last patch leaves its indexes in `scans`,
 * and every later read of the same document and exclusion at that basis or a
 * later one is decided from them in time proportional to its path's depth,
 * whatever the number of patches.
 */
const findConflictSeq = (
  engine: Engine,
  scans: ConflictScans,
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
  afterSeq: number,
  readPath: readonly string[],
  // When true, treat `readPath` as a SHALLOW (shape-only) dependency — conflict
  // only with writes at-or-above it (patchOverlapsNonRecursiveRead). Tier-1
  // (set/delete) stays path-blind even for a shallow read: a whole-doc
  // replace/delete changes the container the shape read observed, so it must
  // still conflict. Only Tier-2 (patch) granularity is refined.
  nonRecursive: boolean = false,
  // True-basis reads (CT-1910): skip writes produced by the own-session
  // layers the read NAMES — the accepted layers whose inclusion in the
  // reader's view the declared array attests. Any own write the array does
  // not name conflicts like a foreign write, whether it is a higher
  // localSeq accepted out of submission order or an omitted predecessor
  // whose write is durable; see the comment on the *_EXCLUDING_SESSION
  // statements.
  exclude?: ConflictExclusion,
): number | null => {
  const own = findConflictSeqOnBranch(
    engine,
    scans,
    branch,
    id,
    scopeKey,
    afterSeq,
    Number.MAX_SAFE_INTEGER,
    readPath,
    nonRecursive,
    exclude,
  );
  // The default branch inherits nothing, which spares its reads the lineage
  // lookup.
  if (own !== null || typeof branch !== "string" || branch === DEFAULT_BRANCH) {
    return own;
  }
  // A fork holds what its ancestors wrote up to each fork point, so a write
  // there after the basis conflicts as one of the fork's own does. An
  // unknown branch has no lineage, and is refused where the commit's branch
  // is resolved.
  let lineage = getLineage(engine, branch);
  while (lineage !== null && lineage.parentBranch !== null) {
    const forkSeq = lineage.forkSeq ?? 0;
    if (afterSeq >= forkSeq) return null;
    const inherited = findConflictSeqOnBranch(
      engine,
      // What a bounded scan learns is not what a scan of the whole branch
      // would, so it is kept apart from those.
      new Map(),
      lineage.parentBranch,
      id,
      scopeKey,
      afterSeq,
      forkSeq,
      readPath,
      nonRecursive,
      exclude,
    );
    if (inherited !== null) return inherited;
    lineage = getLineage(engine, lineage.parentBranch);
  }
  return null;
};

/**
 * Returns whether the history `branch` holds, its own and what it inherits
 * from each ancestor up to the fork point, has a `set` or a `delete` of the
 * instance `scopeKey` of the document `id`.
 */
const hasSetOrDelete = (
  engine: Engine,
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
): boolean => {
  let from: BranchName | null = branch;
  let throughSeq = Number.MAX_SAFE_INTEGER;
  while (from !== null) {
    const row = engine.statement("selectSetDeleteConflict").get({
      branch: from,
      id,
      scope_key: scopeKey,
      after_seq: 0,
      through_seq: throughSeq,
    }) as SetDeleteConflictRow;
    if (row.seq !== null) return true;
    const lineage = requireLineage(engine, from);
    throughSeq = Math.min(throughSeq, lineage.forkSeq ?? 0);
    from = lineage.parentBranch;
  }
  return false;
};

/**
 * Helper for `findConflictSeq()`, which decides a read against the writes
 * `branch` itself holds after `afterSeq` and through `throughSeq`.
 */
const findConflictSeqOnBranch = (
  engine: Engine,
  scans: ConflictScans,
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
  afterSeq: number,
  throughSeq: number,
  readPath: readonly string[],
  nonRecursive: boolean,
  exclude: ConflictExclusion | undefined,
): number | null => {
  const key = conflictScanKey(branch, id, scopeKey, exclude);
  let document = key === undefined ? undefined : scans.get(key);
  if (key !== undefined && document === undefined) {
    document = { writesAfter: new Map() };
    scans.set(key, document);
  }

  const setDeleteStatement = exclude === undefined
    ? engine.statement("selectSetDeleteConflict")
    : engine.statement("selectSetDeleteConflictExcludingSession");
  const patchStatement = exclude === undefined
    ? engine.statement("selectPatchConflicts")
    : engine.statement("selectPatchConflictsExcludingSession");
  const params = {
    branch,
    id,
    scope_key: scopeKey,
    after_seq: afterSeq,
    through_seq: throughSeq,
    ...(exclude === undefined ? {} : {
      exclude_session: exclude.sessionKey,
      named_local_seqs: JSON.stringify(exclude.namedLocalSeqs),
    }),
  };

  let writesAfter = document?.writesAfter.get(afterSeq);
  if (writesAfter === undefined) {
    writesAfter = setDeleteStatement.get(params) as SetDeleteConflictRow;
    document?.writesAfter.set(afterSeq, writesAfter);
  }
  if (writesAfter.seq !== null) {
    return writesAfter.seq;
  }
  if (!writesAfter.patched) {
    return null;
  }

  // Kept patches decide a read by comparing `seq`s here, which agrees with the
  // statements' `seq > :after_seq` because every basis is a safe integer: a
  // seq the engine assigned, or one a read names, which
  // `applyCommitTransaction()` refuses in any other form.
  const kept = document?.patches;
  if (kept !== undefined && kept.basis <= afterSeq) {
    const seq = kept.index.newestMatching(readPath, nonRecursive);
    return seq !== undefined && seq > afterSeq ? seq : null;
  }

  const index = new TouchedPathIndex();
  let exhausted = false;
  // `using` retains both errors in a `SuppressedError` if the scan and its
  // cleanup fail, rather than replacing the scan error with the cleanup error.
  using cleanup = new DisposableStack();
  // This guard is needed until the pinned driver resets iterators on early exit:
  // https://github.com/denodrivers/sqlite3/issues/163
  cleanup.defer(() => {
    if (!exhausted) {
      // `@db/sqlite` 0.13.0 resets an `iter()` statement only on exhaustion,
      // so closing its generator can leave a cursor alive after rollback.
      // `get()` resets before querying; this bound matches no valid seq,
      // releasing the cursor with one index probe and no older row copies.
      patchStatement.get({
        ...params,
        after_seq: Number.MAX_SAFE_INTEGER,
        through_seq: Number.MAX_SAFE_INTEGER,
      });
    }
  });
  for (
    const conflict of patchStatement.iter(params) as Iterable<{
      seq: number;
      data: ValueCell;
    }>
  ) {
    for (const patch of decodeStoredPatchList(engine, conflict.data)) {
      const leaves = touchedLeafPathsForPatch(patch);
      const changesKeys = patchOpChangesParentKeySet(patch);
      for (const path of leaves) index.add(path, conflict.seq, changesKeys);
      const seq = index.newestMatching(readPath, nonRecursive);
      if (seq !== undefined) {
        return seq;
      }
    }
  }
  exhausted = true;
  if (document !== undefined) {
    document.patches = { basis: afterSeq, index };
  }
  return null;
};

/**
 * Returns whether an op of `patches` touches a leaf path overlapping
 * `readPath`: the definition of a patch conflicting with a recursive read,
 * which `findConflictSeq()` decides for a commit's reads.
 *
 * The touched paths are _leaf-only_ (no add/remove/move parent-path
 * injection), the discipline `touchedLeafPathsForPatch()` applies to the
 * scheduler reader-dirty index as well. For a recursive read the injected
 * parent is _redundant_ (bidirectional `pathsOverlap()` already matches a
 * container reader against the leaf write, since the container read is a
 * prefix of the leaf) and _harmful_ (the parent prefix-matches every disjoint
 * sibling reader — e.g. a distinct-key writer's own-key/diff and
 * link-resolution reads — manufacturing a write-contention over-conflict).
 * Same-key writes conflict (the leaf exactly matches an own-key read), and so
 * do whole-container readers (their read prefixes the leaf). Keyset/shape
 * readers are matched by `patchOverlapsNonRecursiveRead()`, which keeps the
 * parent injection.
 */
export const patchOverlapsRead = (
  patches: readonly PatchOp[],
  readPath: readonly string[],
): boolean => {
  // `findConflictSeq()` decides this, and the predicate below, from a
  // `TouchedPathIndex` over the same touched paths rather than by calling
  // either, so a change to one is a change to that index too. A test in
  // `engine-conflicts.test.ts` holds the two together.
  return patches.some((patch) =>
    touchedLeafPathsForPatch(patch).some((path) => pathsOverlap(path, readPath))
  );
};

/**
 * Returns whether an op of `patches` touches `readPath` or an ancestor of it:
 * the definition of a patch conflicting with a _shallow_ (nonRecursive /
 * shape-only) read, which `findConflictSeq()` decides for a commit's reads. A
 * shape read at `readPath` observed the container's key-set / existence but
 * not its descendants' deep values, so it conflicts only with a write touching
 * `readPath` itself or an _ancestor_ of it: `isPrefixPath(touched, readPath)`.
 * The touched paths are the parent-injecting `touchedPathsForPatch()`: a key
 * add/remove injects the patch's parent path, which equals `readPath` for a
 * direct child mutation, so a keyset reader conflicts with key add/remove (the
 * shape it observed changed). A disjoint deep-value `replace` strictly _below_
 * `readPath` touches no ancestor, so it does not conflict.
 */
export const patchOverlapsNonRecursiveRead = (
  patches: readonly PatchOp[],
  readPath: readonly string[],
): boolean => {
  return patches.some((patch) =>
    touchedPathsForPatch(patch).some((path) => isPrefixPath(path, readPath))
  );
};

/** Why the revisions of one instance above a seq touched every path. */
export type RevisionsTouchedWholeReason =
  /** One of them is a `set`, which replaced the document. */
  | "set"
  /** One of them is a `delete`. */
  | "delete"
  /** The instance did not exist at the seq, so one of them made it. */
  | "first"
  /** One of them holds an operation whose paths cannot be read. */
  | "unreadable"
  /** They pass the bound on the revisions or the bytes of patch data read. */
  | "revisions";

/** What the revisions of one instance above a seq wrote. */
export type RevisionsTouched =
  /** One of them touched every path. `seq` is the newest such revision. */
  | { whole: true; seq: number; reason: RevisionsTouchedWholeReason }
  | {
    whole: false;

    /**
     * The first component of each path touched, `""` for the document's
     * root, each with the seq of the newest revision that touched a path
     * that begins with it.
     */
    roots: ReadonlyMap<string, number>;

    /**
     * Returns the seq of the newest revision that touched a path matching
     * `path`, read deep or `shallow`, or `undefined` when none did. The
     * match is the one that decides whether a commit's read of `path`
     * conflicts with a stored patch (`findConflictSeq()`).
     */
    newestMatching(
      path: readonly string[],
      shallow: boolean,
    ): number | undefined;
  };

/**
 * The newest seqs of the revisions {@link revisionsTouchedSince} is asked
 * about, newest first, at most `:revisions`: one more than its bound, so
 * that a long history is not read to find that it passes the bound.
 */
const SELECT_REVISIONS_TOUCHED_SEQS = `
SELECT DISTINCT seq
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq > :after_seq
  AND seq <= :through_seq
ORDER BY seq DESC
LIMIT :revisions
`;

/**
 * The size of each patch of the revisions {@link revisionsTouchedSince} is
 * asked about, read once their count is within its bound: the byte length of
 * a patch held as text, and the id of the value object that holds any other.
 */
const SELECT_REVISIONS_TOUCHED_PATCH_SIZES = `
SELECT
  CASE WHEN typeof(data) = 'integer' THEN data END AS vid,
  CASE WHEN typeof(data) = 'integer' THEN 0
    ELSE COALESCE(length(CAST(data AS BLOB)), 0) END AS bytes
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq > :after_seq
  AND seq <= :through_seq
  AND op = 'patch'
`;

/**
 * Helper for {@link revisionsTouchedSince}, which returns the bytes of patch
 * data one row of `SELECT_REVISIONS_TOUCHED_PATCH_SIZES` stands for. A value
 * object the store does not hold counts as none: reading its revision's
 * operations fails in turn, and that function reports the revision.
 */
const touchedPatchBytes = (
  engine: Engine,
  size: { vid: number | null; bytes: number },
): number => {
  if (size.vid === null) return size.bytes;
  try {
    return engine.values.rowByteLength(size.vid);
  } catch {
    return 0;
  }
};

/** The revisions {@link revisionsTouchedSince} reads, newest first. */
const SELECT_REVISIONS_TOUCHED = `
SELECT seq, op, CASE WHEN op = 'patch' THEN data END AS data
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq > :after_seq
  AND seq <= :through_seq
ORDER BY seq DESC, op_index DESC
`;

/** The operation of the newest revision of an instance at or below a seq. */
const SELECT_OP_AT_OR_BELOW = `
SELECT op
FROM revision
WHERE branch = :branch
  AND id = :id
  AND scope_key = :scope_key
  AND seq <= :seq
ORDER BY seq DESC, op_index DESC
LIMIT 1
`;

/**
 * Returns what the revisions of the instance `(id, scopeKey)` on the default
 * branch above `afterSeq`, and at or below `throughSeq` where it is given,
 * wrote, or `undefined` when there are none. A `set`, a `delete`, a revision
 * of an instance that did not exist at `afterSeq`, and an operation whose
 * paths cannot be read each touch every path. `limit` bounds the revisions
 * and the bytes of patch data read, past which every path is returned as
 * touched.
 *
 * The paths are indexed as `findConflictSeq()` indexes a commit's: a patch's
 * leaf paths for a deep read, and those with the parent of a key an operation
 * adds or removes for a shallow one. A stored patch at an array index is
 * matched as that function matches it (08-conflict-granularity.md).
 */
export const revisionsTouchedSince = (
  engine: Engine,
  options: {
    id: string;
    scopeKey: string;
    afterSeq: number;
    throughSeq?: number;
    limit: { revisions: number; bytes: number };
  },
): RevisionsTouched | undefined => {
  const params = {
    branch: DEFAULT_BRANCH,
    id: options.id,
    scope_key: options.scopeKey,
    after_seq: options.afterSeq,
    through_seq: options.throughSeq ?? Number.MAX_SAFE_INTEGER,
  };
  const seqs = engine.prepare(SELECT_REVISIONS_TOUCHED_SEQS).all({
    ...params,
    revisions: options.limit.revisions + 1,
  }) as Array<{ seq: number }>;
  if (seqs.length === 0) return undefined;
  const newest = seqs[0].seq;
  if (seqs.length > options.limit.revisions) {
    return { whole: true, seq: newest, reason: "revisions" };
  }
  let bytes = 0;
  for (
    const size of engine.prepare(SELECT_REVISIONS_TOUCHED_PATCH_SIZES).all(
      params,
    ) as Array<{ vid: number | null; bytes: number }>
  ) {
    bytes += touchedPatchBytes(engine, size);
  }
  if (bytes > options.limit.bytes) {
    return { whole: true, seq: newest, reason: "revisions" };
  }
  const rows = engine.prepare(SELECT_REVISIONS_TOUCHED).all(params) as Array<
    { seq: number; op: string; data: ValueCell }
  >;
  const index = new TouchedPathIndex();
  const roots = new Map<string, number>();
  for (const { seq, op, data } of rows) {
    if (op === "set" || op === "delete") {
      return { whole: true, seq, reason: op };
    }
    if (op !== "patch") return { whole: true, seq, reason: "unreadable" };
    let patches: PatchOp[];
    let touched: Array<{ leaves: string[][]; changesKeys: boolean }>;
    // A revision whose operations do not decode, or name a kind or a path
    // this build does not read, says nothing of where it wrote, which is an
    // answer here: it touched every path.
    try {
      patches = decodeStoredPatchList(engine, data);
      touched = patches.map((patch) => {
        const leaves = touchedLeafPathsForPatch(patch);
        return { leaves, changesKeys: patchOpChangesParentKeySet(patch) };
      });
    } catch {
      return { whole: true, seq, reason: "unreadable" };
    }
    for (const { leaves, changesKeys } of touched) {
      for (const path of leaves) {
        index.add(path, seq, changesKeys);
        const root = path[0] ?? "";
        if (!roots.has(root)) roots.set(root, seq);
      }
    }
  }
  const before = engine.prepare(SELECT_OP_AT_OR_BELOW).get({
    branch: params.branch,
    id: params.id,
    scope_key: params.scope_key,
    seq: params.after_seq,
  }) as { op: string } | undefined;
  if (before === undefined || before.op === "delete") {
    return { whole: true, seq: rows[rows.length - 1].seq, reason: "first" };
  }
  return {
    whole: false,
    roots,
    newestMatching: (path, shallow) => index.newestMatching(path, shallow),
  };
};

const touchedPathsForPatch = (
  patch: PatchOp,
  leaves: string[][] = touchedPointerPaths(patch),
): string[][] => {
  // Ops that change the parent container's key-set — the structural ops
  // (add/remove/move) and a mergeable op that materialized a previously-absent
  // path (its `createsKey` flag) — also touch the parent, so a shape-only
  // reader of the parent must be invalidated. Ops that only change a value at an
  // already-present path touch only the leaf/array path, which such a reader
  // already prefixes.
  return patchOpChangesParentKeySet(patch)
    ? [...leaves, ...leaves.map((path) => parentPath(path))]
    : leaves;
};

// The EXACT changed leaf paths of a patch — without the ancestor/parent paths
// that `touchedPathsForPatch` adds for add/remove/move. Used by BOTH the
// scheduler reader-dirty index (`schedulerWriteAddressesForRevisions`) and the
// commit-conflict check (`patchOverlapsRead()`, and the index
// `findConflictSeq()` decides it from).
//
// `touchedPathsForPatch` emits a patch's parent path so that whole-container
// reads are invalidated when a key is added/removed. For structural-overlap
// matching that parent path is both REDUNDANT and HARMFUL:
//   - Redundant: bidirectional prefix overlap already matches a reader of the
//     container (e.g. read `["value"]`) against the LEAF write
//     (e.g. `["value","plusOne"]`) — the container read is a prefix of the leaf —
//     so shape/whole-object readers are caught by the leaf alone.
//   - Harmful: the parent write (e.g. `["value"]`) ALSO prefix-matches every
//     disjoint SIBLING reader (`["value","doubled"]`, ...), whose value did not
//     change. The structural match has no way to tell the sibling is unchanged,
//     so it over-fires: spurious reload re-runs for the scheduler index
//     (CT-1623), and spurious commit conflicts for distinct-key writers (the
//     write-contention drops). Emitting only the leaf paths keeps every correct
//     match and drops the spurious sibling match. Keyset/shape (nonRecursive)
//     readers, which DO need to see key add/remove, are matched by a separate
//     path that retains `touchedPathsForPatch`'s parent injection.
const touchedLeafPathsForPatch = (patch: PatchOp): string[][] =>
  touchedPointerPaths(patch);

/**
 * The revisions the commit `commitSeq` stored, as applying its `operations`
 * returned them. A stored revision does not record whether the engine derived
 * it ({@link AppliedRevision.derived}), so that is read off what the engine
 * derives: a revision of an anchors document that the operation at its index
 * does not name, and any revision an `apply-op` left of a document other
 * than its field's, which is the anchors document or the schema document its
 * envelope names.
 */
const selectCommitRevisions = (
  engine: Engine,
  commitSeq: number,
  operations: readonly Operation[],
): AppliedRevision[] => {
  const rows = engine.statement("selectCommitRevisions").all({
    commit_seq: commitSeq,
  }) as RevisionRow[];
  return rows.map((row) => {
    const operation = operations[row.op_index];
    const base = {
      id: row.id,
      scope: scopeOfScopeKey(row.scope_key),
      scopeKey: row.scope_key,
      branch: row.branch,
      seq: row.seq,
      opIndex: row.op_index,
      commitSeq: row.commit_seq,
      op: row.op,
      ...(operation !== undefined && operation.op !== "sqlite" &&
          operation.id !== row.id &&
          (isOperationAnchorsDocId(row.id) || operation.op === "apply-op")
        ? { derived: true as const }
        : {}),
    } satisfies Omit<AppliedRevision, "document" | "patches">;
    if (row.op === "set") {
      return {
        ...base,
        document: decodeStoredDocument(engine, row.data),
      } satisfies AppliedRevision;
    }
    if (row.op === "patch") {
      return {
        ...base,
        patches: decodeStoredPatchList(engine, row.data),
      } satisfies AppliedRevision;
    }
    return base as AppliedRevision;
  });
};

const materializeSnapshots = (
  engine: Engine,
  branch: BranchName,
  revisions: readonly AppliedRevision[],
): void => {
  if (engine.snapshotInterval <= 0) {
    return;
  }

  // Only an entity whose newest revision is a patch can need a snapshot, and
  // the commit's last revision of each entity is its newest.
  const newest = new Map<string, AppliedRevision>();
  for (const revision of revisions) {
    newest.set(revisionKey(branch, revision.id, revision.scopeKey), revision);
  }
  for (const revision of newest.values()) {
    if (revision.op === "patch") {
      maybeMaterializeSnapshot(engine, branch, revision.id, revision.scopeKey);
    }
  }
};

const rejectStoredSyncSchemaRef = (
  document: EntityDocument | undefined,
): void => {
  const ref = findSyncSchemaRef(document);
  if (ref !== undefined) {
    throw new ProtocolError(
      `memory v2 documents may not persist reserved wire schema reference: ${ref}`,
    );
  }
};

const validateStoredSyncSchemaRefs = (
  engine: Engine,
  branch: BranchName,
  revisions: readonly AppliedRevision[],
  serializedCommit: string,
): void => {
  // Every string a set document or patch operation carries appears verbatim
  // in the commit's serialization (already computed for the commit log), so
  // a commit whose serialization lacks both reserved prefixes can only put a
  // reference into a schema position via a JSON Patch move relocating a
  // string that already exists in the stored pre-state.
  const commitMayIntroduceRef = containsReservedSchemaRefSubstring(
    serializedCommit,
  );

  // Entities whose patches need post-state validation, keyed by revision key,
  // preserving this commit's revision order per entity.
  const statefulEntities = new Map<string, AppliedRevision[]>();

  for (const revision of revisions) {
    if (revision.op === "set" && commitMayIntroduceRef) {
      rejectStoredSyncSchemaRef(revision.document);
    }
    // Every revision here is set/patch/delete: sqlite operations never enter
    // the revisions list (see applyCommitTransaction).
    const key = revisionKey(
      branch,
      revision.id,
      revision.scopeKey ?? DEFAULT_SCOPE_KEY,
    );
    const isCandidatePatch = revision.op === "patch" &&
      (revision.patches?.some((patch) => patch.op === "move") === true ||
        (commitMayIntroduceRef &&
          containsSyncSchemaRefString(revision.patches)));
    const group = statefulEntities.get(key);
    if (group !== undefined) {
      // Once an entity is stateful, every later revision participates in the
      // replay so each intermediate stored state is validated.
      group.push(revision);
      continue;
    }
    if (isCandidatePatch) {
      // Earlier same-commit revisions of this entity are irrelevant history:
      // a set baseline is re-established by the replay's reconstruction.
      statefulEntities.set(key, [revision]);
    }
  }

  for (const group of statefulEntities.values()) {
    validateStatefulEntityRevisions(
      engine,
      branch,
      group,
      commitMayIntroduceRef,
    );
  }
};

/** Replays one entity's in-commit revisions, validating each stored state.
 *  Reconstructs the pre-state at most once per entity (and not at all when
 *  neither the commit nor any stored source row can contain a reserved
 *  reference), keeping validation linear in this commit's patch count. */
const validateStatefulEntityRevisions = (
  engine: Engine,
  branch: BranchName,
  entityRevisions: readonly AppliedRevision[],
  commitMayIntroduceRef: boolean,
): void => {
  const first = entityRevisions[0];
  const scopeKey = first.scopeKey ?? DEFAULT_SCOPE_KEY;
  if (
    !commitMayIntroduceRef &&
    !storedEntitySourcesMayContainRef(engine, {
      id: first.id,
      scopeKey,
      branch,
      seq: first.seq,
      opIndex: first.opIndex,
    })
  ) {
    // A move can only relocate an existing string, and every string in the
    // stored pre-state appears verbatim in some stored source row.
    return;
  }

  let document: EntityDocument | undefined;
  for (const revision of entityRevisions) {
    if (revision.op === "set") {
      document = revision.document;
      // Already validated by the set path when the commit can introduce a
      // reference; a clean commit's set document cannot contain one.
      continue;
    }
    if (revision.op !== "patch") {
      // A delete tombstones the entity: later in-commit patches start empty.
      document = emptyEntityDocument();
      continue;
    }
    document = document === undefined
      ? reconstructPatchedDocument(engine, {
        id: revision.id,
        scopeKey,
        branch,
        seq: revision.seq,
        opIndex: revision.opIndex,
      }).document
      : applyPatchToDocument(document, revision.patches ?? []);
    rejectStoredSyncSchemaRef(document);
  }
};

/**
 * The two rows a reconstruction at `(seq, opIndex)` can start from: the
 * newest snapshot at or before `seq` — strictly before it under
 * `snapshotBelow`, for a reconstruction at a row that is not its commit's
 * last on the document — and the newest `set` or `delete` at or before the
 * revision but no older than that snapshot. A base older than the
 * snapshot never wins the choice between them (the snapshot already holds its
 * effect and every patch since), so the base lookup is bounded below by the
 * snapshot's seq rather than walking the document's whole patch history to
 * find a `set` it would then discard.
 */
const latestBaseAndSnapshot = (
  engine: Engine,
  options: {
    branch: BranchName;
    id: EntityId;
    scopeKey: string;
    seq: number;
    opIndex: number;
    /** Consider only snapshots strictly before `seq`: the reconstruction is
     * at an exact row rather than at the end of its commit. */
    snapshotBelow?: boolean;
  },
): { baseRow: ReadRow | undefined; snapshotRow: SnapshotRow | undefined } => {
  const { branch, id, scopeKey, seq, opIndex } = options;
  const snapshotStatement = options.snapshotBelow
    ? engine.statement("selectLatestSnapshotBelow")
    : engine.statement("selectLatestSnapshot");
  const snapshotRow = snapshotStatement.get({
    branch,
    id,
    scope_key: scopeKey,
    seq,
  }) as SnapshotRow | undefined;
  const baseRow = engine.statement("selectLatestBase").get({
    branch,
    id,
    scope_key: scopeKey,
    seq,
    op_index: opIndex,
    floor: snapshotRow?.seq ?? 0,
  }) as ReadRow | undefined;
  return { baseRow, snapshotRow };
};

/** Substring probe over the serialized rows reconstruction would read — the
 *  latest set/snapshot base and the patch span — without decoding any of
 *  them. A negative answer proves the reconstructed pre-state cannot contain
 *  a reserved reference. */
const storedEntitySourcesMayContainRef = (
  engine: Engine,
  options: {
    id: EntityId;
    scopeKey: string;
    branch: BranchName;
    seq: number;
    opIndex: number;
  },
): boolean => {
  const { id, scopeKey, branch, seq, opIndex } = options;
  const { baseRow, snapshotRow } = latestBaseAndSnapshot(engine, {
    branch,
    id,
    scopeKey,
    seq,
    opIndex,
  });

  let baseSeq = 0;
  let baseOpIndex = -1;
  let baseMayContain = false;
  if (snapshotRow && (!baseRow || snapshotRow.seq >= baseRow.seq)) {
    baseSeq = snapshotRow.seq;
    baseOpIndex = Number.MAX_SAFE_INTEGER;
    baseMayContain = engine.values.rowMayContainReservedSchemaRef(
      snapshotRow.value,
    );
  } else if (baseRow) {
    baseSeq = baseRow.seq;
    baseOpIndex = baseRow.op_index;
    baseMayContain = baseRow.op === "set" &&
      engine.values.rowMayContainReservedSchemaRef(baseRow.data);
  }
  if (baseMayContain) return true;
  // With no base on this branch the pre-state starts from the document the
  // branch inherits, whose rows this probe does not read.
  if (
    !snapshotRow && !baseRow && branch !== DEFAULT_BRANCH &&
    requireLineage(engine, branch).parentBranch !== null
  ) {
    return true;
  }

  const patches = engine.statement("selectPatches").all({
    branch,
    id,
    scope_key: scopeKey,
    base_seq: baseSeq,
    base_op_index: baseOpIndex,
    seq,
    op_index: opIndex,
  }) as Array<{ data: ValueCell }>;
  return patches.some((patch) =>
    engine.values.rowMayContainReservedSchemaRef(patch.data)
  );
};

const maybeMaterializeSnapshot = (
  engine: Engine,
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
): void => {
  const current = readStateForScopeKey(engine, { id, scopeKey, branch });
  if (current === null || current.document === null || current.op !== "patch") {
    return;
  }

  const baseSeq = latestMaterializationSeq(
    engine,
    branch,
    id,
    scopeKey,
    current.seq,
  );
  const patchCount = (
    engine.statement("selectPatchCount").get({
      branch,
      id,
      scope_key: scopeKey,
      after_seq: baseSeq,
      seq: current.seq,
    }) as { count: number }
  ).count;
  if (patchCount < engine.snapshotInterval) {
    return;
  }

  engine.statement("insertSnapshot").run({
    branch,
    id,
    scope_key: scopeKey,
    seq: current.seq,
    value: engine.values.storeRowText(encodeMemoryBoundary(current.document)),
  });
  compactSnapshots(engine, branch, id, scopeKey);
};

const compactSnapshots = (
  engine: Engine,
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
): void => {
  if (engine.snapshotRetention <= 0) {
    return;
  }
  engine.statement("deleteOldSnapshots").run({
    branch,
    id,
    scope_key: scopeKey,
    retention: engine.snapshotRetention,
  });
};

const latestMaterializationSeq = (
  engine: Engine,
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
  seq: number,
): number => {
  const { baseRow, snapshotRow } = latestBaseAndSnapshot(engine, {
    branch,
    id,
    scopeKey,
    seq,
    opIndex: Number.MAX_SAFE_INTEGER,
  });
  return Math.max(baseRow?.seq ?? 0, snapshotRow?.seq ?? 0);
};

/**
 * The document a stored revision row produces: the state after exactly that
 * row, and before any later operation the same commit applied to the
 * document.
 *
 * {@link read} at a seq returns the state after the whole commit, which is
 * what every reader wants: a commit's operations on one document land
 * together. One caller wants the row instead — the compaction tool
 * (docs/plans/compact-space.md, §1 option (a)), when a bounded cut falls
 * between two operations of one commit on one document and the boundary it
 * materializes must hold the state the kept operations then replay over. A
 * snapshot at the row's own seq holds the state after the commit's last
 * operation, so the reconstruction starts from a snapshot strictly below the
 * seq, or from the newest `set` or `delete` before the row, and replays the
 * patches up to and including the row. Throws when no such row exists.
 */
export const readRevision = (
  engine: Engine,
  options: {
    branch?: BranchName;
    id: EntityId;
    scopeKey?: string;
    seq: number;
    opIndex: number;
  },
): EntityDocument | null => {
  const branch = options.branch ?? DEFAULT_BRANCH;
  const scopeKey = options.scopeKey ?? DEFAULT_SCOPE_KEY;
  const row = engine.statement("selectRevisionRow").get({
    branch,
    id: options.id,
    scope_key: scopeKey,
    seq: options.seq,
    op_index: options.opIndex,
  }) as ReadRow | undefined;
  if (row === undefined) {
    throw new Error(
      `no revision of ${options.id} at seq ${options.seq} op_index ${options.opIndex}`,
    );
  }
  switch (row.op) {
    case "set":
      return decodeStoredDocument(engine, row.data);
    case "delete":
      return null;
    case "patch":
      return reconstructPatchedDocument(engine, {
        id: options.id,
        scopeKey,
        branch,
        seq: row.seq,
        opIndex: row.op_index,
        exact: true,
      }).document;
    default:
      throw new Error(`unexpected stored revision op: ${row.op}`);
  }
};

const reconstructPatchedDocument = (
  engine: Engine,
  options: {
    id: EntityId;
    scopeKey: string;
    branch: BranchName;
    seq: number;
    opIndex: number;
    /** Reconstruct the state after exactly this row; see
     * {@link readRevision} for why a snapshot at the row's own seq is then
     * not a base. */
    exact?: boolean;
  },
): { document: EntityDocument; encodedBytes: number } => {
  const { id, scopeKey, branch, seq, opIndex } = options;
  const { baseRow, snapshotRow } = latestBaseAndSnapshot(engine, {
    branch,
    id,
    scopeKey,
    seq,
    opIndex,
    snapshotBelow: options.exact === true,
  });

  let baseSeq = 0;
  let baseOpIndex = -1;
  if (snapshotRow && (!baseRow || snapshotRow.seq >= baseRow.seq)) {
    baseSeq = snapshotRow.seq;
    baseOpIndex = Number.MAX_SAFE_INTEGER;
  } else if (baseRow) {
    baseSeq = baseRow.seq;
    baseOpIndex = baseRow.op_index;
  }

  const patches = engine.statement("selectPatches").all({
    branch,
    id,
    scope_key: scopeKey,
    base_seq: baseSeq,
    base_op_index: baseOpIndex,
    seq,
    op_index: opIndex,
  }) as Array<{ data: ValueCell; seq: number; op_index: number }>;

  // A cached revision is an immutable prefix of this exact branch, scope,
  // and operation range. Replaying its suffix preserves frozen subtrees
  // instead of decoding and rebuilding the prefix at every commit.
  //
  // `encodedBytes` is what the document cache weighs the result by: the
  // result itself, as it would be stored. No row the reconstruction read
  // bounds it — additive patches accumulate past any one of them — and a
  // replay-cost sum overstates it several times over (a Topics piece replayed
  // from a base and five near-whole patches decodes ~300 KB to retain ~55).
  // It starts as the exact weight of wherever the replay begins, and each
  // patch adds what it grew the document by.
  let document: EntityDocument | undefined;
  let encodedBytes = 0;
  let replayFrom = 0;
  for (let index = patches.length - 1; index >= 0; index--) {
    const patch = patches[index];
    const cached = cachedDocumentForRevision(
      engine,
      documentCacheKey(
        branch,
        id,
        scopeKey,
        patch.seq,
        patch.op_index,
        "patch",
        cellKey(patch.data),
      ),
    );
    if (cached?.document !== undefined && cached.document !== null) {
      engine.documentCacheStats.resumes++;
      document = cached.document;
      encodedBytes = cached.weight;
      replayFrom = index + 1;
      break;
    }
  }
  if (document === undefined) {
    if (snapshotRow && snapshotRow.seq === baseSeq) {
      // A snapshot is written from the revision its seq ended at, which the
      // commit writing it had just read, so that revision is usually cached.
      // The row is that revision encoded, so its length weighs the document
      // exactly whichever of the two it comes from.
      const snapshotted = cachedSnapshottedRevision(
        engine,
        { id, scopeKey, branch },
        snapshotRow.seq,
      );
      if (snapshotted !== undefined) engine.documentCacheStats.resumes++;
      document = snapshotted ??
        decodeStoredDocument(engine, snapshotRow.value);
      encodedBytes = engine.values.rowByteLength(snapshotRow.value);
    } else if (baseRow?.op === "set") {
      const cachedBase = cachedDocumentForRevision(
        engine,
        documentCacheKey(
          branch,
          id,
          scopeKey,
          baseRow.seq,
          baseRow.op_index,
          baseRow.op,
          cellKey(baseRow.data),
        ),
      );
      document = cachedBase?.document ??
        decodeStoredDocument(engine, baseRow.data);
      encodedBytes = cachedBase?.weight ??
        engine.values.rowByteLength(baseRow.data);
    } else {
      // With no base on this branch, the patches were written over the
      // document the branch inherits, which its parent holds as of the fork
      // point.
      const lineage = baseRow === undefined && branch !== DEFAULT_BRANCH
        ? requireLineage(engine, branch)
        : null;
      const forkSeq = lineage?.forkSeq ?? 0;
      const inherited = lineage !== null && lineage.parentBranch !== null
        ? readStateForScopeKey(engine, {
          id,
          scopeKey,
          branch: lineage.parentBranch,
          seq: forkSeq,
        })?.document
        : undefined;
      document = inherited ?? emptyEntityDocument();
      encodedBytes = encodedByteLength(document);
    }
  }

  // `encodedBytes` stays the weight of `document` for as long as each patch
  // can be weighed by what it changed; after one that cannot, only the result
  // is weighed, by encoding it whole.
  let carried = true;
  for (const patch of patches.slice(replayFrom)) {
    engine.documentCacheStats.patchReplays++;
    const previous = document;
    document = applyPatchToDocument(
      document,
      decodeStoredPatchList(engine, patch.data),
    );
    const growth = carried ? replayedGrowth(previous, document) : undefined;
    if (growth === undefined) {
      carried = false;
    } else {
      encodedBytes += growth;
    }
  }

  return {
    document,
    encodedBytes: carried ? encodedBytes : encodedByteLength(document),
  };
};

/**
 * Helper for {@link reconstructPatchedDocument}, which returns how many more
 * UTF-8 bytes `document` takes than `previous` when each is encoded as
 * stored, where `document` is `previous` with one stored patch applied — or
 * `undefined` when the patch cannot be weighed by what it changed, and the
 * result is to be weighed whole.
 *
 * It cannot be once weighing the pieces would encode more of them than
 * {@link MAX_GROWTH_ENCODES}, and it cannot be when the codec refuses a
 * piece: a revision the replay only passes through can hold a key the
 * runtime reserves, which a later patch removes. Nothing but the result is
 * ever stored, and the codec's answer about the result is the one that
 * counts.
 */
const replayedGrowth = (
  previous: EntityDocument,
  document: EntityDocument,
): number | undefined => {
  try {
    return encodedGrowth(previous, document, {
      remaining: MAX_GROWTH_ENCODES,
    });
  } catch {
    return undefined;
  }
};

/**
 * Helper for {@link reconstructPatchedDocument}, which returns the cached
 * document a snapshot at `seq` holds — the last revision the branch itself
 * wrote at that seq — or `undefined` when the cache does not hold it, or the
 * branch wrote nothing at that seq.
 */
const cachedSnapshottedRevision = (
  engine: Engine,
  { id, scopeKey, branch }: {
    id: EntityId;
    scopeKey: string;
    branch: BranchName;
  },
  seq: number,
): EntityDocument | undefined => {
  const row = engine.statement("selectAtSeqLocal").get({
    branch,
    id,
    scope_key: scopeKey,
    seq,
  }) as ReadRow | undefined;
  const cached = row?.seq === seq
    ? cachedDocumentForRevision(
      engine,
      documentCacheKey(
        branch,
        id,
        scopeKey,
        row.seq,
        row.op_index,
        row.op,
        cellKey(row.data),
      ),
    )
    : undefined;
  return cached?.document ?? undefined;
};

/** Encoded UTF-8 bytes of `value` encoded as stored. */
const encodedByteLength = (value: FabricValue): number =>
  storedByteLength(encodeMemoryBoundary(value));

/**
 * How many values {@link encodedGrowth} encodes for one patch before the
 * revision is weighed by encoding it whole instead. A patch that rewrites a
 * list element by element reaches it, and past it the pieces cost more than
 * the whole.
 */
const MAX_GROWTH_ENCODES = 64;

/** What is left of {@link MAX_GROWTH_ENCODES} for the patch being weighed. */
type GrowthBudget = { remaining: number };

/**
 * Helper for {@link replayedGrowth}, which returns how many more UTF-8 bytes
 * `after` takes than `before` when each is encoded as stored. Throws once
 * `budget` is spent, or when the codec refuses a piece.
 *
 * The two share every subtree the patch did not reach, which the walk passes
 * over by identity, encoding only what differs. The result is exact, because
 * the walk descends only where the encoding composes — a record none of whose
 * keys starts with `/`, and an array with no hole — and encodes each side of
 * any other pair whole. It keeps no guard against a cycle, which no stored
 * document holds.
 */
const encodedGrowth = (
  before: FabricValue,
  after: FabricValue,
  budget: GrowthBudget,
): number => {
  if (Object.is(before, after)) return 0;

  // A member of such a record encodes as it does on its own, and members are
  // joined by one comma each.
  const beforeKeys = composingRecordKeys(before);
  const afterKeys = beforeKeys && composingRecordKeys(after);
  if (beforeKeys !== undefined && afterKeys !== undefined) {
    const beforeRecord = before as Record<string, FabricValue>;
    const afterRecord = after as Record<string, FabricValue>;
    let growth = separatorBytes(afterKeys.length) -
      separatorBytes(beforeKeys.length);
    for (const key of afterKeys) {
      growth += Object.hasOwn(beforeRecord, key)
        ? encodedGrowth(beforeRecord[key], afterRecord[key], budget)
        : memberBytes(key, afterRecord[key], budget);
    }
    for (const key of beforeKeys) {
      if (!Object.hasOwn(afterRecord, key)) {
        growth -= memberBytes(key, beforeRecord[key], budget);
      }
    }
    return growth;
  }

  // An array is first trimmed of the elements it shares with its counterpart
  // at either end, so an insertion or a removal near the front of a long list
  // weighs what went in or out rather than every element it moved.
  if (isHolelessArray(before) && isHolelessArray(after)) {
    const shorter = Math.min(before.length, after.length);
    let start = 0;
    while (start < shorter && Object.is(before[start], after[start])) start++;
    let beforeEnd = before.length;
    let afterEnd = after.length;
    while (
      beforeEnd > start && afterEnd > start &&
      Object.is(before[beforeEnd - 1], after[afterEnd - 1])
    ) {
      beforeEnd--;
      afterEnd--;
    }
    let growth = separatorBytes(after.length) - separatorBytes(before.length);
    if (beforeEnd === afterEnd) {
      for (let index = start; index < beforeEnd; index++) {
        growth += encodedGrowth(before[index], after[index], budget);
      }
      return growth;
    }
    for (let index = start; index < beforeEnd; index++) {
      growth -= elementBytes(before[index], budget);
    }
    for (let index = start; index < afterEnd; index++) {
      growth += elementBytes(after[index], budget);
    }
    return growth;
  }

  return budgetedByteLength(after, budget) -
    budgetedByteLength(before, budget);
};

/**
 * Helper for {@link encodedGrowth}, which returns the keys of `value` if it is
 * a plain record none of whose keys starts with `/`, or `undefined` if it is
 * anything else.
 */
const composingRecordKeys = (value: FabricValue): string[] | undefined => {
  if (!isFabricPlainContainer(value) || Array.isArray(value)) return undefined;
  const keys = Object.keys(value);
  return keys.some((key) => key.startsWith("/")) ? undefined : keys;
};

/**
 * Helper for {@link encodedGrowth}, which returns whether `value` is an array
 * with no hole.
 */
const isHolelessArray = (value: FabricValue): value is FabricValue[] => {
  if (!Array.isArray(value)) return false;
  for (let index = 0; index < value.length; index++) {
    if (!(index in value)) return false;
  }
  return true;
};

/**
 * Helper for {@link encodedGrowth}, which returns the bytes of the commas
 * between `count` members.
 */
const separatorBytes = (count: number): number => count > 1 ? count - 1 : 0;

/**
 * Helper for {@link encodedGrowth}, which returns what {@link
 * encodedByteLength} does, charging one encode to `budget`. Throws when
 * `budget` is already spent.
 */
const budgetedByteLength = (
  value: FabricValue,
  budget: GrowthBudget,
): number => {
  if (budget.remaining <= 0) {
    throw new Error("weighing by pieces spent its budget");
  }
  budget.remaining--;
  return encodedByteLength(value);
};

/**
 * Helper for {@link encodedGrowth}, which returns the bytes one record member
 * adds to the record's encoding: its key, the colon, and its value.
 */
const memberBytes = (
  key: string,
  value: FabricValue,
  budget: GrowthBudget,
): number =>
  budgetedByteLength({ [key]: value }, budget) - encodedByteLength({});

/**
 * Helper for {@link encodedGrowth}, which returns the bytes one array element
 * adds to the array's encoding.
 */
const elementBytes = (value: FabricValue, budget: GrowthBudget): number =>
  budgetedByteLength([value], budget) - encodedByteLength([]);

/**
 * Helper for {@link readStateForScopeKey}, which finds the row holding
 * `options.id` on `options.branch` as of `options.seq`, or as of the branch's
 * head when no seq is given. A branch that holds no row inherits its parent's
 * as of the fork point.
 *
 * @throws When the branch does not exist, or when the seq lies outside the
 * branch's history.
 */
const readRowForBranch = (
  engine: Engine,
  options: {
    id: EntityId;
    scopeKey: string;
    branch: BranchName;
    seq?: number;
  },
): { row: ReadRow; branch: BranchName } | null => {
  const { id, scopeKey, branch, seq } = options;
  const lineage = requireLineage(engine, branch);
  if (seq !== undefined) {
    const firstSeq = branch === DEFAULT_BRANCH ? 0 : lineage.createdSeq;
    // A seq past the head the cache holds asks SQLite for the head now.
    const inHistory = seq >= firstSeq &&
      (seq <= lineage.reachedSeq ||
        seq <= requireBranch(engine, branch).headSeq);
    if (!inHistory) {
      throw new Error(`seq ${seq} is out of range for branch ${branch}`);
    }
  }

  // The current row needs no head: the `head` table holds it.
  const row = (seq === undefined
    ? engine.statement("selectCurrentLocal").get({
      branch,
      id,
      scope_key: scopeKey,
    })
    : engine.statement("selectAtSeqLocal").get({
      branch,
      id,
      scope_key: scopeKey,
      seq,
    })) as ReadRow | undefined;
  if (row !== undefined) {
    return { row, branch };
  }

  if (lineage.parentBranch === null) {
    return null;
  }
  // A branch's head is never behind its fork point.
  return readRowForBranch(engine, {
    id,
    scopeKey,
    branch: lineage.parentBranch,
    seq: Math.min(seq ?? Number.POSITIVE_INFINITY, lineage.forkSeq ?? 0),
  });
};

/**
 * Returns the `branch` row for `branch` as SQLite holds it now, or `null` when
 * there is none, and outside a transaction records what
 * {@link Engine.branchLineages} keeps of it.
 */
const getBranch = (
  engine: Engine,
  branch: BranchName,
): BranchState | null => {
  const row = engine.statement("selectBranch").get({
    branch,
  }) as BranchRow | undefined;
  if (row === undefined) {
    return null;
  }
  const state = toBranchState(row);
  // Inside a transaction the row may be one the transaction wrote, which a
  // rollback would take back.
  if (!engine.database.inTransaction) {
    engine.branchLineages.set(branch, lineageOf(state));
  }
  return state;
};

/** Like {@link getBranch}, except that a branch with no row throws. */
const requireBranch = (
  engine: Engine,
  branch: BranchName,
): BranchState => {
  const state = getBranch(engine, branch);
  if (state === null) {
    throw new Error(`unknown branch: ${branch}`);
  }
  return state;
};

/**
 * Returns what {@link Engine.branchLineages} keeps of `branch`, reading the
 * row when the map has no entry, or `null` when there is no row.
 */
const getLineage = (
  engine: Engine,
  branch: BranchName,
): BranchLineage | null => {
  const known = engine.branchLineages.get(branch);
  if (known !== undefined) {
    return known;
  }
  const state = getBranch(engine, branch);
  return state === null ? null : lineageOf(state);
};

/** Like {@link getLineage}, except that a branch with no row throws. */
const requireLineage = (
  engine: Engine,
  branch: BranchName,
): BranchLineage => {
  const lineage = getLineage(engine, branch);
  if (lineage === null) {
    throw new Error(`unknown branch: ${branch}`);
  }
  return lineage;
};

const lineageOf = (state: BranchState): BranchLineage => ({
  parentBranch: state.parentBranch,
  forkSeq: state.forkSeq,
  createdSeq: state.createdSeq,
  reachedSeq: state.headSeq,
});

const toBranchState = (row: BranchRow): BranchState => ({
  name: row.name,
  parentBranch: row.parent_branch,
  forkSeq: row.fork_seq,
  createdSeq: row.created_seq,
  headSeq: row.head_seq,
  status: row.status,
});

/**
 * The revision a cached document belongs to. Every part of the address is
 * needed: the same entity has a different document per branch and per scope,
 * and a different one again at each point in its history.
 *
 * The stored row's `op` and the length of its data join the address, and both
 * are a cheap discriminator rather than a check on content. Two rows of the
 * same op and size answer to the same key; and for a revision reconstructed
 * from patches the key says nothing at all about the base, snapshot and patch
 * rows the reconstruction read. Making it a real check would mean hashing
 * every row a read touches, which is the pass over the bytes this cache exists
 * to avoid.
 *
 * What the cache rests on is that the engine only ever appends revisions, so
 * what one decodes to does not change while the process runs. The shape in the
 * key covers the part of that which is cheap to cover — a row replaced by
 * something of a different size — and so keeps the engine's validate-on-decode
 * meaningful against it (`v2-engine-validation.test.ts`). A row replaced in
 * place by something of the same op and size is not decoded, and so not
 * validated, while the cache holds its revision or a reader holds the copy
 * of it (`Engine.heldDocuments`), which the same key names. A database that
 * was already wrong when it was opened is caught by the first decode either
 * way.
 */
const documentCacheKey = (
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
  seq: number,
  opIndex: number,
  op: string,
  cell: number | string,
): string =>
  `${branch}\u0000${id}\u0000${scopeKey}\u0000${seq}\u0000${opIndex}` +
  `\u0000${op}\u0000${cell}`;

/** Looks up a revision and records its use without publishing staged entries.
 * The counters stay with the callers: serving a read and finding where a
 * rebuild can resume are separate populations. */
const cachedDocumentForRevision = (
  engine: Engine,
  key: string,
): DocumentCacheEntry | undefined => {
  const staged = engine.stagedDocumentCache?.get(key);
  if (staged !== undefined) return staged;
  const cached = engine.documentCache.get(key);
  if (cached !== undefined) {
    engine.documentCache.delete(key);
    engine.documentCache.set(key, cached);
    engine.documentCacheCoordinator?.touched(engine);
  }
  return cached;
};

/**
 * Remember the document a revision decodes to, and return the copy of it
 * that readers are to be given.
 *
 * `applyCommit()` stages decoded revisions privately for reuse within its
 * transaction. Success publishes those entries; rollback discards them, so
 * a retry at the same sequence and operation index cannot reuse discarded
 * content. A read in an arbitrary external transaction can use durable entries
 * but declines to record newly decoded revisions.
 *
 * Retaining a revision drops every older revision of the same document
 * (branch, id and scope key) that the cache holds, and counts each in
 * `superseded`. Every revision the cache holds is durable, since what a
 * transaction reads is staged until its rows are and discarded if it rolls
 * back, so a newer revision is never taken back and the older one is never
 * the document's head again. A conflicting commit is refused before it
 * writes anything. What reads an older revision once a newer one is cached:
 *
 * - The rebuild of a later patched revision resumes from the newest cached
 *   revision below it, so the one revision it needs is the one being
 *   retained here.
 * - A read at an older seq takes the copy a reader still holds
 *   ({@link Engine.heldDocuments}) and otherwise rebuilds the revision from
 *   its base or snapshot. What it rebuilds is cached and stays until a newer
 *   revision of the document is cached again.
 *
 * A revision older than one the cache already holds is retained beside it
 * only if it fits without evicting anything, so a read at an older seq never
 * displaces a current revision; it drops the revisions older than itself.
 *
 * Eviction is least-recently-read, against a byte budget and an entry cap
 * (see DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES): a working set that fits stays
 * resident across every walk that reads it, and what ages out is what was
 * not read again. An entry heavier than the whole budget is served but not
 * retained, and then drops nothing, since the older revision it would have
 * superseded is still where the next rebuild resumes. The engine's
 * coordinator, if it has one, hears of each insertion and trims across
 * engines then, the one moment its total grows.
 *
 * A durable revision's copy is the one {@link Engine.heldDocuments} holds, so
 * a revision decoded again while a reader holds an earlier copy returns that
 * earlier copy. A staged entry, or one declined inside a transaction, is
 * returned as decoded: its revision is not durable yet.
 */
const cacheDocumentForRevision = (
  engine: Engine,
  revision: DocumentRevision,
  entry: DocumentCacheEntry,
): EntityDocument | null => {
  if (engine.stagedDocumentCache !== undefined) {
    engine.stagedDocumentCache.set(revision.key, { ...entry, revision });
    return entry.document;
  }
  if (engine.database.inTransaction) {
    return entry.document;
  }
  const document = entry.document === null || entry.shared
    ? entry.document
    : engine.heldDocuments.intern(revision.key, entry.document);
  // A weight of at least one keeps the byte budget a real bound even for
  // rows with no data (a delete).
  const weight = Math.max(entry.weight, 1);
  if (weight > engine.documentCacheBudgetBytes) {
    return document;
  }
  let revisions = engine.documentCacheRevisions.get(revision.address);
  if (revisions !== undefined) {
    if (
      !fitsWithoutEviction(engine, weight) &&
      hasNewerRevision(revisions, revision)
    ) {
      return document;
    }
    dropSupersededRevisions(engine, revisions, revision);
  }
  while (
    engine.documentCache.size > 0 &&
    (engine.documentCache.size >= engine.documentCacheMaxEntries ||
      engine.documentCacheBytes + weight > engine.documentCacheBudgetBytes)
  ) {
    dropOldestDocumentCacheEntry(engine);
  }
  // Evicting may have emptied and removed the document's set.
  revisions = engine.documentCacheRevisions.get(revision.address);
  if (revisions === undefined) {
    revisions = new Set();
    engine.documentCacheRevisions.set(revision.address, revisions);
  }
  revisions.add(revision);
  engine.documentCache.set(revision.key, { document, weight, revision });
  engine.documentCacheBytes += weight;
  engine.documentCacheCoordinator?.admitted(engine, weight);
  return document;
};

/**
 * Helper for {@link cacheDocumentForRevision}, which returns whether an entry
 * of `weight` bytes can be retained without evicting another.
 */
const fitsWithoutEviction = (engine: Engine, weight: number): boolean =>
  engine.documentCache.size < engine.documentCacheMaxEntries &&
  engine.documentCacheBytes + weight <= engine.documentCacheBudgetBytes;

/** Returns whether revision `a` precedes revision `b` of the same document. */
const isOlderRevision = (a: DocumentRevision, b: DocumentRevision): boolean =>
  a.seq < b.seq || (a.seq === b.seq && a.opIndex < b.opIndex);

/**
 * Helper for {@link cacheDocumentForRevision}, which returns whether
 * `revisions`, the cached revisions of one document, holds one newer than
 * `revision`.
 */
const hasNewerRevision = (
  revisions: Set<DocumentRevision>,
  revision: DocumentRevision,
): boolean => {
  for (const cached of revisions) {
    if (isOlderRevision(revision, cached)) return true;
  }
  return false;
};

/**
 * Helper for {@link cacheDocumentForRevision}, which removes from the cache
 * every revision in `revisions`, the cached revisions of one document, that
 * is older than `newer`.
 */
const dropSupersededRevisions = (
  engine: Engine,
  revisions: Set<DocumentRevision>,
  newer: DocumentRevision,
): void => {
  for (const older of revisions) {
    if (isOlderRevision(older, newer)) {
      removeDocumentCacheEntry(engine, engine.documentCache.get(older.key)!);
      engine.documentCacheStats.superseded++;
    }
  }
};

/** The document a stored `set` cell holds: shared by vid, or decoded from text. */
const decodeStoredDocument = (
  engine: Engine,
  cell: ValueCell,
): EntityDocument => engine.shared.documentOf(cell);

/** The patches a stored `patch` cell holds: shared by vid, or decoded from text. */
const decodeStoredPatchList = (engine: Engine, cell: ValueCell): PatchOp[] =>
  engine.shared.patchListOf(cell);

/**
 * The stored cell's part of {@link documentCacheKey}: a text cell's length, a
 * vid as `#<vid>`, and `-1` for no payload. A row converted from text to a vid
 * changes key, and is decoded once more under the new one.
 */
const cellKey = (cell: ValueCell): number | string =>
  cell === null ? -1 : typeof cell === "string" ? cell.length : `#${cell}`;

const revisionKey = (
  branch: BranchName,
  id: EntityId,
  scopeKey: string,
): string => `${branch}\0${scopeKey}\0${id}`;

const LEGACY_EMPTY_INVOCATION_REF =
  "memory-v2:legacy-empty-invocation" as Reference;
const LEGACY_EMPTY_AUTHORIZATION_REF =
  "memory-v2:legacy-empty-authorization" as Reference;
const LEGACY_EMPTY_INVOCATION: InvocationRecord = {
  iss: "did:key:memory-v2-legacy-placeholder",
  aud: null,
  cmd: "/memory/transact/legacy-placeholder",
  sub: "did:key:memory-v2-legacy-placeholder",
};
const LEGACY_EMPTY_AUTHORIZATION: AuthorizationRecord = {};

const commitMetadataRefsRequired = (database: Database): boolean => {
  const rows = database.prepare(`PRAGMA table_info("commit")`).all() as Array<{
    name: string;
    notnull: number;
  }>;
  const byName = new Map(rows.map((row) => [row.name, row.notnull] as const));
  return byName.get("invocation_ref") === 1 ||
    byName.get("authorization_ref") === 1;
};
