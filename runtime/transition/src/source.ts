/** Offline memory v2 reads and byte integrity checks for checkpointed copies. */

import { basename, join, toFileUrl } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import * as sqlite from "jsr:@db/sqlite@0.13.0";

import { createHasher } from "@commonfabric/content-hash";
import {
  isFabricPlainObject,
  taggedHashStringOf,
} from "@commonfabric/data-model";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { aclDocId, isACL } from "@commonfabric/memory/acl";
import {
  isCfcLabelDocumentContent,
  isCfcLabelReference,
  isReadableStoredCfcEnvelope,
  storedCfcEnvelopeEntries,
} from "@commonfabric/memory/v2/cfc-stored-envelope";
import {
  decodedLinkOf,
  type EntityDocument,
  getAtPath,
  hashEntityValue,
  parseScope,
  reconstructDocument,
  type SpaceDb,
  spaceDocumentReader,
  storedSchemaOf,
  visibleRevisionRows,
} from "@commonfabric/state-inspector";
import { utf8Compare } from "@commonfabric/text/utf8";

import { carryMaps } from "./maps.ts";
import type { Options } from "./transition.ts";

/** A deployment's inventory pins a pattern and the schema of its durable cell. */
export interface Declaration {
  pattern: string;
  schemaHash: string;
  kind: string;
  state?: "derived" | "view" | "pending" | "effect";
}

/** A current document and the provenance of its classification. */
export interface SourceRow {
  file: string;
  id: string;
  scope: string;
  kind: string;
  history: number;
  fingerprint?: string;
  pattern?: string;
  schemaHash?: string;
  reason?: string;
  document?: EntityDocument;
}

/** The two independent file digests for one run. */
export interface Integrity {
  file: string;
  before: string;
  after: string;
}

/** Preserves the before and after evidence when no report can be returned. */
export class TransitionFailure extends Error {
  constructor(cause: unknown, readonly integrity: Integrity[]) {
    super(describeFailure(cause), { cause });
  }
}

/** Streams the whole file, including unused SQLite pages. */
function digest(path: string) {
  using file = Deno.openSync(path, { read: true });
  const hash = createHasher();
  const buffer = new Uint8Array(1024 * 1024);
  let length;
  while ((length = file.readSync(buffer)) !== null) {
    hash.update(buffer.subarray(0, length));
  }
  return hash.digest().toHex();
}

/** An immutable connection cannot recover uncheckpointed transactions. */
function checkpointed(path: string) {
  if (path.endsWith(".sqlite.gz")) checkpointed(path.slice(0, -3));
  for (const suffix of ["-wal", "-shm", "-journal"]) {
    try {
      Deno.lstatSync(path + suffix);
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) continue;
      throw error;
    }
    throw new Error("Expected a checkpointed SQLite copy without sidecars");
  }
}

