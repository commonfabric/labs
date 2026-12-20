/**
 * A shared board of topics, each a unit of team attention with a title, a
 * living body, and a comment thread. The board shows a card for each topic with
 * its number, a snippet of its body, its author, comment count, and last
 * activity, shows the profile you are acting as, and has a field to start a new
 * topic.
 */
import {
  computed,
  Default,
  handler,
  indexedCollections,
  lift,
  NAME,
  type OpaqueCell,
  pattern,
  type PerSession,
  type PerUser,
  type ReadonlyCell,
  Stream,
  UI,
  type VNode,
  wish,
  Writable,
  type WriteAuthorizedBy,
  WriteonlyCell,
  type WritePolicyAnyOf,
} from "commonfabric";

import {
  type NamingDeclaration,
  SEQUENCE_NAMING,
} from "../../product/collection-naming/naming.ts";
import Topic, {
  rejectMutation,
  snippet,
  TOPIC_STATE_VERSION,
  type TopicAuthor,
  topicAuthorFromAgent,
  topicAuthorFromPerson,
  topicAuthorLabel,
  type TopicBoard,
  type TopicMentionable,
  type TopicMirrored,
  TOPICS_SCREEN_STYLE,
  TOPICS_THEME,
  type TopicSummary,
  whenLabel,
} from "./topic.tsx";

// Re-export the shared types for consumers and tests.
export type {
  AddCommentEvent,
  AddCommentResult,
  AddLinkEvent,
  AddLinkResult,
  AgentAuthoredEvent,
  SetBodyEvent,
  SetBodyResult,
  SetTitleEvent,
  SetTitleResult,
  TopicAuthor,
  TopicBoard,
  TopicComment,
  TopicInput,
  TopicLink,
  TopicLinkKind,
  TopicMentionRef,
  TopicMentionRefMap,
  TopicOutput,
  TopicPiece,
} from "./topic.tsx";

/**
 * What a reader following a listing row's `topic` reference receives of the
 * topic: the display scalars, the body, and what it points at, and no verbs.
 * A caller reaches a Topic's verbs on the Topic itself.
 *
 * Seven of the nine fields carry defaults so a missing path does not make the
 * whole array unreadable. Two do not, for different reasons: `createdAt` is
 * required, because the Topic pattern defaults its input and publishes that
 * path unconditionally, and `shortName` is optional, because a default there
 * cannot be applied over a topic filed before the board numbered anything.
 */
export interface TopicDemand extends TopicSummary {
  /** The topic's display name. */
  [NAME]: string | Default<""> | undefined;
  body: string | Default<"">;
  mentions: unknown[] | Default<[]>;

  /** The board's number for the topic, as the topic publishes it. Absent for
   * a topic that stores none, such as one filed before its board numbered
   * anything. */
  shortName?: string;
}

/**
 * The board's names map: each number to the topic it names, as a reference
 * the board stores and reads nothing through. Declared here and not as
 * `NamesMap`, whose values are `unknown`: a reader of an `unknown` position
 * is answered whether it holds anything, which takes following a link stored
 * there, and an opaque cell asks for nothing of what it names. The entry's
 * type is the least a topic publishes.
 */
export type TopicNames = Record<string, OpaqueCell<TopicSummary>>;

/**
 * The names map as the board publishes it: `TopicNames` with each entry an
 * opaque cell of nothing in particular. A pattern's stored result schema
 * describes a cell-typed position by the shape of what it holds, so
 * publishing the entries as cells of a topic would hand a reader of the
 * stored schema a projection of each topic where it was handed the topic
 * whole. Declared over `unknown`, a reader is handed what it was, and a load
 * that honors the opaque cell follows no entry.
 */
export type PublishedTopicNames = Record<string, OpaqueCell<unknown>>;

/**
 * One row of the board's mention universe: the display name the editor's
 * autocomplete lists and matches on, the title, the board's number for the
 * topic, and the topic itself as a reference. It is `MentionableRow` of
 * `../../product/collection-naming/mentionable.ts` with `piece` declared an
 * opaque cell of a topic where the shared row declares `unknown`, for the
 * reason `TopicNames` gives: the universe holds one reference for each topic,
 * and nothing that reads the universe reads through one.
 */
export interface TopicMentionableRow {
  [NAME]: string;
  title: string | Default<"">;
  shortName: string | Default<"">;

