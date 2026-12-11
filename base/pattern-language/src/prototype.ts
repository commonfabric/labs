/** Compatibility primitives for compiling the existing local row workload wire shape. */

import type { Principal, Statement, Verb, Writable } from "./authoring.ts";

/** Integer validated by the prototype row engine at the storage boundary. */
export type Integer = number;

/** Reads the existing opaque wire key of a local relation row. */
export declare function rowKey(row: object): string;

/** Names one emitted element under its source row and a stable subkey. */
export declare function subRowKey(row: object, subkey: string): string;

/** Compares the keys of two local relation rows in the prototype's stable row order. */
export declare function compareRowKeys(
  left: object,
  right: object,
): number;

/** Refuses the event without applying any row edits when a condition fails. */
export declare function require(condition: boolean): asserts condition;

/** A key from a verified local row or the existing workload's key contract. */
export type LocalKey = string | Principal;

/** Builds a composite key for a legacy workload whose wire IDs already use it. */
export declare function compositeKey(
  ...parts: (string | Integer | Principal)[]
): LocalKey;

/** Compares strings in the local engine's locale-independent order. */
export declare function compareText(left: string, right: string): number;

type RowValue<Row> = Row extends Statement ? Omit<Row, keyof Statement> : Row;

/** A row array with the existing workload's indexed read and write surfaces. */
export type LocalRelation<
  Row extends object,
  Write extends "owner" | "writer" | "self" | "issuer",
  Read extends "all" | "self" | "issuer" = "all",
> = Row[] & {
  readonly storageAccess?: [Write, Read];
  hasKey(key: LocalKey): boolean;
  field<Field extends keyof Row>(key: LocalKey, name: Field): Row[Field] | null;
  putKey(key: LocalKey, row: RowValue<Row>, when?: boolean): void;
  deleteKey(key: LocalKey, when?: boolean): void;
};

/** Binds a child handler to one scalar field on its verified owning row. */
export declare function childField<
  Row extends Statement,
  Field extends Exclude<keyof Row, keyof Statement> & string,
>(
  relation: readonly Row[] & { readonly storageAccess?: ["issuer", "issuer"] },
  ownerArgument: string,
  field: Field,
): Writable<Row[Field]>;

/** Offers a bounded, public equality query for a local operator binding. */
export declare function exportQuery(
  relation: string,
  key: string,
  fields: readonly string[],
  limit: number,
): void;

/** Declares a read-only query input selected by a caller-owned field. */
export declare function inputQuery(
  relation: string,
  key: string,
  parameterRelation: string,
  parameterField: string,
): void;

/** Offers a public row reference resolved through a natural key. */
export declare function exportReference(
  relation: string,
  key: string,
  fields: readonly string[],
): void;

/** Declares a read-only reference input containing zero or one row. */
export declare function inputReference(relation: string, key: string): void;

/** Finds compact public labels for links from the current collection window. */
export declare function publicReferenceLookup(
  window: string,
  links: string,
  sourceKey: string,
  targetKey: string,
  output: string,
  fields: readonly string[],
): void;

/** Opens one public record by its exact key using fields from a bounded view. */
export declare function publicRecordLookup(
  window: string,
  fields: readonly string[],
  details?: { ownership?: "issuer"; activity?: string },
): void;

/** Enables selection and reload of a declared public record. */
/** Reads browser-local editor state for the current projected row. */
export declare function rowEditing(key: string): boolean;

/** Compares a projected principal with the current authenticated viewer. */
export declare function viewerIs(principal: Principal): boolean;

/** Reports whether the current view may show writer affordances. */
export declare function viewerCanWrite(): boolean;

/** Names the current room using its authorized label or authored fallbacks. */
export declare function scopeLabel(base: string, unnamedRoom: string): string;

/** Reports whether the checked file directory is present in the current view. */
export declare function attachmentDirectoryAvailable(): boolean;

