/** Offline memory v2 reads and byte integrity checks for checkpointed copies. */

import { basename, join, toFileUrl } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import * as sqlite from "jsr:@db/sqlite@0.13.0";

import { createHasher } from "@commonfabric/content-hash";
import {
  type FabricValue,
  isFabricPlainObject,
  taggedHashStringOf,
} from "@commonfabric/data-model";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isPlainObject } from "@commonfabric/js-values/types";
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
  hashEntityValue,
  parseScope,
  reconstructDocument,
  type SpaceDb,
  spaceDocumentReader,
  storedSchemaOf,
  visibleRevisionRows,
} from "@commonfabric/state-inspector";
import { utf8Compare } from "@commonfabric/text/utf8";

import type { Binding } from "./identity.ts";
import { carryMaps } from "./maps.ts";
import { topicViews } from "./topic-inventory.ts";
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
  label?: "explicit" | "space-governed";
  person?: string;
  parent?: string;
  index?: number;
  resultId?: string;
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
  if (
    Deno.realPathSync(path).split("/").some((p) =>
      p.toLowerCase() === "cf-snapshots"
    )
  ) {
    throw new Error("Open a temporary copy outside the archive");
  }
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

/** An absent envelope inherits space access. An incomplete one fails closed. */
function checkLabel(
  space: SpaceDb,
  doc: EntityDocument,
  row: SourceRow,
  rootHash?: string,
) {
  if (doc.cfc === undefined) {
    row.label = "space-governed";
    return;
  }
  if (
    !isReadableStoredCfcEnvelope(doc.cfc) || !rootHash ||
    doc.cfc.schemaHash !== rootHash
  ) return "unmapped-label";
  const entries = storedCfcEnvelopeEntries(doc.cfc);
  if (
    !entries.some((e) =>
      !e.path.length && (e.observes === undefined || e.observes === "value")
    )
  ) return "missing-root-label";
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
    if (label.integrity?.length) return "unmapped-label";
    if (label.confidentiality?.length) {
      const [atom] = label.confidentiality;
      if (
        label.confidentiality.length !== 1 || entry.path.length ||
        !isPlainObject(atom) ||
        atom.type !== "https://commonfabric.org/cfc/atom/User" ||
        typeof atom.subject !== "string" || !atom.subject ||
        Object.keys(atom).length !== 2 ||
        (row.person && row.person !== atom.subject)
      ) return "unmapped-label";
      row.person = atom.subject;
    }
  }
  row.label = "explicit";
}

/** Fingerprints the exact stored value, including inline records. */
function eligible(
  space: SpaceDb,
  row: SourceRow,
  doc: EntityDocument,
  root?: string,
) {
  row.document = doc;
  const reason = checkLabel(space, doc, row, root);
  if (reason) return reason;
  if (isFabricPlainObject(doc.value) && Object.hasOwn(doc.value, "$UI")) {
    return "view";
  }
  const result = hashEntityValue(doc.value);
  if ("error" in result) return "incompatible";
  row.fingerprint = result.hash;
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
  if (scope.kind === "user") row.person = scope.principal;
  else if (scope.kind !== "space") {
    return scope.kind === "session" ? "session" : "unsupported-scope";
  }
  if (!declaration || !row.pattern || !schema || !row.schemaHash) {
    return "missing-carry-map";
  }
  if (declaration.state) return declaration.state;
  if (!carryMaps.some((m) => m.kind === row.kind)) return "missing-carry-map";
  if (
    row.kind === "fabrichat" && isFabricPlainObject(doc.value) &&
    Object.hasOwn(doc.value, "recipient")
  ) {
    const subject = doc.value.recipient;
    if (
      typeof subject !== "string" || !subject ||
      (row.person && row.person !== subject)
    ) return "unmapped-label";
    row.person = subject;
  }
  return eligible(space, row, doc, taggedHashStringOf(schema.root));
}

/** Accepts only whole documents in the same space. */
function local(value: FabricValue, legacy: string) {
  const link = decodedLinkOf(value);
  if (
    link && !link.path?.length && (!link.space || link.space === legacy) &&
    (!link.scope || link.scope === "space")
  ) return link.id;
}

