/** Stable field identities and physical names for the local row-plan format. */

import type { ChildPath, ChildSite } from "./child-sites.ts";
import type { Expr, Instruction, Plan, Scalar, Table } from "./lower.ts";

type FieldType = Table["fields"][string];

interface FieldIdentity {
  id: string;
  name: string;
  storage: string;
  type: FieldType;
  retired?: true;
  previousNames?: string[];
}

interface RelationIdentity {
  id: string;
  name: string;
  read: Table["read"];
  write: Table["write"];
  fields: FieldIdentity[];
}

interface DeclarationIdentity {
  id: string;
  path: string[];
  retired?: true;
}

export interface FieldLock {
  format: 1;
  lineage: string;
  revision: number;
  relations: RelationIdentity[];
  declarations?: DeclarationIdentity[];
  childSites?: ChildSite[];
}

export class FieldLockError extends Error {}

function reject(message: string): never {
  throw new FieldLockError(message);
}

function object(
  value: unknown,
  description = "a field lock record",
): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return reject(`Expected ${description}`);
  }
  return value as Record<string, unknown>;
}

function name(value: unknown): string {
  if (
    typeof value !== "string" || !value ||
    ["$", "$key", "__proto__"].includes(value)
  ) {
    return reject("Expected a nonempty, nonreserved field lock name");
  }
  return value;
}

function identifier(value: unknown): string {
  if (typeof value !== "string" || !/^[0-9a-f]{64}$/.test(value)) {
    return reject("Expected a stable field or relation identifier");
  }
  return value;
}

function choice<const Value extends string>(
  value: unknown,
  values: readonly Value[],
): Value {
  return values.find((candidate) => candidate === value) ??
    reject(`Unexpected field lock value ${JSON.stringify(value)}`);
}

function knownKeys(record: Record<string, unknown>, keys: readonly string[]) {
  const unknown = Object.keys(record).find((key) => !keys.includes(key));
  if (unknown !== undefined) {
    reject(`Unexpected field lock property ${unknown}`);
  }
}

function list(value: unknown): unknown[] {
  if (!Array.isArray(value)) {
    return reject("Expected an array in the field lock");
  }
  return value;
}

function unique(values: readonly string[], message: string) {
  if (new Set(values).size !== values.length) reject(message);
}

