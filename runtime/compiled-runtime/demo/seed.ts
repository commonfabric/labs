/**
 * Isolated demo configuration and first-boot seeding for `CompiledRuntimeDemoApp`:
 * defines the default demo viewer identities (`DEMO_IDENTITIES`), the mounted
 * `.tsx` pattern spaces (`DEMO_PATTERN_SPACES`), handler-driven starter data,
 * and optional local JSON snapshot import into `topics`.
 */

import { join } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";

import { PUBLIC_CONF_ID } from "../src/cfc/mod.ts";
import {
  makeEntityCapRef,
  mintEntityId,
  normalizeEntityId,
  type PlanBundleRuntime,
  type SeedTupleEntry,
  type SpaceHost,
} from "../src/runtime/mod.ts";
import type {
  ColumnDescriptor,
  ConfClassId,
  HandlerManifest,
  PlanBundle,
  RelationSchema,
  ScalarValue,
} from "../src/types.ts";

/** Demo principal DID for Alice Chen. */
export const ALICE_DEMO_DID = "did:key:z6MkAliceCompiledDemo";

/** Demo principal DID for Bob Rivera. */
export const BOB_DEMO_DID = "did:key:z6MkBobCompiledDemo";

/** Demo principal DID for Charlie Kim. */
export const CHARLIE_DEMO_DID = "did:key:z6MkCharlieCompiledDemo";

/** Demo principal DID for an unprofiled visitor session. */
export const VISITOR_DEMO_DID = "did:key:z6MkVisitorCompiledDemo";

const TOP_MENTION_RE = /(?:^|[^A-Za-z0-9_/])@?top\/([1-9][0-9]*)/g;

/** Normalized author metadata inside a `TopicsBoardSnapshot` JSON file. */
export interface SnapshotAuthorInfo {
  /** Author category (`"person"`, `"agent"`, or `"legacy"`). */
  readonly kind: string;

  /** Display name captured in the snapshot. */
  readonly name: string;

  /** Optional principal DID (`did:key:...`). */
  readonly principalDid?: string;
}

/** Normalized link entry inside a `TopicsBoardSnapshot` topic record. */
export interface SnapshotLinkEntry {
  /** Stable link identifier within the topic. */
  readonly id: string;

  /** Link category (`"pr"`, `"web"`, `"doc"`, `"other"`). */
  readonly kind: string;

  /** Target URI string. */
  readonly url: string;

  /** Human-readable link label. */
  readonly label: string;

  /** Link author metadata. */
  readonly addedBy: SnapshotAuthorInfo;

  /** ISO-8601 creation timestamp. */
  readonly addedAt: string;

  /** Optional ISO-8601 retraction timestamp. */
  readonly removedAt?: string;
}

/** Normalized comment entry inside a `TopicsBoardSnapshot` topic record. */
export interface SnapshotCommentEntry {
  /** Stable comment identifier within the topic. */
  readonly id: string;

  /** Markdown comment body. */
  readonly body: string;

  /** Comment author metadata. */
  readonly author: SnapshotAuthorInfo;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** Optional ISO-8601 edit timestamp. */
  readonly editedAt?: string;

  /** Optional ISO-8601 retraction timestamp. */
  readonly removedAt?: string;
}

/** Normalized topic record inside a `TopicsBoardSnapshot`. */
export interface SnapshotTopicEntry {
  /** Shorthand display ID (`"top/<N>"`). */
  readonly id: string;

  /** Positive integer sequence number (`1..N`). */
  readonly numericId: number;

  /** Optional opaque piece entity address (`of:fid1:...`). */
  readonly address?: string;

  /** Topic title. */
  readonly title: string;

  /** Living-document Markdown body. */
  readonly body: string;

  /** Topic creator metadata. */
  readonly author: SnapshotAuthorInfo;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** ISO-8601 latest activity timestamp. */
  readonly lastActivityAt: string;

  /** Attached links (active and retracted). */
  readonly links: readonly SnapshotLinkEntry[];

  /** Attached comments (active and retracted). */
  readonly comments: readonly SnapshotCommentEntry[];

  /** Explicit stand-off topic mentions (`"top/<M>"`). */
  readonly mentions: readonly string[];

  /** Confidentiality label (`"public"` or `"team-eng"`). */
  readonly confidentiality: string;

  /** Whether the topic is archived. */
  readonly archived?: boolean;
}

/** Parsed board snapshot payload compatible with `~/cf-snapshots/topics-board-snapshot.json`. */
export interface TopicsBoardSnapshot {
  /** Source space DID. */
  readonly spaceDid: string;

  /** Root board piece entity ID. */
  readonly boardPieceId: string;

  /** ISO-8601 snapshot capture timestamp. */
  readonly capturedAt: string;

  /** Count of topic records in `topics`. */
  readonly topicCount: number;

  /** Highest numeric `top/<N>` ID present in the snapshot. */
  readonly maxNumericId: number;

  /** Normalized topic records. */
  readonly topics: readonly SnapshotTopicEntry[];
}

/** Summary statistics returned by `importTopicsSnapshotIntoSpace()`. */
export interface SnapshotImportSummary {
  /** Number of topics seeded into `topics`. */
  readonly importedTopics: number;

  /** Highest `numericId` seeded into `counters`. */
  readonly maxNumericId: number;

  /** Total link rows seeded into `topicLinks`. */
  readonly importedLinks: number;

  /** Total comment rows seeded into `topicComments`. */
  readonly importedComments: number;

  /** Prose-extracted `@top/N` cross-reference statements seeded. */
  readonly proseCrossrefs: number;