/** Compares one projected key with the selection of the declared related collection. */
export declare function relatedIsSelected(key: string): boolean;

/** Reads the selected root key after its scoped related view has been admitted. */
export declare function selectedRelatedRootKey(): string;

/** Reads a projected text field of the admitted related root. */
export declare function selectedRelatedRootText(
  collection: string,
  field: string,
): string;

/** Reads whether any admitted related rows have the supplied projected key. */
export declare function selectedRelatedHasKey(
  collection: string,
  field: string,
  key: string,
): boolean;

/** Tallies visible issuer rows for each authored value in a selected group. */
export declare function groupedChoices(
  collection: string,
  groupField: string,
  group: string,
  valueField: string,
  choices: readonly string[],
  mode: "present" | "available",
  context: "view" | "related",
): readonly {
  $key: string;
  group: string;
  value: string;
  count: number;
  mine: boolean;
}[];

/** Filters a checked keyed collection in its ordinary or admitted related view. */
export declare function scopedRows<Row extends { $key: string }>(
  rows: readonly Row[],
  context: "view" | "related",
  include: (row: Row) => boolean,
): readonly Row[];

/** Counts matching text keys in a checked projected collection. */
export declare function projectedKeyCount<Row extends object>(
  rows: readonly Row[],
  field: keyof Row & string,
  key: string,
): number;

/** Reads the first boolean in a checked projected collection. */
export declare function firstProjectedBoolean<Row extends object>(
  rows: readonly Row[],
  field: keyof Row & string,
): boolean;

/** Displays the same short principal suffix used in roster badges. */
export declare function principalBadge(principal: Principal): string;

/** Collapses whitespace and shortens projected text to 1–256 code points. */
export declare function textExcerpt(text: string, limit: number): string;

/** Tests string membership in a projected collection field. */
export declare function hasProjectedKey<Row extends object>(
  rows: readonly Row[],
  field: {
    [Key in keyof Row]-?: Row[Key] extends string ? Key : never;
  }[keyof Row],
  key: string,
): boolean;

/** Validates an external HTTP link before its authored verb runs. */
export declare function webLinkInput(
  verb: string,
  url: string,
  label: string,
  kind: string,
  kinds: readonly string[],
): void;

export declare function publicItemRoute(keyFormat: "key" | "number"): void;

/** Selects captured public metadata for a checked point result. */
export declare function publicItemArchive(
  output: string,
  fields: readonly string[],
  protection?: "immutable",
): void;
export declare function publicItemArchive(
  output: string,
  fields: readonly string[],
  window: string,
  summaryFields: readonly string[],
  protection?: "immutable",
): void;

/** Orders a bounded public window by a stored integer clock and position. */
export declare function publicActivityWindow(
  window: string,
  position: string,
  output: string,
  clock?: string,
  clockRelation?: string,
  clockFields?: readonly [created: string, count: string, revision: string],
): void;

/** Declares a newest-first window of live public children under a selected item. */
export declare function publicItemChildWindow(
  relation: string,
  parent: string,
  order: string,
  retiredAt: string,
  output: string,
  collection: string,
  fields: readonly string[],
  limit: number,
): void;

/** Declares append-only public entries with issuer-owned edits and tombstones. */
export declare function publicItemEditedWindow(binding: {
  entries: { relation: string; parent: string; order: string; text: string };
  changes: {
    relation: string;
    target: string;
    parent: string;
    retired: string;
    text: string;
    edited: string;
  };
  output: string;
  collection: string;
}): void;

/** Resolves bracketed numeric references in the checked public item body. */
export declare function publicItemProseReferences(
  window: string,
  number: string,
  title: string,
  body: string,
): void;

/** Searches two text fields in a bounded public row view. */
export declare function publicSearchLookup(
  window: string,
  position: string,
  title: string,
  body: string,
): void;

/** An authorized match in the active public search subscription. */
export interface PublicSearchHit {
  readonly $key: string;
  readonly title: string;
  readonly body: string;
  readonly excerpt: string;
  readonly position: number;
  readonly score: number;
  readonly itemKey: string;
}