/** Parses and validates an independently supplied lock before consuming its names. */
export function parseFieldLock(value: unknown): FieldLock {
  const input = object(value);
  knownKeys(input, [
    "format",
    "lineage",
    "revision",
    "relations",
    "declarations",
    "childSites",
  ]);
  if (
    input.format !== 1 || typeof input.revision !== "number" ||
    !Number.isSafeInteger(input.revision) || input.revision < 1
  ) {
    return reject("Unsupported field lock format or revision");
  }
  const relations = list(input.relations).map((entry): RelationIdentity => {
    const relation = object(entry);
    knownKeys(relation, ["id", "name", "write", "read", "fields"]);
    const fields = list(relation.fields).map((entry): FieldIdentity => {
      const field = object(entry);
      knownKeys(field, [
        "id",
        "name",
        "storage",
        "type",
        "retired",
        "previousNames",
      ]);
      if (field.retired !== undefined && field.retired !== true) {
        reject("Use true to retire a field");
      }
      return {
        id: identifier(field.id),
        name: name(field.name),
        storage: name(field.storage),
        type: choice(field.type, ["string", "integer", "boolean"]),
        ...(field.retired === true ? { retired: true } : {}),
        ...(field.previousNames !== undefined
          ? { previousNames: list(field.previousNames).map(name) }
          : {}),
      };
    });
    unique(
      fields.filter((field) => !field.retired).map((field) => field.name),
      "Duplicate active field name",
    );
    unique(fields.map((field) => field.storage), "Reused physical field name");
    return {
      id: identifier(relation.id),
      name: name(relation.name),
      write: choice(relation.write, ["owner", "writer", "self", "issuer"]),
      read: choice(relation.read, ["issuer", "self", "all"]),
      fields,
    };
  });
  const declarations = input.declarations === undefined
    ? undefined
    : list(input.declarations).map((value): DeclarationIdentity => {
      const item = object(value);
      knownKeys(item, ["id", "path", "retired"]);
      const path = list(item.path).map(name);
      if (
        !((["output", "verb"].includes(path[0]) && path.length === 2) ||
          (["write", "effect"].includes(path[0]) && path.length === 3) ||
          (path[0] === "write" && path.length === 4)) ||
        (item.retired !== undefined && item.retired !== true)
      ) {
        reject("Invalid locked export or write site");
      }
      return {
        id: identifier(item.id),
        path,
        ...(item.retired === true ? { retired: true } : {}),
      };
    });
  const pathOf = (value: unknown): ChildPath => {
    const path = list(value).map(name);
    if (path.length !== 3) return reject("Invalid child application path");
    return [path[0], path[1], path[2]];
  };
  const childSites = input.childSites === undefined
    ? undefined
    : list(input.childSites).map((value): ChildSite => {
      const entry = object(value);
      knownKeys(entry, ["id", "path", "site", "retired", "previousPaths"]);
      if (entry.retired !== undefined && entry.retired !== true) {
        return reject("Invalid retired child identity");
      }
      return {
        id: identifier(entry.id),
        path: pathOf(entry.path),
        site: name(entry.site),
        ...(entry.retired ? { retired: true } : {}),
        ...(entry.previousPaths === undefined ? {} : {
          previousPaths: list(entry.previousPaths).map(pathOf),
        }),
      };
    });
  unique(
    (childSites ?? []).filter(({ retired }) => !retired)
      .map(({ path }) => JSON.stringify(path)),
    "Reused child application path",
  );
  unique(
    (childSites ?? []).filter(({ retired }) => !retired)
      .map(({ site }) => site),
    "Reused child application name",
  );
  unique(
    (declarations ?? []).filter((item) => !item.retired)
      .map((item) => JSON.stringify(item.path)),
    "Reused active export or write site",
  );
  unique(relations.map((relation) => relation.name), "Duplicate relation name");
  unique(
    [
      ...relations.flatMap((
        { id, fields },
      ) => [id, ...fields.map((field) => field.id)]),
      ...(declarations ?? []).map(({ id }) => id),
      ...(childSites ?? []).map(({ id }) => id),
    ],
    "Reused field-lock identifier",
  );
  return {
    format: 1,
    lineage: name(input.lineage),
    revision: input.revision,
    relations,
    ...(declarations ? { declarations } : {}),
    ...(childSites ? { childSites } : {}),
  };
}

export async function newId(
  lineage: string,
  path: string[],
  generation = 1,
): Promise<string> {
  const request = JSON.stringify([
    "commonfabric-local-field-lock-v1",
    lineage,
    path,
    generation,
  ]);
  return await sha256(request);
}

export async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(text),
  );
  return [...new Uint8Array(digest)].map((byte) =>
    byte.toString(16).padStart(2, "0")
  ).join("");
}

function declarationPaths(plan: Plan): string[][] {
  const paths = Object.keys(plan.view).map((name) => ["output", name]);
  for (const [verb, instructions] of Object.entries(plan.events)) {
    paths.push(["verb", verb]);
    const writes = new Set<string>();
    const sinks = new Set<string>();
    const walk = (steps: Instruction[]) => {
      for (const step of steps) {
        if (step.op === "each" || step.op === "eachInput") {
          walk(step.steps);
        } else if (step.op === "if") {
          walk(step.then);
          walk(step.else);
        } else if (step.op === "put") {
          const path = ["write", verb, step.table];
          if (step.caseSite !== undefined) path.push(step.caseSite);
          const key = JSON.stringify(path);
          if (writes.has(key)) {
            reject(`Ambiguous write sites in ${verb} for ${step.table}`);
          }
          writes.add(key);
          paths.push(path);
        } else if (step.op === "schedule") {
          if (sinks.has(step.sink)) {
            reject(`Ambiguous effect sites in ${verb} for ${step.sink}`);
          }
          sinks.add(step.sink);
        }
      }
    };
    walk(instructions);
    for (const sink of sinks) paths.push(["effect", verb, sink]);
  }
  return paths.sort((left, right) => {
    const a = JSON.stringify(left);
    const b = JSON.stringify(right);
    return a < b ? -1 : a > b ? 1 : 0;
  });
}