  /** The topic, written as a reference and never read through here: the
   * editor resolves it when a completion is picked. */
  piece: OpaqueCell<TopicSummary>;
}

export interface TopicsInput {
  /** The last number the board gave a topic, and 0 on a board that has filed
   * none. `addTopic` and the composer's submit each read it, add one, write
   * it back and give the new topic that number, in the transaction that
   * creates the topic. Two creates at once both read it, so the second to
   * commit runs again against the first one's write and takes the next
   * number. */
  lastNumber?: Writable<number | Default<0>>;

  /** Each number to the topic it names, held as an unread reference. A slug
   * bound to this map is what makes a topic addressable as
   * `<collection>/<number>`, which resolves a name by reading the map at that
   * key. Each create writes its own key and reads none, so nothing on the
   * board reads the map; a number is otherwise looked up in the collection. */
  // deno-lint-ignore ban-types
  names?: Writable<Default<TopicNames, {}>>;

  /** How many topics the board has filed, and 0 on a board that has filed
   * none. Each create adds one in the transaction that files its topic, so
   * the stored value is the count for any reader. It is kept by the creates
   * and not derived from the collection because a derived value is stored
   * only when a client that runs the board reads it: with no such client, a
   * reader would be given the count as of the last one. */
  topicCount?: Writable<number | Default<0>>;
}

export interface AddTopicEvent {
  /** The topic's title, trimmed before it is stored. Must be non-empty. */
  title: string;

  /** The topic's initial living-document body. A topic born with a body
   * appears with it atomically — no reader observes the title-only halfway
   * state, and no follow-up `setBody` call is needed to finish a create
   * (verb contract: the atomic-unit rule). */
  body?: string;

  /** The agent making this mutation. The authenticated principal remains the
   * human whose identity key invoked the stream; this is the agent's explicit
   * content-level signature under that shared principal.
   *
   * Required, for the reason given on `AgentAuthoredEvent`: acceptance widens
   * compatibly and narrows only through a break, so tolerating an unsigned
   * create is a tolerance that could never be withdrawn. */
  agentName: string;
}

export interface AddTopicResult {
  /** The topic this call created — the piece itself, not a manufactured
   * identifier. `cf piece call` can project the child link with a `$link` marker;
   * the returned canonical reference composes directly into the next command.
   *
   * Declared through the index's row schema rather than the full `TopicPiece`,
   * and the narrowness is the contract: the declared schema bounds the default
   * readback — a full piece would expand the body, thread, and every
   * referenced sibling — and every name a verb's result publishes is permanent
   * with no gate checking it, so the result publishes the survey row the
   * caller already knows plus the write-time facts only the pattern could
   * resolve (`createdAt`, `createdBy`). */
  topic: TopicIndexRow;

  /** The number the create allocated, as it was passed into the topic. This
   * is the one to read: `topic` is the created topic, so reading its
   * `shortName` waits for that piece to materialize. */
  name: string;
}

/** A topic through a title-and-scalars schema: what `addTopic` returns of the
 * topic it created. The declared schema is the bound, so a reader of the
 * result expands no prose, thread, or verbs. */
export interface TopicIndexRow {
  title: string;
  createdAt: number;

  /** Who filed the topic. A record without structured authorship materializes
   * the inert `{ kind: "person", name: "" }` default, which
   * `topicAuthorLabel()` renders as `someone`. */
  createdBy?: TopicAuthor | Default<{ kind: "person"; name: "" }> | undefined;

  /** Coalesced to 0 for a topic that publishes none, such as one on an older
   * pattern that has never run, so the row itself never carries the
   * mixed-version undefined. */
  commentCount: number | Default<0> | undefined;
  lastActivityAt: number | Default<0> | undefined;

  /** The board's number for the topic, as the topic publishes it, so absent
   * for as long as a topic publishes none. Optional rather than defaulted,
   * unlike the two above, for the reason `TopicDemand.shortName` states. */
  shortName?: string;
}

