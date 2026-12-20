/** Permanent declaration IDs and deterministic JSON for the compiler lock. */

import { sha256 } from "@commonfabric/content-hash";
import { encode, utf8Compare } from "@commonfabric/text/utf8";

import type { SiteId } from "./schema.ts";

const MAX_ID = 0xffff_ffff;
const LOCK_KINDS = [
  "relations",
  "derivedSites",
  "handlers",
  "views",
  "templates",
  "exports",
  "policies",
] as const;

/** Namespaces of permanent IDs shared across a pattern. */
export type LockKind = typeof LOCK_KINDS[number];

/** One namespace of assigned and permanently retired IDs. */
export interface LockNamespace {
  readonly active: Readonly<Record<string, number>>;
  readonly retired: readonly number[];
}

/** The versioned JSON lock of a single pattern lineage. */
export type PlanLock = Readonly<Record<LockKind, LockNamespace>> & {
  readonly version: 1;
  readonly lineage: string;
  /** Field namespaces keyed by permanent relation ID, including retired relations. */
  readonly fields: Readonly<Record<string, LockNamespace>>;
};

/** A relation path and the declared field names within it. */
export interface RelationDeclaration {
  readonly name: string;
  readonly fields: readonly string[];
}

/**
 * Stable declaration paths from lowering. Each site path identifies its
 * containing declaration and what it allocates or applies.
 */
export type LockDeclarations =
  & {
    readonly relations: readonly RelationDeclaration[];
  }
  & Partial<
    Readonly<Record<Exclude<LockKind, "relations">, readonly string[]>>
  >;

/** The namespace of a change or explicit rename. */
export type LockScope =
  | { readonly kind: LockKind }
  | { readonly kind: "fields"; readonly relationId: number };

/** An author-directed transfer of a name while retaining its ID. */
export type LockRename = LockScope & {
  readonly from: string;
  readonly to: string;
};

/** An author-confirmed removal of a declaration from its namespace. */
export type LockRetirement = LockScope & {
  readonly name: string;
};

/** A newly assigned or retired declaration. */
export type LockEntry = LockRetirement & {
  readonly id: number;
};

/** An explicit rename and the permanent ID it retains. */
export type RenamedLockEntry = LockRename & { readonly id: number };

/** Declaration changes needed to reconcile a lock. */
export interface LockDiff {
  readonly added: readonly LockEntry[];
  readonly retired: readonly LockEntry[];
  readonly renamed: readonly RenamedLockEntry[];
}

/** Controls whether reconciliation can change the supplied lock. */
export interface LockOptions {
  readonly updateLock: boolean;
  readonly renames?: readonly LockRename[];

  /** Confirms removals when the same namespace also gains new declarations. */
  readonly retire?: readonly LockRetirement[];
}

/** The reconciled lock and its declaration changes. */
export interface LockResult {
  readonly lock: PlanLock;
  readonly diff: LockDiff;
}

/** PLAN-11 diagnostic carrying the proposed change to the lock. */
export class PlanLockChangeError extends Error {
  #diff: LockDiff;

  constructor(diff: LockDiff) {
    const first = diff.added.at(0) ?? diff.retired.at(0) ?? diff.renamed.at(0);
    const location = first === undefined
      ? ""
      : ` for ${describeScope(first)} ` +
        JSON.stringify("name" in first ? first.name : first.to);
    super(
      `PLAN-11 requires a lock update${location} ` +
        `(${diff.added.length} added, ${diff.retired.length} retired, ${diff.renamed.length} renamed)`,
    );
    this.name = "PlanLockChangeError";
    this.#diff = diff;
  }

  /** Proposed changes, subject to the explicit decisions required by LIFE-3. */
  get diff(): LockDiff {
    return this.#diff;
  }
}

/** LIFE-3 diagnostic for edits that could rename or replace declarations. */
export class PlanLockAmbiguityError extends Error {
  #removed: readonly LockEntry[];
  #added: readonly string[];

  /** Constructs an instance identifying the edits an author must classify. */
  constructor(
    scope: LockScope,
    removed: readonly LockEntry[],
    added: readonly string[],
  ) {
    super(
      `LIFE-3 ambiguous change in ${describeScope(scope)}. ` +
        `Removed ${JSON.stringify(removed.map(({ name }) => name))}, ` +
        `added ${JSON.stringify(added)}. ` +
        "Use `renames` to retain IDs or `retire` to confirm removals.",
    );
    this.name = "PlanLockAmbiguityError";
    this.#removed = removed;
    this.#added = added;
  }