/** Explicitly adopts or updates export and write identities without positional matching. */
export async function lockDeclarations(
  plan: Plan,
  previous: FieldLock,
): Promise<FieldLock> {
  const lock = parseFieldLock(previous);
  const declarations = lock.declarations ?? [];
  const active = new Set(
    declarationPaths(plan).map((path) => JSON.stringify(path)),
  );
  let changed = lock.declarations === undefined;
  for (const item of declarations) {
    if (!item.retired && !active.has(JSON.stringify(item.path))) {
      item.retired = true;
      changed = true;
    }
  }
  for (const entry of active) {
    const previous = declarations.filter(({ path }) =>
      JSON.stringify(path) === entry
    );
    if (previous.some(({ retired }) => !retired)) continue;
    const path: string[] = JSON.parse(entry);
    const id = await newId(
      lock.lineage,
      ["declaration", ...path],
      previous.length + 1,
    );
    declarations.push({ id, path });
    changed = true;
  }
  if (changed) lock.revision++;
  return parseFieldLock({ ...lock, declarations });
}

/** Resolves effect sites after the field aliases are applied. */
export function bindEffectSites(
  plan: Plan,
  lock: FieldLock | undefined,
  draft: boolean,
): Plan {
  const sites = new Map(
    (lock?.declarations ?? []).filter(({ retired }) => !retired)
      .map(({ path, id }) => [JSON.stringify(path), id]),
  );
  const publicTables = Object.values(plan.tables).every((table) =>
    table.read === "all" && table.write !== "self" && table.write !== "issuer"
  );
  const stringPayload = (value: Expr): boolean => {
    if (typeof value === "string") return true;
    if (!value || typeof value !== "object" || Array.isArray(value)) {
      return false;
    }
    return value.$ === "arg" && typeof value.name === "string" ||
      value.$ === "trim" && stringPayload(value.value);
  };
  const seen = new Set<string>();
  const bind = (
    verb: string,
    instructions: Instruction[],
    topLevel = true,
  ): Instruction[] =>
    instructions.map((instruction) => {
      if (instruction.op === "if") {
        return {
          ...instruction,
          then: bind(verb, instruction.then, false),
          else: bind(verb, instruction.else, false),
        };
      }
      if (
        instruction.op === "put" && instruction.allocationSite !== undefined
      ) {
        const key = JSON.stringify([
          "write",
          verb,
          instruction.table,
          instruction.caseSite,
        ]);
        const identity = sites.get(key);
        if (!identity && !draft) {
          return reject("Lock the collection push allocation sites");
        }
        return { ...instruction, allocationSite: identity ?? "0".repeat(64) };
      }
      if (instruction.op !== "schedule") return instruction;
      if (!topLevel || !publicTables || !stringPayload(instruction.payload)) {
        return reject(
          "Schedule loopback only at the top level of a public handler with a direct string argument or literal",
        );
      }
      const key = JSON.stringify(["effect", verb, instruction.sink]);
      if (seen.has(verb)) {
        return reject(
          `Ambiguous effect sites in ${verb} for ${instruction.sink}`,
        );
      }
      seen.add(verb);
      const site = sites.get(key);
      if (!site && !draft) {
        return reject(`Lock the effect site in ${verb} before emitting a plan`);
      }
      return { ...instruction, site: site ?? "" };
    });
  return {
    ...plan,
    events: Object.fromEntries(
      Object.entries(plan.events).map((
        [name, instructions],
      ) => [name, bind(name, instructions)]),
    ),
  };
}

async function lockRelation(
  lineage: string,
  relation: string,
  schema: Table,
): Promise<RelationIdentity> {
  const fields = [];
  for (const [field, type] of Object.entries(schema.fields)) {
    fields.push({
      id: await newId(lineage, [relation, field]),
      name: field,
      storage: field,
      type,
    });
  }
  return {
    id: await newId(lineage, [relation]),
    name: relation,
    read: schema.read,
    write: schema.write,
    fields,
  };
}

