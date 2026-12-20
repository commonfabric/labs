// Type-level checks for the authoring entry point.

import {
  type AdmitsSender,
  agent,
  type Anchor,
  anchorsOf,
  type AnyOf,
  type AuthoredByCurrentUser,
  type Available,
  type CfcExpiresAtom,
  type CfcPromptSlotBoundAtom,
  type CfcStamp,
  type CfcUserAtom,
  type Collection,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  embed,
  fetchJson,
  type FieldAnchors,
  generateObject,
  generateText,
  handler,
  hasError,
  hasIntegrity,
  type InstanceRef,
  type Integrity,
  type InterfaceRow,
  isObsolete,
  isPending,
  type JSX,
  type Kept,
  llmDialog,
  type Members,
  nearest,
  once,
  type Pattern,
  pattern,
  type PatternRef,
  type PerRowRef,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Presence,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresIntegrity,
  searchText,
  type Statement,
  type Text,
  type TextRange,
  TITLE,
  type TrustedActionWrite,
  UI,
  type Vector,
  type Verb,
  type Writable,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Assert<Condition extends true> = Condition;
type Assignable<From, To> = [From] extends [To] ? true : false;

type Note = { flavor: string; note: string };

/** Sender admission adds no fields to the event. */
export type NoteKeys = Assert<Assignable<keyof AdmitsSender<Note>, keyof Note>>;

/** The bound verb accepts the same event that the handler receives. */
export const leaveNote: (state: Note) => Verb<Note> = handler<
  AdmitsSender<Note>,
  Note
>(({ flavor, note }, state) => {
  state.flavor = flavor;
  state.note = note;
});

type Metadata<T extends { readonly __ct_cfc__?: CfcStamp<unknown, unknown> }> =
  NonNullable<NonNullable<T["__ct_cfc__"]>["meta"]>;

type TasterA = CfcUserAtom & { readonly subject: "did:example:a" };
type TasterB = CfcUserAtom & { readonly subject: "did:example:b" };
type Friday = CfcExpiresAtom & { readonly timestamp: 1_800_000_000_000 };

type VisibleUntilFriday = Confidential<
  string,
  readonly [AnyOf<readonly [TasterA, TasterB]>, Friday]
>;
type Confidentiality = Metadata<VisibleUntilFriday>["confidentiality"];
type Alternatives = NonNullable<Confidentiality[0]["__ct_cfc_any_of__"]>;
export type HasTwoAlternatives = Assert<
  Assignable<Alternatives, readonly [TasterA, TasterB]>
>;
export type HasSeparateExpiry = Assert<Assignable<Confidentiality[1], Friday>>;
// @ts-expect-error The expiry is a second clause, not a third alternative.
export type ExpiryInOr = Assert<Assignable<Friday, Alternatives[number]>>;

type Authored = AuthoredByCurrentUser<string>;
type Represented = RepresentsCurrentUser<string>;
type Writer = WriteAuthorizedBy<string, CurrentPrincipal>;
export type AuthorSubject = Assert<
  Assignable<Metadata<Authored>["addIntegrity"][0], {
    readonly kind: "authored-by";
    readonly subject: CurrentPrincipal;
  }>
>;
export type RepresentedSubject = Assert<
  Assignable<Metadata<Represented>["addIntegrity"][0], {
    readonly kind: "represents-principal";
    readonly subject: CurrentPrincipal;
  }>
>;
export type WriterSubject = Assert<
  Assignable<Metadata<Writer>["writeAuthorizedBy"], CurrentPrincipal>
>;
export type AuthorshipAsRepresentation = Assert<
  // @ts-expect-error An authorship declaration cannot stand in for representation.
  Assignable<Authored, Represented>
>;
// @ts-expect-error An authorship declaration cannot stand in for a writer.
export type AuthorshipAsWriter = Assert<Assignable<Authored, Writer>>;
// @ts-expect-error A represented principal is not a writer declaration.
export type RepresentationAsWriter = Assert<Assignable<Represented, Writer>>;

type Source = { readonly tag: "compose" };
type RequiredPromptSlot = CfcPromptSlotBoundAtom<Source, "system"> & {
  readonly surface: "review";
  readonly valueDigest: "sha256:test";
};
type Prompt = RequiresIntegrity<string, readonly [RequiredPromptSlot]>;
type Requirement = Metadata<Prompt>["requiredIntegrity"][0];
export type IntegrityParameters = Assert<
  Assignable<Requirement, {
    readonly source: Source;
    readonly role: "system";
    readonly surface: "review";
    readonly valueDigest: "sha256:test";
  }>
>;
export type MissingDigest = Assert<
  // @ts-expect-error This requirement calls for a value digest.
  Assignable<Omit<Requirement, "valueDigest">, Requirement>
>;
export type WrongRole = Assert<
  // @ts-expect-error The prompt role and source parameters have different types.
  Assignable<Requirement["source"], Requirement["role"]>
>;

interface Flavor {
  name: string;
}

interface Rating extends Statement {
  flavor: Flavor;
  mark: boolean;
  note: string | undefined;
  weight: Default<number, 1>;
}

interface Inputs {
  ratings: PerSpace<Rating[]>;
  count: PerUser<number>;
  draft: PerSession<Default<string, "">>;
  title: Writable<string>;
}

const rate = handler<
  { flavor: Flavor; mark: boolean },
  { ratings: Rating[]; title: Writable<string> }
>(({ flavor, mark }, { ratings, title }, { issuer }) => {
  const existing = ratings.find((row) => row.issuer === issuer);
  if (existing) {
    existing.mark = mark;
    ratings.remove(existing);
    // @ts-expect-error Only the runtime assigns the issuer.
    existing.issuer = issuer;
  } else {
    ratings.push({ flavor, mark });
    // @ts-expect-error A row literal is not a previously issued statement.
    ratings.push({ flavor, mark, issuer });
    // @ts-expect-error A row literal must supply every non-default required field.
    ratings.push({ flavor });
  }
  title.set(title.get());
  // @ts-expect-error A number cannot be assigned through a string field reference.
  title.set(1);
});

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

export const asyncBody = handler<void, object>(
  // @ts-expect-error Handlers must finish synchronously.
  async () => {
    await Promise.resolve();
  },
);
export const thenableBody = handler<void, object>(
  // @ts-expect-error Handlers cannot return thenables.
  (): PromiseLike<unknown> => Promise.resolve(),
);
export const nullableEvent = handler<{ text: string | null }, object>(
  // @ts-expect-error An event payload type cannot contain null.
  () => {},
);
export const nullableWrite = handler<void, { title: Writable<string | null> }>(
  // @ts-expect-error A writable field type cannot contain null.
  () => {},
);

export const handlesDecodedValue = pattern<
  { read: () => { text: string | null } },
  { text: string | undefined }
>(({ read }) => ({ text: read().text ?? undefined }));

export function nullableQueryParameters(query: string | null) {
  const rows = [{ text: "title" }];
  // @ts-expect-error A query parameter cannot contain null.
  searchText(rows, query, { fields: (row) => [row.text] });
}

export const writeEmptyValue = handler<
  void,
  { title: PerSession<Writable<string | undefined>> }
>(
  (_, { title }) => {
    title.set(undefined);
  },
);

interface Output {
  rate: Verb<{ flavor: Flavor; mark: boolean }>;
  [UI]: JSX.Element;
}

const Card = pattern<{ text: string }, { [UI]: JSX.Element }>(({ text }) => ({
  [UI]: <span>{text}</span>,
}));

export default pattern<Inputs, Output>(
  ({ ratings, title, draft }, { viewer }) => {
    const flavors: Kept<Flavor[]> = ratings.map((rating) => rating.flavor);
    const ownRating = ratings.find((rating) => rating.issuer === viewer);
    return {
      rate: rate({ ratings, title }),
      [UI]: <Card text={ownRating?.flavor.name ?? flavors[0]?.name ?? draft} />,
    };
  },
);

// @ts-expect-error A string cannot represent a principal.
export type StringAsPrincipal = Assert<Assignable<string, Principal>>;
// @ts-expect-error An opaque vector cannot be read by component index.
export type VectorComponent = Vector<"numbers">[0];

export function nearestTypeChecks(
  rows: readonly { key: Vector<"embedder"> }[],
  correct: Vector<"embedder">,
  other: Vector<"numbers">,
) {
  nearest(rows, (row) => row.key, correct);
  nearest(
    rows,
    (row) => row.key,
    embed({ sink: "embedder", text: "notes" }).result,
  );
  // @ts-expect-error The query vector and indexed key have different sources.
  nearest(rows, (row) => row.key, other);
}

const inferred = pattern(({ title }: { title: string }) => ({
  display: title,
}));
export const composedDisplay: string = inferred({ title: "Home" }).display;

export function interfaceOutputTypeChecks(flavor: Flavor) {
  const inferred = pattern(() => flavor);
  const declared = pattern<object, Flavor>(() => ({ ...flavor }));
  return { inferred: inferred({}).name, declared: declared({}).name };
}

interface Address {
  street: Confidential<string, readonly [TasterA]>;
  lines: string[];
  entry: { kind: "door"; code: string } | { kind: "desk"; floor: number };
}

interface Listing {
  address: Address;
  title: string;
  note: string | undefined;
  caption: Writable<string>;
  rename: Verb<{ text: string }>;
}

export type ReadsNestedPolicy = Assert<
  Assignable<
    Metadata<Listing["address"]["street"]>["confidentiality"][0],
    TasterA
  >
>;

const ListingCard = pattern<
  { title: string; listing: Listing },
  { summary: string; [UI]: JSX.Element }
>(({ title, listing }) => ({
  summary: listing.address.street,
  [UI]: <div>{title}</div>,
}));

export function referenceTypeChecks(
  listing: InstanceRef<Listing>,
  members: Members<Listing>,
) {
  const reference: PatternRef<{ listing: Listing }, { summary: string }> =
    ListingCard.bind({ title: "Entry" });
  const perRow: PerRowRef<{ listing: Listing }, { summary: string }> =
    reference;
  const rows = [{ kind: perRow, listing }];
  const views = rows.map((row) => <row.kind listing={row.listing} />);
  const first = members.find((member) => member === listing);
  if (first !== undefined) {
    first.caption.set("New caption");
    first.rename({ text: "Updated" });
  }
  members.push(listing);
  const raw: Listing = listing;
  // @ts-expect-error A member is an instance reference rather than an interface-shaped record.
  members.push(raw);
  const mounted = (
    <section>{members.map((member) => <article>{member}</article>)}</section>
  );
  reference({ listing });
  reference.bind({ listing })({});
  // @ts-expect-error The remaining required input must be supplied.
  reference({});
  // @ts-expect-error This input is already bound.
  reference.bind({ title: "Again" });
  const invalidInput = { listing, extra: true };
  // @ts-expect-error Binding a variable cannot hide an unknown input.
  reference.bind(invalidInput);
  const partial: Partial<{ listing: Listing }> = {};
  // @ts-expect-error A possibly absent key cannot be removed from the input type.
  reference.bind(partial);
  // @ts-expect-error The input has the wrong type.
  reference.bind({ listing: "Entry" });
  // @ts-expect-error The result does not export a rank.
  const wrong: PatternRef<{ listing: Listing }, { rank: number }> = reference;
  return { views, mounted, wrong };
}

// T-LANG-24 and T-LABEL-38 share the same draft and reviewed control.
type DraftRoom = {
  title: string;
  editor: PatternRef<{ text: Writable<string> }, { title: string }>;
  draft: Writable<string>;
  notes: TrustedActionWrite<{ text: string }[], typeof addNote>;
};

const addNote: (state: DraftRoom) => Verb<{ text: string }> = handler<
  { text: string },
  DraftRoom
>(
  ({ text }, room) => {
    room.notes.push({ text });
  },
);

export function composerTypeChecks(room: DraftRoom) {
  const editor = room.editor({ text: room.draft });
  return (
    <div>
      {room.title}
      {editor.title}
      <room.editor text={room.draft} />
      <cf-submit-input discloses={[room.title]} onSubmit={addNote(room)} />
    </div>
  );
}

export function writeAndVerbTypeChecks(title: Writable<string>) {
  // @ts-expect-error A caller cannot widen the values that may be written to the field.
  const writable: Writable<string | number> = title;
  // @ts-expect-error An ordinary callback is not a verb bound by the runtime.
  const verb: Verb<void> = () => {};
  return { writable, verb };
}

export function unionBindTypeChecks(
  reference: PatternRef<{ a: string; b: string }, { display: string }>,
  first: { a: string } | { b: string },
  sameKeys: { a: "one" } | { a: "two" },
) {
  // @ts-expect-error The union does not supply the same keys in every branch.
  reference.bind(first);
  return reference.bind(sameKeys).bind({ b: "second" })({});
}

export function interfaceRowTypeChecks(row: InterfaceRow<Listing>) {
  const title: Available<string> = row.title;
  const note: Available<string | undefined> = row.note;
  // @ts-expect-error A field of an interface row can be unavailable.
  const plainTitle: string = title;
  if (hasError(title) || isObsolete(title)) {
    const message: string | undefined = title.message;
    return message;
  }
  if (isPending(note)) {
    // @ts-expect-error A pending reason carries no message.
    return note.message;
  }
  return plainTitle;
}

export function hasIntegrityTypeChecks(value: { text: string }) {
  if (hasIntegrity<readonly [RequiredPromptSlot]>(value)) {
    const text: string = value.text;
    const proved: Integrity<{ text: string }, readonly [RequiredPromptSlot]> =
      value;
    return { text, proved };
  }
}

export const presentation = (
  <cf-theme>
    <cf-screen>
      <cf-card style={{ flex: 1, fontFamily: "Georgia, serif" }}>
        <cf-badge color="primary" />
        <cf-avatar name="A" />
        <cf-profile-badge variant="chip" />
        <cf-markdown content="Text" />
        <cf-code-editor language="text/markdown" />
        <cf-cell-link label="Open" />
        <cf-submit-input buttonText="Save" />
        <a href="/more">
          <time dateTime="2026-01-01">January</time>
        </a>
        <progress value={2} max={3} style="width:100%" />
        <svg viewBox="0 0 20 20">
          <g stroke="currentColor">
            <path d="M0 0L10 10" />
            <circle cx={10} cy={10} r={2} />
            <rect width={4} height={5} />
            <line x1={0} y1={0} x2={4} y2={5} />
          </g>
        </svg>
      </cf-card>
    </cf-screen>
  </cf-theme>
);

// @ts-expect-error The title is inferred only from the pattern result.
pattern<object, { [TITLE]: string }>(() => ({ [TITLE]: "Hello" }));
// @ts-expect-error Titles are plain text.
pattern<object, Record<never, never>>(() => ({ [TITLE]: 12 }));
// @ts-expect-error The host chooses how an outside link opens.
const linkTarget = <a href="https://example.org" target="_blank" />;
// @ts-expect-error A form cannot submit to a URL.
const formDestination = <form action="https://example.org" />;
void linkTarget;
void formDestination;

// @ts-expect-error Style declarations are flat.
export const nestedStyle = <div style={{ color: { value: "red" } }} />;

type Picked = { picked: string; count: number };
const pickLabel = handler<{ label: string }, Picked>((event, state) => {
  state.picked = event.label;
});
// deno-lint-ignore ban-types -- A chip's events carry no data.
const countChip = handler<{}, Picked>((_, state) => {
  state.count = state.count + 1;
});
const needsValue = handler<{ value: string }, Picked>((event, state) => {
  state.picked = event.value;
});
const clear = handler<void, Picked>((_, state) => {
  state.picked = "";
});

/** Native inputs supply the field that the person edited. */
export const inputControls = (
  state: Picked,
  check: Verb<{ checked: boolean }>,
  kind: Verb<{ type: string }>,
  price: Verb<{ value: number }>,
  presence: Presence<string>,
  checked: Presence<{ checked: boolean }>,
  value: Presence<{ value: string }>,
  inputType: Presence<{ type: string }>,
) => (
  <div>
    <input onInput={needsValue(state)} />
    <input type="number" onInput={needsValue(state)} />
    <input type="checkbox" onInput={check} />
    <input type="radio" onInput={check} />
    <input type="rAdIo" onInput={check} />
    <input type={state.picked} onInput={kind} />
    <input type="text" onInput={clear(state)} />
    <input onInput={() => clear(state)()} />
    <input onInput={presence} />
    <input type="number" onInput={value} />
    <input type="ChEcKbOx" onInput={checked} />
    <input type={state.picked} onInput={inputType} />
    {/* @ts-expect-error A number input still supplies a string. */}
    <input type="number" onInput={price} />
    {/* @ts-expect-error A checkbox supplies checked. */}
    <input type="checkbox" onInput={needsValue(state)} />
    {/* @ts-expect-error A radio button cannot publish a text value. */}
    <input type="RADIO" onInput={presence} />
    {/* @ts-expect-error A dynamic type has no fixed value for presence. */}
    <input type={state.picked} onInput={presence} />
    {/* @ts-expect-error Only checkable inputs publish a check mark. */}
    <input type="number" onInput={checked} />
    {/* @ts-expect-error A compiled binding has no access to the DOM event. */}
    <input onInput={(_event: Event) => clear(state)()} />
    {/* @ts-expect-error Text inputs supply value. */}
    <input onInput={check} />
    {/* @ts-expect-error A dynamic type can switch to a radio button. */}
    <input type={state.picked} onInput={needsValue(state)} />
    {/* @ts-expect-error A dynamic type can switch to a text input. */}
    <input type={state.picked} onInput={check} />
    {/* @ts-expect-error Inputs supply no label. */}
    <input onInput={pickLabel(state)} />
  </div>
);

/** The display controls take plain values and bind their own events. */
export const displayControls = (state: Picked) => {
  const count = countChip(state);
  return (
    <div>
      <cf-heading level={2} noMargin>Title</cf-heading>
      <cf-text variant="caption" tone="muted" block truncate slot="header">
        Note
      </cf-text>
      <cf-separator orientation="vertical" decorative />
      <cf-chip
        label={state.picked}
        color="primary"
        size="sm"
        removable
        interactive
        oncf-click={count}
        oncf-remove={clear(state)}
      />
      <cf-chip label="Bob" oncf-remove={() => count({})} />
      <cf-list-item label="Clear" oncf-click={clear(state)} />
      <cf-list-item
        label="Settings"
        description="Preferences"
        expandable
        oncf-click={() => pickLabel(state)({ label: "Settings" })}
      />
      {/* @ts-expect-error A text tone is one of the declared names. */}
      <cf-text tone="loud" />
      {/* @ts-expect-error The chip's sizes are the component's own. */}
      <cf-chip size="s" />
      {/* @ts-expect-error The chip no longer takes a variant. */}
      <cf-chip variant="primary" />
      {/* @ts-expect-error A heading level is a number. */}
      <cf-heading level="2" />
      {/* @ts-expect-error A list item's click carries no value. */}
      <cf-list-item oncf-click={needsValue(state)} />
      {/* @ts-expect-error The pattern set the label, so the click does not echo it. */}
      <cf-list-item label="Settings" oncf-click={pickLabel(state)} />
      {/* @ts-expect-error A chip's click carries no label. */}
      <cf-chip oncf-click={pickLabel(state)} />
      {/* @ts-expect-error A list item's expansion carries no label. */}
      <cf-list-item oncf-expand={pickLabel(state)} />
    </div>
  );
};

const pressKey = handler<{ code: string; ctrl: boolean }, Picked>((
  event,
  state,
) => {
  state.picked = event.code;
});
const toggleOpen = handler<{ open: boolean }, Picked>((event, state) => {
  state.picked = String(event.open);
});

const clearKey = handler<undefined, Picked>((_, state) => {
  state.picked = "";
});

/** Keyboard and layout controls take plain values and their own events. */
export const layoutControls = (state: Picked) => (
  <div>
    <cf-keybind
      name="next"
      code="BracketRight"
      ctrl
      alt
      preventDefault
      oncf-keybind={pressKey(state)}
    />
    <cf-keybind code="Escape" oncf-keybind={clearKey(state)} />
    <cf-collapsible open oncf-toggle={toggleOpen(state)}>
      <cf-text slot="trigger">More</cf-text>
      Details
    </cf-collapsible>
    <cf-resizable-panel-group direction="horizontal" stackBelow={768}>
      <cf-resizable-panel defaultSize={28} minSize={20} maxSize={45}>
        A
      </cf-resizable-panel>
      <cf-resizable-handle withHandle />
      <cf-resizable-panel defaultSize={72} minSize={40} hideWhenStacked>
        B
      </cf-resizable-panel>
    </cf-resizable-panel-group>
    {/* @ts-expect-error A shortcut matches by code. JSX reserves key. */}
    <cf-keybind key="k" />
    {/* @ts-expect-error A keybind's event carries no open state. */}
    <cf-keybind code="KeyR" oncf-keybind={toggleOpen(state)} />
    {/* @ts-expect-error A collapsible's toggle carries no key code. */}
    <cf-collapsible oncf-toggle={pressKey(state)} />
    {/* @ts-expect-error A panel's size is a number. */}
    <cf-resizable-panel defaultSize="28" />
  </div>
);

const selectMarker = handler<{ index: number }, Picked>((event, state) => {
  state.picked = String(event.index);
});

/** A map reports only the selected index, never the marker's data. */
export const mapControls = (state: Picked) => (
  <div>
    <cf-map
      markers={[{ position: { lat: 1, lng: 2 }, title: "Park" }]}
      center={{ lat: 1, lng: 2 }}
      zoom={10}
      selection={0}
      oncf-marker-click={selectMarker(state)}
    />
    {/* @ts-expect-error A marker selection carries no key code. */}
    <cf-map oncf-marker-click={pressKey(state)} />
    {/* @ts-expect-error Coordinates are numbers. */}
    <cf-map center={{ lat: "1", lng: 2 }} />
  </div>
);

type SharedNote = {
  body: Default<Text, "">;
  cursor?: Anchor;
  selection?: TextRange;
};

/** Selections keep the version observed by the editor. */
export const selectText = handler<
  { start: number; end: number; version: number },
  SharedNote
>((event, note) => {
  const offsets: FieldAnchors = anchorsOf(note.body);
  note.cursor = note.body.anchor(offsets.get("start") ?? 0);
  note.selection = note.body.range(event.start, event.end, event.version);
  note.body.applyChanges([{
    from: 0,
    to: note.body.length,
    insert: note.body.trim(),
  }]);
  // @ts-expect-error A computed string has no field identity.
  anchorsOf(note.body.trim());
  // @ts-expect-error The index belongs to the runtime.
  offsets.set("start", 0);
});

/** A shared editor takes the stored field and a list of positioned highlights. */
export const sharedEditor = (body: Text, range: TextRange) => (
  <cf-code-editor $value={body} highlights={[{ range, active: true }]} />
);

// @ts-expect-error An ordinary string has no version.
export const unboundEditor = <cf-code-editor $value="plain" />;

type ConnectorRating = { confidence: "high" | "low"; values?: number[] };

export function issuedTasks(
  tasks: { text: string; version: number }[],
  save: Verb<{ text: string }>,
) {
  return tasks.map((task) => {
    const event = { text: task.text };
    const sent = once(save, event, task.version);
    const perUser = once<PerUser<boolean>>(save, task.text ? event : undefined);
    const run = agent<ConnectorRating>({
      prompt: ["Rate", task.text],
      inputs: { task, tasks },
      progress: true,
      key: { version: task.version },
      ceiling: [],
    });
    const message: string | undefined = run.progress?.message;
    const value: ConnectorRating | undefined = run.result;
    // @ts-expect-error A verb that accepts text cannot receive a number.
    once(save, { text: 3 });
    // @ts-expect-error An input names a reference.
    agent<string>({ prompt: "Read", inputs: { task: task.text } });
    return {
      pending: sent.pending || perUser.pending,
      error: run.error,
      message,
      value,
    };
  });
}

export function connectorTypes(active: boolean) {
  const prompt = active ? "rate" : undefined;
  const request = { prompt, context: { items: [1, 2] }, model: "small" };
  generateText(request);
  generateObject<ConnectorRating>(request);
  fetchJson<ConnectorRating[]>({ url: active ? "/ratings" : undefined });
  // @ts-expect-error A decoded reply cannot construct an instance reference.
  fetchJson<{ target: InstanceRef<ConnectorRating> }>({ url: "/ratings" });
  // @ts-expect-error Optional data can be absent but cannot be null.
  generateObject<{ score?: number | null }>(request);
  const save = handler<ConnectorRating, object>((event) => ({
    saved: event.confidence,
  }));
  const lookup = (query: { name: string }) => query.name;
  const dialog = llmDialog({
    model: "small",
    tools: { save: save({}), lookup: { kind: "view", view: lookup } },
  });
  dialog.clear({});
}
