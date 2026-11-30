#!/usr/bin/env -S deno run --allow-read --allow-write --allow-env --allow-ffi --allow-net=github.com,release-assets.githubusercontent.com

/**
 * Export every topic's authored content from a Topics space snapshot,
 * offline. The export is the restore payload `topics-restore.ts` consumes,
 * and the portable backup the content-safety plan calls for: it survives the
 * space becoming unusable, and it diffs against a later export.
 *
 * Usage:
 *   scripts/topics-export.ts <snapshot.sqlite> --out <export.json>
 *     [--space <did>] [--topic-identity <id>]... [--board-identity <id>]
 *
 * The snapshot is a `VACUUM INTO` copy of the space store (the acquisition
 * step of docs/development/space-clone-rehearsal.md); everything here reads
 * it directly through `@commonfabric/state-inspector`, so no server is
 * involved and no subprocess is spawned per entity.
 *
 * The export has to know which space the snapshot is of, because it follows
 * a link that names a space only into that one. `--space` names it; without
 * it, the snapshot's file name has to be the space's DID, as the store's own
 * file name is (`<did>.sqlite`). Where the snapshot holds a space's
 * access-control document, which is the store's own record of its space, the
 * space must be that one. The export refuses before reading anything else
 * where nothing names the space or the three disagree, and the summary says
 * which space it read and whether the access-control document confirmed it
 * (`snapshotSpace` in `topics-rehearsal-lib.ts`). With no identity flags,
 * topics are selected by verb shape — a piece whose result offers
 * `addComment`, `addLink`, and `setBody` — and the board by `addTopic`; the
 * selected pattern identities are printed so an operator can confirm them
 * against the migration manifest, and explicit flags override the inference.
 *
 * Comment and link array elements are stored as links to entities of their
 * own, so the export resolves each element. Any deeper link inside a content
 * field aborts the export: recording a reference as if it were content is
 * exactly the silent corruption this tool exists to rule out.
 *
 * A topic's `mentioned` entries and the destinations of its `references` are
 * links to other topics, and stay links in the export. Some link a redirect
 * document in place of the topic: the address `addTopic` returns names a
 * document whose whole value is a link to the topic it created, and a board
 * that stored that address mentions it. The export follows each such link to
 * the topic it reaches and records the pair in `redirects`, so that
 * `topics-recreate.ts` can point the entry at the topic recreated from that
 * one. A link whose redirects lead to a document the snapshot does not hold,
 * or back to one already followed, is listed in `unfollowed` and in the
 * summary, and the export goes on. The summary also counts the entries by
 * what they link: a topic, a redirect to one, another document, another
 * space or scope, nothing it could follow, or nothing at all, so that links
 * the export did not follow show up as a count.
 *
 * The board is exported from either of its two forms, and its `names` map,
 * each number to its topic, is recorded for both. One that holds its topics
 * in a list has that `topics` list recorded. One that holds them in an
 * indexed collection has no list in its input: the collection's rows are in
 * a database file of their own beside the space store, which a snapshot of
 * the store does not include. Such a board's
 * export names the collection's handle document, which every topic the board
 * created links from its `board` input, and the summary counts those topics.
 * Either way a topic's number is the `shortName` its own input stores.
 *
 * The permissions in the shebang are the complete set the store read needs,
 * and the omission is as deliberate as the inclusions. Opening the snapshot
 * loads SQLite over FFI and reads its configuration from the environment, so
 * `--allow-ffi --allow-env`. The library is not shipped with `@db/sqlite`
 * either: on a cold cache `plug` fetches it at RUNTIME from the two hosts
 * named — the release URL and the target it redirects to — which is an
 * ordinary `fetch` and so wants `--allow-net`. Only `--allow-run` is absent,
 * because nothing here starts a process.
 *
 * `scripts/topics-export.test.ts` asserts this exact list, so changing it is
 * a deliberate act rather than a drift. Verify any change against an empty
 * `DENO_DIR`, never the cache this machine happens to be carrying: a warm
 * cache makes the SQLite download disappear, and with it the evidence that
 * the program ever reached the network at all.
 */

import type { FabricValue } from "@commonfabric/data-model";
import {
  annotate,
  getValueAt,
  isCompleteScan,
  listEntityModels,
  openSpace,
  resolveSpace,
} from "@commonfabric/state-inspector";