/** Explicitly adopts an existing local plan's physical field names. */
export async function createFieldLock(
  plan: Plan,
  lineage: string,
): Promise<FieldLock> {
  name(lineage);
  const relations = await Promise.all(
    Object.entries(plan.tables).map(([relation, schema]) =>
      lockRelation(lineage, relation, schema)
    ),
  );
  const lock = await lockDeclarations(plan, {
    format: 1,
    lineage,
    revision: 1,
    relations,
  });
  return { ...lock, revision: 1 };
}

/** Adds explicitly selected, previously undeclared relations to the lock. */
export async function addRelationLock(
  plan: Plan,
  previous: FieldLock,
  relation: string,
  ...additional: string[]
): Promise<FieldLock> {
  const lock = parseFieldLock(previous);
  for (const name of [relation, ...additional]) {
    if (
      !Object.hasOwn(plan.tables, name) ||
      lock.relations.some(({ name: existing }) => existing === name)
    ) {
      return reject("Choose a newly declared relation");
    }
    lock.relations.push(
      await lockRelation(lock.lineage, name, plan.tables[name]),
    );
  }
  lock.revision++;
  // Check the physical schema here. New verbs and write sites require the
  // separate declaration update even when they use a relation just added.
  bindFieldLock(plan, { ...lock, declarations: undefined });
  return parseFieldLock(lock);
}

export type FieldChange =
  | { kind: "rename"; relation: string; from: string; to: string }
  | { kind: "retire"; relation: string; field: string }
  | { kind: "add"; relation: string; field: string; type: FieldType };

/** Applies explicit reviewable changes. A retired identity cannot be revived or reused. */
export async function evolveFieldLock(
  previous: FieldLock,
  changes: readonly FieldChange[],
) {
  if (!changes.length) return reject("Supply at least one field change");
  const lock = parseFieldLock(previous);
  lock.revision++;
  for (const change of changes) {
    const relation = lock.relations.find(({ name }) =>
      name === change.relation
    );
    if (!relation) return reject(`Unknown locked relation ${change.relation}`);
    const field = (name: string) =>
      relation.fields.find((field) => !field.retired && field.name === name);
    if (change.kind === "rename") {
      const original = field(change.from);
      if (
        !original || field(change.to) || change.to === "issuer" ||
        original.storage === "issuer"
      ) {
        return reject(
          "Rename an active non-issuer field to an unused source name",
        );
      }
      (original.previousNames ??= []).push(original.name);
      original.name = name(change.to);
    } else if (change.kind === "retire") {
      const original = field(change.field);
      if (!original || original.storage === "issuer") {
        return reject("Retire an active non-issuer field");
      }
      original.retired = true;
    } else {
      const fieldName = name(change.field);
      if (field(fieldName) || fieldName === "issuer") {
        return reject("Add an unused non-issuer field name");
      }
      const id = await newId(
        lock.lineage,
        [relation.name, fieldName],
        lock.revision,
      );
      const storage = relation.fields.some((field) =>
          field.storage === fieldName
        )
        ? `field_${id}`
        : fieldName;
      relation.fields.push({ id, name: fieldName, storage, type: change.type });
    }
  }
  return parseFieldLock(lock);
}

function storedField(
  aliases: Map<string, Map<string, string>>,
  table: string,
  field: string,
) {
  if (field === "$key") return field;
  return aliases.get(table)?.get(field) ??
    reject(`No active identity for ${table}.${field}`);
}

function renameRecord<Value>(
  record: Record<string, Value>,
  rename: (key: string) => string,
) {
  return Object.fromEntries(
    Object.entries(record).map(([key, value]) => [rename(key), value]),
  );
}

