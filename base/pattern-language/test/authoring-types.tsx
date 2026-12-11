// Type-level checks for the authoring entry point.

import {
  type AnyOf,
  type AuthoredByCurrentUser,
  type Available,
  type CfcExpiresAtom,
  type CfcPromptSlotBoundAtom,
  type CfcStamp,
  type CfcUserAtom,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  embed,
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
  type Members,
  nearest,
  pattern,
  type PatternRef,
  type PerRowRef,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresIntegrity,
  type Statement,
  UI,
  type Vector,
  type Verb,
  type Writable,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Assert<Condition extends true> = Condition;
type Assignable<From, To> = [From] extends [To] ? true : false;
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

interface NullableDefaultRow {
  title: Default<string | null, "untitled">;
  nullOnly: null;
  nullable: string | null;
}

export const appendNullableDefault = handler<
  void,
  { rows: NullableDefaultRow[] }
>(
  (_, { rows }) => {
    rows.push({ nullOnly: null, nullable: null });
    rows.insertBefore({ title: null, nullOnly: null, nullable: "" }, rows[0]);
    // @ts-expect-error A null-only field has no default marker.
    rows.push({ nullable: null });
    // @ts-expect-error A nullable field has no default marker either.
    rows.push({ nullOnly: null });
  },
);

const nullableDefault = pattern<NullableDefaultRow, { title: string | null }>(
  ({ title }) => ({ title }),
);
export const omittedNullableDefault = nullableDefault({
  nullOnly: null,
  nullable: null,
});
export const explicitNullableDefault = nullableDefault({
  title: null,
  nullOnly: null,
  nullable: "",
});
// @ts-expect-error A null-only field has no default marker.
export const missingNullOnlyField = nullableDefault({ nullable: null });
// @ts-expect-error A nullable field has no default marker either.
export const missingNullableField = nullableDefault({ nullOnly: null });

interface NullDefaults {
  nullOnly: Default<null, null>;
  nullable: Default<string | null, null>;
}

export const appendNullDefaults = handler<
  void,
  { rows: PerSpace<NullDefaults[]> }
>(
  (_, { rows }) => {
    rows.push({});
    rows.push({ nullOnly: null, nullable: null });
    rows.insertBefore({}, rows[0]);
    rows[0].nullOnly = null;
    return rows.find((row) => {
      const value: null = row.nullOnly;
      return value === null;
    });
  },
);

const nullDefaults = pattern<NullDefaults, { value: null }>(
  ({ nullOnly }) => ({ value: nullOnly }),
);
export const omittedNullDefaults = nullDefaults({});
export const explicitNullDefaults = nullDefaults({
  nullOnly: null,
  nullable: null,
});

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
  // @ts-expect-error The first bind may already have bound `a`.
  reference.bind(first).bind({ a: "second" });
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