type PublicSearchField = readonly [
  projection: string,
  field: string,
  kind: "text" | "count" | "dateTime",
];

/** Iterates current public matches in the template of a pattern with a search lookup. */
export declare function publicSearchHits(): readonly PublicSearchHit[];
export declare function publicSearchHits<
  const Fields extends Readonly<Record<string, PublicSearchField>>,
>(fields: Fields): readonly (
  & PublicSearchHit
  & {
    readonly [Name in keyof Fields]: Fields[Name][2] extends "count"
      ? number | null
      : string | null;
  }
)[];

/** Iterates the checked public record window using the search declaration's columns. */
export declare function publicWindowRows<
  const Fields extends Readonly<Record<string, PublicSearchField>>,
>(fields?: Fields): readonly Omit<
  ReturnType<typeof publicSearchHits<Fields>>[number],
  "score"
>[];

/** Reads the admitted board window and its current paging controls. */
export declare function publicWindowState(
  field: "hasRows" | "more" | "fewer",
): boolean;

/** Reads local state from the current authorized public search view. */
export declare function publicSearchState(field: "query"): string;
export declare function publicSearchState(
  field: "active" | "ready" | "hasMatches",
): boolean;

/** Reads local selection state for the template's checked item route. */
export declare function selectedItemState(field: "error" | "key"): string;
export declare function selectedItemState(
  field: "active" | "loading" | "ready",
): boolean;

/** Reads one declared field of the current public record. */
export declare function selectedItemValue(
  field: string,
  type: "text" | "dateTime",
  projection?: string,
): string | null;
export declare function selectedItemValue(
  field: string,
  type: "integer",
  projection?: string,
): number | null;
export declare function selectedItemValue(
  field: string,
  type: "boolean" | "present",
  projection?: string,
): boolean | null;

type ItemChildKind =
  | "text"
  | "dateTime"
  | "self"
  | "manage"
  | "integer"
  | "httpUrl";
type ItemChildSource = {
  projection: string;
  collection: string;
  key: string;
  fields: Readonly<Record<string, readonly [string, ItemChildKind]>>;
};
type ItemChildFieldName<Fields> = Fields extends object ? keyof Fields : never;
type ItemChildFieldKind<Fields, Name extends PropertyKey> = Fields extends
  Record<Name, readonly [string, infer Kind]> ? Kind : never;

/** Renders a bounded local page over checked collections of the selected item. */
export declare function selectedItemRows<
  const Sources extends readonly ItemChildSource[],
>(
  sources: Sources,
  pageSize: number,
  empty: string,
): readonly (
  & {
    $key: string;
  }
  & {
    [Name in ItemChildFieldName<Sources[number]["fields"]>]:
      ItemChildFieldKind<Sources[number]["fields"], Name> extends
        "self" | "manage" ? boolean | null
        : ItemChildFieldKind<Sources[number]["fields"], Name> extends "integer"
          ? number | null
        : string | null;
  }
)[];

/** Renders a fixed preview over checked collections of the selected item. */
export declare function selectedItemPreviewRows<
  const Sources extends readonly ItemChildSource[],
>(
  sources: Sources,
  limit: number,
): ReturnType<typeof selectedItemRows<Sources>>;

/** Pages independently over a declared archive collection already in the item response. */
export declare function selectedItemLocalRows<
  const Sources extends readonly ItemChildSource[],
>(
  sources: Sources,
  pageSize: number,
  empty: string,
): ReturnType<typeof selectedItemRows<Sources>>;

/** Iterates a selected public item's admitted reference targets or filing choices. */
export declare function selectedItemReferences(
  mode: "linked" | "choices",
): readonly {
  $key: string;
  itemKey: string;
  title: string;
  position: number;
}[];