import {
  findLink,
  followRedirects,
  LINKED_ARRAY_FIELDS,
  SCALAR_CONTENT_FIELDS,
  type SnapshotSpace,
  snapshotSpace,
  type TopicContent,
  type TopicExportRow,
  type TopicsExport,
  type UnfollowedLink,
} from "./topics-rehearsal-lib.ts";

import { aclSpacesOf, argumentIdOf } from "./topics-snapshot-lib.ts";

interface PieceInfo {
  id: string;
  pattern?: { identity?: string };
  input?: { id?: string };
  resultKeys?: string[];
}

function usage(): never {
  console.error(
    "usage: topics-export.ts <snapshot.sqlite> --out <export.json> " +
      "[--space <did>] [--topic-identity <id>]... [--board-identity <id>]",
  );
  Deno.exit(2);
}

const positional: string[] = [];
const topicIdentities: string[] = [];
let boardIdentity: string | undefined;
let outPath: string | undefined;
let spaceOption: string | undefined;
for (let i = 0; i < Deno.args.length; i++) {
  const arg = Deno.args[i];
  if (arg === "--out") outPath = Deno.args[++i];
  else if (arg === "--space") spaceOption = Deno.args[++i] ?? usage();
  else if (arg === "--topic-identity") topicIdentities.push(Deno.args[++i]);
  else if (arg === "--board-identity") boardIdentity = Deno.args[++i];
  else if (arg.startsWith("--")) usage();
  else positional.push(arg);
}
const snapshot = positional[0];
if (!snapshot || positional.length > 1 || !outPath) usage();

// Named past any plausible piece count so the cap never bites in practice. A
// finite cap is still a cliff, so the scan's own extent is checked below
// rather than trusted.
const PIECE_LIMIT = 1_000_000;

// Every read below goes through this ONE handle. The obvious spelling — shell
// out to `cf` per entity — costs a `deno task` resolution and a fresh open of
// a multi-gigabyte database for each of several thousand reads, which is hours
// for a board this size. Same answers, one process.
//
// `annotate` at unbounded depth is not decoration either: it is what
// `cf inspect value-at --json --full-depth` returns, and `findLink` below
// reads the `$link` shape that annotation produces. Reading the raw value
// instead would quietly change what the export records.
const space = openSpace(await resolveSpace(snapshot));
const annotateFully = (value: FabricValue) =>
  annotate(value, Number.POSITIVE_INFINITY);

// Decided before the sweep, so that a snapshot nothing names a space for is
// refused in a second rather than after minutes of reading.
const recordedSpaces = aclSpacesOf(space);
let decidedSpace: SnapshotSpace;
try {
  decidedSpace = snapshotSpace({
    option: spaceOption,
    path: snapshot,
    recorded: recordedSpaces,
  });
} catch (error) {
  if (!(error instanceof Error)) throw error;
  console.error(`refusing: ${error.message}`);
  Deno.exit(1);
}
const spaceDid = decidedSpace.did;

const listing = listEntityModels(space, { limit: PIECE_LIMIT, kind: "piece" });
// An incomplete listing would hand the export a subset of the space's pieces,
// and a rollback payload missing topics reads exactly like a complete one. A
// `kind` scan falls short two ways — it can hit the cap, and it drops any
// entity it could not reconstruct well enough to classify — so the refusal
// names which one happened, because only the first is answered by a larger
// limit.
if (!isCompleteScan(listing.extent)) {
  const { limit, total, truncated, unreadable } = listing.extent;
  console.error(
    "refusing: the piece listing does not cover the space, so this export " +
      "would be a subset of it with nothing to say so" +
      (truncated ? `; capped at ${limit} of ${total} entities` : "") +
      (unreadable > 0
        ? `; ${unreadable} of ${total} entities could not be reconstructed`
        : ""),
  );
  Deno.exit(1);
}