/**
 * The instant a row sorts by: its published `lastActivityAt`, or its
 * `createdAt` when it has published none.
 *
 * A topic on the current pattern is created with `lastActivityAt` and keeps it
 * stored. A topic on an older pattern derives it, so it exists only once that
 * topic has run: one filed headlessly and never opened publishes none, and
 * {@link TopicIndexRow} coalesces that absence to `0`. Ordering on that `0`
 * puts the newest topic on the board beneath every topic that has ever run —
 * the opposite of what a board sorted by recency is for, and invisible,
 * because the row is present and merely last.
 *
 * `createdAt` is the one instant a cold row always carries: the Topic pattern
 * defaults its input and publishes that path unconditionally, which is why the
 * demand declares it required. Falling back to it orders a cold topic by when
 * it was filed, which is what a reader means by recency for a topic that has
 * had no activity since.
 *
 * The absence arrives as `0` rather than `undefined`, so this tests the value
 * and does not merely coalesce with `??`. A published `lastActivityAt` is a max
 * that includes `createdAt`, so it is never `0` for a topic that has run, and
 * the fallback cannot mask a real one.
 */
export function activityOrderOf(
  row: {
    lastActivityAt: number | Default<0> | undefined;
    createdAt: number;
  },
): number {
  return (row.lastActivityAt ?? 0) || row.createdAt;
}

/**
 * One rendered card, derived once for the cards the board shows.
 *
 * Everything a card shows is a plain string here, and that is the point: the
 * card list is a mapped sub-pattern, so any helper call or conditional in the
 * card's JSX — `snippet(card.body)`, `topicAuthorLabel(card.createdBy)`,
 * `whenLabel(...)`, `x ? <a/> : null` — becomes a computed cell of its own,
 * minted per card, persisted per user and watched by every reader.
 * Deriving the strings in one computation over the query's rows pays that
 * once per change in place of every card paying it on every load.
 *
 * `topic` is the member itself, held as a reference and never read through
 * here: the card's Open link navigates to it.
 */
export interface CardRow {
  /** The topic, as a reference: what the card's Open link navigates to. */
  topic: unknown;

  /** The board's number for the topic, or the empty string where it publishes
   * none — the one conditional the card keeps, since a badge with no text is
   * still a badge. */
  badge: string;
  title: string;

  /** The body's first 120 characters, or the empty string for a bodiless
   * topic, which the card renders as no line at all. */
  snippet: string;

  /** The caption line: comment count, author, and when the topic was last
   * active. */
  caption: string;
}

/**
 * How many cards a user is shown at first, and how many each press of "Show
 * more…" adds: the most recently active topics, a page at a time.
 *
 * Every card a user is shown is an instance of the card list's mapped
 * sub-pattern, and a browser rendering the list watches each instance. Under
 * server execution each watched instance is demand, so the server starts every
 * card a viewer is shown. So a user starts at one page and holds more only
 * once they ask for them, and what one user asks for grows no other user's
 * list.
 *
 * What a user asks for persists until they reset it with "Show fewer", which
 * returns them to one page. Until then every later load of theirs, in every
 * tab, shows each page they asked for, and each page beyond the first adds up
 * to 50 card instances that the server starts and the browser watches on
 * every one of those loads.
 */
export const CARD_PAGE = 50;

/**
 * The cards' topics, most recently active first, as many as the user has
 * asked to see, each with what its card shows. The order is
 * `activityOrderOf()`'s, stated in SQL, with the topic's reference breaking
 * ties so that the order is total.
 */
const CARDS_SQL = `
  SELECT member_cf_link AS topic,
    COALESCE(CAST(number AS TEXT), '') AS shortName,
    COALESCE(title, '') AS title,
    COALESCE(substr(body, 1, 400), '') AS lead,
    COALESCE(commentCount, 0) AS commentCount,
    COALESCE(authorKind, 'person') AS authorKind,
    COALESCE(authorName, '') AS authorName,
    COALESCE(lastActivityAt, 0) AS lastActivityAt,
    COALESCE(createdAt, 0) AS createdAt
  FROM topics
  ORDER BY CASE WHEN COALESCE(lastActivityAt, 0) > 0 THEN lastActivityAt
    ELSE createdAt END DESC, member_cf_link
  LIMIT :shown`;

/**
 * The cards of the rows the card query returned. A lift at module scope, so
 * that its declared parameter is the whole of what it reads, and so that a
 * measurement can name it.
 *
 * The rows are the user's, as the count of them is, so the cards are stored
 * per user too: at space scope, each user's page would replace the last one
 * written. A page load is a new session, and cards stored per session would be
 * derived and committed again, card instances and all, by every load; under
 * server execution a new session would also find no stored instance of them to
 * be served from, so its first card would wait for the board to start. Stored
 * per user, a later session of the same user starts from what an earlier one
 * stored.
 */
const cardRowsByActivity = lift(
  ({ rows }: { rows?: CardFields[] }): PerUser<CardRow[]> =>
    cardRowsOf(rows ?? []),
);