/** Reports whether the same selected-item reference window exposes any rows. */
export declare function selectedItemReferenceState(
  mode: "linked" | "choices",
): boolean;

/** Declares a field-locked indexed text relation with universally readable issuer rows. */
export declare function publicTextIndex(
  relation: string,
  referenceField: string,
): void;

/** Declares fixed columns for a public issuer relation with primitive fields. */
export declare function mixedIssuerStorage(
  relation: string,
  columns: Readonly<Record<string, string>>,
): void;

/** Declares deterministic initial records for a local synthetic workload. */
export declare function seedRows<Seed extends object>(rows: Seed): Seed;

/** Projects a bounded public equijoin in input row-key order. */
export declare function joinRows<
  Left extends object,
  Right extends object,
  Result extends object,
>(
  left: readonly Left[],
  leftKey: keyof Left | "$key",
  right: readonly Right[],
  rightKey: keyof Right | "$key",
  limit: number,
  project: (left: Left, right: Right) => Result,
): (Result & { readonly $key: string })[];

type IntegerField<Row> = {
  [Field in keyof Row]-?: Row[Field] extends Integer ? Field : never;
}[keyof Row];

export interface RowSummary<Row> {
  readonly count: Integer;
  sum(field: IntegerField<Row>): Integer;
  min(field: IntegerField<Row>): Integer | null;
  max(field: IntegerField<Row>): Integer | null;
}

/** Summarizes matching public rows for each row in a bounded left window. */
export declare function summarizeRows<
  Left extends object,
  Right extends object,
  Result extends object,
>(
  left: readonly Left[],
  leftKey: keyof Left | "$key",
  right: readonly Right[],
  rightKey: keyof Right | "$key",
  limit: number,
  project: (left: Left, group: RowSummary<Right>) => Result,
): (Result & { readonly $key: string })[];

/** Reads the locally bound request identifier inside a compiled handler. */
export declare function requestId(): string;

/** Counts occurrences by one scalar field of visible local rows. */
export declare function countBy<Row extends object, Field extends keyof Row>(
  rows: readonly Row[],
  field: Field,
): { key: Row[Field]; count: Integer }[];

/** Groups visible records by string key and returns bounded integer totals. */
export declare function rollupBy<Row extends object, Total extends keyof Row>(
  rows: readonly Row[],
  key: keyof Row,
  totals: readonly Total[],
  descending: readonly ("count" | Total)[],
  tie: keyof Row,
  inputLimit: number,
  outputLimit: number,
): ({ $key: string; count: Integer } & Record<Total, Integer>)[];

/** An existing same-relation wire link. The empty string denotes no parent. */
export type LocalRowLink = string;

interface ReactionControl {
  $key: string;
  messageId: string;
  emoji: string;
  own: boolean;
  label: string;
  display: string;
}

interface MessageView {
  $key: string;
  issuer: Principal;
  memberLabel: string;
  memberInitials: string;
  text: string;
  reactionChoices: ReactionControl[];
  reactions: ReactionControl[];
}
interface ThreadView extends MessageView {
  rootKey: string;
  alsoToMain: boolean;
  opened: boolean;
  replyLabel: string;
  replies: MessageView[];
}
export interface FabriChatPresentation {
  room: string;
  hasFileDirectory: boolean;
  hasMessages: boolean;
  messageLabel: string;
  threads: ThreadView[];
  threadPanel: ThreadView[];
  messageEdits: { messageId: string }[];
  selectedMessageEdits: { messageId: string }[];
}
interface TopicLink {
  $key: string;
  routeNumber: string;
  label: string;
}
interface TopicCard extends TopicLink {
  selected: boolean;
  badge: string;
  cardTitle: string;
  snippet: string;
  cardMeta: string;
}

interface TopicCommentPresentation {
  $key: string;
  commentBody: string;
  commentAuthor: string;
  commentTime: string;
  commentId: string;
  commentTopicId: string;
  canManage: boolean;
  editLabel?: string;
}