// Selection reads each piece's DOCUMENT, not its description. `describePiece`
// additionally resolves owned cells and lineage, which is what an operator
// wants when inspecting one piece and ruinous across every piece in a space:
// measured at ~22s each here against ~1.7ms for the document, which is the
// difference between this export finishing in under a minute and not finishing
// at all. Everything selection needs is in the document — the pattern identity
// it carries, the argument it links, and its result keys, which are exactly the
// keys of `value` (verified against `describePiece` on a topic).
//
// The space holds far more pieces than the board's children: 14807 in the
// 2026-08-27 snapshot, of which about 126 are the board and its topics. The
// sweep is what makes finding them affordable.
const infos: PieceInfo[] = [];
for (const row of listing.entities) {
  const document = getValueAt(space, { id: row.id }).document;
  if (!document) continue;
  const value = document.value as Record<string, unknown> | undefined;
  const identity = document.patternIdentity as
    | { identity?: string }
    | string
    | undefined;
  infos.push({
    id: row.id,
    pattern: {
      identity: typeof identity === "string" ? identity : identity?.identity,
    },
    input: { id: argumentIdOf(document) },
    resultKeys: value ? Object.keys(value) : [],
  });
  if (infos.length % 2000 === 0) {
    console.error(`  swept ${infos.length}/${listing.entities.length} pieces`);
  }
}

const hasVerbs = (info: PieceInfo, verbs: string[]) =>
  verbs.every((verb) => info.resultKeys?.includes(verb));
const isTopic = (info: PieceInfo) =>
  topicIdentities.length > 0
    ? topicIdentities.includes(info.pattern?.identity ?? "")
    : hasVerbs(info, ["addComment", "addLink", "setBody"]);
const isBoard = (info: PieceInfo) =>
  boardIdentity !== undefined
    ? info.pattern?.identity === boardIdentity
    : hasVerbs(info, ["addTopic"]);

const topicInfos = infos.filter(isTopic);
const boardInfos = infos.filter(isBoard);
if (boardInfos.length > 1) {
  console.error(
    `refusing: ${boardInfos.length} board-shaped pieces; ` +
      `name one with --board-identity:\n` +
      boardInfos.map((b) => `  ${b.id}  ${b.pattern?.identity}`).join("\n"),
  );
  Deno.exit(1);
}
if (topicInfos.length === 0) {
  console.error("refusing: no topic-shaped pieces found in the snapshot");
  Deno.exit(1);
}

function argumentValue(info: PieceInfo): unknown {
  const argumentId = info.input?.id;
  if (!argumentId) {
    throw new Error(`piece ${info.id} reports no argument entity`);
  }
  const at = getValueAt(space, { id: argumentId });
  if (!at.exists) throw new Error(`argument ${argumentId} does not exist`);
  return annotateFully(at.value);
}

/** A link as `annotate` renders it. */
interface AnnotatedLink {
  id: string;
  path?: string[];
  space?: string;
  scope?: string;
}

/** How many links in a row {@link aliasTarget} follows to reach a value. */
const ALIAS_HOPS = 16;

/**
 * The link `value` is, as `annotate` renders one, or `undefined`. `where`
 * names the value in the error thrown for a link this export cannot follow.
 *
 * Every read here is of the snapshot's own space, by id, at the space scope,
 * so a link into another space or into a user's or a session's instance
 * would read some other document than the one it names. Such a link is
 * refused rather than followed.
 */
function annotatedLinkOf(
  value: unknown,
  where: string,
): AnnotatedLink | undefined {
  const link = (value as { $link?: Partial<AnnotatedLink> } | null)?.$link;
  if (typeof link?.id !== "string") return undefined;
  if (link.space !== undefined && link.space !== spaceDid) {
    throw new Error(
      `${where} links into ${link.space}, and this export reads only ` +
        spaceDid,
    );
  }
  if (link.scope !== undefined && link.scope !== "space") {
    throw new Error(
      `${where} links into the ${link.scope} scope, and this export reads ` +
        "only the space scope",
    );
  }
  return { id: link.id, ...(link.path ? { path: link.path } : {}) };
}

/**
 * The value `start` reaches: its target document's value at its path,
 * following a link met on the way or at the end, up to {@link ALIAS_HOPS}
 * links in a row. `where` names the field the alias is in.
 */