  /** Explicit stand-off cross-reference statements seeded. */
  readonly explicitCrossrefs: number;

  /** Total cross-reference statements seeded into `crossrefs`. */
  readonly totalCrossrefs: number;
}

/** Viewer identity metadata registered into `SpaceHost` for the demo UI. */
export interface DemoIdentityConfig {
  /** Short key accepted in URL query parameters (for example `"alice"`). */
  readonly key: string;

  /** Authenticated principal DID (`"did:key:..."`). */
  readonly did: string;

  /** Human-readable display name shown in the identity switcher. */
  readonly label: string;

  /** Role summary displayed in identity badges and tooltips. */
  readonly role: string;

  /** Confidentiality clearance atoms registered via `setPrincipalClearance()`. */
  readonly clearanceAtoms: readonly string[];
}

/** Configuration describing one pattern space to compile and mount. */
export interface DemoSpaceMountConfig {
  /** Unique logical space identifier within `SpaceHost`. */
  readonly spaceId: string;

  /** Human-readable tab title displayed in the browser chrome. */
  readonly title: string;

  /**
   * Path to the `.tsx` pattern source module (relative to
   * `runtime/compiled-runtime` or absolute) when `bundle` is not pre-supplied.
   */
  readonly patternFile?: string;

  /** Optional inline `.tsx` pattern source text override. */
  readonly sourceText?: string;

  /** Optional pre-compiled `PlanBundle` override for synthetic bundle hosts. */
  readonly bundle?: PlanBundle;

  /** Optional space DID (`"did:key:space:" + spaceId` by default). */
  readonly spaceDid?: string;

  /** Optional explicit `wishBindings` alias or query mapping to target `spaceId`s. */
  readonly wishMap?: Readonly<Record<string, string>>;
}

/** Startup seeding options accepted by `seedDefaultDemoSpaces()`. */
export interface DemoSeedOptions {
  /**
   * Whether to preload `~/cf-snapshots/topics-board-snapshot.json` (or
   * `CF_TOPICS_SNAPSHOT_PATH`) into the `topics` space when present on disk.
   */
  readonly preloadLocalTopicsSnapshot?: boolean;

  /** Pattern-agnostic alias enabling local snapshot preload when available. */
  readonly preloadLocalSnapshot?: boolean;
}

/** Default viewer identities registered in the interactive demo switcher. */
export const DEMO_IDENTITIES: readonly DemoIdentityConfig[] = [
  {
    key: "alice",
    did: ALICE_DEMO_DID,
    label: "Alice Chen",
    role: "Owner & Engineering Lead",
    clearanceAtoms: ["team-eng", "owner-private"],
  },
  {
    key: "bob",
    did: BOB_DEMO_DID,
    label: "Bob Rivera",
    role: "Engineering Member",
    clearanceAtoms: ["team-eng", "owner-private"],
  },
  {
    key: "charlie",
    did: CHARLIE_DEMO_DID,
    label: "Charlie Kim",
    role: "External Collaborator",
    clearanceAtoms: ["owner-private"],
  },
  {
    key: "visitor",
    did: VISITOR_DEMO_DID,
    label: "New Visitor",
    role: "Unprofiled Guest",
    clearanceAtoms: [],
  },
];

/** Default compiled pattern spaces mounted by `CompiledRuntimeDemoApp`. */
export const DEMO_PATTERN_SPACES: readonly DemoSpaceMountConfig[] = [
  {
    spaceId: "profiles",
    title: "Profile Home & Inbox",
    patternFile: "patterns/profile-home.tsx",
    spaceDid: "did:key:space:profile-home",
  },
  {
    spaceId: "fabrichat",
    title: "FabriChat",
    patternFile: "patterns/fabrichat-room.tsx",
    spaceDid: "did:key:space:fabrichat",
    wishMap: { "#profile": "profiles" },
  },
  {
    spaceId: "topics",
    title: "Topics Board",
    patternFile: "patterns/topics.tsx",
    spaceDid: "did:key:space:topics",
    wishMap: { "#profile": "profiles" },
  },
  {
    spaceId: "lunch-poll",
    title: "Cozy Lunch Poll",
    patternFile: "patterns/lunch-poll.tsx",
    spaceDid: "did:key:space:lunch-poll",
    wishMap: { "#profile": "profiles" },
  },
];

/** Returns a typed fallback scalar value for a column omitted during seeding. */
function defaultScalarForColumn(
  col: ColumnDescriptor,
  spaceDid: string,
  primaryKey: string,
): ScalarValue {
  if (col.defaultValue !== undefined) {
    return col.defaultValue;
  }
  if (col.nullable) {
    return null;
  }
  switch (col.kind) {
    case "bool":
      return false;
    case "i64":
      return 0n;
    case "f64":
      return 0;
    case "bytes":
      return new Uint8Array(0);
    case "cap":
      return makeEntityCapRef({ spaceDid, entityId: primaryKey });
    default:
      return "";
  }
}

/** Projects `candidate` onto `schema.columns`, filling any missing columns safely. */
function adaptSeedRecordToSchema(
  schema: RelationSchema,
  candidate: Readonly<Record<string, ScalarValue>>,
  spaceDid: string,
  primaryKey: string,
): Readonly<Record<string, ScalarValue>> {
  const out: Record<string, ScalarValue> = {};
  for (const col of schema.columns) {
    if (Object.hasOwn(candidate, col.name)) {
      out[col.name] = candidate[col.name];
    } else {
      out[col.name] = defaultScalarForColumn(col, spaceDid, primaryKey);
    }
  }
  return out;
}