interface ArchiveLink {
  $key: string;
  linkLabel: string;
  kind: string;
  safeUrl?: string;
  hasWebUrl: boolean;
  linkByline: string;
  canRetractLink: boolean;
  linkTopicId: string;
  linkId: string;
}

interface TopicView {
  $key: string;
  title: string;
  body: string;
  heading: string;
  badge: string;
  byline: string;
  canEdit: boolean;
  hasDiscussion: boolean;
  canComment: boolean;
  comments: TopicCommentPresentation[];
  archiveLinks: ArchiveLink[];
  moreWebLinks: boolean;
  canAddLink: boolean;
  backlinks: TopicLink[];
  hasBacklinks: boolean;
  moreBacklinks: boolean;
  moreMentions: boolean;
  bodyParts: {
    $key: string;
    text: string;
    link: boolean;
    routeNumber: string;
  }[];
  hasBodyParts: boolean;
  references: TopicLink[];
  choices: TopicLink[];
  hasReferences: boolean;
  canReference: boolean;
}
export interface TopicsPresentation {
  detailScreen: boolean;
  searchQuery: string;
  searching: boolean;
  searchNotice: string;
  topicNotice: string;
  emptyNotice: string;
  hasTopics: boolean;
  moreCards: boolean;
  fewerCards: boolean;
  rows: TopicCard[];
  detail: TopicView[];
}
type PresentationModels = {
  fabrichat: FabriChatPresentation;
  topics: TopicsPresentation;
};

/** Describes a template over the pattern's authorized output and exported verbs. */
export declare function template<Model, Verbs, Element>(
  render: (values: Model, verbs: Verbs) => Element,
): Element;
export declare function template<
  Kind extends keyof PresentationModels,
  Verbs,
  Element,
>(
  presentation: Kind,
  render: (values: PresentationModels[Kind], verbs: Verbs) => Element,
): Element;

/** Gives each row its one-based rank, then renders it in another keyed collection's order. */
export declare function rankedRows<Row extends { $key: string }>(
  rows: readonly Row[],
  order: readonly { $key: string }[],
): (Omit<Row, "rank"> & { rank: number })[];

/** Supplies presentation keys for a list of public text, including duplicate text. */
export declare function textRows<Field extends string>(
  rows: readonly Record<Field, string>[],
  field: Field,
): (Record<Field, string> & { $key: string })[];

/** Adds selected safe-integer fields of already projected rows. */
export declare function sumRows<Field extends string>(
  rows: readonly Record<Field, number>[],
  fields: readonly Field[],
): number;

/** Reads an already-authorized civil-calendar field supplied by the host. */
export declare function calendarField(field: "date" | "timezone"): string;

/** Formats a civil date received as ISO text or as an integer Unix day. */
export declare function civilDate(
  day: string | number,
  style: "full" | "medium",
): string;

/** Binds a template form's named string fields to an exported verb. */
export declare function submit<Event>(
  verb: (event: Event) => void,
  bindings?: Partial<Event>,
): () => void;

/** Binds a native textarea to one authored text update verb. */
export declare function writeText<Event>(
  verb: (event: Event) => void,
  field: keyof Event & string,
): (event: unknown) => void;

type ChildHandler = (state: never) => Verb<never>;
type ChildVerbs =
  | string
  | ChildHandler
  | readonly [ChildHandler, ChildHandler, ...ChildHandler[]];

type ForwardedVerbs<Verbs, Owner extends string> = {
  [Name in keyof Verbs]: Verbs[Name] extends Verb<infer Event>
    ? Verb<Event & Record<Owner, string>>
    : never;
};

/** Selects kept public children for the current kept parent in an authored template. */
export declare function keptChildren<Row>(
  rows: readonly Row[],
  parentKey: string,
  parentField: keyof Row & string,
  placementField: keyof Row & string,
): readonly Row[];

/** Applies a row-owned child at a keyed occurrence of a kept projection.
 * Use a local verb name or bind one or more handlers declared in the child module.
 */
