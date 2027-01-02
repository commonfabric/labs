// Type-level checks for the authoring entry point.

import {
  type AdmitsSender,
  agent,
  type AnyOf,
  type AuthoredByCurrentUser,
  type AuthoredForCurrentUser,
  type Available,
  type CfcExpiresAtom,
  type CfcPromptSlotBoundAtom,
  type CfcStamp,
  type CfcUserAtom,
  type CommandByAction,
  type Confidential,
  createSpace,
  type CurrentPrincipal,
  type Default,
  embed,
  fetchJson,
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
  pattern,
  type PatternRef,
  type PatternState,
  type PerRowRef,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresIntegrity,
  searchText,
  type Statement,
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

type Risk = {
  type: "https://commonfabric.org/cfc/atom/Caveat";
  kind: "prompt-injection-risk-unscreened";
  source:
    "cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a";
};
type Sheet = Confidential<AuthoredForCurrentUser<string>, readonly [Risk]>;
export type SheetCaveat = Assert<
  Assignable<Metadata<Sheet>["confidentiality"][0], Risk>
>;

type Authored = AuthoredByCurrentUser<string>;
type AuthoredFor = AuthoredForCurrentUser<string>;
type Represented = RepresentsCurrentUser<string>;
type Writer = WriteAuthorizedBy<string, CurrentPrincipal>;
export type AuthorSubject = Assert<
  Assignable<Metadata<Authored>["addIntegrity"][0], {
    readonly kind: "authored-by";
    readonly subject: CurrentPrincipal;
  }>
>;
export type AuthoredForSubject = Assert<
  Assignable<Metadata<AuthoredFor>["addIntegrity"][0], {
    readonly kind: "authored-for";
    readonly subject: CurrentPrincipal;
  }>
>;
// @ts-expect-error The weaker declaration cannot stand in for authorship.
export type AuthoredForAsAuthorship = Assert<Assignable<AuthoredFor, Authored>>;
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
  () => {},
);
export const nullableWrite = handler<void, { title: Writable<string | null> }>(
  (_, { title }) => title.set(title.get() === null ? "title" : null),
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
  // @ts-expect-error A new space cannot supply a title or listing.
  createSpace(ListingCard);
  const room = pattern((s: PatternState<{ seats: Default<number, 0> }>) => ({
    seats: s.seats,
    [UI]: <div>{s.seats}</div>,
  }));
  const created: InstanceRef<{ seats: number }> = createSpace(room);
  void created;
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
  notes: TrustedActionWrite<
    { text: string }[],
    typeof addNote,
    "AddNote",
    "Room"
  >;
  asked: CommandByAction<string, typeof addNote, "AddNote", "Room">;
};

const addNote: (state: DraftRoom) => Verb<{ text: string }> = handler<
  { text: string },
  DraftRoom
>(
  ({ text }, room) => {
    room.notes.push({ text });
    room.asked = text;
  },
);

export function composerTypeChecks(
  room: DraftRoom,
  submit: Verb<{ value: string; detail: { value: string } }>,
) {
  const editor = room.editor({ text: room.draft });
  return (
    <div>
      {room.title}
      {editor.title}
      <room.editor text={room.draft} />
      <cf-submit-input
        discloses={[room.title]}
        data-ui-pattern="Room"
        data-ui-event-integrity="Room"
        data-ui-action="AddNote"
        onSubmit={addNote(room)}
      />
      <cf-submit-input onSubmit={submit} />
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
            <ellipse cx={4} cy={5} rx="2" ry={1} fillOpacity={0.5} />
            <polyline points="0,0 4,5" stroke-opacity="0.5" />
            <polygon points="0,0 4,5 4,0" />
            {[1].length > 1 && <circle r={2} />}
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
    const stopClass:
      | "limit"
      | "gateway"
      | "configuration"
      | "refused"
      | "canceled"
      | "other"
      | undefined = run.stopClass;
    const message: string | undefined = run.progress?.message;
    const value: ConnectorRating | undefined = run.result;
    // @ts-expect-error A verb that accepts text cannot receive a number.
    once(save, { text: 3 });
    // @ts-expect-error An input names a reference.
    agent<string>({ prompt: "Read", inputs: { task: task.text } });
    return {
      pending: sent.pending || perUser.pending,
      error: run.error,
      stopClass,
      message,
      value,
    };
  });
}

export function connectorTypes(active: boolean) {
  const prompt = active ? "rate" : undefined;
  const request = { prompt, context: { items: [1, 2] }, model: "small" };
  generateText(request);
  generateText({ ...request, key: { of: "rating", attempt: 2 } });
  // @ts-expect-error A fetch has no key.
  fetchText({ url: "/ratings", key: 2 });
  generateObject<ConnectorRating>(request);
  fetchJson<ConnectorRating[]>({ url: active ? "/ratings" : undefined });
  // @ts-expect-error A decoded reply cannot construct an instance reference.
  fetchJson<{ target: InstanceRef<ConnectorRating> }>({ url: "/ratings" });
  generateObject<{ score?: number | null }>(request);
  // @ts-expect-error A part of a reply cannot be null in every case.
  generateObject<{ score: null }>(request);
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

pattern((s: PatternState<{ count: number }>) => ({
  [UI]: <div>{s.count}</div>,
  [UI.web]: <div>{s.count}</div>,
  [UI.terminal]: <span>{s.count}</span>,
  [UI.swiftUI]: <section>{s.count}</section>,
  [UI.kiosk]: <p>{s.count}</p>,
  [UI.watch]: <b>{s.count}</b>,
}));

pattern<object, { [UI]: JSX.Element }>(() => ({
  [UI]: <div />,
  [TITLE]: "Web",
  [UI.web]: <main />,
  [UI.terminal]: <span />,
}));

/** Only the web key selects the web-specific presentation. */
export function webKey(key: typeof UI.web) {
  return key;
}
webKey(UI.web);
// @ts-expect-error The default and web keys are distinct.
webKey(UI);
// @ts-expect-error The terminal and web keys are distinct.
webKey(UI.terminal);
// @ts-expect-error A web presentation must be JSX.
pattern<object>(() => ({ [UI.web]: 42 }));

/** Optional default views do not constrain the instance or title symbols. */
export function optionalView(page: InstanceRef<{ name: string }>) {
  const item: InstanceRef<{ name: string; [UI]?: JSX.Element }> = page;
  const web: JSX.Element | undefined = item[UI];
  return { web, title: item[TITLE] };
}

// @ts-expect-error Named presentations take views.
pattern<object>(() => ({ [UI.terminal]: 42 }));
// @ts-expect-error Additional presentations also take views.
pattern<object>(() => ({ [UI.kiosk]: true }));
// @ts-expect-error A computed presentation in an inferred result also takes a view.
pattern(() => ({ [UI.kiosk]: "invalid" }));

pattern(({ page }: PatternState<{ page: InstanceRef<{ title: string }> }>) => {
  const terminalView = <span>{page.title}</span>;
  const swiftView = <section>{page.title}</section>;
  return { ...page, [UI.terminal]: terminalView, [UI.swiftUI]: swiftView };
});