  /** Removed entries awaiting an explicit decision. */
  get removed(): readonly LockEntry[] {
    return this.#removed;
  }

  /** Newly declared paths in the same namespace. */
  get added(): readonly string[] {
    return this.#added;
  }
}

/** Creates an empty lock with a lineage represented by 64 lowercase hex digits. */
export function createPlanLock(lineage: string): PlanLock {
  checkLineage(lineage);
  return {
    version: 1,
    lineage,
    relations: emptyNamespace(),
    fields: {},
    derivedSites: emptyNamespace(),
    handlers: emptyNamespace(),
    views: emptyNamespace(),
    templates: emptyNamespace(),
    exports: emptyNamespace(),
    policies: emptyNamespace(),
  };
}

/** Reads and validates a version 1 lock. */
export function parsePlanLock(json: string): PlanLock {
  checkUniqueMembers(json);
  return normalizeLock(JSON.parse(json));
}

/** Writes canonical JSON with a terminal newline. */
export function serializePlanLock(lock: PlanLock): string {
  return JSON.stringify(normalizeLock(lock), null, 2) + "\n";
}

/** Computes the 32-byte wire identity of a site recorded in the lock. */
export function deriveSiteId(lock: PlanLock, declarationPath: string): SiteId {
  if (!Object.hasOwn(lock.derivedSites.active, declarationPath)) {
    throw new Error(`PLAN-12 missing site ${JSON.stringify(declarationPath)}`);
  }
  const id = lock.derivedSites.active[declarationPath];
  return sha256(encode(JSON.stringify(["CRPL site v1", lock.lineage, id])));
}

/**
 * Resolves declaration IDs against a lock without mutating either input.
 * Fresh IDs derive from the lineage and path and are reserved lineage-wide.
 */
export function reconcilePlanLock(
  lock: PlanLock,
  declarations: LockDeclarations,
  options: LockOptions,
): LockResult {
  const reserved = new Set<number>();
  const result = normalizeLock(lock, reserved);
  const changes: MutableDiff = { added: [], retired: [], renamed: [] };
  const renames = groupEdits(options.renames ?? []);
  const retirements = groupEdits(options.retire ?? []);
  const reconcile = (
    scope: LockScope,
    previous: LockNamespace,
    names: Iterable<string>,
  ) => {
    const key = scopeKey(scope);
    const edits = {
      updateLock: options.updateLock,
      renames: renames.get(key),
      retire: retirements.get(key),
    };
    renames.delete(key);
    retirements.delete(key);
    return reconcileNamespace(
      scope,
      previous,
      names,
      edits,
      changes,
      (name) => assignId(result.lineage, key, name, reserved),
    );
  };

  const relations = new Map<string, readonly string[]>();
  for (const { name, fields } of declarations.relations) {
    if (relations.has(name)) throw duplicateName({ kind: "relations" }, name);
    relations.set(name, fields);
  }
  result.relations = reconcile(
    { kind: "relations" },
    result.relations,
    relations.keys(),
  );
  const activeFields = new Map(
    Object.entries(result.relations.active).map(([name, id]) => [
      id,
      relations.get(name)!,
    ]),
  );
  for (const id of [...activeFields.keys(), ...result.relations.retired]) {
    result.fields[id] = reconcile(
      { kind: "fields", relationId: id },
      result.fields[id] ?? emptyNamespace(),
      activeFields.get(id) ?? [],
    );
  }
  for (const kind of LOCK_KINDS) {
    if (kind === "relations") continue;
    result[kind] = reconcile({ kind }, result[kind], declarations[kind] ?? []);
  }
  const unrecognizedRename = renames.values().next().value?.[0];
  if (unrecognizedRename) {
    throw new Error(
      `PLAN-11 unknown rename namespace ${describeScope(unrecognizedRename)}`,
    );
  }
  const unrecognizedRetirement = retirements.values().next().value?.[0];
  if (unrecognizedRetirement) {
    throw new Error(
      `LIFE-3 unknown retirement namespace ${
        describeScope(unrecognizedRetirement)
      }`,
    );
  }
  if (
    options.updateLock !== true &&
    (changes.added.length || changes.retired.length || changes.renamed.length)
  ) throw new PlanLockChangeError(changes);

  return { lock: result, diff: changes };
}