/**
 * Every topic of the board, in filing order: numbered topics by number, then
 * unnumbered topics in the order they joined the collection. A number is
 * allocated densely at filing, so it is the filing order of every topic that
 * has one. A topic `addTopic` has just created has no mirrored number until
 * it has been set up, and for that moment it sorts last, where its number
 * will put it.
 *
 * The columns carry the names the board's published lists are read by, so
 * that each list is this query's rows and nothing is derived from them: a
 * survey row's scalars, and a mention universe row's display name, title and
 * `piece`. An unset column reads as the empty string or 0, which is what a
 * topic that has not been set up yet shows.
 */
const LISTING_SQL = `
  SELECT member_cf_link AS topic, member_cf_link AS piece,
    COALESCE(NULLIF(trim(title), ''), '(untitled topic)') AS "$NAME",
    COALESCE(title, '') AS title,
    COALESCE(CAST(number AS TEXT), '') AS shortName,
    COALESCE(createdAt, 0) AS createdAt,
    COALESCE(commentCount, 0) AS commentCount,
    COALESCE(lastActivityAt, 0) AS lastActivityAt,
    COALESCE(authorKind, 'person') AS authorKind,
    COALESCE(authorName, '') AS authorName
  FROM topics
  ORDER BY number IS NULL, number, rowid`;

/**
 * A row of `LISTING_SQL`: one topic of the board as its collection mirrors
 * it, which is one row of the board's `topics`, `index` and `mentionable`.
 * Every field but the two references is a copy the collection holds, so a
 * reader of a row reads no topic.
 */
export interface TopicListing {
  /** The topic, as a reference: its address is the one to pass as the piece
   * for the topic's own reads and verbs. */
  topic: OpaqueCell<TopicDemand>;

  /** The topic again, under the name a mention universe row carries its
   * member by. */
  piece: OpaqueCell<TopicDemand>;

  /** The topic's display name: its title, or `(untitled topic)`. */
  [NAME]: string;
  title: string;

  /** The board's number for the topic, or the empty string for a topic the
   * collection holds no number for. */
  shortName: string;
  createdAt: number;

  /** How many of the topic's comments are not retracted, as the topic stores
   * the count, or 0 where it stores none. The topic's own verbs keep the
   * count and a writer on an older topic module does not, so it is current
   * once every writer runs the current one. */
  commentCount: number;

  /** When the topic was last active, or 0 where it stores no such time. Kept
   * the way `commentCount` is, so it is current once every writer runs the
   * current topic module. */
  lastActivityAt: number;

  /** Who filed the topic, as the create stored it: `person`, `agent` or
   * `legacy`, and the name. A topic that stores no author reads as a person
   * with the empty name, which `topicAuthorLabel()` renders as `someone`. */
  authorKind: string;
  authorName: string;
}

/** A row of `CARDS_SQL`: one topic's mirrored scalars and its reference. */
export interface CardSource {
  /** The topic, as a reference that is passed along unread. */
  topic: OpaqueCell<TopicDemand>;
  shortName: string;
  title: string;

  /** The start of the body, longer than a card's snippet. */
  lead: string;
  commentCount: number;
  authorKind: string;
  authorName: string;
  lastActivityAt: number;
  createdAt: number;
}

/**
 * What a card is formatted from: a `CardSource` whose topic is declared as
 * something passed along, so that the derivation over these rows reads no
 * topic.
 */
export type CardFields = Omit<CardSource, "topic"> & { topic: unknown };

/**
 * The cards of `rows`, in the order given: each row's strings, formatted as a
 * card shows them, beside the row's topic.
 */
export function cardRowsOf(rows: readonly CardFields[]): CardRow[] {
  return rows.map((row) => ({
    topic: row.topic,
    badge: row.shortName,
    title: row.title || "(untitled topic)",
    snippet: row.lead ? snippet(row.lead, 120) : "",
    caption: `${row.commentCount} comments · by ${
      topicAuthorLabel({ kind: row.authorKind, name: row.authorName })
    } · ${whenLabel(row.lastActivityAt)}`,
  }));
}