function rewriteExpression(
  expression: Expr,
  aliases: Map<string, Map<string, string>>,
  itemTable?: string,
  projectAsSource = false,
): Expr {
  if (expression === null || typeof expression !== "object") return expression;
  const rewrite = (value: Expr) => rewriteExpression(value, aliases, itemTable);
  if (Array.isArray(expression)) return expression.map(rewrite);
  const record = Object.fromEntries(
    Object.entries(expression).map(([key, value]) => [key, rewrite(value)]),
  );
  if (expression.$ === "rows" && typeof expression.table === "string") {
    const table = expression.table;
    const field = (name: string) => storedField(aliases, table, name);
    if (
      record.where && !Array.isArray(record.where) &&
      typeof record.where === "object"
    ) {
      record.where = renameRecord(record.where, field);
    }
    if (
      record.requireKey &&
      !Array.isArray(record.requireKey) &&
      typeof record.requireKey === "object" &&
      typeof record.requireKey.field === "string"
    ) {
      record.requireKey.field = field(record.requireKey.field);
    }

    if (Array.isArray(record.sort)) {
      record.sort = record.sort.map((column) => {
        const part = object(column);
        return {
          ...column as Record<string, Expr>,
          field: field(String(part.field)),
        };
      });
    }
    if (Array.isArray(record.project)) {
      const projected = record.project.map((name) =>
        [String(name), field(String(name))] as const
      );
      record.project = projected.map(([, stored]) => stored);
      if (
        !projectAsSource &&
        projected.some(([source, stored]) => source !== stored)
      ) {
        return {
          $: "map",
          rows: record,
          value: Object.fromEntries(
            projected.map((
              [source, stored],
            ) => [source, { $: "item", field: stored }]),
          ),
        };
      }
    }
  } else if (
    (expression.$ === "get" || expression.$ === "quantify" ||
      expression.$ === "findKey") &&
    typeof expression.table === "string" &&
    typeof expression.field === "string"
  ) {
    record.field = storedField(aliases, expression.table, expression.field);
  } else if (expression.$ === "joinRows" || expression.$ === "summarizeRows") {
    const left = object(expression.left);
    const right = object(expression.right);
    const alias = (input: Record<string, unknown>, key: string) =>
      storedField(aliases, String(input.table), key);
    record.left = { ...left, key: alias(left, String(left.key)) };
    record.right = { ...right, key: alias(right, String(right.key)) };
    record.columns = Object.fromEntries(
      Object.entries(object(expression.columns)).map(([name, value]) => {
        if (expression.$ === "summarizeRows") {
          return [name, alias(left, String(value))];
        }
        const column = object(value);
        return [name, {
          ...column,
          field: alias(
            column.side === "left" ? left : right,
            String(column.field),
          ),
        }];
      }),
    );
    if (expression.$ === "summarizeRows") {
      record.aggregates = Object.fromEntries(
        Object.entries(object(expression.aggregates)).map(([name, value]) => {
          const aggregate = object(value);
          const stored: Record<string, Expr> = { op: String(aggregate.op) };
          if (typeof aggregate.field === "string") {
            stored.field = alias(right, aggregate.field);
          }
          return [name, stored];
        }),
      );
    }
  } else if (
    expression.$ === "flatMapRows" && typeof expression.table === "string"
  ) {
    record.callback = rewriteExpression(
      expression.callback,
      aliases,
      expression.table,
    );
  } else if (
    expression.$ === "item" && typeof expression.field === "string" && itemTable
  ) {
    record.field = storedField(aliases, itemTable, expression.field);
  } else if (
    expression.rows && !Array.isArray(expression.rows) &&
    typeof expression.rows === "object" &&
    expression.rows.$ === "rows" && typeof expression.rows.table === "string"
  ) {
    const table = expression.rows.table;
    if (
      expression.$ === "map" ||
      ["groupCount", "sum", "max", "numberSum"].includes(String(expression.$))
    ) {
      record.rows = rewriteExpression(
        expression.rows,
        aliases,
        itemTable,
        true,
      );
      if (expression.$ === "map") {
        record.value = rewriteExpression(expression.value, aliases, table);
        // A source alias can disappear once the stable storage names are
        // applied. Keep that projection in its original physical normal form.
        const source = expression.value;
        const physical = record.value;
        const columns = object(record.rows).project;
        if (
          source && typeof source === "object" && !Array.isArray(source) &&
          physical && typeof physical === "object" &&
          !Array.isArray(physical) &&
          Array.isArray(columns)
        ) {
          const entries = Object.entries(physical);
          if (
            entries.length === columns.length &&
            entries.every(([name, value], index) =>
              name === columns[index] && value && typeof value === "object" &&
              !Array.isArray(value) && value.$ === "item" &&
              value.field === name
            ) &&
            entries.some(([name]) =>
              JSON.stringify(source[name]) !== JSON.stringify(physical[name])
            )
          ) {
            return record.rows;
          }
        }
      } else if (typeof expression.field === "string") {
        record.field = storedField(aliases, table, expression.field);
      }
    }
  }
  return record;
}