function aliasTarget(start: AnnotatedLink, where: string): unknown {
  let link = start;
  for (let hop = 0; hop < ALIAS_HOPS; hop++) {
    const at = getValueAt(space, { id: link.id });
    if (!at.exists) throw new Error(`${link.id} does not exist`);
    let value: unknown = annotateFully(at.value);
    const path = link.path ?? [];
    let next: AnnotatedLink | undefined;
    for (let step = 0; step < path.length && next === undefined; step++) {
      const met = annotatedLinkOf(value, where);
      if (met !== undefined) {
        next = { id: met.id, path: [...(met.path ?? []), ...path.slice(step)] };
      } else {
        value = typeof value === "object" && value !== null
          ? (value as Record<string, unknown>)[path[step]]
          : undefined;
      }
    }
    next ??= annotatedLinkOf(value, where);
    if (next === undefined) return value;
    link = next;
  }
  throw new Error(`the links from ${start.id} run past ${ALIAS_HOPS} in a row`);
}

/**
 * Replaces each field of `record` that holds a link with the value the link
 * reaches, and adds `<prefix>.<field>` to `aliased` for each. Such a field is
 * how the store records a write that set it to another record's field, so
 * the value is the content. Only the record's own fields are resolved; a link
 * deeper in it, or one inside the value a field reaches, is left for the
 * caller's refusal. `topicFid` names the topic in the error thrown for a link
 * {@link annotatedLinkOf} refuses.
 */
function resolveAliases(
  record: unknown,
  topicFid: string,
  prefix: string,
  aliased: string[],
): unknown {
  if (typeof record !== "object" || record === null || Array.isArray(record)) {
    return record;
  }
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(record)) {
    const where = `${topicFid} ${prefix}.${key}`;
    const link = annotatedLinkOf(value, where);
    if (link === undefined) {
      out[key] = value;
    } else {
      out[key] = aliasTarget(link, where);
      aliased.push(`${prefix}.${key}`);
    }
  }
  return out;
}

function resolveElement(
  topicFid: string,
  field: string,
  index: number,
  element: unknown,
  aliased: string[],
): unknown {
  const link = annotatedLinkOf(element, `${topicFid} ${field}[${index}]`);
  const resolved = resolveAliases(
    link !== undefined
      ? annotateFully(getValueAt(space, { id: link.id }).value)
      : element,
    topicFid,
    `${field}[${index}]`,
    aliased,
  );
  const deeper = findLink(resolved);
  if (deeper) {
    throw new Error(
      `${topicFid} ${field}[${index}] holds a link at ${deeper}; ` +
        "the export cannot flatten it and refuses to record a reference " +
        "as content",
    );
  }
  return resolved;
}

// Fields this tool classifies; anything else an argument document carries is
// still exported raw and restored by `buildRestoreDocument`, and is worth a
// line in the summary so a schema that grew is noticed at export time.
const CLASSIFIED_FIELDS = new Set<string>([
  ...SCALAR_CONTENT_FIELDS,
  ...LINKED_ARRAY_FIELDS,
  "myName",
  "mentionable",
  "board",
]);

const topicFids = new Set(topicInfos.map((info) => info.id));
const redirects: Record<string, string> = {};
const unfollowed: UnfollowedLink[] = [];

/**
 * How many `mentioned` entries and `references` destinations link each kind
 * of thing, as {@link recordRedirect} classifies them.
 */
const linkedCounts = {
  /** Entries linking one of the exported topics. */
  topic: 0,

  /**
   * Entries linking a redirect that reaches an exported topic, recorded in
   * `redirects`.
   */
  redirect: 0,

  /** Entries linking a document of the space that is neither of those. */
  other: 0,

  /** Entries linking into another space or scope, which are not followed. */
  elsewhere: 0,

  /** Entries whose redirects reach no document, listed in `unfollowed`. */
  unfollowed: 0,

  /** Entries that are not links. */
  notLink: 0,
};

/** Helper for {@link followRedirects}, which reads a document's value. */
function readAnnotated(id: string): { value: unknown } | undefined {
  const at = getValueAt(space, { id });
  return at.exists ? { value: annotateFully(at.value) } : undefined;
}

/**
 * Counts `entry`, a `mentioned` entry or a `references` destination of the
 * topic `topicFid`, in {@link linkedCounts}, and follows it where it links a
 * document of the snapshot's space that is not a topic. A chain of redirects
 * that ends at a topic is added to `redirects`, and one that ends at a
 * missing document or in a cycle to `unfollowed`, where `where` names the
 * entry. An entry that is not a link, or links another space or scope, is
 * left for the recreate to decide.
 */