/**
 * Topics — a tracker over #topic pieces: durable units of shared attention
 * (CT-1878). Deliberately minimal: no statuses, labels, or assignees; topics
 * sort by last activity. Replaces Linear / GitHub issues / loose process docs
 * for the team; PR workflows stay in GitHub and arrive here as links.
 *
 * Headless use: survey the whole board with one bounded read of `index` — a
 * row carries its Topic as the reference `topic`, so select `topic@`
 * alongside `title` and use that address as the piece for the Topic's reads
 * and verbs.
 * File with `addTopic`, title and optional initial body in one call, then work
 * on the Topic directly: the body is its living document, the thread its
 * append-only deliberation. Sign every authored-content mutation with
 * `agentName`; Fabric records the human principal behind the key, and the name
 * says which agent acted under it. Reference-only `mention` and `unmention`
 * calls carry no content signature.
 */
export interface TopicsOutput {
  [NAME]: string;
  [UI]: VNode;

  /** The board's topics, in filing order: one row per topic, read out of the
   * board's collection, carrying the topic as a reference beside the scalars
   * a listing shows. The same rows as `index`. A caller that means to read or
   * mutate a topic addresses the topic itself, by the row's `topic`. */
  topics?: TopicListing[] | Default<[]>;

  /** The board's topics as a collection: what `addTopic` adds to, and what a
   * topic asks which topics mention it. Published so a topic composed outside
   * `addTopic` can be wired to the collection the board's own children ask,
   * and so a caller can put its own question to the tables `TopicBoard`
   * names. */
  board: TopicBoard;

  /** The board's mention universe, under the name the topic pattern's editor
   * autocompletes over — what `addTopic` wires into each child. One row per
   * topic, read out of the board's collection: the topic as an unread
   * reference, its title, and its number, or the empty string where it has
   * none. A reader of the universe expands no topic, and a `#42` query finds
   * a member without expanding one; `TopicMentionableRow` says how its
   * declaration differs from the shared `MentionableRow`. */
  mentionable?: TopicMentionableRow[] | Default<[]>;

  /** Each number to the topic it names: what a slug is bound to so that a
   * topic is addressable as `<collection>/<number>`. Published under the
   * default its input carries. */
  // deno-lint-ignore ban-types
  names: Default<PublishedTopicNames, {}>;

  /** What the board declares about its names, for a consumer deciding whether
   * a name may be held rather than an identity. */
  naming: NamingDeclaration;

  /** How many topics the board has filed. Each create adds one in its own
   * transaction, so the stored value is current for a reader whether or not
   * any client is running the board. */
  topicCount: number;

  /** The full-board survey surface: one row per topic, in filing order,
   * carrying the scalars a survey reads and the topic as a reference. The
   * rows are copies the board's collection holds, so reading them reads no
   * topic; `--select topic@,title` reads each topic's address beside its
   * title. */
  index?: TopicListing[] | Default<[]>;

  /** Session-local draft for the footer composer (exposed for embedding and
   * headless driving, like the chat exemplar's drafts). */
  newTitle?: PerSession<Writable<string>>;

  /** File a topic. The atomic unit takes the initial body with the title, so
   * no reader observes a title-only halfway state and no follow-up `setBody`
   * finishes a create. Returns the created topic as its survey row — the
   * reference plus the write-time facts the pattern resolved. */
  addTopic: Stream<AddTopicEvent, AddTopicResult>;

  /** Submit the footer composer as the current viewer's canonical Profile. */
  submitTopic: Stream<void>;
}

/** Browser composer submit. Profile wishes are resolved by the pattern and
 * bound into this handler as plain snapshot values, which keeps the mutation
 * independently testable without weakening the canonical Profile path. */