/** Applies locked physical column names to a lowered plan without guessing schema edits. */
export function bindFieldLock(plan: Plan, value: FieldLock): Plan {
  const lock = parseFieldLock(value);
  if (lock.declarations) {
    const active = new Set(
      lock.declarations.filter(({ retired }) => !retired)
        .map(({ path }) => JSON.stringify(path)),
    );
    const expected = declarationPaths(plan);
    if (
      active.size !== expected.length ||
      expected.some((path) => !active.has(JSON.stringify(path)))
    ) {
      reject("Explicitly update the lock for changed exports or write sites");
    }
  }
  const aliases = new Map<string, Map<string, string>>();
  for (const relation of lock.relations) {
    const schema = plan.tables[relation.name];
    if (
      !schema || schema.read !== relation.read ||
      schema.write !== relation.write
    ) {
      return reject(`Missing relation or changed access for ${relation.name}`);
    }
    const active = relation.fields.filter((field) => !field.retired);
    if (
      active.length !== Object.keys(schema.fields).length ||
      active.some((field) => schema.fields[field.name] !== field.type)
    ) {
      return reject(`Explicitly update the field lock for ${relation.name}`);
    }
    aliases.set(
      relation.name,
      new Map(active.map((field) => [field.name, field.storage])),
    );
  }
  if (aliases.size !== Object.keys(plan.tables).length) {
    return reject("A declared relation has no locked identity");
  }
  const field = (table: string) => (name: string) =>
    storedField(aliases, table, name);
  const expr = (value: Expr) => rewriteExpression(value, aliases);
  const steps = (items: Instruction[], itemTable?: string): Instruction[] => {
    const expr = (value: Expr) => rewriteExpression(value, aliases, itemTable);
    const write = (item: { key: Expr; when?: Expr }) => ({
      key: expr(item.key),
      ...(item.when === undefined ? {} : { when: expr(item.when) }),
    });
    return items.map((item) => {
      switch (item.op) {
        case "capture":
          return { ...item, value: expr(item.value) };
        case "each":
          return { ...item, steps: steps(item.steps, item.table) };
        case "eachInput":
          return { ...item, steps: steps(item.steps, itemTable) };
        case "require":
          return { ...item, test: expr(item.test) };
        case "schedule":
          return { ...item, payload: expr(item.payload) };
        case "if":
          return {
            ...item,
            test: expr(item.test),
            then: steps(item.then, itemTable),
            else: steps(item.else, itemTable),
          };
        case "put":
          return {
            ...item,
            ...write(item),
            fields: Object.fromEntries(
              Object.entries(item.fields).map(([name, value]) => [
                field(item.table)(name),
                expr(value),
              ]),
            ),
          };
        case "delete":
          return { ...item, ...write(item) };
      }
    });
  };
  return {
    tables: Object.fromEntries(
      Object.entries(plan.tables).map((
        [key, table],
      ) => [key, { ...table, fields: renameRecord(table.fields, field(key)) }]),
    ),
    initial: Object.fromEntries(
      Object.entries(plan.initial).map((
        [key, rows],
      ) => [
        key,
        Object.fromEntries(
          Object.entries(rows).map((
            [id, row],
          ) => [id, renameRecord(row, field(key))]),
        ),
      ]),
    ),
    events: Object.fromEntries(
      Object.entries(plan.events).map(([name, items]) => [name, steps(items)]),
    ),
    ...(plan.eventInputs ? { eventInputs: plan.eventInputs } : {}),
    view: Object.fromEntries(
      Object.entries(plan.view).map(([name, value]) => [name, expr(value)]),
    ),
  };
}

type LocalSnapshot = Record<string, Record<string, Record<string, Scalar>>>;