/** Expands only declared result schemas into arguments and ordered replies. */
function thread(
  space: SpaceDb,
  legacy: string,
  view: SourceRow,
  read: ReturnType<typeof spaceDocumentReader>,
) {
  const id = local(view.document?.argument, legacy);
  const base = {
    file: view.file,
    scope: "space",
    history: 0,
    pattern: view.pattern,
    schemaHash: view.schemaHash,
    resultId: view.id,
  };
  const topic: SourceRow = { ...base, kind: "topics", id: id ?? view.id };
  const rows = [topic];
  function classifyPart(row: SourceRow, doc?: EntityDocument) {
    if (!doc) return "missing-reference";
    try {
      const schema = storedSchemaOf(doc, read);
      return eligible(
        space,
        row,
        doc,
        schema ? taggedHashStringOf(schema.root) : undefined,
      );
    } catch {
      return "incompatible";
    }
  }
  const doc = id ? read(id) : undefined;
  topic.reason = classifyPart(topic, doc);
  if (!id || !doc) return rows;
  const value = doc.value;
  if (!isFabricPlainObject(value) || !Array.isArray(value.comments)) {
    topic.reason ??= "incompatible";
    return rows;
  }
  for (const [index, entry] of value.comments.entries()) {
    const linked = decodedLinkOf(entry);
    const ref = local(entry, legacy);
    const row: SourceRow = {
      ...base,
      id: ref ?? id,
      kind: "comments",
      parent: id,
      index,
    };
    rows.push(row);
    if (linked) row.reason = classifyPart(row, ref ? read(ref) : undefined);
    else row.reason = classifyPart(row, { ...doc, value: entry });
    if (topic.reason || topic.person) row.reason ??= "missing-reference";
  }
  return rows;
}

/** Reconstructs the default branch, keeping history separate from current values. */
export function snapshot(
  path: string,
  sourceSpace: string,
  catalog: readonly Declaration[] = topicViews,
  records?: { binding?: string; root?: string },
) {
  const space = immutable(path);
  try {
    const file = basename(path);
    const rows: SourceRow[] = [];
    const read = spaceDocumentReader(space);
    const aclId = aclDocId(sourceSpace);
    let acl;
    const parts = new Map<string, SourceRow>();
    const inline: SourceRow[] = [];
    const bindings: Binding[] = [];
    const profiles: { legacy: string; root: string }[] = [];
    if (records?.binding) {
      const value = read(records.binding)?.value;
      if (
        isFabricPlainObject(value) && value.legacy === sourceSpace &&
        typeof value.signature === "string" &&
        typeof value.publicKey === "string" &&
        typeof value.mldsa65Did === "string" &&
        (value.bytes === undefined || typeof value.bytes === "string")
      ) {
        bindings.push({
          legacy: sourceSpace,
          signature: value.signature,
          publicKey: value.publicKey,
          mldsa65Did: value.mldsa65Did,
          bytes: value.bytes,
        });
      } else if (value !== undefined) {
        bindings.push({
          legacy: sourceSpace,
          signature: "",
          publicKey: "",
          mldsa65Did: "",
        });
      }
    }
    if (records?.root) {
      const value = read(records.root)?.value;
      profiles.push({
        legacy: sourceSpace,
        root: typeof value === "string" ? value : "",
      });
    }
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
      if (
        row.kind === "topic-view" && row.reason === "view" && scope === "space"
      ) {
        for (const part of thread(space, sourceSpace, row, read)) {
          if (
            part.id === part.parent ||
            part.reason === "missing-reference" && !part.document
          ) inline.push(part);
          else if (parts.has(part.id)) {
            parts.get(part.id)!.reason = "ambiguous-reference";
          } else parts.set(part.id, part);
        }
      }
      if (id === aclId && scope === "space") acl = row.document?.value;
      // Excluded views and histories can occupy gigabytes. Only eligible
      // values participate in projection and field comparison.
      if (row.reason) delete row.document;
      rows.push(row);
    }
    for (const [i, row] of rows.entries()) {
      if (row.scope !== "space") continue;
      const part = parts.get(row.id);
      if (part) {
        // A link cannot opt an independently classified cell into a different map.
        if (row.reason !== "missing-carry-map") {
          row.reason ??= "ambiguous-reference";
          continue;
        }
        part.history = row.history;
        rows[i] = part;
      }
    }
    for (const row of inline) rows.push(row);
    return { rows, acl: isACL(acl) ? acl : undefined, bindings, profiles };
  } finally {
    space.close();
  }
}

/** Reads the explicit list of spaces and all referenced scoped principals. */
export function readCopies(
  options: Options,
  paths: string[],
) {
  const copies = new Map<string, ReturnType<typeof snapshot>>();
  const principals = new Set<string>();
  const seen = new Set<string>();
  for (const path of paths) {
    const file = basename(path);
    const config = options.spaces[file];
    if (!Object.hasOwn(options.spaces, file) || !config.legacy) {
      throw new Error("Missing space inventory");
    }
    if (seen.has(config.legacy)) throw new Error("Duplicate source space");
    seen.add(config.legacy);
    const copy = snapshot(
      path,
      config.legacy,
      config.catalog,
      config.home,
    );
    for (const row of copy.rows) {
      if (row.person) principals.add(row.person);
    }
    copies.set(file, copy);
    for (const id of Object.keys(copy.acl ?? {})) principals.add(id);
  }
  if (Object.keys(options.spaces).length !== copies.size) {
    throw new Error("Incomplete source inventory");
  }
  return {
    copies,
    principals,
    bindings: [...copies.values()].flatMap((c) => c.bindings),
    profiles: [...copies.values()].flatMap((c) => c.profiles),
  };
}