/** Resolves the bundle-local `ConfClassId` carrying `atom`, or `undefined`. */
function findConfClassIdForAtom(
  bundle: PlanBundle,
  atom: string,
): ConfClassId | undefined {
  for (const spec of bundle.confClasses ?? []) {
    if (spec.atoms.includes(atom)) {
      return spec.id;
    }
  }
  return undefined;
}

/** Filters `candidateArgs` to parameter names declared on `manifest`. */
function bindDeclaredHandlerArgs(
  manifest: HandlerManifest,
  candidateArgs: Readonly<Record<string, ScalarValue>>,
): Readonly<Record<string, ScalarValue>> {
  const bound: Record<string, ScalarValue> = {};
  for (const param of manifest.params) {
    if (Object.hasOwn(candidateArgs, param.name)) {
      bound[param.name] = candidateArgs[param.name];
    }
  }
  return bound;
}

/**
 * Dispatches `handlerName` on `spaceId` when both the space and handler exist
 * in the mounted bundle, returning `undefined` only when the space or handler
 * is absent and letting handler execution failures propagate.
 */
function tryDispatchSeedHandler(
  host: SpaceHost,
  spaceId: string,
  handlerName: string,
  callerDid: string,
  candidateArgs: Readonly<Record<string, ScalarValue>>,
): ScalarValue | undefined {
  if (!host.hasSpace(spaceId)) {
    return undefined;
  }
  const runtime = host.getSpace(spaceId);
  const manifest = (runtime.bundle.handlers ?? []).find(
    (h) => h.name === handlerName,
  );
  if (manifest === undefined) {
    return undefined;
  }
  const res = host.dispatchHandler(spaceId, handlerName, {
    callerDid,
    args: bindDeclaredHandlerArgs(manifest, candidateArgs),
  });
  const ret = res.returnValue;
  if (
    ret === null ||
    typeof ret === "string" ||
    typeof ret === "number" ||
    typeof ret === "bigint" ||
    typeof ret === "boolean"
  ) {
    return ret;
  }
  return undefined;
}

/** Resolves the local untracked Topics snapshot path, or `undefined` if unset. */
export function resolveLocalTopicsSnapshotPath(): string | undefined {
  try {
    const envOverride = Deno.env.get("CF_TOPICS_SNAPSHOT_PATH");
    if (envOverride !== undefined && envOverride.trim().length > 0) {
      return envOverride.trim();
    }
    const home = Deno.env.get("HOME") ?? Deno.env.get("USERPROFILE");
    if (home === undefined || home.trim().length === 0) {
      return undefined;
    }
    return join(home.trim(), "cf-snapshots", "topics-board-snapshot.json");
  } catch {
    return undefined;
  }
}

/** Reads an optional string property from an untrusted JSON object. */
function readJsonStr(
  obj: Record<string, unknown>,
  key: string,
  fallback = "",
): string {
  const val = obj[key];
  return typeof val === "string" ? val : fallback;
}

/** Normalizes an untrusted author object from a snapshot JSON record. */
function parseSnapshotAuthor(
  rawAuthor: unknown,
  fallbackDid = ALICE_DEMO_DID,
): SnapshotAuthorInfo {
  if (!isObjectNotArray(rawAuthor)) {
    return {
      kind: "person",
      name: "Member",
      principalDid: fallbackDid,
    };
  }
  const kind = readJsonStr(rawAuthor, "kind", "person") || "person";
  const name = readJsonStr(rawAuthor, "name", "Member") || "Member";
  const did = readJsonStr(rawAuthor, "principalDid");
  return {
    kind,
    name,
    ...(did.length > 0 ? { principalDid: did } : {}),
  };
}