/** Prepares an offline field migration and retains removed values outside the active rows. */
export function migrateLockedRows(
  previousValue: FieldLock,
  nextValue: FieldLock,
  snapshotValue: unknown,
  defaultsValue: unknown,
): { rows: LocalSnapshot; retired: LocalSnapshot } {
  const previous = parseFieldLock(previousValue);
  const next = parseFieldLock(nextValue);
  const defaults = scalarRecord(defaultsValue);
  const snapshot: LocalSnapshot = Object.fromEntries(
    Object.entries(object(snapshotValue, "the snapshot relation map")).map((
      [table, rows],
    ) => [
      table,
      Object.fromEntries(
        Object.entries(object(rows, "a relation's rows")).map((
          [key, row],
        ) => [key, scalarRecord(row)]),
      ),
    ]),
  );
  if (
    previous.lineage !== next.lineage || next.revision <= previous.revision ||
    next.relations.length !== previous.relations.length
  ) return reject("The candidate lock does not extend this version");
  const rows: LocalSnapshot = {};
  const retired: LocalSnapshot = {};
  for (const table of Object.keys(snapshot)) {
    if (!previous.relations.some((relation) => relation.name === table)) {
      reject(`Unknown stored relation ${table}`);
    }
  }
  for (const relation of previous.relations) {
    const successor = next.relations.find((candidate) =>
      candidate.id === relation.id
    );
    if (
      !successor || successor.name !== relation.name ||
      successor.read !== relation.read ||
      successor.write !== relation.write
    ) {
      return reject(
        `Incompatible relation or access change for ${relation.name}`,
      );
    }
    const old = new Map(relation.fields.map((field) => [field.id, field]));
    const current = new Map(successor.fields.map((field) => [field.id, field]));
    for (const field of old.values()) {
      const continued = current.get(field.id);
      if (
        !continued || continued.type !== field.type ||
        continued.storage !== field.storage ||
        (field.retired && !continued.retired)
      ) {
        return reject(
          `Changed or missing historical field identity: ${field.id}`,
        );
      }
      const past = continued.previousNames ?? [];
      const expected = field.previousNames ?? [];
      if (
        expected.some((name, index) => past[index] !== name) ||
        (continued.name !== field.name && past[expected.length] !== field.name)
      ) {
        return reject(
          `Changed field history for ${relation.name}.${field.name}`,
        );
      }
    }
    for (const field of current.values()) {
      if (old.has(field.id) || field.retired) continue;
      const value = defaults[field.id];
      if (!matchesType(value, field.type)) {
        reject(`Missing typed default for ${relation.name}.${field.name}`);
      }
    }
    const active = Object.entries(snapshot[relation.name] ?? {});
    const copies = active.map(([key, value]) => {
      const row: Record<string, Scalar> = {};
      const removed: Record<string, Scalar> = {};
      const original = [...old.values()].filter((field) => !field.retired);
      if (Object.keys(value).length !== original.length) {
        reject(`Unexpected stored fields in ${relation.name}`);
      }
      for (const field of original) {
        if (!matchesType(value[field.storage], field.type)) {
          reject(`Invalid stored value in ${relation.name}.${field.name}`);
        }
      }
      for (const field of current.values()) {
        const was = old.get(field.id);
        if (field.retired) {
          if (was && !was.retired) {
            removed[field.storage] = value[field.storage];
          }
        } else {
          row[field.storage] = was ? value[field.storage] : defaults[field.id];
        }
      }
      return { key, row, removed };
    });
    rows[relation.name] = Object.fromEntries(
      copies.map(({ key, row }) => [key, row]),
    );
    retired[relation.name] = Object.fromEntries(
      copies
        .filter(({ removed }) => Object.keys(removed).length)
        .map(({ key, removed }) => [key, removed]),
    );
  }
  return { rows, retired };
}

function scalarRecord(value: unknown): Record<string, Scalar> {
  return Object.fromEntries(
    Object.entries(object(value, "a record of scalar fields")).map(
      ([name, item]) => {
        if (
          item !== null && typeof item !== "boolean" &&
          typeof item !== "string" &&
          !(typeof item === "number" && Number.isSafeInteger(item))
        ) {
          return reject(`Invalid scalar field ${name}`);
        }
        return [name, item as Scalar];
      },
    ),
  );
}

function matchesType(value: Scalar | undefined, type: FieldType): boolean {
  switch (type) {
    case "integer":
      return typeof value === "number" && Number.isSafeInteger(value);
    case "boolean":
      return typeof value === "boolean";
    case "string":
      return typeof value === "string";
  }
}