export declare function childPattern<Row, Verbs, Element>(
  verb: ChildVerbs,
  ownerArgument: string,
  render: (item: Row, verbs: Verbs) => Element,
): (input: { item: Row; key?: string }) => Element;

/** Binds a keyed child to sparse state with literal defaults. */
export declare function childPattern<
  Row,
  State extends Partial<Row>,
  Verbs,
  Element,
>(
  verb: ChildVerbs,
  ownerArgument: string,
  render: (item: Row, verbs: Verbs) => Element,
  state: {
    relation: string;
    defaults: State & Record<Exclude<keyof State, keyof Row>, never>;
    perUser?: true;
  },
): (input: { item: Omit<Row, keyof State>; key?: string }) => Element;

/** Gives a child explicit scalar presentation inputs from the current view. */
export declare function childPattern<
  Row,
  Verbs,
  Inputs extends object,
  Element,
>(
  verb: ChildVerbs,
  ownerArgument: string,
  render: (item: Row, verbs: Verbs, inputs: Readonly<Inputs>) => Element,
): (input: { item: Row; inputs: Inputs; key?: string }) => Element;

/** Gives a child presentation inputs and its separately owned state. */
export declare function childPattern<
  Row,
  State extends Partial<Row>,
  Verbs,
  Inputs extends object,
  Element,
>(
  verb: ChildVerbs,
  ownerArgument: string,
  render: (item: Row, verbs: Verbs, inputs: Readonly<Inputs>) => Element,
  state: {
    relation: string;
    defaults: State & Record<Exclude<keyof State, keyof Row>, never>;
    perUser?: true;
  },
): (
  input: { item: Omit<Row, keyof State>; inputs: Inputs; key?: string },
) => Element;

/** Renders an imported item and forwards its actions to parent-owned verbs. */
export declare function forwardChildPattern<
  Row,
  Verbs,
  Model,
  Owner extends string,
  Element,
>(
  methods: readonly (keyof Verbs & string)[],
  ownerArgument: Owner,
  render: (
    item: Row,
    verbs: Verbs,
    model: Readonly<Model>,
    index: number,
  ) => Element,
): (input: {
  item: Row;
  model: Model;
  index: number;
  verbs: ForwardedVerbs<Verbs, Owner>;
  key?: string;
}) => Element;

/** Schedules the opt-in local fixture connector at the handler's locked site. */
export declare function scheduleLoopback(payload: string): void;

/** Schedules the public loopback fixture with a typed record response. */
export declare function scheduleLoopbackRecord(payload: string): void;

/** Schedules the public local fixture with a checked flat record response. */
export declare function scheduleTypedLoopback<Record extends object>(
  payload: string,
): void;

export interface RecordEffectView<Record extends object> {
  readonly pending: boolean;
  readonly ready: boolean;
  readonly error: boolean;
  readonly value: Readonly<Record> | null;
}

/** Renders this browser's latest accepted typed response without exposing other sessions. */
export declare function effectRecord<Event, Record extends object, View>(
  verb: (event: Event) => void,
  render: (result: RecordEffectView<Record>) => View,
): View;

/** Schedules an opt-in local proposal whose tool arguments require caller confirmation. */
export declare function scheduleLoopbackTool(payload: string): void;

/** Schedules a local, event-owned embedding for a bound public text row. */
export declare function scheduleLoopbackEmbedding(payload: string): void;

/** Displays the text response to this browser's latest accepted loopback verb. */
export declare function effectText<Event>(verb: (event: Event) => void): string;

/** Shows caller-owned turns from this mounted view's accepted local text requests. */
export declare function effectDialog<Event extends object>(
  verb: (event: Event) => void,
  field: keyof Event & string,
  clear?: (event: Record<never, never>) => void,
  options?: { readonly stop: true },
): string;

export { nearest, type NearestResult, toVector } from "./search.ts";