export const submitProfileTopic = handler<void, {
  /** The board's collection, which the new topic is added to and handed, so
   * that it can ask which topics mention it. */
  board: TopicBoard;

  /** The mention universe, declared at the child's own demand — the three
   * strings a universe entry carries. Handed to the new topic as it arrives;
   * nothing here reads an entry. */
  mentionable?: ReadonlyCell<TopicMentionable[] | Default<[]>>;

  /** The last number the board gave a topic. Read and written inside this
   * handler, so the number and the add are one transaction. */
  lastNumber: Writable<number | Default<0>>;

  /** The map a slug resolves a number through, written at the new number.
   * Declared write-only: a create writes its own key and can read none. */
  // deno-lint-ignore ban-types
  names: WriteonlyCell<Default<TopicNames, {}>>;

  /** How many topics the board has filed, which this create adds one to. */
  topicCount: Writable<number | Default<0>>;
  newTitle: Writable<string>;
  profileName: string;
}>((
  _,
  { board, mentionable, lastNumber, names, topicCount, newTitle, profileName },
) => {
  const trimmed = newTitle.get().trim();
  const author = topicAuthorFromPerson(profileName);
  if (!trimmed || !author) return;
  // The number, the create, and the add are one transaction, as they are in
  // `addTopic`: no reader observes the topic without its number, and a
  // concurrent create runs again against this one's write to the counter
  // rather than taking the same number.
  const filedAt = Date.now();
  const name = nextNumber(lastNumber);
  const piece = Topic({
    topicStateVersion: TOPIC_STATE_VERSION,
    title: trimmed,
    createdAt: filedAt,
    // Kept by the topic's verbs from here on; a new topic has no comment and
    // no activity but its creation.
    commentCount: 0,
    lastActivityAt: filedAt,
    createdBy: author,
    // The number this create allocated, stored with the topic, which is what
    // lets the topic report it without reading the board.
    shortName: name,
    // Same wiring `addTopic` gives its children.
    mentionable,
    board,
  });
  names.key(name).set(piece);
  board.add("topics", piece);
  countFiled(topicCount);
  newTitle.set("");
});

/** What the handlers that create a topic are bound to. */
interface BoardCreateState {
  /** The board's collection, which the new topic is added to and handed. */
  board: TopicBoard;

  /** The mention universe, handed to the new topic as it arrives. */
  mentionable?: ReadonlyCell<TopicMentionable[] | Default<[]>>;

  /** The last number the board gave a topic. */
  lastNumber: Writable<number | Default<0>>;

  /** The map a slug resolves a number through, written at the new number.
   * Declared write-only: a create writes its own key and can read none. */
  // deno-lint-ignore ban-types
  names: WriteonlyCell<Default<TopicNames, {}>>;

  /** How many topics the board has filed, which a create adds one to. */
  topicCount: Writable<number | Default<0>>;
}

/**
 * Adds one to the board's count of topics filed, in the caller's
 * transaction, so the count and the topic it counts commit together.
 */
function countFiled(topicCount: Writable<number | Default<0>>): void {
  topicCount.set(topicCount.get() + 1);
}

/**
 * Takes the board's next number: one more than `lastNumber` holds, which it
 * then holds. Returns the number as the decimal string a topic stores.
 *
 * The read and the write are the caller's transaction's, which is what makes
 * a number unique: of two creates that read the same value, the second to
 * commit is run again against the first one's write.
 */
function nextNumber(lastNumber: Writable<number | Default<0>>): string {
  const last = lastNumber.get();
  if (!Number.isSafeInteger(last) || last < 0) {
    throw new Error(`The board's last number is not a count: ${last}`);
  }
  lastNumber.set(last + 1);
  return String(last + 1);
}

/** Files a topic: the number, the create and the add, in one transaction. */
const addTopicHandler = handler<
  AddTopicEvent,
  BoardCreateState,
  AddTopicResult
>((
  { title, body, agentName },
  { board, mentionable, lastNumber, names, topicCount },
) => {
  const trimmed = (title ?? "").trim();
  const author = topicAuthorFromAgent(agentName) ??
    rejectMutation("addTopic", "agentName must be non-blank");
  if (!trimmed) rejectMutation("addTopic", "title must be non-empty");
  // The number, the create, and the add are one transaction: the topic is
  // built holding its number, no reader observes the topic without it, and a
  // concurrent create runs again against this one's write to the counter,
  // taking the next number rather than the same one.
  const filedAt = Date.now();
  const name = nextNumber(lastNumber);
  const piece = Topic({
    topicStateVersion: TOPIC_STATE_VERSION,
    title: trimmed,
    // Body at create is part of the create's atomic unit; created-with is
    // not an update, so bodyUpdatedBy/At stay unset (createdBy covers it).
    // Preserved verbatim, matching setBody and the UI save path — trimming
    // would corrupt whitespace-sensitive Markdown (indented code blocks).
    body: body ?? "",
    createdAt: filedAt,
    // Kept by the topic's verbs from here on; a new topic has no comment
    // and no activity but its creation.
    commentCount: 0,
    lastActivityAt: filedAt,
    createdBy: author,
    // The number this create allocated, stored with the topic, which is
    // what lets the topic report it without reading the board.
    shortName: name,
    // The board's mention universe, which the editor autocompletes over.
    mentionable,
    // The board's collection, which the topic asks for the topics that
    // mention it.
    board,
  });
  // The key a slug resolves this number through. A write at one key reads no
  // other, so it adds nothing a concurrent create conflicts on.
  names.key(name).set(piece);
  // The session composer draft is `submitTopic`'s to clear; a headless
  // create has no draft.
  board.add("topics", piece);
  countFiled(topicCount);
  return { topic: piece, name };
});