/** Parses and validates an untrusted JSON value into a `TopicsBoardSnapshot`. */
export function parseTopicsBoardSnapshot(raw: unknown): TopicsBoardSnapshot {
  if (!isObjectNotArray(raw) || !Array.isArray(raw.topics)) {
    throw new Error("Invalid TopicsBoardSnapshot: expected topics array");
  }
  let maxNumericId = typeof raw.maxNumericId === "number" &&
      Number.isFinite(raw.maxNumericId)
    ? Math.max(0, Math.floor(raw.maxNumericId))
    : 0;
  const topics: SnapshotTopicEntry[] = [];
  let idx = 0;

  for (const item of raw.topics) {
    if (!isObjectNotArray(item)) continue;
    idx++;
    const rawId = readJsonStr(item, "id");
    const numericId = typeof item.numericId === "number" &&
        Number.isFinite(item.numericId)
      ? Math.max(1, Math.floor(item.numericId))
      : rawId.startsWith("top/")
      ? Math.max(1, Math.floor(Number(rawId.slice(4)) || idx))
      : idx;
    if (numericId > maxNumericId) {
      maxNumericId = numericId;
    }
    const id = `top/${numericId}`;
    const address = readJsonStr(item, "address") ||
      readJsonStr(item, "entityId");
    const createdAt = readJsonStr(
      item,
      "createdAt",
      "2026-12-09T00:00:00.000Z",
    );
    const lastActivityAt = readJsonStr(item, "lastActivityAt", createdAt) ||
      createdAt;
    const author = parseSnapshotAuthor(
      item.author ?? item.createdBy,
      ALICE_DEMO_DID,
    );

    const links: SnapshotLinkEntry[] = [];
    if (Array.isArray(item.links)) {
      let lIdx = 0;
      for (const rl of item.links) {
        if (!isObjectNotArray(rl)) continue;
        lIdx++;
        const removedAt = readJsonStr(rl, "removedAt");
        links.push({
          id: readJsonStr(rl, "id") || `${id}:link:${lIdx}`,
          kind: readJsonStr(rl, "kind", "web") || "web",
          url: readJsonStr(rl, "url"),
          label: readJsonStr(rl, "label"),
          addedBy: parseSnapshotAuthor(
            rl.addedBy ?? rl.author,
            author.principalDid ?? ALICE_DEMO_DID,
          ),
          addedAt: readJsonStr(rl, "addedAt", createdAt) || createdAt,
          ...(removedAt.length > 0 ? { removedAt } : {}),
        });
      }
    }

    const comments: SnapshotCommentEntry[] = [];
    if (Array.isArray(item.comments)) {
      let cIdx = 0;
      for (const rc of item.comments) {
        if (!isObjectNotArray(rc)) continue;
        cIdx++;
        const editedAt = readJsonStr(rc, "editedAt");
        const removedAt = readJsonStr(rc, "removedAt");
        comments.push({
          id: readJsonStr(rc, "id") || `${id}:cmt:${cIdx}`,
          body: readJsonStr(rc, "body"),
          author: parseSnapshotAuthor(
            rc.author ?? rc.createdBy,
            author.principalDid ?? ALICE_DEMO_DID,
          ),
          createdAt: readJsonStr(rc, "createdAt", createdAt) || createdAt,
          ...(editedAt.length > 0 ? { editedAt } : {}),
          ...(removedAt.length > 0 ? { removedAt } : {}),
        });
      }
    }

    const mentions: string[] = [];
    if (Array.isArray(item.mentions)) {
      for (const m of item.mentions) {
        if (typeof m === "string" && m.trim().length > 0) {
          mentions.push(m.trim());
        }
      }
    }

    topics.push({
      id,
      numericId,
      ...(address.length > 0 ? { address } : {}),
      title: readJsonStr(item, "title", id) || id,
      body: readJsonStr(item, "body"),
      author,
      createdAt,
      lastActivityAt,
      links,
      comments,
      mentions,
      confidentiality: readJsonStr(item, "confidentiality", "public") ||
        "public",
      ...(typeof item.archived === "boolean"
        ? { archived: item.archived }
        : {}),
    });
  }

  return {
    spaceDid: readJsonStr(raw, "spaceDid", "did:key:space:topics"),
    boardPieceId: readJsonStr(raw, "boardPieceId", "of:fid1:topics-board"),
    capturedAt: readJsonStr(raw, "capturedAt", "2026-12-09T00:00:00.000Z"),
    topicCount: topics.length,
    maxNumericId,
    topics,
  };
}

/** Extracts decimal `top/<N>` target numbers mentioned in `text`. */
function extractMentionNumbers(text: string): readonly string[] {
  const out = new Set<string>();
  TOP_MENTION_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = TOP_MENTION_RE.exec(text)) !== null) {
    if (match[1] !== undefined && match[1].length > 0) {
      out.add(String(Number(match[1])));
    }
  }
  return [...out];
}

/** Slices up to `maxCodepoints` Unicode codepoints from `text`. */
function sliceCodepoints(text: string, maxCodepoints: number): string {
  return Array.from(text).slice(0, maxCodepoints).join("");
}

/** Resolves a deterministic principal DID from snapshot author metadata. */
function resolveSnapshotAuthorDid(
  author: SnapshotAuthorInfo,
  fallbackDid?: string,
): string {
  if (author.principalDid !== undefined && author.principalDid.length > 0) {
    return author.principalDid;
  }
  if (author.name.length > 0) {
    return `did:key:snapshot-author:${
      author.name.replace(/[^A-Za-z0-9_-]/g, "_") || "member"
    }`;
  }
  return fallbackDid ?? "did:key:snapshot-author:member";
}

/**
 * Seeds a parsed `TopicsBoardSnapshot` into a mounted `topics` `PlanBundleRuntime`
 * via `seedTuples()`, matching the exact relational schema of `patterns/topics.tsx`.
 */
