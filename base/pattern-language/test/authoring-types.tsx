// Type-level checks for the authoring entry point.

import {
  type AnyOf,
  type AuthoredByCurrentUser,
  type CfcExpiresAtom,
  type CfcPromptSlotBoundAtom,
  type CfcStamp,
  type CfcUserAtom,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  embed,
  handler,
  type JSX,
  type Kept,
  nearest,
  pattern,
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
}

export const appendNullableDefault = handler<
  void,
  { rows: NullableDefaultRow[] }
>(
  (_, { rows }) => {
    rows.push({ nullOnly: null });
    rows.insertBefore({ title: null, nullOnly: null }, rows[0]);
    // @ts-expect-error A null-only field has no default marker.
    rows.push({});
  },
);

const nullableDefault = pattern<NullableDefaultRow, { title: string | null }>(
  ({ title }) => ({ title }),
);
export const omittedNullableDefault = nullableDefault({ nullOnly: null });
export const explicitNullableDefault = nullableDefault({
  title: null,
  nullOnly: null,
});
// @ts-expect-error Only the defaulted field can be omitted.
export const missingNullOnlyField = nullableDefault({});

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
