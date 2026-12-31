// Type-level checks for stored rows, creation inputs and pattern outputs.

import {
  type Collection,
  type Default,
  handler,
  type Pattern,
  pattern,
  type PatternRef,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

interface OrdinaryRow {
  issuer: string;
  name: string;
}

export const appendOrdinary = handler<void, { rows: OrdinaryRow[] }>(
  (_, { rows }) => {
    const row = { issuer: "authoring field", name: "ordinary row" };
    rows.push(row);
    // @ts-expect-error An ordinary row's issuer remains a required field.
    rows.push({ name: "missing issuer" });
    const anchor = rows[0];
    rows.insertBefore(row, anchor);
    // @ts-expect-error Insertion also requires an ordinary row's issuer.
    rows.insertBefore({ name: "missing issuer" }, anchor);
  },
);

interface DefaultedRow {
  title: Default<string, "untitled">;
  note: string | undefined;
}

export const appendDefaulted = handler<void, { rows: DefaultedRow[] }>(
  (_, { rows }) => {
    rows.push({});
    rows.insertBefore({ title: "", note: undefined }, rows[0]);
    rows[0].note = undefined;
    // @ts-expect-error An empty stored field takes undefined.
    rows[0].note = null;
    // @ts-expect-error A new row cannot contain null.
    rows.push({ note: null });
  },
);

const defaulted = pattern<DefaultedRow, { note: string | undefined }>(
  ({ note }) => ({ note }),
);
export const omittedDefaults = defaulted({});
export const clearedNote = defaulted({ note: undefined });
// @ts-expect-error A creation input cannot contain null.
export const nullInput = defaulted({ note: null });

const defaultedRows = pattern<
  { rows: DefaultedRow[]; tags: string[] },
  { total: number }
>(({ rows }) => ({ total: rows.length }));
export const firstRows = [
  defaultedRows({ rows: [], tags: [] }),
  defaultedRows({ rows: [{}, { title: "first" }], tags: ["new"] }),
  defaultedRows({ rows: ["a", "b"].map((title) => ({ title })), tags: [] }),
];
export const nullRow = defaultedRows({
  // @ts-expect-error A first row cannot contain null.
  rows: [{ note: null }],
  tags: [],
});
export const unknownColumn = defaultedRows({
  // @ts-expect-error A first row names only the columns of its collection.
  rows: [{ titel: "first" }],
  tags: [],
});
// @ts-expect-error A collection without a default needs its rows.
export const missingRows = defaultedRows({ tags: [] });
const requiredRows = pattern<{ rows: OrdinaryRow[] }, { total: number }>(
  ({ rows }) => ({ total: rows.length }),
);
export const incompleteRow = requiredRows({
  // @ts-expect-error A first row must supply every required column.
  rows: [{ name: "missing issuer" }],
});

// @ts-expect-error A default has the type of its field.
export type NullDefaultValue = Default<string | undefined, null>;

interface NullableDefaults {
  only: Default<null, null>;
  word: Default<string | null, "untitled">;
  closed: Default<string | null, null>;
  nested: Default<{ title: string | null }, { title: null }>;
  scoped: PerSpace<Default<string | null, null>>;
}
const nullableDefaults = pattern<NullableDefaults, { word: string | null }>(
  ({ word }) => ({ word }),
);
export const omittedNulls = nullableDefaults({ only: null });
// @ts-expect-error A field that is always null has to be given.
nullableDefaults({});
export const givenNulls = nullableDefaults({
  only: null,
  word: null,
  closed: "2026-01-02",
  nested: { title: "title" },
  scoped: null,
});
// @ts-expect-error A field that allows null does not take another type.
nullableDefaults({ only: null, scoped: 1 });

/** Reads the values of scoped and defaulted fields, `null` among them. */
export const readNulls = handler<void, NullableDefaults>((_, state) => {
  const closed: string | null = state.closed;
  const scoped: string | null = state.scoped;
  // @ts-expect-error A scoped field that allows null can hold it.
  const text: string = state.scoped;
  state.closed = scoped;
  state.scoped = null;
  state.nested = { title: closed ?? text };
});

interface NullableRow {
  details: { notes: readonly (string | null)[] };
}

export function nullableCollection(
  rows: Collection<NullableRow>,
  issues: Collection<{ title: string; gone: null; closed: string | null }>,
) {
  rows.push({ details: { notes: [null] } });
  issues.push({ title: "a", gone: null, closed: null });
  // @ts-expect-error A field that is always null has to be given.
  issues.push({ title: "a", closed: null });
  // @ts-expect-error A field that allows null has to be given.
  issues.push({ title: "a", gone: null });
}

export const nullableInput = pattern<{ row: NullableRow }, object>(
  () => ({}),
);
export const inferredNullableInput = pattern(
  ({ text }: { text: string | null }) => ({ text: text ?? undefined }),
);
export const nullableOutput = pattern<object, { text: string | null }>(
  () => ({ text: "title" }),
);
interface Details {
  title: string | undefined;
}

/** A record containing another interface. */
interface DetailGroup {
  /** The group's summary. */
  summary: Details;
}

const details: Details = { title: undefined };
const group: DetailGroup = { summary: details };
const items: readonly Details[] = [details];
const interfaceFieldOutput = pattern<
  object,
  {
    details: Details;
    group: DetailGroup;
    items: readonly Details[];
    count?: number;
  }
>(() => ({
  details,
  group,
  items,
  [UI]: <span>{details.title}</span>,
}));
const interfaceFields = interfaceFieldOutput({});
export const interfaceField: Details = interfaceFields.details;
export const nestedInterfaceField: DetailGroup = interfaceFields.group;
export const readonlyInterfaceArray: readonly Details[] = interfaceFields.items;
export const optionalCount: number | undefined = interfaceFields.count;

export const unionOutput = pattern<
  { detailed: boolean },
  { details: Details } | { summary: DetailGroup }
>(({ detailed }) =>
  detailed
    ? { details, [UI]: <span>{details.title}</span> }
    : { summary: group, [UI]: <span>{group.summary.title}</span> }
);

const inferredInterfaceOutput = pattern(({ id }: { id: string }) => ({
  id,
  details,
  group,
  items,
}));
const inferredFields = inferredInterfaceOutput({ id: "entry" });
export const inferredInterfaceField: Details = inferredFields.details;
export const inferredNestedInterfaceField: DetailGroup = inferredFields.group;
export const inferredReadonlyInterfaceArray: readonly Details[] =
  inferredFields.items;

export const nullableInterfaceField = pattern<object, { row: NullableRow }>(
  () => ({ row: { details: { notes: [] } } }),
);
export const nullableExtraWithInterface = pattern<
  object,
  { details?: Details }
>(
  // @ts-expect-error The output declaration does not include `extra`.
  () => ({ extra: { title: "ok", invalid: null } }),
);

const optionalOutput = pattern<object, { count?: number }>(
  () => ({}),
) satisfies Pattern<object, { count?: number }>;
// @ts-expect-error Only declared output fields are available to callers.
export const extraOutputDetails = optionalOutput({}).details;

/** The explicit overload's contextual return type for a declared output. */
type DeclaredPatternResult<Output extends object> = ReturnType<
  Parameters<typeof pattern<object, Output>>[0]
>;

export const nullableExtraOutput = pattern<object, { details: Details }>(
  (): DeclaredPatternResult<{ details: Details }> => ({
    details,
    // @ts-expect-error The return annotation checks excess fields on the literal.
    extra: { title: "ok", invalid: null },
  }),
);
export const excessInterfaceField = pattern<object, { details: Details }>(
  (): DeclaredPatternResult<{ details: Details }> => ({
    // @ts-expect-error The literal must match the declared interface.
    details: { title: "ok", invalid: null },
  }),
);
export const excessInterfaceArray = pattern<
  object,
  { items: readonly Details[] }
>(
  (): DeclaredPatternResult<{ items: readonly Details[] }> => ({
    // @ts-expect-error Each array element must match the declared interface.
    items: [{ title: "ok", invalid: null }],
  }),
);
export const nullDeclaredField = pattern<object, { details: Details }>(
  // @ts-expect-error A declared interface field cannot be replaced with `null`.
  () => ({ details: null }),
);
export const broadFields = pattern<
  object,
  { value: unknown; items: readonly [string, object] }
>(() => ({ value: { count: 1 }, items: ["entry", { count: 2 }] }));

pattern<object, { value: object }>(() => ({ value: [1, 2] }));
pattern<object, { value: object }>(() => ({ value: { title: "ok" } }));
export const nullableOptionalOutput = pattern<
  object,
  { title?: string | null }
>(
  () => ({}),
);
export const inferredNullableOutput = pattern(() => ({ text: null }));
export const standalone = pattern<{ id: string }>(({ id }) => ({
  details: [{ id, note: undefined }],
  [UI]: <span>{id}</span>,
}));
export const emptyOutput = pattern<{ id: string }, Record<never, never>>(
  ({ id }) => ({ id, [UI]: <span>{id}</span> }),
);

export function exportedVerbTypeChecks(
  rename: Verb<Details>,
  nullableRename: Verb<{ title: string; invalid: null }>,
  nullableStringRename: Verb<string | null>,
) {
  const valid = pattern<object, { rename: Verb<Details> }>(() => ({ rename }));
  const standalone = pattern<object>(() => ({ rename }));
  valid({}).rename({ title: "ok" });
  // @ts-expect-error A payload literal can only supply declared event fields.
  valid({}).rename({ title: "ok", invalid: null });
  const nullable = pattern<object>(
    () => ({ actions: { rename: nullableRename } }),
  );
  const declared = pattern<object, { rename: typeof nullableRename }>(
    () => ({ rename: nullableRename }),
  );
  const callable = pattern<object, { rename: (event: string) => void }>(
    () => ({ rename: nullableStringRename }),
  );
  return { valid, standalone, nullable, declared, callable };
}

export function nullableReference(
  reference: PatternRef<{ title: string | null }, object>,
) {
  reference({ title: null });
  reference.bind({ title: null });
}

export function runtimeUpdateChecks() {
  const body = () => ({ [UI]: <p>text</p> });
  const stated = pattern(body, { runtimeUpdates: "never-relax" });
  const declared = pattern<object, { title: string }>(
    () => ({ title: "" }),
    { runtimeUpdates: "never-relax" },
  );
  // @ts-expect-error A source states only that updates never relax it.
  pattern(body, { runtimeUpdates: "allow" });
  // @ts-expect-error The options name no other setting.
  pattern(body, { updates: "never-relax" });
  return { stated, declared };
}