export function importTopicsSnapshotIntoSpace(
  host: SpaceHost,
  topicsRuntime: PlanBundleRuntime,
  snapshot: TopicsBoardSnapshot,
): SnapshotImportSummary {
  const { bundle, spaceDid } = topicsRuntime;
  const schemaByName = new Map<string, RelationSchema>();
  for (const rel of bundle.relations) {
    schemaByName.set(rel.name, rel);
  }

  const topicsSchema = schemaByName.get("topics");
  if (topicsSchema === undefined) {
    throw new Error("Target space bundle does not declare a topics relation");
  }
  const linksSchema = schemaByName.get("topicLinks");
  const commentsSchema = schemaByName.get("topicComments");
  const crossrefsSchema = schemaByName.get("crossrefs");
  const namesSchema = schemaByName.get("names");
  const countersSchema = schemaByName.get("counters");
  const targetsSchema = schemaByName.get("topicTargets");
  const teamGateSchema = schemaByName.get("teamGate");
  const privateGateSchema = schemaByName.get("privateGate");

  const teamConfId = findConfClassIdForAtom(bundle, "team-eng") ??
    topicsSchema.sharedPartitionMaxExistenceConfId ??
    PUBLIC_CONF_ID;

  interface PreparedTopicItem {
    readonly entry: SnapshotTopicEntry;
    readonly entityId: string;
    readonly shortName: string;
    readonly displayId: string;
    readonly confId: ConfClassId;
    readonly isTeamOnly: boolean;
    readonly authorDid: string;
    readonly topicCap: ReturnType<typeof makeEntityCapRef>;
  }

  const preparedTopics: PreparedTopicItem[] = [];
  const topicByShortName = new Map<string, PreparedTopicItem>();
  let maxNumericId = snapshot.maxNumericId;

  for (const item of snapshot.topics) {
    if (item.numericId > maxNumericId) {
      maxNumericId = item.numericId;
    }
    const shortName = String(item.numericId);
    const displayId = `top/${shortName}`;
    const entityId = item.address !== undefined && item.address.length > 0
      ? normalizeEntityId(item.address)
      : mintEntityId(
        host.wasmEngine,
        spaceDid,
        `snapshot-topic:${shortName}`,
        item.numericId,
      );
    const isTeamOnly = item.confidentiality !== "public";
    const confId = isTeamOnly ? teamConfId : PUBLIC_CONF_ID;
    const authorDid = resolveSnapshotAuthorDid(item.author);
    const topicCap = makeEntityCapRef({
      spaceDid,
      entityId,
      right: "read",
      linkConfId: confId,
    });
    const prepared: PreparedTopicItem = {
      entry: item,
      entityId,
      shortName,
      displayId,
      confId,
      isTeamOnly,
      authorDid,
      topicCap,
    };
    preparedTopics.push(prepared);
    topicByShortName.set(shortName, prepared);
  }

  const entries: SeedTupleEntry[] = [];
  if (teamGateSchema !== undefined) {
    entries.push({
      relation: teamGateSchema.relationId,
      primaryKey: "init",
      actorDid: ALICE_DEMO_DID,
      confId: PUBLIC_CONF_ID,
      values: adaptSeedRecordToSchema(
        teamGateSchema,
        { gateKey: "init", mark: "" },
        spaceDid,
        "init",
      ),
    });
  }
  if (privateGateSchema !== undefined) {
    entries.push({
      relation: privateGateSchema.relationId,
      primaryKey: "init",
      actorDid: ALICE_DEMO_DID,
      confId: PUBLIC_CONF_ID,
      values: adaptSeedRecordToSchema(
        privateGateSchema,
        { gateKey: "init", mark: "" },
        spaceDid,
        "init",
      ),
    });
  }

  let importedLinks = 0;
  let importedComments = 0;
  let proseCrossrefs = 0;
  let explicitCrossrefs = 0;
  const seededTargets = new Set<string>();

  for (const t of preparedTopics) {
    const parsedActivityMs = Date.parse(t.entry.lastActivityAt);
    const baseMs = Number.isFinite(parsedActivityMs)
      ? Math.max(1, Math.floor(parsedActivityMs))
      : 1_765_000_000_000 + t.entry.numericId * 1_000;
    const lastActivitySeq = BigInt(baseMs) * 1000n + BigInt(t.entry.numericId);

    const activeLinks = t.entry.links.filter((l) => l.removedAt === undefined);
    const activeComments = t.entry.comments.filter(
      (c) => c.removedAt === undefined,
    );

    if (namesSchema !== undefined) {
      entries.push({
        relation: namesSchema.relationId,
        primaryKey: t.shortName,
        actorDid: t.authorDid,
        confId: PUBLIC_CONF_ID,
        values: adaptSeedRecordToSchema(
          namesSchema,
          {
            shortName: t.shortName,
            entityId: t.entityId,
            numericId: BigInt(t.entry.numericId),
          },
          spaceDid,
          t.shortName,
        ),
      });
    }

    if (targetsSchema !== undefined && !seededTargets.has(t.entityId)) {
      seededTargets.add(t.entityId);
      entries.push({
        relation: targetsSchema.relationId,
        primaryKey: t.entityId,
        actorDid: t.authorDid,
        confId: PUBLIC_CONF_ID,
        values: adaptSeedRecordToSchema(
          targetsSchema,
          {
            entityId: t.entityId,
            topicCap: makeEntityCapRef({
              spaceDid,
              entityId: t.entityId,
              right: "read",
            }),
          },
          spaceDid,
          t.entityId,
        ),
      });
    }

    entries.push({
      relation: topicsSchema.relationId,
      primaryKey: t.entityId,
      actorDid: t.authorDid,
      confId: t.confId,
      values: adaptSeedRecordToSchema(
        topicsSchema,
        {
          entityId: t.entityId,
          numericId: BigInt(t.entry.numericId),
          shortName: t.shortName,
          topicCap: t.topicCap,
          title: t.entry.title,
          body: t.entry.body,
          authorDid: t.authorDid,
          authorName: t.entry.author.name,
          authorKind: t.entry.author.kind,
          createdAt: t.entry.createdAt,
          lastActivityAt: t.entry.lastActivityAt,
          lastActivitySeq,
          titleUpdatedBy: "",
          titleUpdatedAt: "",
          bodyUpdatedBy: "",
          bodyUpdatedAt: "",
          commentCount: BigInt(activeComments.length),
          linkCount: BigInt(activeLinks.length),
          isTeamOnly: t.isTeamOnly,
          archived: Boolean(t.entry.archived),
        },
        spaceDid,
        t.entityId,
      ),
    });

    if (linksSchema !== undefined) {
      for (const link of t.entry.links) {
        importedLinks++;
        const linkAuthorDid = resolveSnapshotAuthorDid(
          link.addedBy,
          t.authorDid,
        );
        const isRemoved = link.removedAt !== undefined &&
          link.removedAt.length > 0;
        entries.push({
          relation: linksSchema.relationId,
          primaryKey: link.id,
          actorDid: linkAuthorDid,
          confId: t.confId,
          values: adaptSeedRecordToSchema(
            linksSchema,
            {
              linkId: link.id,
              topicEntityId: t.entityId,
              kind: link.kind,
              url: link.url,
              label: link.label,
              addedByDid: linkAuthorDid,
              addedByName: link.addedBy.name,
              addedAt: link.addedAt,
              removed: isRemoved,
            },
            spaceDid,
            link.id,
          ),
        });
      }
    }

    if (commentsSchema !== undefined) {
      let cIdx = 0;
      for (const cmt of t.entry.comments) {
        cIdx++;
        importedComments++;
        const cmtAuthorDid = resolveSnapshotAuthorDid(cmt.author, t.authorDid);
        const parsedCmtMs = Date.parse(cmt.createdAt);
        const createdMs = BigInt(
          Number.isFinite(parsedCmtMs)
            ? Math.max(1, Math.floor(parsedCmtMs))
            : baseMs + cIdx,
        );
        const isRemoved = cmt.removedAt !== undefined &&
          cmt.removedAt.length > 0;
        entries.push({
          relation: commentsSchema.relationId,
          primaryKey: cmt.id,
          actorDid: cmtAuthorDid,
          confId: t.confId,
          values: adaptSeedRecordToSchema(
            commentsSchema,
            {
              commentId: cmt.id,
              topicEntityId: t.entityId,
              body: cmt.body,
              authorDid: cmtAuthorDid,
              authorName: cmt.author.name,
              authorKind: cmt.author.kind,
              createdAt: cmt.createdAt,
              createdMs,
              editedAt: cmt.editedAt ?? "",
              removed: isRemoved,
            },
            spaceDid,
            cmt.id,
          ),
        });
      }
    }

    if (crossrefsSchema !== undefined) {
      const bodyProseNums = extractMentionNumbers(t.entry.body);
      const explicitNums = new Set<string>();
      for (const rawMention of t.entry.mentions) {
        const cleaned = rawMention.startsWith("@")
          ? rawMention.slice(1)
          : rawMention;
        const digits = cleaned.startsWith("top/") ? cleaned.slice(4) : cleaned;
        if (/^[1-9][0-9]*$/.test(digits)) {
          explicitNums.add(String(Number(digits)));
        }
      }

      const emitCrossref = (
        targetShortName: string,
        stmtIdPrefix: string,
        kindCategory: "prose" | "explicit",
        stmtKind: string,
        issuerDid: string,
        excerpt: string,
      ): void => {
        if (targetShortName === t.shortName) return;
        const target = topicByShortName.get(targetShortName);
        if (target === undefined) return;
        if (kindCategory === "prose") {
          proseCrossrefs++;
        } else {
          explicitCrossrefs++;
        }
        const stmtId = `${stmtIdPrefix}:${t.entityId}->${target.entityId}`;
        const confidentialityTag = t.isTeamOnly ? "team-eng" : "public";

        entries.push({
          relation: crossrefsSchema.relationId,
          primaryKey: stmtId,
          actorDid: issuerDid,
          confId: t.confId,
          values: adaptSeedRecordToSchema(
            crossrefsSchema,
            {
              stmtId,
              subjectCap: t.topicCap,
              targetCap: makeEntityCapRef({
                spaceDid,
                entityId: target.entityId,
                right: "read",
              }),
              sourceTopicId: t.displayId,
              sourceEntityId: t.entityId,
              sourceTitle: t.entry.title,
              targetTopicId: target.displayId,
              targetEntityId: target.entityId,
              issuerDid,
              stmtKind,
              confidentialityTag,
              excerpt,
              payload: excerpt,
            },
            spaceDid,
            stmtId,
          ),
        });
      };

      const bodyExcerpt = sliceCodepoints(t.entry.body, 120);
      for (const num of bodyProseNums) {
        emitCrossref(
          num,
          "prose:body",
          "prose",
          "prose-mention",
          t.authorDid,
          bodyExcerpt,
        );
      }
      for (const cmt of activeComments) {
        const cmtAuthorDid = resolveSnapshotAuthorDid(cmt.author, t.authorDid);
        const cleanCmtBody = cmt.body.trim();
        const cmtExcerpt = sliceCodepoints(cleanCmtBody, 120);
        for (const num of extractMentionNumbers(cleanCmtBody)) {
          emitCrossref(
            num,
            `prose:cmt:${cmt.id}`,
            "prose",
            "prose-mention",
            cmtAuthorDid,
            cmtExcerpt,
          );
        }
      }
      for (const num of explicitNums) {
        emitCrossref(
          num,
          "explicit",
          "explicit",
          "explicit-mention",
          t.authorDid,
          bodyExcerpt,
        );
      }
    }
  }

  if (countersSchema !== undefined) {
    if (maxNumericId > 0) {
      for (const key of ["topic_seq", "names_counter"]) {
        entries.push({
          relation: countersSchema.relationId,
          primaryKey: key,
          actorDid: ALICE_DEMO_DID,
          confId: PUBLIC_CONF_ID,
          values: adaptSeedRecordToSchema(
            countersSchema,
            {
              counterKey: key,
              nextValue: BigInt(maxNumericId),
            },
            spaceDid,
            key,
          ),
        });
      }
    }
    for (
      const [key, count] of [
        ["link_seq", importedLinks],
        ["comment_seq", importedComments],
      ] as const
    ) {
      entries.push({
        relation: countersSchema.relationId,
        primaryKey: key,
        actorDid: ALICE_DEMO_DID,
        confId: PUBLIC_CONF_ID,
        values: adaptSeedRecordToSchema(
          countersSchema,
          {
            counterKey: key,
            nextValue: BigInt(count),
          },
          spaceDid,
          key,
        ),
      });
    }
  }

  topicsRuntime.seedTuples(entries);
  return {
    importedTopics: preparedTopics.length,
    maxNumericId,
    importedLinks,
    importedComments,
    proseCrossrefs,
    explicitCrossrefs,
    totalCrossrefs: proseCrossrefs + explicitCrossrefs,
  };
}