type MutableDiff = {
  [K in keyof LockDiff]: LockDiff[K][number][];
};

type MutableLock =
  & {
    -readonly [K in keyof PlanLock]: PlanLock[K];
  }
  & { fields: Record<string, LockNamespace> };

function describeScope(scope: LockScope): string {
  return scope.kind === "fields"
    ? `fields of relation ${scope.relationId}`
    : scope.kind;
}

function scopeKey(scope: LockScope): string {
  return scope.kind === "fields" ? `fields/${scope.relationId}` : scope.kind;
}

/** Groups explicit edits by the namespace whose declarations they change. */
function groupEdits<T extends LockScope>(
  edits: readonly T[],
): Map<string, T[]> {
  const groups = new Map<string, T[]>();
  for (const edit of edits) {
    const key = scopeKey(edit);
    const group = groups.get(key);
    if (group) group.push(edit);
    else groups.set(key, [edit]);
  }
  return groups;
}

function duplicateName(scope: LockScope, name: string): Error {
  return new Error(
    `PLAN-12 ambiguous ${describeScope(scope)} name ${JSON.stringify(name)}`,
  );
}

/** Applies explicit edits before classifying and assigning remaining paths. */
function reconcileNamespace(
  scope: LockScope,
  previous: LockNamespace,
  names: Iterable<string>,
  options: LockOptions,
  changes: MutableDiff,
  allocate: (name: string) => number,
): LockNamespace {
  const declared = new Set<string>();
  for (const name of names) {
    checkName(name);
    if (declared.has(name)) throw duplicateName(scope, name);
    declared.add(name);
  }

  const active = new Map(Object.entries(previous.active));
  const retired = [...previous.retired];
  for (
    const rename of (options.renames ?? []).toSorted((a, b) =>
      utf8Compare(a.from, b.from)
    )
  ) {
    const { from, to } = rename;
    const id = active.get(from);
    if (
      id === undefined || active.has(to) || declared.has(from) ||
      !declared.has(to)
    ) {
      throw new Error(
        `PLAN-11 cannot rename ${describeScope(scope)} ${
          JSON.stringify(from)
        } to ${JSON.stringify(to)}`,
      );
    }
    active.delete(from);
    active.set(to, id);
    changes.renamed.push({ ...scope, from, to, id });
  }

  const confirmed = new Set<string>();
  for (const { name } of options.retire ?? []) {
    if (confirmed.has(name) || !active.has(name) || declared.has(name)) {
      throw new Error(
        `LIFE-3 cannot retire ${describeScope(scope)} ${JSON.stringify(name)}`,
      );
    }
    confirmed.add(name);
  }
  const removed: LockEntry[] = [];
  for (const [name, id] of active) {
    if (!declared.has(name)) removed.push({ ...scope, name, id });
  }
  const added = [...declared].filter((name) => !active.has(name)).sort(
    utf8Compare,
  );
  if (options.updateLock === true && added.length > 0) {
    const unconfirmed = removed.filter(({ name }) => !confirmed.has(name));
    if (unconfirmed.length > 0) {
      throw new PlanLockAmbiguityError(scope, unconfirmed, added);
    }
  }
  for (const entry of removed) {
    active.delete(entry.name);
    retired.push(entry.id);
    changes.retired.push(entry);
  }
  for (const name of added) {
    const id = allocate(name);
    active.set(name, id);
    changes.added.push({ ...scope, name, id });
  }
  return orderedNamespace(active, retired);
}

/** Assigns a PLAN-9 candidate, probing past all PLAN-10 reservations. */
function assignId(
  lineage: string,
  namespace: string,
  path: string,
  reserved: Set<number>,
): number {
  const hash = sha256(encode(JSON.stringify([lineage, namespace, path])));
  const candidate = new DataView(hash.buffer, hash.byteOffset).getUint32(0) ||
    1;
  let id = candidate;
  while (reserved.has(id)) {
    id = id === MAX_ID ? 1 : id + 1;
    if (id === candidate) throw new Error("PLAN-10 exhausted permanent IDs");
  }
  reserved.add(id);
  return id;
}