/** Brackets reads, writes and verification, including exceptional exits. */
export async function guarded<T>(
  source: string,
  run: (paths: string[]) => Promise<T>,
) {
  const root = Deno.realPathSync(source);
  const paths = Deno.statSync(root).isDirectory
    ? Array.from(Deno.readDirSync(root)).filter((e) =>
      e.isFile && /\.(sqlite3?|db)$/.test(e.name)
    ).map((e) => join(root, e.name)).sort(utf8Compare)
    : [root];
  if (!paths.length) throw new Error("No SQLite copies found");
  const integrity: Integrity[] = paths.map((path) => ({
    file: basename(path),
    before: digest(path),
    after: "",
  }));
  let result: { value: T } | { error: unknown };
  try {
    paths.forEach(checkpointed);
    result = { value: await run(paths) };
  } catch (error) {
    result = { error };
  }
  const failures: unknown[] = [];
  for (const [index, path] of paths.entries()) {
    try {
      const item = integrity[index];
      item.after = digest(path);
      if (item.before !== item.after) failures.push(item);
      checkpointed(path);
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length) {
    throw new TransitionFailure(
      new AggregateError(failures, "Source integrity check failed"),
      integrity,
    );
  }
  if ("error" in result) throw new TransitionFailure(result.error, integrity);
  return { result: result.value, integrity };
}

/**
 * Supplies the inspector's query interface with SQLITE_OPEN_URI and
 * SQLITE_OPEN_READONLY. Immutable mode suppresses even WAL index creation.
 */
export function immutable(path: string): SpaceDb {
  const db = new sqlite.Database(
    toFileUrl(path).href + "?mode=ro&immutable=1",
    {
      flags: 0x40 | 0x01,
      parseJson: false,
    },
  );
  const statements = new Map<string, sqlite.Statement>();
  function prepare(sql: string) {
    let statement = statements.get(sql);
    if (!statement) statements.set(sql, statement = db.prepare(sql));
    return statement;
  }
  return {
    db,
    path,
    get: <T extends object>(sql: string, ...params: sqlite.BindValue[]) =>
      prepare(sql).get<T>(...params),
    all: <T extends object>(sql: string, ...params: sqlite.BindValue[]) =>
      prepare(sql).all<T>(...params),
    close() {
      for (const statement of statements.values()) statement.finalize();
      db.close();
    },
  };
}

/** Only an explicit public value label with no more restrictive descendants fits. */
function labelReason(space: SpaceDb, doc: EntityDocument, rootHash: string) {
  if (doc.cfc === undefined) return "missing-label";
  if (
    !isReadableStoredCfcEnvelope(doc.cfc) || doc.cfc.schemaHash !== rootHash
  ) return "unmapped-label";
  const entries = storedCfcEnvelopeEntries(doc.cfc);
  if (
    !entries.some((e) =>
      e.path.length === 0 &&
      (e.observes === undefined || e.observes === "value")
    )
  ) return "missing-label";
  for (const entry of entries) {
    let label = entry.label;
    if (isCfcLabelReference(label)) {
      const value = reconstructDocument(space, { id: label.$ref })?.value;
      if (
        !isCfcLabelDocumentContent(value) ||
        "cid:" + taggedHashStringOf(value) !== label.$ref
      ) return "unmapped-label";
      label = value;
    }
    if (label.confidentiality?.length || label.integrity?.length) {
      return "unmapped-label";
    }
  }
}

/** Resolves the owner and external schema through the same snapshot. */
function classify(
  space: SpaceDb,
  row: SourceRow,
  catalog: readonly Declaration[],
) {
  const doc = reconstructDocument(space, row);
  if (!doc) return "deleted";
  row.document = doc;
  const read = spaceDocumentReader(space);
  const owner = decodedLinkOf(doc.result);
  const pattern = doc.patternIdentity ??
    (owner?.id && !owner.space && !owner.scope && !owner.path?.length
      ? read(owner.id)?.patternIdentity
      : undefined);
  if (isFabricPlainObject(pattern) && typeof pattern.identity === "string") {
    row.pattern = pattern.identity;
  }
  const schema = storedSchemaOf(doc, read);
  if (schema) row.schemaHash = taggedHashStringOf(schema.schema);
  const candidates = catalog.filter((c) =>
    c.pattern === row.pattern && c.schemaHash === row.schemaHash
  );
  const declaration = candidates.length === 1 ? candidates[0] : undefined;
  row.kind = declaration?.kind ?? row.pattern ?? "unknown";
  const scope = parseScope(row.scope);
  if (scope.kind !== "space") {
    return scope.kind === "session" ? "session" : "unsupported-scope";
  }
  if (!declaration || !row.pattern || !schema || !row.schemaHash) {
    return "unclassified";
  }
  if (declaration.state) return declaration.state;
  if (isFabricPlainObject(doc.value) && Object.hasOwn(doc.value, "$UI")) {
    return "view";
  }
  const label = labelReason(space, doc, taggedHashStringOf(schema.root));
  if (label) return label;
  const result = hashEntityValue(doc.value);
  if ("error" in result) return "incompatible";
  row.fingerprint = result.hash;
}

/** Observes current documents while the immutable reader is open. */
export type Observer = (
  row: Readonly<SourceRow>,
  read: ReturnType<typeof spaceDocumentReader>,
) => void;

/** Reconstructs the default branch, keeping history separate from current values. */
export function snapshot(
  path: string,
  sourceSpace: string,
  catalog: readonly Declaration[],
  observe?: Observer,
) {
  const space = immutable(path);
  try {
    const file = basename(path);
    const rows: SourceRow[] = [];
    const read = spaceDocumentReader(space);
    const aclId = aclDocId(sourceSpace);
    let acl;
    for (const { id, scope, revisions } of visibleRevisionRows(space)) {
      const row: SourceRow = {
        file,
        id,
        scope,
        kind: "unknown",
        history: revisions - 1,
      };
      try {
        row.reason = classify(space, row, catalog);
      } catch {
        row.reason = "incompatible";
      }
      if (id === aclId && scope === "space") acl = row.document?.value;
      observe?.(row, read);
      // Excluded views and histories can occupy gigabytes. Only eligible
      // values participate in projection and field comparison.
      if (row.reason) delete row.document;
      rows.push(row);
    }
    return { rows, acl: isACL(acl) ? acl : undefined };
  } finally {
    space.close();
  }
}

/** Reads the explicit list of spaces and all referenced scoped principals. */
export function readCopies(
  options: Options,
  paths: string[],
  observe?: Observer,
) {
  const copies = new Map<string, ReturnType<typeof snapshot>>();
  const principals = new Set<string>();
  for (const path of paths) {
    const file = basename(path);
    const config = options.spaces[file];
    if (
      !Object.hasOwn(options.spaces, file) || !config.legacy ||
      !/^[0-9a-f]{64}$/.test(config.space)
    ) throw new Error("Missing or invalid space inventory for " + file);
    const copy = snapshot(path, config.legacy, config.catalog, (row, read) => {
      observe?.(row, read);
      const scope = parseScope(row.scope);
      if (scope.kind === "user" && scope.principal) {
        principals.add(scope.principal);
      }
      const map = (options.maps ?? carryMaps).find((m) => m.kind === row.kind);
      for (const field of Object.values(map?.fields ?? {})) {
        if (field.type !== "principal") continue;
        const id = getAtPath(row.document?.value, field.path);
        if (typeof id === "string") principals.add(id);
      }
    });
    copies.set(file, copy);
    for (const id of Object.keys(copy.acl ?? {})) principals.add(id);
  }
  if (Object.keys(options.spaces).length !== copies.size) {
    throw new Error("Incomplete source inventory");
  }
  return { copies, principals };
}