/**
 * Loads `~/cf-snapshots/topics-board-snapshot.json` into `topicsRuntime` via
 * `importTopicsSnapshotIntoSpace()` when present, without logging any data.
 */
async function tryPreloadLocalTopicsSnapshot(
  host: SpaceHost,
  topicsRuntime: PlanBundleRuntime,
): Promise<boolean> {
  const snapshotPath = resolveLocalTopicsSnapshotPath();
  if (snapshotPath === undefined) {
    return false;
  }
  let rawText: string;
  try {
    rawText = await Deno.readTextFile(snapshotPath);
  } catch {
    return false;
  }

  let snapshot: TopicsBoardSnapshot;
  try {
    snapshot = parseTopicsBoardSnapshot(JSON.parse(rawText));
  } catch {
    return false;
  }
  if (snapshot.topics.length === 0) {
    return false;
  }
  importTopicsSnapshotIntoSpace(host, topicsRuntime, snapshot);
  return true;
}

/**
 * Seeds minimal starter records across empty mounted demo spaces (`headSeq() === 0`)
 * exclusively through `host.dispatchHandler()`, plus optional local JSON
 * snapshot import when `preloadLocalTopicsSnapshot` is enabled.
 */
export async function seedDefaultDemoSpaces(
  host: SpaceHost,
  options: DemoSeedOptions = {},
): Promise<void> {
  // 1. Seed `profiles` for Alice, Bob, and Charlie (leaving Visitor unprofiled).
  if (
    host.hasSpace("profiles") &&
    host.getSpace("profiles").tupleStore.headSeq() === 0
  ) {
    tryDispatchSeedHandler(host, "profiles", "createProfile", ALICE_DEMO_DID, {
      name: "Alice Chen",
      avatar: "🧭",
      bio: "Distributed runtime & security systems",
    });
    tryDispatchSeedHandler(
      host,
      "profiles",
      "addExternalLink",
      ALICE_DEMO_DID,
      {
        label: "Common Fabric Runtime Architecture",
        url: "https://commonfabric.org/runtime",
      },
    );
    tryDispatchSeedHandler(host, "profiles", "createProfile", BOB_DEMO_DID, {
      name: "Bob Rivera",
      avatar: "🛠️",
      bio: "Incremental view maintenance & compilers",
    });
    tryDispatchSeedHandler(
      host,
      "profiles",
      "createProfile",
      CHARLIE_DEMO_DID,
      {
        name: "Charlie Kim",
        avatar: "🌿",
        bio: "Design partner & external collaborator",
      },
    );
    tryDispatchSeedHandler(
      host,
      "profiles",
      "sendInboxOffer",
      ALICE_DEMO_DID,
      {
        toPrincipalDid: BOB_DEMO_DID,
        kind: "room-invite",
        title: "Core Security (TeamEng) Room Invite",
        resourceId: "fabrichat-eng-sec",
        roomId: "fabrichat-eng-sec",
      },
    );
  }

  // 2. Seed `topics` from local snapshot if requested, otherwise via handlers.
  if (
    host.hasSpace("topics") &&
    host.getSpace("topics").tupleStore.headSeq() === 0
  ) {
    const topicsRuntime = host.getSpace("topics");
    const shouldPreload = options.preloadLocalTopicsSnapshot === true ||
      options.preloadLocalSnapshot === true;
    const loadedSnapshot = shouldPreload
      ? await tryPreloadLocalTopicsSnapshot(host, topicsRuntime)
      : false;

    if (!loadedSnapshot) {
      tryDispatchSeedHandler(host, "topics", "submitTopic", ALICE_DEMO_DID, {
        title: "Ahead-of-Time PlanBundle Compilation & Safe-Rust SSA VM",
        body:
          "Patterns lower directly to relational GraphIr and verified TypedSSA bytecode with zero privileged host callbacks.",
        isTeamOnly: false,
      });
      tryDispatchSeedHandler(host, "topics", "submitTopic", BOB_DEMO_DID, {
        title: "Split CFC Confidentiality & Audited Skip Notes",
        body:
          "Internal engineering notes extending @top/1 with confidential cross-references under CFC §8.17.",
        isTeamOnly: true,
      });
      tryDispatchSeedHandler(host, "topics", "submitTopic", CHARLIE_DEMO_DID, {
        title: "Declarative UiNode Surface Hydration Feedback",
        body:
          "External review notes linking back to @top/1 from a public collaborator perspective.",
        isTeamOnly: false,
      });
      tryDispatchSeedHandler(host, "topics", "addLink", ALICE_DEMO_DID, {
        topicId: "top/1",
        kind: "doc",
        url: "https://commonfabric.org/specs/cfc",
        label: "CFC Specification §8.17",
      });
      tryDispatchSeedHandler(host, "topics", "addComment", BOB_DEMO_DID, {
        topicId: "top/1",
        body:
          "Verified all 118 TypedSSA functions pass the Safe-Rust PlanVerifier.",
      });
    }
  }

  // 3. Seed `lunch-poll` via compiled handlers.
  if (
    host.hasSpace("lunch-poll") &&
    host.getSpace("lunch-poll").tupleStore.headSeq() === 0
  ) {
    tryDispatchSeedHandler(host, "lunch-poll", "joinPoll", ALICE_DEMO_DID, {});
    tryDispatchSeedHandler(
      host,
      "lunch-poll",
      "claimHost",
      ALICE_DEMO_DID,
      {},
    );
    tryDispatchSeedHandler(host, "lunch-poll", "joinPoll", BOB_DEMO_DID, {});
    tryDispatchSeedHandler(
      host,
      "lunch-poll",
      "joinPoll",
      CHARLIE_DEMO_DID,
      {},
    );

    const ramenId = tryDispatchSeedHandler(
      host,
      "lunch-poll",
      "addOption",
      ALICE_DEMO_DID,
      { title: "Hinode Ramen Bar" },
    );
    const tacosId = tryDispatchSeedHandler(
      host,
      "lunch-poll",
      "addOption",
      ALICE_DEMO_DID,
      { title: "Sol Taqueria" },
    );
    const mezzeId = tryDispatchSeedHandler(
      host,
      "lunch-poll",
      "addOption",
      ALICE_DEMO_DID,
      { title: "Cedar Mezze Kitchen" },
    );

    if (typeof ramenId === "string" && ramenId.length > 0) {
      tryDispatchSeedHandler(host, "lunch-poll", "castVote", ALICE_DEMO_DID, {
        optionId: ramenId,
        voteType: "green",
      });
      tryDispatchSeedHandler(host, "lunch-poll", "castVote", BOB_DEMO_DID, {
        optionId: ramenId,
        voteType: "green",
      });
    }
    if (typeof tacosId === "string" && tacosId.length > 0) {
      tryDispatchSeedHandler(host, "lunch-poll", "castVote", CHARLIE_DEMO_DID, {
        optionId: tacosId,
        voteType: "green",
      });
    }
    if (typeof mezzeId === "string" && mezzeId.length > 0) {
      tryDispatchSeedHandler(host, "lunch-poll", "castVote", BOB_DEMO_DID, {
        optionId: mezzeId,
        voteType: "yellow",
      });
    }
  }

  // 4. Seed `fabrichat` via compiled handlers.
  if (
    host.hasSpace("fabrichat") &&
    host.getSpace("fabrichat").tupleStore.headSeq() === 0
  ) {
    tryDispatchSeedHandler(host, "fabrichat", "createRoom", ALICE_DEMO_DID, {
      roomId: "fabrichat-general",
      slug: "fabrichat-general",
      title: "General Architecture",
      joinable: true,
      requiresTeamOnly: false,
      ownersMayObliterate: true,
    });
    tryDispatchSeedHandler(host, "fabrichat", "addMember", ALICE_DEMO_DID, {
      roomId: "fabrichat-general",
      targetDid: BOB_DEMO_DID,
      accessLevel: "WRITE",
    });
    tryDispatchSeedHandler(host, "fabrichat", "addMember", ALICE_DEMO_DID, {
      roomId: "fabrichat-general",
      targetDid: CHARLIE_DEMO_DID,
      accessLevel: "WRITE",
    });

    const msg1 = tryDispatchSeedHandler(
      host,
      "fabrichat",
      "sendMessage",
      ALICE_DEMO_DID,
      {
        roomId: "fabrichat-general",
        body:
          "Welcome! Every message, reaction, and view in this room runs inside .wasm + DemandIvmEngine (see @top/1).",
      },
    );
    const msg2 = tryDispatchSeedHandler(
      host,
      "fabrichat",
      "sendMessage",
      BOB_DEMO_DID,
      {
        roomId: "fabrichat-general",
        body:
          "Cross-space #profile wish resolution and declarative UiNode rendering are live!",
        ...(typeof msg1 === "string" && msg1.length > 0
          ? { quotesMsgId: msg1 }
          : {}),
      },
    );
    if (typeof msg1 === "string" && msg1.length > 0) {
      tryDispatchSeedHandler(
        host,
        "fabrichat",
        "toggleReaction",
        BOB_DEMO_DID,
        {
          roomId: "fabrichat-general",
          messageId: msg1,
          emoji: "🚀",
        },
      );
      tryDispatchSeedHandler(
        host,
        "fabrichat",
        "toggleReaction",
        CHARLIE_DEMO_DID,
        {
          roomId: "fabrichat-general",
          messageId: msg1,
          emoji: "👍",
        },
      );
      tryDispatchSeedHandler(
        host,
        "fabrichat",
        "sendMessage",
        CHARLIE_DEMO_DID,
        {
          roomId: "fabrichat-general",
          body: "Opening a design-review thread on the PlanBundle pipeline.",
          threadRootId: msg1,
          threadTitle: "PlanBundle Pipeline Review",
          alsoToMain: false,
        },
      );
    }
    if (typeof msg2 === "string" && msg2.length > 0) {
      tryDispatchSeedHandler(
        host,
        "fabrichat",
        "toggleReaction",
        ALICE_DEMO_DID,
        {
          roomId: "fabrichat-general",
          messageId: msg2,
          emoji: "✨",
        },
      );
    }

    // Confidential TeamEng room visible only to Alice & Bob.
    tryDispatchSeedHandler(host, "fabrichat", "createRoom", ALICE_DEMO_DID, {
      roomId: "fabrichat-eng-sec",
      slug: "eng-security",
      title: "Core Security (TeamEng)",
      joinable: true,
      requiresTeamOnly: true,
      ownersMayObliterate: true,
    });
    tryDispatchSeedHandler(host, "fabrichat", "addMember", ALICE_DEMO_DID, {
      roomId: "fabrichat-eng-sec",
      targetDid: BOB_DEMO_DID,
      accessLevel: "WRITE",
    });
    tryDispatchSeedHandler(host, "fabrichat", "sendMessage", ALICE_DEMO_DID, {
      roomId: "fabrichat-eng-sec",
      body:
        "Confidential security review notes gated by Split CFC clearance (invisible to public collaborators).",
    });
  }
}