/** Rejects duplicate decoded names before parsing the complete JSON value. */
function checkUniqueMembers(json: string): void {
  const members: Set<string>[] = [];
  for (let index = 0; index < json.length; index++) {
    const token = json[index];
    if (token === "{") members.push(new Set());
    else if (token === "}") members.pop();
    else if (token === '"') {
      // Skip entire strings to keep braces and colons in their contents opaque.
      const start = index++;
      while (index < json.length && json[index] !== '"') {
        index += json[index] === "\\" ? 2 : 1;
      }
      const keys = members.at(-1);
      if (keys === undefined) continue;
      // In valid JSON only a member name is followed by a colon.
      let next = index + 1;
      while (/^[ \t\n\r]$/.test(json[next] ?? "")) next++;
      if (json[next] !== ":") continue;
      const name: string = JSON.parse(json.slice(start, index + 1));
      if (keys.has(name)) {
        throw new Error(
          `Duplicate JSON member ${JSON.stringify(name)} in plan lock`,
        );
      }
      keys.add(name);
    }
  }
}

function checkLineage(lineage: unknown): asserts lineage is string {
  if (typeof lineage !== "string" || !/^[0-9a-f]{64}$/.test(lineage)) {
    throw new Error("Invalid plan lock lineage");
  }
}

function checkName(name: unknown): asserts name is string {
  if (typeof name !== "string" || name.length === 0) {
    throw new Error("Invalid plan lock declaration name");
  }
}

function checkId(id: unknown): asserts id is number {
  if (
    typeof id !== "number" || !Number.isInteger(id) || id < 0 || id > MAX_ID
  ) {
    throw new Error("Invalid permanent ID in plan lock");
  }
}

function asRecord(value: unknown): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("Expected a JSON object in plan lock");
  }
  return value as Record<string, unknown>;
}

function checkKeys(object: Record<string, unknown>, keys: readonly string[]) {
  if (
    Object.keys(object).length !== keys.length ||
    keys.some((key) => !Object.hasOwn(object, key))
  ) throw new Error("Unexpected properties in plan lock");
}

function emptyNamespace(): LockNamespace {
  return orderedNamespace(new Map(), []);
}

function orderedNamespace(
  active: ReadonlyMap<string, number>,
  retired: readonly number[],
): LockNamespace {
  const byName: Record<string, number> = Object.create(null);
  for (const [name, id] of [...active].sort(([a], [b]) => utf8Compare(a, b))) {
    byName[name] = id;
  }
  return {
    active: byName,
    retired: retired.toSorted((a, b) => a - b),
  };
}

/** Validates a namespace while reserving its IDs across the lineage. */
function normalizeNamespace(
  value: unknown,
  reserved: Set<number>,
): LockNamespace {
  const namespace = asRecord(value);
  checkKeys(namespace, ["active", "retired"]);
  const active = new Map<string, number>();
  const addId = (id: unknown): number => {
    checkId(id);
    if (reserved.has(id)) {
      throw new Error(`Duplicate permanent ID ${id} in plan lock`);
    }
    reserved.add(id);
    return id;
  };
  for (const [name, id] of Object.entries(asRecord(namespace.active))) {
    checkName(name);
    active.set(name, addId(id));
  }
  if (!Array.isArray(namespace.retired)) {
    throw new Error("Expected retired ID list");
  }
  const retired = Array.from(namespace.retired, addId);
  return orderedNamespace(active, retired);
}

/** Validates and copies lock data in canonical order. */
function normalizeLock(
  value: unknown,
  reserved = new Set<number>(),
): MutableLock {
  const source = asRecord(value);
  checkKeys(source, ["version", "lineage", ...LOCK_KINDS, "fields"]);
  if (source.version !== 1) throw new Error("Unsupported plan lock version");
  checkLineage(source.lineage);

  const lock = { ...createPlanLock(source.lineage), fields: {} };
  for (const kind of LOCK_KINDS) {
    lock[kind] = normalizeNamespace(source[kind], reserved);
  }

  const active = new Set(Object.values(lock.relations.active));
  const fields = asRecord(source.fields);
  checkKeys(fields, [...active, ...lock.relations.retired].map(String));
  const normalizedFields = new Map<number, LockNamespace>();
  for (const [key, value] of Object.entries(fields)) {
    const scope = normalizeNamespace(value, reserved);
    const relationId = Number(key);
    if (!active.has(relationId) && Object.keys(scope.active).length !== 0) {
      throw new Error(`Retired relation ${key} has active fields`);
    }
    normalizedFields.set(relationId, scope);
  }
  lock.fields = Object.fromEntries(normalizedFields);
  return lock;
}