function recordRedirect(topicFid: string, where: string, entry: unknown): void {
  const link = (entry as { $link?: Partial<AnnotatedLink> } | null)?.$link;
  if (typeof link?.id !== "string") {
    linkedCounts.notLink++;
    return;
  }
  if (
    (link.space !== undefined && link.space !== spaceDid) ||
    (link.scope !== undefined && link.scope !== "space")
  ) {
    linkedCounts.elsewhere++;
    return;
  }
  if (topicFids.has(link.id)) {
    linkedCounts.topic++;
    return;
  }
  if (Object.hasOwn(redirects, link.id)) {
    linkedCounts.redirect++;
    return;
  }
  const end = followRedirects(
    link.id,
    (id) => topicFids.has(id),
    readAnnotated,
    spaceDid,
  );
  if (end.reached === "topic") {
    redirects[link.id] = end.id;
    linkedCounts.redirect++;
  } else if (end.reached === "other") {
    linkedCounts.other++;
  } else {
    unfollowed.push({
      topic: topicFid,
      where,
      id: link.id,
      reason: end.reached,
    });
    linkedCounts.unfollowed++;
  }
}

/**
 * The handle document of the collection the board `info` publishes as
 * `board`, or `undefined` for a board that publishes none. The board's result
 * links the handle through documents whose whole value is a link, which are
 * followed to the first document that holds a value of its own.
 */
function collectionHandleOf(info: PieceInfo): string | undefined {
  const result = readAnnotated(info.id)?.value as
    | Record<string, unknown>
    | undefined;
  let link = annotatedLinkOf(result?.board, `${info.id} board`);
  const followed = new Set<string>();
  while (link !== undefined && !followed.has(link.id)) {
    followed.add(link.id);
    const value = readAnnotated(link.id)?.value;
    const next = annotatedLinkOf(value, `${link.id}`);
    if (next === undefined) {
      return typeof (value as { id?: unknown } | undefined)?.id === "string"
        ? link.id
        : undefined;
    }
    link = next;
  }
  return undefined;
}

const topics: TopicExportRow[] = [];
const unclassified = new Set<string>();
let commentTotal = 0;
let linkTotal = 0;
let aliasedTotal = 0;
for (const info of topicInfos) {
  const raw = argumentValue(info) as Record<string, unknown>;
  const content = { comments: [], links: [] } as TopicContent;
  for (const field of SCALAR_CONTENT_FIELDS) {
    const value = raw[field];
    const linkPath = value === undefined ? null : findLink(value);
    if (linkPath) {
      throw new Error(
        `${info.id} ${field} holds a link at ${linkPath}; refusing to ` +
          "record a reference as content",
      );
    }
    if (value !== undefined) content[field] = value;
  }
  const aliased: string[] = [];
  for (const field of LINKED_ARRAY_FIELDS) {
    const elements = Array.isArray(raw[field]) ? raw[field] as unknown[] : [];
    const resolved: unknown[] = [];
    for (let i = 0; i < elements.length; i++) {
      resolved.push(resolveElement(info.id, field, i, elements[i], aliased));
    }
    content[field] = resolved;
  }
  aliasedTotal += aliased.length;
  const mentioned = Array.isArray(raw.mentioned) ? raw.mentioned : [];
  for (let i = 0; i < mentioned.length; i++) {
    recordRedirect(info.id, `mentioned[${i}]`, mentioned[i]);
  }
  const references = typeof raw.references === "object" &&
      raw.references !== null && !Array.isArray(raw.references)
    ? raw.references as Record<string, unknown>
    : {};
  for (const [key, reference] of Object.entries(references)) {
    recordRedirect(
      info.id,
      `references.${key}`,
      (reference as { destination?: unknown } | null)?.destination,
    );
  }
  for (const field of Object.keys(raw)) {
    if (!CLASSIFIED_FIELDS.has(field)) unclassified.add(field);
  }
  commentTotal += content.comments.length;
  linkTotal += content.links.length;
  topics.push({
    fid: info.id,
    patternIdentity: info.pattern?.identity ?? "",
    argumentId: info.input?.id ?? "",
    content,
    rawArgument: raw,
    ...(aliased.length > 0 ? { aliased } : {}),
  });
}

