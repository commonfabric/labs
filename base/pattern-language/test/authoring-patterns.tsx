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

// @ts-expect-error A null-only field cannot declare a default.
export type NullDefault = Default<null, null>;
// @ts-expect-error A defaulted field type cannot include null.
export type NullableDefault = Default<string | null, "untitled">;
// @ts-expect-error The only empty default is undefined.
export type NullDefaultValue = Default<string | undefined, null>;
// @ts-expect-error A defaulted record cannot contain a nullable field.
export type NestedNullDefault = Default<{ title: string | null }, {
  title: null;
}>;
// @ts-expect-error A scoped field type cannot include null.
export type NullableScope = PerSpace<string | null>;

interface NullableRow {
  details: { notes: readonly (string | null)[] };
}

export function nullableCollection(rows: Collection<NullableRow>) {
  // @ts-expect-error Nested row fields cannot contain null.
  rows.push({ details: { notes: [null] } });
}

export const nullableInput = pattern<{ row: NullableRow }, object>(
  // @ts-expect-error A pattern input type cannot contain null.
  () => ({}),
);
export const inferredNullableInput = pattern(
  // @ts-expect-error Inferred pattern inputs cannot contain null either.
  ({ text }: { text: string | null }) => ({ text: text ?? undefined }),
);
export const nullableOutput = pattern<object, { text: string | null }>(
  // @ts-expect-error A pattern output type cannot contain null.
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
  // @ts-expect-error Declared interface fields are checked for nested nulls.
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
pattern<object, { value: object }>(
  // @ts-expect-error An array in an `object` field cannot contain `null`.
  () => ({ value: [1, null] }),
);

export const nullableObjectField = pattern<object, { value: object }>(
  // @ts-expect-error A field declared as `object` cannot contain nested nulls.
  () => ({ value: { invalid: null } }),
);
export const nullableUnknownField = pattern<object, { value: unknown }>(
  // @ts-expect-error A field declared as `unknown` cannot be returned as `null`.
  () => ({ value: null }),
);
export const nullableObjectArray = pattern<
  object,
  { items: readonly object[] }
>(
  // @ts-expect-error Broadly typed array elements still have stored fields.
  () => ({ items: [{ invalid: null }] }),
);
export const nullableNestedObject = pattern<
  object,
  { box: { value?: object } }
>(
  // @ts-expect-error An optional nested `object` field cannot contain null.
  () => ({ box: { value: { invalid: null } } }),
);
export const nullableOptionalOutput = pattern<
  object,
  { title?: string | null }
>(
  // @ts-expect-error An optional output's declared type cannot contain null.
  () => ({}),
);
// @ts-expect-error Inferred pattern outputs cannot contain null either.
export const inferredNullableOutput = pattern(() => ({ text: null }));
// @ts-expect-error Inference checks every field of the returned record.
export const inferredExcessInterfaceField = pattern(() => ({
  details: { ...details, invalid: null },
}));
// @ts-expect-error Inference checks every field of every array element.
export const inferredExcessInterfaceArray = pattern(() => ({
  items: [{ ...details, invalid: null }],
}));
export function inferredNullableInterfaceOutput(row: NullableRow) {
  // @ts-expect-error Inference also checks nested fields of interface types.
  return pattern(() => ({ row }));
}

export const standalone = pattern<{ id: string }>(({ id }) => ({
  details: [{ id, note: undefined }],
  [UI]: <span>{id}</span>,
}));
export const standaloneNullableOutput = pattern<{ id: string }>(
  // @ts-expect-error A pattern with only its input type specified still checks its output.
  ({ id }) => ({ id, title: null }),
);
export const standaloneNestedNullableOutput = pattern<{ id: string }>(
  // @ts-expect-error A standalone pattern also checks fields in nested records.
  ({ id }) => ({ details: [{ id, title: null }] }),
);
export const broadNullableOutput = pattern<{ id: string }, object>(
  // @ts-expect-error An explicit object output still checks its data fields.
  ({ id }) => ({ id, title: null }),
);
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
  const invalid = pattern<object>(
    // @ts-expect-error An exported verb's event cannot contain null.
    () => ({ actions: { rename: nullableRename } }),
  );
  const invalidDeclared = pattern<object, { rename: typeof nullableRename }>(
    // @ts-expect-error A declared verb's event cannot contain null either.
    () => ({ rename: nullableRename }),
  );
  const invalidCallable = pattern<object, { rename: (event: string) => void }>(
    // @ts-expect-error A nullable verb cannot be exported as a plain callable.
    () => ({ rename: nullableStringRename }),
  );
  return { valid, standalone, invalid, invalidDeclared, invalidCallable };
}

export function nullableReference(
  reference: PatternRef<{ title: string | null }, object>,
) {
  // @ts-expect-error Creation through a pattern reference cannot store null.
  reference({ title: null });
  // @ts-expect-error Binding a creation input cannot store null.
  reference.bind({ title: null });
}