/**
 * The count a write to the board also advances, and who may advance it. A
 * topic holds the board's handle so that it can ask which topics mention it,
 * and anything the board's handle is linked into holds it too; these two are
 * the board's own ways of adding a topic.
 */
type BoardGuard = WritePolicyAnyOf<number, [
  WriteAuthorizedBy<unknown, typeof addTopicHandler>,
  WriteAuthorizedBy<unknown, typeof submitProfileTopic>,
]>;

/**
 * Shows another page of cards to the user who asked for it, in every session
 * of theirs.
 */
const showMoreCards = handler<void, { shown: Writable<number> }>(
  (_, { shown }) => {
    shown.set((shown.get() ?? CARD_PAGE) + CARD_PAGE);
  },
);

/**
 * Returns the user who asked for it to the first page of cards, in every
 * session of theirs.
 */
const showFewerCards = handler<void, { shown: Writable<number> }>(
  (_, { shown }) => {
    shown.set(CARD_PAGE);
  },
);

export default pattern<TopicsInput, TopicsOutput>((
  { lastNumber, names, topicCount },
) => {
  const newTitle = new Writable.perSession("");
  // How many cards this user is shown. A board is read most recent first, so
  // a user who wants older topics asks for them a page at a time, and no other
  // user's list grows with it.
  //
  // The name of each paging binding is the name of the document it is stored
  // in. A board that has run per-session paging holds session instances under
  // the names that paging used, and a document whose broader instance links to
  // a narrower one goes on being written behind that link. So the user's
  // count, query, cards and checks are stored under names of their own.
  const userCardCount = new Writable.perUser(CARD_PAGE);

  // The board's topics. Membership lives here and nowhere else: every listing
  // below is a query, so none of them reads a topic.
  // Who may write the board: see `BoardGuard`.
  const guard = new Writable<BoardGuard>(0);

  const board = indexedCollections<{ topics: TopicMirrored }>({
    topics: {
      columns: {
        title: "text",
        body: "text",
        // The topic's number, which the topic stores as the decimal string
        // `shortName`. The column's integer affinity stores that string as
        // an integer, so a number is looked up and ordered as one.
        number: { type: "integer", path: ["shortName"] },
        createdAt: "integer",
        commentCount: "integer",
        lastActivityAt: "integer",
        authorKind: { type: "text", path: ["filedBy", "kind"] },
        authorName: { type: "text", path: ["filedBy", "name"] },
      },
      // What a topic points at. `mentioned` is what the `mention` verb
      // stores; `mentions` is what the topic derives from that, its prose and
      // its links, once it has run.
      relations: ["mentioned", "mentions"],
      // A topic is looked up by its number: `WHERE number = :n`.
      indexes: [["number"]],
    },
  }, { guard });

  const counted = board.query<{ n: number }>(
    "SELECT count(*) AS n FROM topics",
  );
  // A count that has not arrived yet is not a count of none.
  const hasNoTopics = computed<boolean>(() => counted.result?.[0]?.n === 0);

  // The cards the board shows, already in order, and the strings each
  // renders, derived in one computation. The query is asked for the user's
  // own count, so its result, and each row it returns, is the user's: at the
  // default scope, the result every user reads would be the page the user who
  // asked last asked for.
  const userCardQuery = board.query<CardSource>(CARDS_SQL, {
    params: { shown: userCardCount },
    scope: "user",
  });
  const userCards = cardRowsByActivity({ rows: userCardQuery.result });
  const userHasMoreCards = computed<boolean>(() =>
    (counted.result?.[0]?.n ?? 0) > userCardCount.get()
  );
  // Whether the user has asked for more than the first page.
  const userHasExtraPages = computed<boolean>(() =>
    userCardCount.get() > CARD_PAGE
  );
  const showMore = showMoreCards({ shown: userCardCount });
  const showFewer = showFewerCards({ shown: userCardCount });

  // Every topic, in filing order. The rows are the board's `topics`, `index`
  // and `mentionable` as they stand, and the mention universe every child's
  // editor autocompletes over.
  const listing = board.query<TopicListing>(LISTING_SQL);

  // Browser authorship comes from the current viewer's canonical Profile.
  // CLI streams below remain wish-free: agents sign each mutation in the
  // event payload, while Fabric records the human principal behind the key.
  // One wish, not two: `#profile` resolves the profile itself, and `name` is a
  // field on it. The `#profileName` target is the same field reached through a
  // second resolution of the same profile.
  const profileWish = wish<{ name: string }>({
    query: "#profile",
  });
  // A wish resolves after setup, so each of these stays a derivation. Reading
  // the fields once here would pin the composer to the empty profile the board
  // started with: the Start button never enables, and a topic filed through it
  // carries blank attribution.
  const profileName = profileWish.result?.name ?? "";
  const hasProfile = profileName.trim().length > 0;

  const addTopic = addTopicHandler({
    board,
    mentionable: listing.result,
    lastNumber,
    names,
    topicCount,
  });

  const submitTopic = submitProfileTopic({
    board,
    mentionable: listing.result,
    lastNumber,
    names,
    topicCount,
    newTitle,
    profileName,
  });

  return {
    [NAME]: computed(() => `Topics (${topicCount.get()})`),
    [UI]: (
      <cf-theme theme={TOPICS_THEME}>
        <cf-screen style={TOPICS_SCREEN_STYLE}>
          <cf-vstack slot="header" gap="2" padding="4">
            <cf-hstack justify="between" align="center">
              <cf-vstack gap="0">
                <cf-heading level={3}>Topics</cf-heading>
                <cf-text variant="caption" tone="muted">
                  {topicCount} topics · durable units of shared attention
                </cf-text>
              </cf-vstack>
              <cf-hstack gap="2" align="center">
                <cf-text variant="caption" tone="muted">Acting as</cf-text>
                {hasProfile
                  ? (
                    <cf-profile-badge
                      $profile={profileWish.result}
                      size="sm"
                      noNavigate
                    />
                  )
                  : <div>{profileWish[UI]}</div>}
              </cf-hstack>
            </cf-hstack>
          </cf-vstack>

          <cf-vstack gap="2" padding="4">
            {userCards.map((card) => (
              <cf-card>
                <cf-hstack gap="3" align="center">
                  {card.badge
                    ? (
                      <cf-badge size="sm" color="primary" data-member-name="">
                        {card.badge}
                      </cf-badge>
                    )
                    : null}
                  <cf-vstack gap="0" style="flex: 1; min-width: 0;">
                    <cf-text block style="font-weight: 600;">
                      {card.title}
                    </cf-text>
                    {card.snippet
                      ? (
                        <cf-text tone="muted" block truncate>
                          {card.snippet}
                        </cf-text>
                      )
                      : null}
                    <cf-text variant="caption" tone="muted">
                      {card.caption}
                    </cf-text>
                  </cf-vstack>
                  <cf-cell-link $cell={card.topic} label="Open" static />
                </cf-hstack>
              </cf-card>
            ))}

            <cf-hstack gap="2">
              {userHasMoreCards
                ? (
                  <cf-button
                    id="show-more-cards"
                    variant="secondary"
                    onClick={showMore}
                  >
                    Show more…
                  </cf-button>
                )
                : null}
              {userHasExtraPages
                ? (
                  <cf-button
                    id="show-fewer-cards"
                    variant="secondary"
                    onClick={showFewer}
                  >
                    Show fewer
                  </cf-button>
                )
                : null}
            </cf-hstack>

            {hasNoTopics
              ? (
                <cf-empty-state message="No topics yet. Start the first one below." />
              )
              : null}
          </cf-vstack>

          <cf-vstack slot="footer" gap="2" padding="4">
            <cf-hstack gap="2" align="end">
              <cf-field label="New topic" style="flex: 1;">
                <cf-input
                  $value={newTitle}
                  placeholder="What deserves shared attention?"
                />
              </cf-field>
              <cf-button
                variant="primary"
                disabled={!hasProfile}
                onClick={submitTopic}
              >
                Start
              </cf-button>
            </cf-hstack>
          </cf-vstack>
        </cf-screen>
      </cf-theme>
    ),
    topics: listing.result,
    board,
    mentionable: listing.result,
    names,
    // The sequence policy, claiming no name for the board: what it is bound
    // as is decided where the binding is made.
    naming: SEQUENCE_NAMING,
    topicCount,
    index: listing.result,
    newTitle,
    addTopic,
    submitTopic,
  };
});