let board: TopicsExport["board"] = null;
let collectionTopics = 0;
if (boardInfos.length === 1) {
  const info = boardInfos[0];
  const raw = argumentValue(info) as Record<string, unknown>;
  const collection = collectionHandleOf(info);
  if (collection !== undefined) {
    collectionTopics = topics.filter((topic) =>
      (topic.rawArgument as { board?: { $link?: { id?: unknown } } }).board
        ?.$link?.id === collection
    ).length;
  }
  board = {
    fid: info.id,
    patternIdentity: info.pattern?.identity ?? "",
    argumentId: info.input?.id ?? "",
    topicsLinks: Array.isArray(raw.topics) ? raw.topics as unknown[] : [],
    names: typeof raw.names === "object" && raw.names !== null &&
        !Array.isArray(raw.names)
      ? raw.names as Record<string, unknown>
      : {},
    ...(collection !== undefined ? { collection } : {}),
  };
}

const topicsExport: TopicsExport = {
  version: 1,
  exportedAt: new Date().toISOString(),
  snapshot,
  spaceDid,
  board,
  topics,
  ...(Object.keys(redirects).length > 0 ? { redirects } : {}),
  ...(unfollowed.length > 0 ? { unfollowed } : {}),
  manifest: infos.map((info) => ({
    fid: info.id,
    patternIdentity: info.pattern?.identity ?? "",
    resultKeys: info.resultKeys ?? [],
  })),
};

await Deno.writeTextFile(
  outPath,
  JSON.stringify(topicsExport, null, 2) + "\n",
);

const identities = [...new Set(topicInfos.map((t) => t.pattern?.identity))];
console.log(`wrote ${outPath}`);
console.log(
  `space: ${spaceDid}, from ` +
    (decidedSpace.source === "--space" ? "`--space`" : "the file name") +
    (decidedSpace.confirmed
      ? "; the snapshot holds its access-control document"
      : "; the snapshot holds no access-control document to confirm it"),
);
console.log(
  `topics: ${topics.length}  comments: ${commentTotal}  links: ${linkTotal}`,
);
console.log(`topic pattern identities: ${identities.join(", ")}`);
const linkedTotal = Object.values(linkedCounts).reduce((a, b) => a + b, 0);
console.log(
  `mentioned entries and reference destinations: ${linkedTotal}; ` +
    `${linkedCounts.topic} link a topic, ` +
    `${linkedCounts.redirect} follow redirects to one, ` +
    `${linkedCounts.other} link another document, ` +
    `${linkedCounts.elsewhere} link another space or scope, ` +
    `${linkedCounts.unfollowed} could not be followed, ` +
    `${linkedCounts.notLink} are not links`,
);
if (aliasedTotal > 0) {
  console.log(
    `note: ${aliasedTotal} record field(s) linked another record's value and ` +
      "are recorded as that value; each topic's `aliased` names them",
  );
}
if (Object.keys(redirects).length > 0) {
  console.log(
    `note: ${Object.keys(redirects).length} redirect document(s) linked ` +
      "from `mentioned` or `references` reach a topic; `redirects` maps each " +
      "to its topic",
  );
}
if (unfollowed.length > 0) {
  console.log(
    `note: ${unfollowed.length} link(s) in \`mentioned\` or \`references\` ` +
      "could not be followed and are exported as they are stored:\n" +
      unfollowed.map((link) =>
        `  ${link.topic} ${link.where} -> ${link.id} (${link.reason})`
      ).join("\n"),
  );
}
if (unclassified.size > 0) {
  console.log(
    `note: unclassified authored fields, carried raw and restored ` +
      `verbatim: ${[...unclassified].sort().join(", ")}`,
  );
}
if (board) {
  console.log(
    `board: ${board.fid} (${board.patternIdentity}), ` +
      `${board.topicsLinks.length} membership links, ` +
      `${Object.keys(board.names).length} named topics` +
      (board.collection !== undefined
        ? `, ${collectionTopics} topics linking its collection ` +
          board.collection
        : ""),
  );
} else {
  console.log("board: none selected");
}
