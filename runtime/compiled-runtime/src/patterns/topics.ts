/**
 * Faithful `Topics` board and `Topic` detail pattern sources plus a compiled
 * relational workspace with opaque `of:fid1:...` entity primary keys, userland
 * Collection Naming (`TOPIC_NAMES_REL_ID` + WASM-verified transactional counter
 * tuple), unnumbered legacy topic support, WASM `@top/N` mention extraction,
 * kernel `authored-by` integrity atoms, and CFC §8.17 `StatementUniverseManager`
 * stand-off `CapabilityRef` backlinks.
 */

import { cfcAtom } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  type ActorContext,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import {
  DemandIvmEngine,
  type SkipAuditRecord,
  type StatementCommitInput,
  StatementUniverseManager,
} from "../ivm/mod.ts";
import { SqliteTupleStore } from "../store/mod.ts";
import type {
  CapabilityRef,
  CommitWaveInput,
  ConfClassId,
  IntegRecordId,
  PlanBundle,
  RelationId,
  RelationSchema,
  RowLabelHeader,
  RowMode,
  ScalarValue,
  StoredTuple,
  TypedSsaFunction,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import { createWorkCounters } from "../types.ts";
import {
  encodeBinaryTuple,
  isCapabilityRef,
  WasmCoreEngine,
} from "../vm/mod.ts";
import {
  authoredByAtom,
  hydratePersistedIntegTable,
  isOpaqueEntityId,
  makeEntityCapRef,
  mintEntityId,
  normalizeEntityId,
  readPrincipalClaimFromInteg,
  recordTupleIntegPrincipal,
} from "./entity-id.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  type CompiledProfileWorkspace,
} from "./profile-home.ts";

/** Editorial light theme copied from `patterns/apps/topics/topic.tsx`. */
export const TOPICS_THEME = {
  fontFamily: "'Iowan Old Style', 'Palatino', 'Georgia', serif",
  borderRadius: "0.5rem",
  density: "comfortable" as const,
  colorScheme: "light" as const,
  colors: {
    primary: "#31572c",
    primaryForeground: "#fdfcf8",
    background: "#fdfcf8",
    surface: "#f6f3ea",
    text: "#26241f",
    textMuted: "#7d7767",
    border: "#e4dfd1",
    accent: "#a4531f",
    accentForeground: "#fdfcf8",
  },
} as const;

/** Screen styling matching `TOPICS_SCREEN_STYLE` in `topic.tsx`. */
export const TOPICS_SCREEN_STYLE = {
  background: "var(--cf-theme-color-background)",
  color: "var(--cf-theme-color-text)",
} as const;

/** Current topic state schema version. */
export const TOPIC_STATE_VERSION = 1;

/** Relation ID for userland `NamesMap` (`shortName` `"42"` -> `CapabilityRef`). */
export const TOPIC_NAMES_REL_ID = 14;

/** Relation ID for the transactional userland naming counter (`names_counter`). */
export const TOPIC_COUNTER_REL_ID = 15;

const NAMES_COUNTER_KEY = "names_counter";

/** Author snapshot attached atomically to topic content. */
export interface TopicAuthor {
  readonly kind: "person" | "agent" | "legacy";
  readonly name: string;
  readonly principalDid: string;
  readonly avatar?: string;
}

/** Open rendering-hint kind for links attached to a topic. */
export type TopicLinkKind = "web" | "pr" | "topic" | "session" | string;

/** Hyperlink attached to a topic (`removedAt` marks retracted links). */
export interface TopicLink {
  readonly id: string;
  readonly kind: TopicLinkKind;
  readonly url: string;
  readonly label: string;
  readonly addedBy: TopicAuthor;
  readonly addedAt: string;
  readonly removedAt?: string;
}

/** Comment entry on a topic (`removedAt` marks retracted comments). */
export interface TopicComment {
  readonly id: string;
  readonly body: string;
  readonly author: TopicAuthor;
  readonly createdAt: string;
  readonly editedAt?: string;
  readonly removedAt?: string;
}

/** Backlink row displayed in a topic's `"Referenced by"` panel. */
export interface TopicCrossrefRecord {
  readonly statementId: string;
  readonly sourceTopicId: string;
  readonly sourceEntityId: string;
  readonly sourceTitle: string;
  readonly targetTopicId: string;
  readonly targetEntityId: string;
  readonly issuerDid: string;
  readonly kind: "prose-mention" | "explicit-mention" | "private-note";
  readonly confidentiality: "public" | "team-eng" | "private";
  readonly excerpt: string;
}

/** Compact summary returned by `surveyIndex()`. */
export interface TopicSummary {
  /** Display identifier (`"top/N"` when numbered, or `entityId` when unnumbered). */
  readonly id: string;

  /** Canonical opaque `of:fid1:...` piece entity ID. */
  readonly entityId: string;

  /** Optional userland `NamesMap` decimal short name (`"42"`). */
  readonly shortName?: string;

  /** Unforgeable `CapabilityRef` targeting `entityId` on the Topics space. */
  readonly cellCap: CapabilityRef;

  /** Trimmed single-line topic title. */
  readonly title: string;

  /** ISO-8601 latest activity timestamp. */
  readonly lastActivityAt: string;

  /** Active non-retracted comment count. */
  readonly commentCount: number;

  /** Active non-retracted link count. */
  readonly linkCount: number;

  /** Confidentiality tier (`"public"` or `"team-eng"`). */
  readonly confidentiality: "public" | "team-eng";
}

/** Full materialized topic document. */
export interface TopicRecord {
  /** Display identifier (`"top/N"` when numbered, or `entityId` when unnumbered). */
  readonly id: string;

  /** Canonical opaque `of:fid1:...` piece entity ID (`TOPIC_REL_ID` primaryKey). */
  readonly entityId: string;

  /** Optional userland `NamesMap` decimal short name (`"42"`). */
  readonly shortName?: string;

  /** Numeric short name (`42` when numbered, `0` when unnumbered). */
  readonly numericId: number;

  /** Unforgeable `CapabilityRef` targeting `entityId` on the Topics space. */
  readonly cellCap: CapabilityRef;

  /** Trimmed single-line topic title. */
  readonly title: string;

  /** Verbatim Markdown body. */
  readonly body: string;

  /** Topic creator attribution. */
  readonly author: TopicAuthor;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** ISO-8601 latest activity timestamp. */
  readonly lastActivityAt: string;

  /** Optional latest `setTitle` attribution. */
  readonly titleUpdatedBy?: TopicAuthor;

  /** Optional latest `setTitle` ISO-8601 timestamp. */
  readonly titleUpdatedAt?: string;

  /** Optional latest `setBody` attribution. */
  readonly bodyUpdatedBy?: TopicAuthor;

  /** Optional latest `setBody` ISO-8601 timestamp. */
  readonly bodyUpdatedAt?: string;

  /** Attached links (active + soft-retracted). */
  readonly links: readonly TopicLink[];

  /** Thread comments (active + edited + soft-retracted). */
  readonly comments: readonly TopicComment[];

  /** Active outbound mention identifiers (`"top/N"` or `of:fid1:...`). */
  readonly activeMentions: readonly string[];

  /** Confidentiality tier (`"public"` or `"team-eng"`). */
  readonly confidentiality: "public" | "team-eng";
}

/** Outcome of querying `"Referenced by"` backlinks under CFC §8.17. */
export type TopicReferencedByResult =
  | {
    readonly status: "ok";
    readonly items: readonly TopicCrossrefRecord[];
    readonly skipAuditRecord?: SkipAuditRecord;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
    readonly items: readonly [];
  };

/** Single topic entry inside a {@link TopicsBoardSnapshot}. */
export interface TopicsSnapshotItem {
  /** Board-scoped identifier (`"top/N"` or fallback ID). */
  readonly id: string;

  /** Numeric sequence value (`N` in `"top/N"`, or `0` when unnumbered). */
  readonly numericId: number;

  /** Optional piece address on the origin space (`"/of:fid1:..."`). */
  readonly address?: string;

  /** Trimmed single-line topic title. */
  readonly title: string;

  /** Verbatim living Markdown body. */
  readonly body: string;

  /** Attribution snapshot for topic creation. */
  readonly author: TopicAuthor;

  /** ISO-8601 creation timestamp. */
  readonly createdAt: string;

  /** ISO-8601 latest activity timestamp across edits, comments, and links. */
  readonly lastActivityAt: string;

  /** Optional attribution for the latest `setTitle` mutation. */
  readonly titleUpdatedBy?: TopicAuthor;

  /** Optional ISO-8601 timestamp for the latest `setTitle` mutation. */
  readonly titleUpdatedAt?: string;

  /** Optional attribution for the latest `setBody` mutation. */
  readonly bodyUpdatedBy?: TopicAuthor;

  /** Optional ISO-8601 timestamp for the latest `setBody` mutation. */
  readonly bodyUpdatedAt?: string;

  /** Attached hyperlinks (including soft-retracted entries with `.removedAt`). */
  readonly links: readonly TopicLink[];

  /** Thread comments (including edited and soft-retracted entries). */
  readonly comments: readonly TopicComment[];

  /** Explicit `mention` target topic IDs (`"top/N"` or `"of:fid1:..."`). */
  readonly mentions: readonly string[];

  /** Topic confidentiality tier (`"public"` default). */
  readonly confidentiality?: "public" | "team-eng";
}

/** Point-in-time snapshot of a `Topics` board and its `Topic` documents. */
export interface TopicsBoardSnapshot {
  /** Space DID of the captured board. */
  readonly spaceDid: string;

  /** Root board piece address. */
  readonly boardPieceId: string;

  /** ISO-8601 capture timestamp. */
  readonly capturedAt: string;

  /** Number of topics stored in `.topics`. */
  readonly topicCount: number;

  /** Maximum allocated numeric `top/N` identifier on the board (`0` if empty). */
  readonly maxNumericId: number;

  /** Materialized topic items sorted in deterministic order. */
  readonly topics: readonly TopicsSnapshotItem[];
}

/** Empirical counts and wall-clock timings returned by `importSnapshot()`. */
export interface TopicsSnapshotImportStats {
  /** Number of topics imported. */
  readonly importedTopics: number;

  /** Highest numeric `top/N` counter after import. */
  readonly maxNumericId: number;

  /** Next `top/N` sequence number that `submitTopic` or `addTopic` allocates. */
  readonly nextSeqNumber: number;

  /** Total comments imported (active + retracted). */
  readonly importedComments: number;

  /** Active non-retracted comments imported. */
  readonly activeComments: number;

  /** Soft-retracted comments preserved with `.removedAt`. */
  readonly retractedComments: number;

  /** Total hyperlinks imported (active + retracted). */
  readonly importedLinks: number;

  /** Active non-retracted hyperlinks imported. */
  readonly activeLinks: number;

  /** Soft-retracted hyperlinks preserved with `.removedAt`. */
  readonly retractedLinks: number;

  /** Explicit `mention` crossref statements indexed. */
  readonly explicitCrossrefs: number;

  /** Distinct WASM-extracted prose `top/N` crossref statements indexed. */
  readonly proseCrossrefs: number;

  /** Total stand-off crossref statements committed in `StatementUniverseManager`. */
  readonly totalCrossrefs: number;

  /** Total UTF-8 Markdown bytes across imported topic bodies and comments. */
  readonly totalMarkdownBytes: number;

  /** End-to-end wall-clock import duration in milliseconds. */
  readonly elapsedMs: number;

  /** Average import time per topic in microseconds. */
  readonly perTopicUs: number;

  /** Work counters accumulated across the batched WAL commit. */
  readonly counters: WorkCounters;
}

/** Verbatim Common Fabric TSX source for `patterns/apps/topics/main.tsx`. */
export const TOPICS_PATTERN_SOURCE = `
import {
  action,
  computed,
  Default,
  equals,
  handler,
  lift,
  NAME,
  pattern,
  PerSession,
  SELF,
  Stream,
  UI,
  wish,
  Writable,
} from "commonfabric";

export const TOPICS_BOARD_SURFACE = "TopicsBoard";
export const TOPICS_ADD_ACTION = "AddTopic";
export const SEQUENCE_NAMING = "top/";

export interface TopicCounter {
  counterKey: string;
  seqValue: bigint;
}

export interface TopicNameEntry {
  shortName: string;
  entityId: string;
}

export interface TopicItem {
  entityId: string;
  shortName: string;
  title: string;
  body: string;
  authorName: string;
  lastActivityAt: number;
  confidentiality: string;
}

export interface TopicCrossrefItem {
  id: string;
  sourceId: string;
  targetId: string;
  issuerDid: string;
}

export interface TopicsInput {
  counters: Writable<Record<string, TopicCounter> | Default<Record<string, TopicCounter>, {}>>;
  names: Writable<Record<string, TopicNameEntry> | Default<Record<string, TopicNameEntry>, {}>>;
  topics: Writable<TopicItem[] | Default<TopicItem[], []>>;
  crossrefs: Statement<TopicCrossrefItem[] | Default<TopicCrossrefItem[], []>>;
  draftTitle: PerSession<string | Default<string, "">>;
  draftBody: PerSession<string | Default<string, "">>;
}

export interface TopicsOutput {
  topics: TopicItem[];
  index: { id: string; title: string }[];
  crossrefTable: TopicCrossrefItem[];
}

const addTopic = action<
  { entityId: string; title: string; body: string; agentName: string },
  void
>((event) => {
  const cleanTitle = event.title.trim();
  const ts = Date.now();
  if (cleanTitle.length > 0) {
    const seq = nextSeq("names_counter");
    topics.push({
      id: event.entityId,
      entityId: event.entityId,
      shortName: seq,
      title: cleanTitle,
      body: event.body,
      authorName: event.agentName,
      lastActivityAt: ts,
      confidentiality: "public",
    });
  }
});

const submitTopic = handler<
  { entityId: string; title: string; body: string; authorName: string },
  { topics: Writable<TopicItem[]> }
>((event, state) => {
  const cleanTitle = event.title.trim();
  const ts = Date.now();
  if (cleanTitle.length > 0) {
    const seq = nextSeq("names_counter");
    state.topics.push({
      id: event.entityId,
      entityId: event.entityId,
      shortName: seq,
      title: cleanTitle,
      body: event.body,
      authorName: event.authorName,
      lastActivityAt: ts,
      confidentiality: "public",
    });
  }
});

export default pattern<TopicsInput, TopicsOutput>(({
  counters,
  names,
  topics,
  crossrefs,
  draftTitle,
  draftBody,
}) => {
  const profileWish = wish({ query: "#profile" });
  const visibleRows = computed(() =>
    topics
      .get()
      .filter((t) => t.title.length > 0)
      .sort((a, b) => b.lastActivityAt - a.lastActivityAt)
      .slice(0, 50)
  );
  const index = computed(() =>
    topics.get().map((t) => ({ id: t.entityId, title: t.title })).slice(0, 217)
  );
  const crossrefView = computed(() =>
    crossrefTable(topics, crossrefs, { rowMode: "cleared" })
  );

  return {
    [NAME]: "Topics",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={TOPICS_BOARD_SURFACE}
          data-ui-action={TOPICS_ADD_ACTION}
        >
          <span>Acting as</span>
          <cf-profile-badge $profile={profileWish.result} />
          <cf-input $value={draftTitle} />
          <cf-textarea $value={draftBody} />
          <cf-button onClick={submitTopic({ entityId: "of:fid1:draft", title: draftTitle, body: draftBody, authorName: "Viewer" })}>
            New topic
          </cf-button>
          <div>
            {visibleRows.map((row) => (
              <cf-card>
                <span>{row.shortName}</span>
                <span>{row.title}</span>
              </cf-card>
            ))}
          </div>
        </cf-screen>
      </cf-theme>
    ),
    topics,
    index,
    crossrefTable: crossrefView,
  };
});
`;

/** Verbatim Common Fabric TSX source for `patterns/apps/topics/topic.tsx`. */
export const TOPIC_DETAIL_PATTERN_SOURCE = `
import {
  action,
  computed,
  Default,
  handler,
  NAME,
  pattern,
  PerSession,
  UI,
  wish,
  Writable,
} from "commonfabric";

export const TOPIC_DETAIL_SURFACE = "TopicDetail";
export const TOPIC_COMMENT_ACTION = "AddComment";

export interface TopicCommentItem {
  id: string;
  topicId: string;
  body: string;
  authorName: string;
  createdAt: number;
  editedAt: number;
  removedAt: number;
}

export interface TopicLinkItem {
  id: string;
  topicId: string;
  kind: string;
  url: string;
  label: string;
  removedAt: number;
}

export interface TopicDetailInput {
  id: Writable<string>;
  title: Writable<string>;
  body: Writable<string>;
  comments: Writable<TopicCommentItem[] | Default<TopicCommentItem[], []>>;
  links: Writable<TopicLinkItem[] | Default<TopicLinkItem[], []>>;
  crossrefs: Statement<
    { id: string; sourceId: string; targetId: string; issuerDid: string }[]
  >;
  draftComment: PerSession<string | Default<string, "">>;
}

export interface TopicDetailOutput {
  id: string;
  title: string;
  body: string;
  comments: TopicCommentItem[];
  links: TopicLinkItem[];
}

const setTitle = handler<{ title: string }, { title: Writable<string> }>(
  (event, state) => {
    const clean = event.title.trim();
    if (clean.length > 0) {
      state.title.set(clean);
    }
  },
);

const setBody = handler<{ body: string }, { body: Writable<string> }>(
  (event, state) => {
    state.body.set(event.body);
  },
);

const addComment = handler<
  { id: string; topicId: string; body: string; authorName: string },
  { comments: Writable<TopicCommentItem[]> }
>((event, state) => {
  const clean = event.body.trim();
  const ts = Date.now();
  if (clean.length > 0) {
    state.comments.push({
      id: event.id,
      topicId: event.topicId,
      body: clean,
      authorName: event.authorName,
      createdAt: ts,
      editedAt: 0,
      removedAt: 0,
    });
  }
});

export default pattern<TopicDetailInput, TopicDetailOutput>(({
  id,
  title,
  body,
  comments,
  links,
  crossrefs,
  draftComment,
}) => {
  const profileWish = wish({ query: "#profile" });
  const activeComments = computed(() =>
    comments.get().filter((c) => c.removedAt === 0).slice(0, 100)
  );
  const referencedBy = computed(() =>
    crossrefTable(id, crossrefs, { rowMode: "cleared" })
  );

  return {
    [NAME]: computed(() => \`\${id.get()} · \${title.get()}\`),
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={TOPIC_DETAIL_SURFACE}
          data-ui-action={TOPIC_COMMENT_ACTION}
        >
          <cf-profile-badge $profile={profileWish.result} />
          <cf-input $value={title} />
          <cf-textarea $value={body} />
          <cf-textarea $value={draftComment} />
          <cf-button onClick={addComment({ id: "c1", topicId: id, body: draftComment, authorName: "Viewer" })}>
            Comment
          </cf-button>
          <section aria-label="Referenced by">
            {referencedBy.map((ref) => (
              <cf-card>
                <span>{ref.sourceId}</span>
              </cf-card>
            ))}
          </section>
          <section>
            {activeComments.map((c) => (
              <cf-card>
                <span>{c.body}</span>
              </cf-card>
            ))}
          </section>
        </cf-screen>
      </cf-theme>
    ),
    id,
    title,
    body,
    comments,
    links,
  };
});
`;

const TOPIC_REL_ID = 10;
const LINK_REL_ID = 11;
const COMMENT_REL_ID = 12;
const CROSSREF_REL_ID = 13;
const TOPICS_UNIVERSE_ID = "universe:topics";

const TOPIC_SCHEMA: RelationSchema = {
  relationId: TOPIC_REL_ID,
  descriptorId: 1,
  name: "topics",
  tableKind: "relation",
  primaryKeyFieldUids: [100],
  columns: [
    {
      slotId: 0,
      fieldUid: 100,
      name: "entityId",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 1,
      fieldUid: 101,
      name: "numericId",
      kind: "i64",
      nullable: false,
    },
    { slotId: 2, fieldUid: 102, name: "title", kind: "utf8", nullable: false },
    { slotId: 3, fieldUid: 103, name: "body", kind: "utf8", nullable: false },
    {
      slotId: 4,
      fieldUid: 104,
      name: "authorKind",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 105,
      name: "authorName",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 6,
      fieldUid: 106,
      name: "authorDid",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 7,
      fieldUid: 107,
      name: "createdAt",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 8,
      fieldUid: 108,
      name: "lastActivityAt",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 9,
      fieldUid: 109,
      name: "confidentiality",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 10,
      fieldUid: 110,
      name: "metaJson",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const TOPIC_NAMES_SCHEMA: RelationSchema = {
  relationId: TOPIC_NAMES_REL_ID,
  descriptorId: 1,
  name: "names",
  tableKind: "relation",
  primaryKeyFieldUids: [150],
  columns: [
    {
      slotId: 0,
      fieldUid: 150,
      name: "shortName",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 1,
      fieldUid: 151,
      name: "memberCap",
      kind: "cap",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const TOPIC_COUNTER_SCHEMA: RelationSchema = {
  relationId: TOPIC_COUNTER_REL_ID,
  descriptorId: 1,
  name: "counters",
  tableKind: "relation",
  primaryKeyFieldUids: [160],
  columns: [
    {
      slotId: 0,
      fieldUid: 160,
      name: "counterKey",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 1,
      fieldUid: 161,
      name: "seqValue",
      kind: "i64",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const TOPIC_LINK_SCHEMA: RelationSchema = {
  relationId: LINK_REL_ID,
  descriptorId: 1,
  name: "topicLinks",
  tableKind: "relation",
  primaryKeyFieldUids: [120],
  columns: [
    { slotId: 0, fieldUid: 120, name: "id", kind: "utf8", nullable: false },
    {
      slotId: 1,
      fieldUid: 121,
      name: "topicEntityId",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 122, name: "kind", kind: "utf8", nullable: false },
    { slotId: 3, fieldUid: 123, name: "url", kind: "utf8", nullable: false },
    { slotId: 4, fieldUid: 124, name: "label", kind: "utf8", nullable: false },
    {
      slotId: 5,
      fieldUid: 125,
      name: "authorJson",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 6,
      fieldUid: 126,
      name: "addedAt",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 7,
      fieldUid: 127,
      name: "removedAt",
      kind: "utf8",
      nullable: true,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const TOPIC_COMMENT_SCHEMA: RelationSchema = {
  relationId: COMMENT_REL_ID,
  descriptorId: 1,
  name: "topicComments",
  tableKind: "relation",
  primaryKeyFieldUids: [130],
  columns: [
    { slotId: 0, fieldUid: 130, name: "id", kind: "utf8", nullable: false },
    {
      slotId: 1,
      fieldUid: 131,
      name: "topicEntityId",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 132, name: "body", kind: "utf8", nullable: false },
    {
      slotId: 3,
      fieldUid: 133,
      name: "authorJson",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 4,
      fieldUid: 134,
      name: "createdAt",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 135,
      name: "editedAt",
      kind: "utf8",
      nullable: true,
    },
    {
      slotId: 6,
      fieldUid: 136,
      name: "removedAt",
      kind: "utf8",
      nullable: true,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const TEAM_ENG_CONCEPT = "https://commonfabric.org/team/TeamEng";
const UTF8_ENCODER = new TextEncoder();

/**
 * Pure WASM NFA kernel extracting `@top/N` or `top/N` mentions without side
 * effects.
 */
const MENTION_EXTRACT_FN: TypedSsaFunction = {
  name: "topics_extract_mention",
  role: "kernel",
  paramTypes: ["utf8"],
  returnType: "utf8",
  registerCount: 2,
  maxFuel: 10_000,
  declaredReadRelations: [],
  declaredWriteRelations: [],
  instructions: [
    { op: "load_arg", dst: 0, argIndex: 0, expectedType: "utf8" },
    {
      op: "regex_extract",
      dst: 1,
      src: 0,
      pattern: "@?top/[0-9]+",
    },
    { op: "ret", src: 1 },
  ],
};

/**
 * WASM-verified transactional counter SSA handler incrementing the userland
 * `names_counter` tuple (`read_tuple` -> `tuple_get` -> `add_i64(1)` ->
 * `write_tuple`) inside the topic creation commit wave.
 */
const NEXT_TOPIC_SEQ_SSA: TypedSsaFunction = {
  name: "topics_next_collection_name_seq",
  role: "handler",
  paramTypes: [],
  returnType: "i64",
  registerCount: 5,
  maxFuel: 10_000,
  declaredReadRelations: [TOPIC_COUNTER_REL_ID],
  declaredWriteRelations: [TOPIC_COUNTER_REL_ID],
  instructions: [
    { op: "const_utf8", dst: 0, value: NAMES_COUNTER_KEY },
    {
      op: "read_tuple",
      dst: 1,
      relationId: TOPIC_COUNTER_REL_ID,
      keyReg: 0,
    },
    {
      op: "tuple_get",
      dst: 2,
      tupleReg: 1,
      slotId: 1,
      expectedType: "i64",
    },
    { op: "const_i64", dst: 3, value: 1n },
    { op: "add_i64", dst: 4, lhs: 2, rhs: 3 },
    {
      op: "write_tuple",
      relationId: TOPIC_COUNTER_REL_ID,
      keyReg: 0,
      slotValues: [
        { slotId: 0, reg: 0 },
        { slotId: 1, reg: 4 },
      ],
      targetMaxConfId: PUBLIC_CONF_ID,
    },
    { op: "ret", src: 4 },
  ],
};

function topicCapRef(
  spaceDid: string,
  entityId: string,
  linkConfId: ConfClassId = PUBLIC_CONF_ID,
  linkIntegId: IntegRecordId = EMPTY_INTEG_ID,
): CapabilityRef {
  return makeEntityCapRef({
    spaceDid,
    entityId,
    right: "read",
    linkConfId,
    linkIntegId,
  });
}

function validateTopicUrl(rawUrl: string): string {
  const clean = rawUrl.trim();
  if (!clean.startsWith("https://") && !clean.startsWith("http://")) {
    throw new Error(`TopicLink url must use http(s)://, got "${clean}"`);
  }
  return clean;
}

function slotStr(tuple: StoredTuple, idx: number): string {
  const v = tuple.values[idx];
  return typeof v === "string" ? v : "";
}

function slotOptStr(tuple: StoredTuple, idx: number): string | undefined {
  const v = tuple.values[idx];
  return typeof v === "string" && v.length > 0 ? v : undefined;
}

function slotNum(tuple: StoredTuple, idx: number): number {
  const v = tuple.values[idx];
  if (typeof v === "bigint") return Number(v);
  return typeof v === "number" ? v : 0;
}

function slotCap(tuple: StoredTuple, idx: number): CapabilityRef | undefined {
  const v = tuple.values[idx];
  return isCapabilityRef(v) ? v : undefined;
}

function toAuthorKind(val: string): TopicAuthor["kind"] {
  if (val === "person" || val === "agent" || val === "legacy") return val;
  return "legacy";
}

function toConfidentiality(val: string): "public" | "team-eng" {
  return val === "team-eng" ? "team-eng" : "public";
}

function parseTopicAuthor(raw: string): TopicAuthor {
  const parsed: unknown = JSON.parse(raw);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return { kind: "legacy", name: "Unknown", principalDid: "" };
  }
  const fields = new Map<string, unknown>(Object.entries(parsed));
  const kindVal = fields.get("kind");
  const nameVal = fields.get("name");
  const didVal = fields.get("principalDid");
  const avatarVal = fields.get("avatar");
  const kind = typeof kindVal === "string" ? toAuthorKind(kindVal) : "legacy";
  const name = typeof nameVal === "string" ? nameVal : "Unknown";
  const principalDid = typeof didVal === "string" ? didVal : "";
  const avatar = typeof avatarVal === "string" ? avatarVal : undefined;
  return {
    kind,
    name,
    principalDid,
    ...(avatar !== undefined ? { avatar } : {}),
  };
}

function parseCrossrefRecord(raw: string): TopicCrossrefRecord | undefined {
  const parsed: unknown = JSON.parse(raw);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return undefined;
  }
  const fields = new Map<string, unknown>(Object.entries(parsed));
  const statementId = fields.get("statementId");
  const sourceTopicId = fields.get("sourceTopicId");
  const sourceEntityId = fields.get("sourceEntityId");
  const sourceTitle = fields.get("sourceTitle");
  const targetTopicId = fields.get("targetTopicId");
  const targetEntityId = fields.get("targetEntityId");
  const issuerDid = fields.get("issuerDid");
  const excerpt = fields.get("excerpt");
  const kindVal = fields.get("kind");
  const confVal = fields.get("confidentiality");
  if (
    typeof statementId !== "string" ||
    typeof sourceTopicId !== "string" ||
    typeof sourceTitle !== "string" ||
    typeof targetTopicId !== "string" ||
    typeof issuerDid !== "string" ||
    typeof excerpt !== "string"
  ) {
    return undefined;
  }
  const kind = kindVal === "explicit-mention" || kindVal === "private-note"
    ? kindVal
    : "prose-mention";
  const confidentiality = confVal === "private" || confVal === "team-eng"
    ? confVal
    : "public";
  return {
    statementId,
    sourceTopicId,
    sourceEntityId: typeof sourceEntityId === "string"
      ? sourceEntityId
      : sourceTopicId,
    sourceTitle,
    targetTopicId,
    targetEntityId: typeof targetEntityId === "string"
      ? targetEntityId
      : targetTopicId,
    issuerDid,
    kind,
    confidentiality,
    excerpt,
  };
}

function makeTopicActorContext(
  principal: string,
  nowSec: number,
): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function buildTopicEncodedTuple(input: {
  readonly relationId: RelationId;
  readonly primaryKey: string;
  readonly values: readonly ScalarValue[];
  readonly seq: number;
  readonly confId: ConfClassId;
  readonly integId: IntegRecordId;
  readonly header: RowLabelHeader;
  readonly writerPlanHash: string;
  readonly issuerDid?: string;
}): StoredTuple {
  const tuple: StoredTuple = {
    relationId: input.relationId,
    descriptorId: 1,
    primaryKey: input.primaryKey,
    createdSeq: input.seq,
    opIdx: 0,
    updatedSeq: input.seq,
    header: input.header,
    slots: input.values.map((_v, slotId) => ({
      slotId,
      confId: input.confId,
      integId: input.integId,
      lastSlotWriteSeq: input.seq,
    })),
    values: input.values,
    encodedBytes: new Uint8Array(0),
    writerPlanHash: input.writerPlanHash,
    ...(input.issuerDid !== undefined ? { issuerDid: input.issuerDid } : {}),
  };
  return {
    ...tuple,
    encodedBytes: encodeBinaryTuple(tuple),
  };
}

function extractAllTopMentionsWithWasm(
  wasmEngine: WasmCoreEngine,
  text: string,
): string[] {
  if (!text.includes("top/")) {
    return [];
  }
  const found = new Set<string>();
  let remaining = text;
  while (remaining.length > 0) {
    const topPos = remaining.indexOf("top/");
    if (topPos < 0) break;
    const prevChar = topPos > 0 ? remaining[topPos - 1] ?? "" : "";
    const hasAtPrefix = prevChar === "@";
    const beforeToken = hasAtPrefix
      ? (topPos > 1 ? remaining[topPos - 2] ?? "" : "")
      : prevChar;
    if (/[A-Za-z0-9_]/.test(beforeToken)) {
      remaining = remaining.slice(topPos + 4);
      continue;
    }
    const tokenStart = hasAtPrefix ? topPos - 1 : topPos;
    const candidate = remaining.slice(tokenStart, topPos + 24);
    const res = wasmEngine.executeFunction({
      func: MENTION_EXTRACT_FN,
      eventId: "ev-extract",
      commitSeq: 1,
      args: [{
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        value: candidate,
      }],
    });
    const matchVal = res.ok ? res.returnValue?.value : "";
    if (
      typeof matchVal !== "string" ||
      matchVal.length === 0 ||
      !candidate.startsWith(matchVal)
    ) {
      remaining = remaining.slice(topPos + 4);
      continue;
    }
    const cleanId = matchVal.startsWith("@") ? matchVal.slice(1) : matchVal;
    found.add(cleanId);
    remaining = remaining.slice(tokenStart + matchVal.length);
  }
  return [...found];
}

function normalizeSnapshotUrl(rawUrl: string): string {
  const clean = rawUrl.trim();
  if (clean.length === 0) {
    return "https://invalid.commonfabric.local/";
  }
  return clean;
}

function isoFromUnknown(raw: unknown, fallbackIso: string): string {
  if (typeof raw === "string" && raw.trim().length > 0) {
    return raw.trim();
  }
  if (typeof raw === "number" && Number.isFinite(raw) && raw > 0) {
    return new Date(raw).toISOString();
  }
  return fallbackIso;
}

function parseSnapshotAuthor(
  raw: unknown,
  fallbackDid = "did:key:z6MkTopicsLegacyAuthor",
): TopicAuthor {
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    const agentSuffix = " (agent)";
    const personSuffix = " (person)";
    if (trimmed.endsWith(agentSuffix)) {
      const name = trimmed.slice(0, -agentSuffix.length).trim() || "Agent";
      return {
        kind: "agent",
        name,
        principalDid: `${fallbackDid}:${encodeURIComponent(name)}`,
      };
    }
    if (trimmed.endsWith(personSuffix)) {
      const name = trimmed.slice(0, -personSuffix.length).trim() || "Person";
      return {
        kind: "person",
        name,
        principalDid: `${fallbackDid}:${encodeURIComponent(name)}`,
      };
    }
    const name = trimmed || "Unknown";
    return {
      kind: "legacy",
      name,
      principalDid: `${fallbackDid}:${encodeURIComponent(name)}`,
    };
  }
  if (!isObjectNotArray(raw)) {
    return { kind: "legacy", name: "Unknown", principalDid: fallbackDid };
  }
  const kind = typeof raw.kind === "string" ? toAuthorKind(raw.kind) : "legacy";
  const name = typeof raw.name === "string" && raw.name.trim().length > 0
    ? raw.name.trim()
    : "Unknown";
  const principalDid =
    typeof raw.principalDid === "string" && raw.principalDid.trim().length > 0
      ? raw.principalDid.trim()
      : `${fallbackDid}:${encodeURIComponent(name)}`;
  const avatar = typeof raw.avatar === "string" && raw.avatar.trim().length > 0
    ? raw.avatar.trim()
    : undefined;
  return {
    kind,
    name,
    principalDid,
    ...(avatar !== undefined ? { avatar } : {}),
  };
}

/**
 * Validates and normalizes an untyped JSON payload into a
 * {@link TopicsBoardSnapshot}. Accepts either a normalized snapshot object or
 * a raw `topics show --offline --json` array produced by `dump-topics.sh`.
 *
 * @throws Error when `raw` is neither a snapshot object nor a topic array.
 */
export function parseTopicsBoardSnapshot(raw: unknown): TopicsBoardSnapshot {
  let spaceDid = "did:key:space:topics";
  let boardPieceId = "of:fid1:topics-board";
  let capturedAt = "1970-01-01T00:00:00.000Z";
  let rawItems: readonly unknown[];

  if (Array.isArray(raw)) {
    rawItems = raw;
  } else if (isObjectNotArray(raw) && Array.isArray(raw.topics)) {
    rawItems = raw.topics;
    if (typeof raw.spaceDid === "string" && raw.spaceDid.trim().length > 0) {
      spaceDid = raw.spaceDid.trim();
    }
    if (
      typeof raw.boardPieceId === "string" &&
      raw.boardPieceId.trim().length > 0
    ) {
      boardPieceId = raw.boardPieceId.trim();
    }
    if (
      typeof raw.capturedAt === "string" &&
      raw.capturedAt.trim().length > 0
    ) {
      capturedAt = raw.capturedAt.trim();
    }
  } else {
    throw new Error(
      "Invalid TopicsBoardSnapshot: expected an object with a topics array or a raw topic array",
    );
  }

  const addrToTopicId = new Map<string, string>();
  for (let i = 0; i < rawItems.length; i++) {
    const item = rawItems[i];
    if (!isObjectNotArray(item)) continue;
    const numCandidate = typeof item.numericId === "number"
      ? item.numericId
      : typeof item.number === "string" && /^[0-9]+$/.test(item.number)
      ? Number(item.number)
      : typeof item.number === "number"
      ? item.number
      : 0;
    const rawAddr =
      typeof item.address === "string" && item.address.trim().length > 0
        ? normalizeEntityId(item.address)
        : undefined;
    const id = typeof item.id === "string" && item.id.trim().length > 0
      ? item.id.trim()
      : numCandidate > 0
      ? `top/${Math.floor(numCandidate)}`
      : (rawAddr ?? `of:fid1:unnumbered-${i + 1}`);
    if (rawAddr !== undefined) {
      addrToTopicId.set(rawAddr, id);
      addrToTopicId.set(`/${rawAddr}`, id);
    }
  }

  let maxNumericId = 0;
  const topics: TopicsSnapshotItem[] = [];

  for (let i = 0; i < rawItems.length; i++) {
    const item = rawItems[i];
    if (!isObjectNotArray(item)) {
      throw new Error(`Invalid topic entry at index ${i}: expected an object`);
    }
    let numericId = 0;
    if (
      typeof item.numericId === "number" &&
      Number.isFinite(item.numericId) &&
      item.numericId > 0
    ) {
      numericId = Math.floor(item.numericId);
    } else if (
      typeof item.number === "string" && /^[0-9]+$/.test(item.number)
    ) {
      numericId = Number(item.number);
    } else if (
      typeof item.number === "number" &&
      Number.isFinite(item.number) &&
      item.number > 0
    ) {
      numericId = Math.floor(item.number);
    } else if (typeof item.id === "string" && /^top\/[0-9]+$/.test(item.id)) {
      numericId = Number(item.id.slice(4));
    }
    if (numericId > maxNumericId) {
      maxNumericId = numericId;
    }

    const address =
      typeof item.address === "string" && item.address.trim().length > 0
        ? item.address.trim()
        : undefined;
    const id = typeof item.id === "string" && item.id.trim().length > 0
      ? item.id.trim()
      : numericId > 0
      ? `top/${numericId}`
      : (address !== undefined
        ? normalizeEntityId(address)
        : `of:fid1:unnumbered-${i + 1}`);
    const title = typeof item.title === "string" ? item.title : "";
    const body = typeof item.body === "string" ? item.body : "";
    const createdAt = isoFromUnknown(
      item.createdAt,
      "1970-01-01T00:00:00.000Z",
    );
    const lastActivityAt = isoFromUnknown(item.lastActivityAt, createdAt);
    const author = parseSnapshotAuthor(item.author ?? item.createdBy);
    const confidentiality = item.confidentiality === "team-eng"
      ? "team-eng"
      : "public";

    const titleUpdatedBy = item.titleUpdatedBy !== undefined
      ? parseSnapshotAuthor(item.titleUpdatedBy)
      : undefined;
    const titleUpdatedAt = item.titleUpdatedAt !== undefined
      ? isoFromUnknown(item.titleUpdatedAt, lastActivityAt)
      : undefined;
    const bodyUpdatedBy = item.bodyUpdatedBy !== undefined
      ? parseSnapshotAuthor(item.bodyUpdatedBy)
      : undefined;
    const bodyUpdatedAt = item.bodyUpdatedAt !== undefined
      ? isoFromUnknown(item.bodyUpdatedAt, lastActivityAt)
      : undefined;

    const rawLinks = Array.isArray(item.links) ? item.links : [];
    const links: TopicLink[] = [];
    for (let lIdx = 0; lIdx < rawLinks.length; lIdx++) {
      const l = rawLinks[lIdx];
      if (!isObjectNotArray(l)) continue;
      const url = normalizeSnapshotUrl(typeof l.url === "string" ? l.url : "");
      const label = typeof l.label === "string" && l.label.trim().length > 0
        ? l.label.trim()
        : url;
      const kind = typeof l.kind === "string" && l.kind.trim().length > 0
        ? l.kind.trim()
        : "web";
      const linkId = typeof l.id === "string" && l.id.trim().length > 0
        ? l.id.trim()
        : `link-${numericId || i + 1}-${lIdx + 1}`;
      const addedBy = l.addedBy !== undefined
        ? parseSnapshotAuthor(l.addedBy)
        : author;
      const addedAt = isoFromUnknown(l.addedAt, createdAt);
      const removedAt = l.removedAt !== undefined && l.removedAt !== ""
        ? isoFromUnknown(l.removedAt, lastActivityAt)
        : undefined;
      links.push({
        id: linkId,
        kind,
        url,
        label,
        addedBy,
        addedAt,
        ...(removedAt !== undefined ? { removedAt } : {}),
      });
    }

    const rawComments = Array.isArray(item.comments) ? item.comments : [];
    const comments: TopicComment[] = [];
    for (let cIdx = 0; cIdx < rawComments.length; cIdx++) {
      const c = rawComments[cIdx];
      if (!isObjectNotArray(c)) continue;
      const cId = typeof c.id === "string" && c.id.trim().length > 0
        ? c.id.trim()
        : `comment-${numericId || i + 1}-${cIdx + 1}`;
      const cBody = typeof c.body === "string" ? c.body : "";
      const cAuthor = c.author !== undefined
        ? parseSnapshotAuthor(c.author)
        : author;
      const cCreatedAt = isoFromUnknown(c.createdAt ?? c.sentAt, createdAt);
      const cEditedAt = c.editedAt !== undefined && c.editedAt !== ""
        ? isoFromUnknown(c.editedAt, cCreatedAt)
        : undefined;
      const cRemovedAt = c.removedAt !== undefined && c.removedAt !== ""
        ? isoFromUnknown(c.removedAt, cCreatedAt)
        : undefined;
      comments.push({
        id: cId,
        body: cBody,
        author: cAuthor,
        createdAt: cCreatedAt,
        ...(cEditedAt !== undefined ? { editedAt: cEditedAt } : {}),
        ...(cRemovedAt !== undefined ? { removedAt: cRemovedAt } : {}),
      });
    }

    const rawMentions = Array.isArray(item.mentions) ? item.mentions : [];
    const mentionsSet = new Set<string>();
    for (const m of rawMentions) {
      if (typeof m !== "string" || m.trim().length === 0) continue;
      const cleanM = m.trim();
      const mapped = addrToTopicId.get(cleanM) ??
        (cleanM.startsWith("top/") || isOpaqueEntityId(cleanM)
          ? normalizeEntityId(cleanM)
          : /^[0-9]+$/.test(cleanM)
          ? `top/${cleanM}`
          : undefined);
      if (mapped !== undefined && mapped !== id) {
        mentionsSet.add(mapped);
      }
    }

    topics.push({
      id,
      numericId,
      ...(address !== undefined ? { address } : {}),
      title,
      body,
      author,
      createdAt,
      lastActivityAt,
      ...(titleUpdatedBy !== undefined && titleUpdatedAt !== undefined
        ? { titleUpdatedBy, titleUpdatedAt }
        : {}),
      ...(bodyUpdatedBy !== undefined && bodyUpdatedAt !== undefined
        ? { bodyUpdatedBy, bodyUpdatedAt }
        : {}),
      links,
      comments,
      mentions: [...mentionsSet],
      confidentiality,
    });
  }

  return {
    spaceDid,
    boardPieceId,
    capturedAt,
    topicCount: topics.length,
    maxNumericId,
    topics,
  };
}

interface IndexedTopicSummary {
  readonly entityId: string;
  readonly shortName?: string;
  readonly numericId: number;
  readonly title: string;
  readonly lastActivityAt: string;
  readonly commentCount: number;
  readonly linkCount: number;
  readonly confidentiality: "public" | "team-eng";
}

interface TopicMetaJson {
  readonly titleUpdatedBy?: TopicAuthor;
  readonly titleUpdatedAt?: string;
  readonly bodyUpdatedBy?: TopicAuthor;
  readonly bodyUpdatedAt?: string;
}

/**
 * Live compiled runtime workspace for `Topics` + `Topic` backed by
 * `SqliteTupleStore`, `WasmCoreEngine`, `SplitCfcEngine`, `DemandIvmEngine`,
 * userland Collection Naming (`TOPIC_NAMES_REL_ID` + transactional counter),
 * and `StatementUniverseManager`.
 */
export class CompiledTopicsWorkspace {
  readonly #store: SqliteTupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #wasmEngine: WasmCoreEngine;
  readonly #ivmEngine: DemandIvmEngine;
  readonly #universe: StatementUniverseManager;
  readonly #profiles: CompiledProfileWorkspace | undefined;
  readonly #boardBundle: PlanBundle;
  readonly #detailBundle: PlanBundle;
  readonly #teamEngConfId: ConfClassId;
  readonly #alicePrivateConfId: ConfClassId;
  readonly #crossrefSchema: RelationSchema;
  readonly #entityIdByShortName = new Map<string, string>();
  readonly #shortNameByEntityId = new Map<string, string>();
  readonly #explicitMentions = new Map<string, Set<string>>();
  readonly #topicMetaByEntityId = new Map<string, TopicMetaJson>();
  readonly #summariesByEntityId = new Map<string, IndexedTopicSummary>();
  readonly #linksByEntityId = new Map<string, Map<string, TopicLink>>();
  readonly #linksArrayCache = new Map<string, readonly TopicLink[]>();
  readonly #commentsByEntityId = new Map<string, Map<string, TopicComment>>();
  readonly #commentsArrayCache = new Map<string, readonly TopicComment[]>();
  readonly #bodyMentionsByEntityId = new Map<string, readonly string[]>();
  readonly #commentMentionsById = new Map<string, readonly string[]>();
  readonly #activeMentionsCache = new Map<string, readonly string[]>();
  #counterTuple: StoredTuple;
  #sortedSummariesCache: readonly IndexedTopicSummary[] | undefined;
  #boardLeaseAcquired = false;
  #eventSeq = 1;
  #topicMintSeq = 1;
  #linkSeq = 1;
  #commentSeq = 1;
  #stmtSeq = 1;
  #clockMs = 1_765_100_000_000;

  private constructor(
    store: SqliteTupleStore,
    cfcEngine: SplitCfcEngine,
    wasmEngine: WasmCoreEngine,
    profiles: CompiledProfileWorkspace | undefined,
    boardBundle: PlanBundle,
    detailBundle: PlanBundle,
    seedDefault: boolean,
  ) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
    this.#wasmEngine = wasmEngine;
    this.#profiles = profiles;
    this.#boardBundle = boardBundle;
    this.#detailBundle = detailBundle;

    this.#teamEngConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.concept(TEAM_ENG_CONCEPT),
    ]);
    this.#alicePrivateConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.user(ALICE_DID),
    ]);

    this.#crossrefSchema = {
      relationId: CROSSREF_REL_ID,
      descriptorId: 1,
      name: "crossrefs",
      tableKind: "statement",
      primaryKeyFieldUids: [140],
      columns: [
        {
          slotId: 0,
          fieldUid: 140,
          name: "statementId",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 1,
          fieldUid: 141,
          name: "subject",
          kind: "cap",
          nullable: false,
        },
        {
          slotId: 2,
          fieldUid: 142,
          name: "target",
          kind: "cap",
          nullable: false,
        },
        {
          slotId: 3,
          fieldUid: 143,
          name: "payload",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 4,
          fieldUid: 144,
          name: "issuerDid",
          kind: "utf8",
          nullable: false,
        },
      ],
      skipPolicy: "audited",
      sharedPartitionMaxExistenceConfId: this.#teamEngConfId,
      announcedAcrossSpaces: true,
      writeAuthorizedPrincipals: ["*"],
    };

    this.#ivmEngine = new DemandIvmEngine(this.#store, this.#cfcEngine);
    this.#universe = new StatementUniverseManager(this.#store, this.#cfcEngine);

    this.#store.registerSchema(TOPIC_SCHEMA);
    this.#store.registerSchema(TOPIC_NAMES_SCHEMA);
    this.#store.registerSchema(TOPIC_COUNTER_SCHEMA);
    this.#store.registerSchema(TOPIC_LINK_SCHEMA);
    this.#store.registerSchema(TOPIC_COMMENT_SCHEMA);

    this.#universe.registerUniverse({
      universeId: TOPICS_UNIVERSE_ID,
      spaceDid: this.#store.spaceDid,
      relationIds: [
        TOPIC_REL_ID,
        TOPIC_NAMES_REL_ID,
        TOPIC_COUNTER_REL_ID,
        LINK_REL_ID,
        COMMENT_REL_ID,
        CROSSREF_REL_ID,
      ],
    });
    this.#universe.registerAspect({
      relationId: CROSSREF_REL_ID,
      aspectName: "crossrefs",
      universeId: TOPICS_UNIVERSE_ID,
      schema: this.#crossrefSchema,
    });

    this.#ivmEngine.registerView({
      viewId: "topics:board",
      planHash: this.#boardBundle.planHash,
      rootOperatorId: "topics_top50",
      operators: [
        { kind: "scan", operatorId: "topics_scan", relationId: TOPIC_REL_ID },
        {
          kind: "top_k",
          operatorId: "topics_top50",
          inputId: "topics_scan",
          orderBySlot: 8,
          direction: "desc",
          limit: 50,
        },
      ],
    });

    this.#counterTuple = this.#buildCounterTuple(0n, 1, ALICE_DID);

    if (this.#store.headSeq() > 0) {
      this.#hydrateIndexesFromStore();
    } else {
      this.#store.commitWave({
        eventId: `ev-topic-counter-init-${this.#eventSeq++}`,
        actorDid: ALICE_DID,
        timeSec: Math.floor(this.#clockMs / 1000),
        partition: { kind: "space" },
        deltas: [{
          relationId: TOPIC_COUNTER_REL_ID,
          tuple: this.#counterTuple,
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      if (seedDefault) {
        this.#seedInitialTopics();
      }
    }
  }

  /** Creates a `CompiledTopicsWorkspace`, optionally wired to `profiles`. */
  static async create(options?: {
    readonly profiles?: CompiledProfileWorkspace;
    readonly spaceDid?: string;
    readonly dbPath?: string;
    readonly seedDefault?: boolean;
  }): Promise<CompiledTopicsWorkspace> {
    const wasmEngine = await WasmCoreEngine.create();
    const cfcEngine = new SplitCfcEngine();
    const store = new SqliteTupleStore({
      spaceDid: options?.spaceDid ?? "did:key:space:topics",
      dbPath: options?.dbPath ?? ":memory:",
    });
    const boardBundle = compilePatternSource({
      file: "patterns/apps/topics/main.tsx",
      sourceText: TOPICS_PATTERN_SOURCE,
      patternName: "Topics",
    });
    const detailBundle = compilePatternSource({
      file: "patterns/apps/topics/topic.tsx",
      sourceText: TOPIC_DETAIL_PATTERN_SOURCE,
      patternName: "Topic",
    });
    return new CompiledTopicsWorkspace(
      store,
      cfcEngine,
      wasmEngine,
      options?.profiles,
      boardBundle,
      detailBundle,
      options?.seedDefault ?? true,
    );
  }

  //
  // Instance members
  //

  /** Compiled `PlanBundle` for `TOPICS_PATTERN_SOURCE`. */
  get boardPlanBundle(): PlanBundle {
    return this.#boardBundle;
  }

  /** Compiled `PlanBundle` for `TOPIC_DETAIL_PATTERN_SOURCE`. */
  get detailPlanBundle(): PlanBundle {
    return this.#detailBundle;
  }

  /** Backing `SqliteTupleStore`. */
  get tupleStore(): SqliteTupleStore {
    return this.#store;
  }

  /** Backing `SplitCfcEngine` storing `authored-by` and `TeamEng` labels. */
  get cfcEngine(): SplitCfcEngine {
    return this.#cfcEngine;
  }

  /** Releases SQLite resources cleanly. */
  close(): void {
    this.#store.close();
  }

  /**
   * Verifies all emitted SSA kernels plus `MENTION_EXTRACT_FN` and
   * `NEXT_TOPIC_SEQ_SSA` via `.wasm`.
   */
  verifyCompiledFunctions(): boolean {
    const allFns = [
      MENTION_EXTRACT_FN,
      NEXT_TOPIC_SEQ_SSA,
      ...this.#boardBundle.functions,
      ...this.#detailBundle.functions,
    ];
    for (const fn of allFns) {
      if (!this.#wasmEngine.verifyFunction(fn).ok) return false;
    }
    return true;
  }

  /** Returns the total number of topics stored in the workspace. */
  get totalTopicCount(): number {
    return this.#summariesByEntityId.size;
  }

  /** Returns the next decimal name that userland `NamesMap` will allocate. */
  get nextSeqNumber(): number {
    return slotNum(this.#counterTuple, 1) + 1;
  }

  /**
   * Resolves `"of:fid1:..."`, `"/of:fid1:..."`, `"top/42"`, `"@top/42"`,
   * `"42"`, or `"#42"` to the canonical `of:fid1:...` piece `entityId` in `O(1)`.
   */
  resolveTopicEntityId(ref: string): string | undefined {
    let clean = ref.trim();
    if (clean.length === 0) return undefined;
    if (clean.startsWith("@")) {
      clean = clean.slice(1).trim();
    }
    clean = normalizeEntityId(clean);
    if (this.#summariesByEntityId.has(clean)) {
      return clean;
    }
    if (clean.startsWith("top/")) {
      const shortName = clean.slice(4);
      return this.#entityIdByShortName.get(shortName);
    }
    if (clean.startsWith("#")) {
      const shortName = clean.slice(1);
      return this.#entityIdByShortName.get(shortName);
    }
    if (/^[0-9]+$/.test(clean)) {
      return this.#entityIdByShortName.get(clean);
    }
    const existingTuple = this.#store.getTuple(TOPIC_REL_ID, clean);
    return existingTuple ? clean : undefined;
  }

  /**
   * Reads the kernel `authored-by` integrity claim directly from a stored topic
   * tuple in `SplitCfcEngine.integTable`.
   */
  authoredPrincipalOfTopic(topicRef: string): string | undefined {
    const entityId = this.resolveTopicEntityId(topicRef);
    if (!entityId) return undefined;
    const tuple = this.#store.getTuple(TOPIC_REL_ID, entityId);
    if (!tuple) return undefined;
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      tuple.header.derivedIntegId,
      "authored-by",
    );
  }

  /**
   * Reads the userland `NamesMap` `CapabilityRef` bound to `shortName` (e.g.
   * `"42"`).
   */
  getNamedTopicCapability(shortName: string): CapabilityRef | undefined {
    const clean = shortName.startsWith("top/")
      ? shortName.slice(4)
      : shortName.startsWith("#")
      ? shortName.slice(1)
      : shortName.trim();
    const tuple = this.#store.getTuple(TOPIC_NAMES_REL_ID, clean);
    return tuple ? slotCap(tuple, 1) : undefined;
  }

  /** Agent/CLI topic creation verb (`addTopic`). */
  addTopic(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly agentName: string;
      readonly confidentiality?: "public" | "team-eng";
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const cleanTitle = input.title.trim();
    if (cleanTitle.length === 0) {
      throw new Error("Topic title cannot be empty");
    }
    const cleanAgent = input.agentName.trim();
    if (cleanAgent.length === 0) {
      throw new Error("addTopic requires explicit non-empty agentName");
    }
    const face = this.#profiles?.profileFace(input.actorDid);
    const author: TopicAuthor = {
      kind: "agent",
      name: `${cleanAgent} (${face?.name ?? input.actorDid})`,
      principalDid: input.actorDid,
      ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
    };
    return this.#createTopicInternal({
      title: cleanTitle,
      body: input.body,
      author,
      confidentiality: input.confidentiality ?? "public",
      numbered: true,
      counters,
    });
  }

  /** Browser profile-authored topic creation verb (`submitTopic`). */
  submitTopic(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly confidentiality?: "public" | "team-eng";
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const cleanTitle = input.title.trim();
    if (cleanTitle.length === 0) {
      throw new Error("Topic title cannot be empty");
    }
    const face = this.#profiles?.profileFace(input.actorDid);
    if (!face) {
      throw new Error(
        `submitTopic requires a resolved ProfileHome for ${input.actorDid}`,
      );
    }
    const author: TopicAuthor = {
      kind: "person",
      name: face.name,
      principalDid: input.actorDid,
      ...(face.avatar !== undefined ? { avatar: face.avatar } : {}),
    };
    return this.#createTopicInternal({
      title: cleanTitle,
      body: input.body,
      author,
      confidentiality: input.confidentiality ?? "public",
      numbered: true,
      counters,
    });
  }

  /**
   * Creates an unnumbered legacy topic identified solely by its opaque
   * `of:fid1:...` piece `entityId` and `CapabilityRef`, with no `top/N` entry
   * in `TOPIC_NAMES_REL_ID`.
   */
  createUnnumberedTopic(
    input: {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly agentName?: string;
      readonly confidentiality?: "public" | "team-eng";
      readonly entityId?: string;
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const cleanTitle = input.title.trim();
    if (cleanTitle.length === 0) {
      throw new Error("Topic title cannot be empty");
    }
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    return this.#createTopicInternal({
      title: cleanTitle,
      body: input.body,
      author,
      confidentiality: input.confidentiality ?? "public",
      numbered: false,
      explicitEntityId: input.entityId,
      counters,
    });
  }

  /** Updates a topic's title (`setTitle`). */
  setTitle(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly title: string;
    readonly agentName?: string;
  }): TopicRecord {
    const clean = input.title.trim();
    if (clean.length === 0) {
      throw new Error("Topic title cannot be empty");
    }
    const existing = this.#requireTopicTuple(input.topicId);
    const entityId = existing.primaryKey;
    const nowIso = this.#tickIso();
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const meta = this.#topicMetaByEntityId.get(entityId) ?? {};
    this.#topicMetaByEntityId.set(entityId, {
      ...meta,
      titleUpdatedBy: author,
      titleUpdatedAt: nowIso,
    });
    this.#writeTopicTuple({
      entityId,
      shortName: this.#shortNameByEntityId.get(entityId),
      numericId: slotNum(existing, 1),
      title: clean,
      body: slotStr(existing, 3),
      authorKind: toAuthorKind(slotStr(existing, 4)),
      authorName: slotStr(existing, 5),
      authorDid: slotStr(existing, 6),
      createdAt: slotStr(existing, 7),
      lastActivityAt: nowIso,
      confidentiality: toConfidentiality(slotStr(existing, 9)),
      actorDid: input.actorDid,
    });
    return this.getTopic(entityId, input.actorDid)!;
  }

  /** Updates a topic's Markdown body verbatim and updates `@top/N` backlinks. */
  setBody(
    input: {
      readonly actorDid: string;
      readonly topicId: string;
      readonly body: string;
      readonly agentName?: string;
    },
    counters?: WorkCounters,
  ): TopicRecord {
    const existing = this.#requireTopicTuple(input.topicId);
    const entityId = existing.primaryKey;
    const nowIso = this.#tickIso();
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const meta = this.#topicMetaByEntityId.get(entityId) ?? {};
    this.#topicMetaByEntityId.set(entityId, {
      ...meta,
      bodyUpdatedBy: author,
      bodyUpdatedAt: nowIso,
    });
    const conf = toConfidentiality(slotStr(existing, 9));
    const title = slotStr(existing, 2);
    this.#writeTopicTuple({
      entityId,
      shortName: this.#shortNameByEntityId.get(entityId),
      numericId: slotNum(existing, 1),
      title,
      body: input.body,
      authorKind: toAuthorKind(slotStr(existing, 4)),
      authorName: slotStr(existing, 5),
      authorDid: slotStr(existing, 6),
      createdAt: slotStr(existing, 7),
      lastActivityAt: nowIso,
      confidentiality: conf,
      actorDid: input.actorDid,
      counters,
    });
    const bodyMentions = extractAllTopMentionsWithWasm(
      this.#wasmEngine,
      input.body,
    );
    this.#bodyMentionsByEntityId.set(entityId, bodyMentions);
    this.#activeMentionsCache.delete(entityId);
    this.#commitProseMentions({
      sourceEntityId: entityId,
      sourceTitle: title,
      issuerDid: input.actorDid,
      targets: bodyMentions,
      excerptText: input.body,
      confidentiality: conf,
      counters,
    });
    return this.getTopic(entityId, input.actorDid)!;
  }

  /** Adds a validated `http(s)://` link to a topic (`addLink`). */
  addLink(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly kind?: TopicLinkKind;
    readonly url: string;
    readonly label?: string;
    readonly agentName?: string;
  }): TopicLink {
    const existing = this.#requireTopicTuple(input.topicId);
    const entityId = existing.primaryKey;
    const cleanUrl = validateTopicUrl(input.url);
    const cleanLabel = (input.label ?? "").trim() || cleanUrl;
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const nowIso = this.#tickIso();
    const link: TopicLink = {
      id: `link-${this.#linkSeq++}`,
      kind: (input.kind ?? "web").trim() || "web",
      url: cleanUrl,
      label: cleanLabel,
      addedBy: author,
      addedAt: nowIso,
    };
    this.#writeLinkTuple(entityId, link, input.actorDid);
    this.#touchTopicActivity(existing, nowIso, input.actorDid);
    return link;
  }

  /** Soft-retracts a topic link by stamping `removedAt` (`removeLink`). */
  removeLink(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly linkId: string;
  }): TopicLink | undefined {
    const entityId = this.resolveTopicEntityId(input.topicId);
    if (!entityId) return undefined;
    const existingLink = this.#linksByEntityId.get(entityId)?.get(input.linkId);
    if (!existingLink) return undefined;
    const removedAt = this.#tickIso();
    const updated: TopicLink = {
      ...existingLink,
      removedAt,
    };
    this.#writeLinkTuple(entityId, updated, input.actorDid);
    return updated;
  }

  /** Appends a comment to a topic (`addComment`) and indexes `@top/N` mentions. */
  addComment(
    input: {
      readonly actorDid: string;
      readonly topicId: string;
      readonly body: string;
      readonly agentName?: string;
    },
    counters?: WorkCounters,
  ): TopicComment {
    const clean = input.body.trim();
    if (clean.length === 0) {
      throw new Error("Comment body cannot be empty");
    }
    const existing = this.#requireTopicTuple(input.topicId);
    const entityId = existing.primaryKey;
    const nowIso = this.#tickIso();
    const author = this.#resolveAuthor(input.actorDid, input.agentName);
    const comment: TopicComment = {
      id: `comment-${this.#commentSeq++}`,
      body: clean,
      author,
      createdAt: nowIso,
    };
    const commentMentions = extractAllTopMentionsWithWasm(
      this.#wasmEngine,
      clean,
    );
    this.#commentMentionsById.set(comment.id, commentMentions);
    this.#activeMentionsCache.delete(entityId);
    this.#writeCommentTuple(entityId, comment, input.actorDid, counters);
    this.#touchTopicActivity(existing, nowIso, input.actorDid, counters);
    const conf = toConfidentiality(slotStr(existing, 9));
    this.#commitProseMentions({
      sourceEntityId: entityId,
      sourceTitle: slotStr(existing, 2),
      issuerDid: input.actorDid,
      targets: commentMentions,
      excerptText: clean,
      confidentiality: conf,
      counters,
    });
    return comment;
  }

  /** Edits a comment body and stamps `editedAt` (`editComment`). */
  editComment(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly commentId: string;
    readonly body: string;
  }): TopicComment {
    const clean = input.body.trim();
    if (clean.length === 0) {
      throw new Error("Edited comment body cannot be empty");
    }
    const topicTuple = this.#requireTopicTuple(input.topicId);
    const entityId = topicTuple.primaryKey;
    const existingComment = this.#commentsByEntityId.get(entityId)?.get(
      input.commentId,
    );
    if (!existingComment) {
      throw new Error(
        `Comment ${input.commentId} not found on ${input.topicId}`,
      );
    }
    const updated: TopicComment = {
      ...existingComment,
      body: clean,
      editedAt: this.#tickIso(),
    };
    const commentMentions = extractAllTopMentionsWithWasm(
      this.#wasmEngine,
      clean,
    );
    this.#commentMentionsById.set(updated.id, commentMentions);
    this.#activeMentionsCache.delete(entityId);
    this.#writeCommentTuple(entityId, updated, input.actorDid);
    if (!updated.removedAt && commentMentions.length > 0) {
      this.#commitProseMentions({
        sourceEntityId: entityId,
        sourceTitle: slotStr(topicTuple, 2),
        issuerDid: input.actorDid,
        targets: commentMentions,
        excerptText: clean,
        confidentiality: toConfidentiality(slotStr(topicTuple, 9)),
      });
    }
    return updated;
  }

  /** Soft-retracts a comment by stamping `removedAt` (`removeComment`). */
  removeComment(input: {
    readonly actorDid: string;
    readonly topicId: string;
    readonly commentId: string;
  }): TopicComment | undefined {
    const entityId = this.resolveTopicEntityId(input.topicId);
    if (!entityId) return undefined;
    const existingComment = this.#commentsByEntityId.get(entityId)?.get(
      input.commentId,
    );
    if (!existingComment) return undefined;
    const updated: TopicComment = {
      ...existingComment,
      removedAt: this.#tickIso(),
    };
    this.#activeMentionsCache.delete(entityId);
    this.#writeCommentTuple(entityId, updated, input.actorDid);
    return updated;
  }

  /**
   * Records an explicit stand-off crossref statement between `source` and
   * `target` using their `of:fid1:...` `CapabilityRef`s.
   */
  mention(
    input: {
      readonly actorDid: string;
      readonly sourceTopicId?: string;
      readonly sourceCap?: CapabilityRef;
      readonly targetTopicId?: string;
      readonly targetCap?: CapabilityRef;
      readonly note?: string;
    },
    counters?: WorkCounters,
  ): void {
    const srcRef = input.sourceCap?.handleId ?? input.sourceTopicId;
    const tgtRef = input.targetCap?.handleId ?? input.targetTopicId;
    if (!srcRef || !tgtRef) {
      throw new Error("mention requires source and target topic references");
    }
    const src = this.#requireTopicTuple(srcRef);
    const tgt = this.#requireTopicTuple(tgtRef);
    const sourceEntityId = src.primaryKey;
    const targetEntityId = tgt.primaryKey;

    const set = this.#explicitMentions.get(sourceEntityId) ?? new Set();
    set.add(targetEntityId);
    this.#explicitMentions.set(sourceEntityId, set);
    this.#activeMentionsCache.delete(sourceEntityId);

    const conf = toConfidentiality(slotStr(src, 9));
    this.#commitMentionStatement({
      sourceEntityId,
      sourceTitle: slotStr(src, 2),
      targetEntityId,
      issuerDid: input.actorDid,
      statementId: `explicit:${sourceEntityId}->${targetEntityId}`,
      kind: "explicit-mention",
      confidentiality: conf,
      excerpt: input.note ?? slotStr(src, 2),
      counters,
    });
  }

  /**
   * Retracts an explicit stand-off crossref statement (enforcing issuer-only
   * retraction `issuerDid === actorDid` in `StatementUniverseManager`).
   */
  unmention(
    input: {
      readonly actorDid: string;
      readonly sourceTopicId?: string;
      readonly sourceCap?: CapabilityRef;
      readonly targetTopicId?: string;
      readonly targetCap?: CapabilityRef;
    },
    counters?: WorkCounters,
  ): boolean {
    const srcRef = input.sourceCap?.handleId ?? input.sourceTopicId;
    const tgtRef = input.targetCap?.handleId ?? input.targetTopicId;
    if (!srcRef || !tgtRef) return false;
    const sourceEntityId = this.resolveTopicEntityId(srcRef);
    const targetEntityId = this.resolveTopicEntityId(tgtRef);
    if (!sourceEntityId || !targetEntityId) return false;

    const res = this.#universe.retractStatement({
      universeId: TOPICS_UNIVERSE_ID,
      relationId: CROSSREF_REL_ID,
      subjectHandleId: sourceEntityId,
      targetHandleId: targetEntityId,
      issuerDid: input.actorDid,
      statementId: `explicit:${sourceEntityId}->${targetEntityId}`,
      actorContext: makeTopicActorContext(
        input.actorDid,
        Math.floor(this.#clockMs / 1000),
      ),
      counters,
    });
    if (res.permitted && res.retracted) {
      this.#explicitMentions.get(sourceEntityId)?.delete(targetEntityId);
      this.#activeMentionsCache.delete(sourceEntityId);
      return true;
    }
    return false;
  }

  /**
   * Resolves one topic by `"top/N"`, `"N"`, `"#N"`, or `"of:fid1:..."` with
   * live profile faces and clearance enforcement.
   */
  getTopic(topicRef: string, viewerDid: string): TopicRecord | undefined {
    const entityId = this.resolveTopicEntityId(topicRef);
    if (!entityId) return undefined;
    const tuple = this.#store.getTuple(TOPIC_REL_ID, entityId);
    if (!tuple) return undefined;
    const confidentiality = toConfidentiality(slotStr(tuple, 9));
    if (
      confidentiality === "team-eng" &&
      !this.#hasTeamEngClearance(viewerDid)
    ) {
      return undefined;
    }

    const shortName = this.#shortNameByEntityId.get(entityId);
    const numericId = shortName !== undefined
      ? Number(shortName)
      : slotNum(tuple, 1);
    const displayId = shortName !== undefined ? `top/${shortName}` : entityId;
    const confId = confidentiality === "team-eng"
      ? this.#teamEngConfId
      : PUBLIC_CONF_ID;
    const cellCap = topicCapRef(
      this.#store.spaceDid,
      entityId,
      confId,
      tuple.header.derivedIntegId,
    );

    const authorDid = slotStr(tuple, 6);
    const face = this.#profiles?.profileFace(authorDid);
    const authorKind = toAuthorKind(slotStr(tuple, 4));
    const author: TopicAuthor = {
      kind: authorKind,
      name: authorKind === "person" && face ? face.name : slotStr(tuple, 5),
      principalDid: authorDid,
      ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
    };

    const links = this.#getLinksArray(entityId);
    const comments = this.#getCommentsArray(entityId);
    const activeMentions = this.#getActiveMentionsArray(entityId);
    const meta = this.#topicMetaByEntityId.get(entityId);

    return {
      id: displayId,
      entityId,
      ...(shortName !== undefined ? { shortName } : {}),
      numericId,
      cellCap,
      title: slotStr(tuple, 2),
      body: slotStr(tuple, 3),
      author,
      createdAt: slotStr(tuple, 7),
      lastActivityAt: slotStr(tuple, 8),
      ...(meta?.titleUpdatedBy !== undefined
        ? {
          titleUpdatedBy: meta.titleUpdatedBy,
          titleUpdatedAt: meta.titleUpdatedAt,
        }
        : {}),
      ...(meta?.bodyUpdatedBy !== undefined
        ? {
          bodyUpdatedBy: meta.bodyUpdatedBy,
          bodyUpdatedAt: meta.bodyUpdatedAt,
        }
        : {}),
      links,
      comments,
      activeMentions,
      confidentiality,
    };
  }

  /**
   * Queries `"Referenced by"` stand-off crossrefs for `topicRef` under CFC
   * §8.17 (`rowMode: "fail"` vs `rowMode: "cleared"` + `SkipAuditRecord`).
   */
  getReferencedBy(
    topicRef: string,
    viewerDid: string,
    rowMode: RowMode = "fail",
  ): TopicReferencedByResult {
    const targetEntityId = this.resolveTopicEntityId(topicRef);
    if (!targetEntityId) {
      return { status: "ok", items: [] };
    }
    const actorContext = makeTopicActorContext(
      viewerDid,
      Math.floor(this.#clockMs / 1000),
    );
    const boundary = this.#displayBoundaryFor(viewerDid);
    const res = this.#universe.queryStatements({
      queryId: `topics:referenced-by:${targetEntityId}:${rowMode}`,
      universeId: TOPICS_UNIVERSE_ID,
      relationId: CROSSREF_REL_ID,
      targetHandleId: targetEntityId,
      rowMode,
      accept: {
        scope: "anySpaceMember",
      },
      includeUserPartitionDid: viewerDid,
      actorContext,
      boundary,
    });
    if (res.status === "refused") {
      return {
        status: "refused",
        reason: res.reason,
        items: [],
      };
    }

    const items: TopicCrossrefRecord[] = [];
    for (const item of res.items) {
      if (typeof item.value !== "string") continue;
      const parsed = parseCrossrefRecord(item.value);
      if (parsed) items.push(parsed);
    }
    return {
      status: "ok",
      items,
      ...(res.skipAuditRecord !== undefined
        ? { skipAuditRecord: res.skipAuditRecord }
        : {}),
    };
  }

  /** Pulls the bounded `K = 50` board window directly through `DemandIvmEngine`. */
  pullBoardWindow(viewerDid: string, counters?: WorkCounters): {
    readonly status: "ok" | "refused";
    readonly rowCount: number;
  } {
    if (!this.#boardLeaseAcquired) {
      this.#ivmEngine.acquireLease("topics:board", counters);
      this.#boardLeaseAcquired = true;
    }
    const actorContext = makeTopicActorContext(
      viewerDid,
      Math.floor(this.#clockMs / 1000),
    );
    const res = this.#ivmEngine.pull("topics:board", {
      actorContext,
      boundary: this.#displayBoundaryFor(viewerDid),
      counters,
    });
    return {
      status: res.status === "ok" ? "ok" : "refused",
      rowCount: res.rows.length,
    };
  }

  /** Lists top `limit` (default `50`) topics ordered by `lastActivityAt` desc. */
  listActiveTopics(viewerDid: string, limit = 50): readonly TopicRecord[] {
    if (limit <= 0) return [];
    const canReadTeamEng = this.#hasTeamEngClearance(viewerDid);
    const sorted = this.#getSortedSummaries();
    const out: TopicRecord[] = [];
    for (const summary of sorted) {
      if (summary.confidentiality !== "public" && !canReadTeamEng) {
        continue;
      }
      const rec = this.getTopic(summary.entityId, viewerDid);
      if (rec) {
        out.push(rec);
        if (out.length >= limit) break;
      }
    }
    return out;
  }

  /** Returns compact index metadata capped at `limit` (default `217`). */
  surveyIndex(viewerDid: string, limit = 217): readonly TopicSummary[] {
    if (limit <= 0) return [];
    const canReadTeamEng = this.#hasTeamEngClearance(viewerDid);
    const sorted = this.#getSortedSummaries();
    const out: TopicSummary[] = [];
    for (const s of sorted) {
      if (s.confidentiality !== "public" && !canReadTeamEng) {
        continue;
      }
      const displayId = s.shortName !== undefined
        ? `top/${s.shortName}`
        : s.entityId;
      const confId = s.confidentiality === "team-eng"
        ? this.#teamEngConfId
        : PUBLIC_CONF_ID;
      out.push({
        id: displayId,
        entityId: s.entityId,
        ...(s.shortName !== undefined ? { shortName: s.shortName } : {}),
        cellCap: topicCapRef(this.#store.spaceDid, s.entityId, confId),
        title: s.title,
        lastActivityAt: s.lastActivityAt,
        commentCount: s.commentCount,
        linkCount: s.linkCount,
        confidentiality: s.confidentiality,
      });
      if (out.length >= limit) break;
    }
    return out;
  }

  /**
   * Imports a {@link TopicsBoardSnapshot} in batched `commitGroup()` waves,
   * using normalized `of:fid1:...` `item.address` values as primary keys,
   * populating userland `TOPIC_NAMES_REL_ID` + `names_counter`, and indexing
   * explicit + WASM-extracted prose mentions as `CapabilityRef` crossrefs.
   */
  importSnapshot(
    snapshot: TopicsBoardSnapshot,
    options?: {
      readonly replaceExisting?: boolean;
      readonly counters?: WorkCounters;
    },
  ): TopicsSnapshotImportStats {
    const t0 = performance.now();
    const workCounters = options?.counters ?? createWorkCounters();
    const replaceExisting = options?.replaceExisting ?? false;

    if (this.#boardLeaseAcquired) {
      this.#ivmEngine.releaseLease("topics:board");
      this.#boardLeaseAcquired = false;
    }

    const waves: CommitWaveInput[] = [];
    let currentSpaceDeltas: ZSetDelta[] = [];
    let simulatedSeq = this.#store.headSeq();
    const nowSec = Math.floor(this.#clockMs / 1000);

    const pushSpaceDelta = (delta: ZSetDelta, actorDid: string): number => {
      if (currentSpaceDeltas.length === 0 || currentSpaceDeltas.length >= 512) {
        simulatedSeq += 1;
        currentSpaceDeltas = [];
        waves.push({
          eventId: `ev-topic-import-${this.#eventSeq++}`,
          actorDid,
          timeSec: nowSec,
          partition: { kind: "space" },
          deltas: currentSpaceDeltas,
          stagedOutboxIntents: [],
        });
      }
      currentSpaceDeltas.push(delta);
      return simulatedSeq;
    };

    if (replaceExisting) {
      for (
        const relId of [
          TOPIC_REL_ID,
          TOPIC_NAMES_REL_ID,
          TOPIC_COUNTER_REL_ID,
          LINK_REL_ID,
          COMMENT_REL_ID,
          CROSSREF_REL_ID,
        ]
      ) {
        for (const existing of this.#store.scanRelation(relId)) {
          pushSpaceDelta(
            { relationId: relId, tuple: existing, weight: -1 },
            ALICE_DID,
          );
        }
      }
      const aliceUserRows: ZSetDelta[] = [];
      for (
        const row of this.#store.scanRelation(CROSSREF_REL_ID, {
          includeUserPartitionDid: ALICE_DID,
        })
      ) {
        const userTuple = this.#store.getTuple(
          CROSSREF_REL_ID,
          row.primaryKey,
          { userPartitionDid: ALICE_DID },
        );
        if (userTuple !== undefined) {
          aliceUserRows.push({
            relationId: CROSSREF_REL_ID,
            tuple: userTuple,
            weight: -1,
          });
        }
      }
      if (aliceUserRows.length > 0) {
        waves.push({
          eventId: `ev-topic-import-clear-user-${this.#eventSeq++}`,
          actorDid: ALICE_DID,
          timeSec: nowSec,
          partition: { kind: "user", ownerDid: ALICE_DID },
          deltas: aliceUserRows,
          stagedOutboxIntents: [],
        });
      }

      this.#summariesByEntityId.clear();
      this.#entityIdByShortName.clear();
      this.#shortNameByEntityId.clear();
      this.#sortedSummariesCache = undefined;
      this.#linksByEntityId.clear();
      this.#linksArrayCache.clear();
      this.#commentsByEntityId.clear();
      this.#commentsArrayCache.clear();
      this.#explicitMentions.clear();
      this.#bodyMentionsByEntityId.clear();
      this.#commentMentionsById.clear();
      this.#activeMentionsCache.clear();
      this.#topicMetaByEntityId.clear();
    } else {
      const prevCounter = this.#store.getTuple(
        TOPIC_COUNTER_REL_ID,
        NAMES_COUNTER_KEY,
      );
      if (prevCounter) {
        pushSpaceDelta(
          {
            relationId: TOPIC_COUNTER_REL_ID,
            tuple: prevCounter,
            weight: -1,
          },
          ALICE_DID,
        );
      }
    }

    let maxNumericId = replaceExisting ? 0 : slotNum(this.#counterTuple, 1);
    if (snapshot.maxNumericId > maxNumericId) {
      maxNumericId = snapshot.maxNumericId;
    }

    // Pass 1: assign canonical `of:fid1:...` entityId and `shortName` for every
    // snapshot item so forward/backward crossrefs resolve in O(1).
    const assignedEntities: {
      readonly item: TopicsSnapshotItem;
      readonly entityId: string;
      readonly shortName?: string;
    }[] = [];
    for (let idx = 0; idx < snapshot.topics.length; idx++) {
      const item = snapshot.topics[idx];
      if (item.numericId > maxNumericId) {
        maxNumericId = item.numericId;
      }
      const entityId = item.address !== undefined && item.address.length > 0
        ? normalizeEntityId(item.address)
        : isOpaqueEntityId(item.id)
        ? normalizeEntityId(item.id)
        : mintEntityId(
          this.#wasmEngine,
          this.#store.spaceDid,
          `snapshot:${item.id}`,
          idx + 1,
        );
      const shortName = item.numericId > 0 ? String(item.numericId) : undefined;
      if (shortName !== undefined) {
        this.#entityIdByShortName.set(shortName, entityId);
        this.#shortNameByEntityId.set(entityId, shortName);
      }
      assignedEntities.push({ item, entityId, shortName });
    }

    let maxActivityMs = this.#clockMs;
    let importedComments = 0;
    let activeComments = 0;
    let retractedComments = 0;
    let importedLinks = 0;
    let activeLinks = 0;
    let retractedLinks = 0;
    let explicitCrossrefs = 0;
    let proseCrossrefs = 0;
    let totalMarkdownBytes = 0;

    const integByPrincipal = new Map<string, IntegRecordId>();
    const getAuthoredIntegId = (principalDid: string): IntegRecordId => {
      const existing = integByPrincipal.get(principalDid);
      if (existing !== undefined) return existing;
      const interned = this.#internAuthoredBy(principalDid);
      integByPrincipal.set(principalDid, interned);
      return interned;
    };

    const crossrefInputs: StatementCommitInput[] = [];
    const stagedInserts: {
      readonly delta: ZSetDelta;
      readonly actorDid: string;
    }[] = [];

    for (const { item, entityId, shortName } of assignedEntities) {
      const activityMs = Date.parse(item.lastActivityAt);
      if (Number.isFinite(activityMs) && activityMs >= maxActivityMs) {
        maxActivityMs = activityMs + 1000;
      }
      totalMarkdownBytes += UTF8_ENCODER.encode(item.body).byteLength;

      const conf = item.confidentiality === "team-eng" ? "team-eng" : "public";
      const confId = conf === "team-eng" ? this.#teamEngConfId : PUBLIC_CONF_ID;
      const authorIntegId = getAuthoredIntegId(item.author.principalDid);
      const topicHeader = createRowLabelHeader({
        declaredConfId: confId,
        declaredIntegId: authorIntegId,
        derivedConfId: confId,
        derivedIntegId: authorIntegId,
        shapeConfId: confId,
        linkCarriedConfId: PUBLIC_CONF_ID,
      });

      const meta: TopicMetaJson = {
        ...(item.titleUpdatedBy !== undefined
          ? {
            titleUpdatedBy: item.titleUpdatedBy,
            titleUpdatedAt: item.titleUpdatedAt,
          }
          : {}),
        ...(item.bodyUpdatedBy !== undefined
          ? {
            bodyUpdatedBy: item.bodyUpdatedBy,
            bodyUpdatedAt: item.bodyUpdatedAt,
          }
          : {}),
      };
      if (
        meta.titleUpdatedBy !== undefined ||
        meta.bodyUpdatedBy !== undefined
      ) {
        this.#topicMetaByEntityId.set(entityId, meta);
      }

      const targetSeq = simulatedSeq + 1;
      const topicTuple = buildTopicEncodedTuple({
        relationId: TOPIC_REL_ID,
        primaryKey: entityId,
        values: [
          entityId,
          BigInt(item.numericId),
          item.title,
          item.body,
          item.author.kind,
          item.author.name,
          item.author.principalDid,
          item.createdAt,
          item.lastActivityAt,
          conf,
          JSON.stringify(meta),
        ],
        seq: targetSeq,
        confId,
        integId: authorIntegId,
        header: topicHeader,
        writerPlanHash: this.#boardBundle.planHash,
        issuerDid: item.author.principalDid,
      });
      stagedInserts.push({
        delta: { relationId: TOPIC_REL_ID, tuple: topicTuple, weight: 1 },
        actorDid: item.author.principalDid,
      });

      if (shortName !== undefined) {
        const nameTuple = this.#buildNameTuple(
          shortName,
          entityId,
          targetSeq,
          item.author.principalDid,
          authorIntegId,
        );
        stagedInserts.push({
          delta: {
            relationId: TOPIC_NAMES_REL_ID,
            tuple: nameTuple,
            weight: 1,
          },
          actorDid: item.author.principalDid,
        });
      }

      let topicActiveLinks = 0;
      const linkMap = new Map<string, TopicLink>();
      for (const link of item.links) {
        importedLinks += 1;
        if (link.removedAt) {
          retractedLinks += 1;
        } else {
          activeLinks += 1;
          topicActiveLinks += 1;
        }
        linkMap.set(link.id, link);
        this.#linkSeq += 1;
        const linkIntegId = getAuthoredIntegId(link.addedBy.principalDid);
        const linkHeader = createRowLabelHeader({
          declaredConfId: PUBLIC_CONF_ID,
          declaredIntegId: linkIntegId,
          derivedConfId: PUBLIC_CONF_ID,
          derivedIntegId: linkIntegId,
          shapeConfId: PUBLIC_CONF_ID,
          linkCarriedConfId: PUBLIC_CONF_ID,
        });
        const linkTuple = buildTopicEncodedTuple({
          relationId: LINK_REL_ID,
          primaryKey: link.id,
          values: [
            link.id,
            entityId,
            link.kind,
            normalizeSnapshotUrl(link.url),
            link.label,
            JSON.stringify(link.addedBy),
            link.addedAt,
            link.removedAt ?? "",
          ],
          seq: simulatedSeq + 1,
          confId: PUBLIC_CONF_ID,
          integId: linkIntegId,
          header: linkHeader,
          writerPlanHash: this.#detailBundle.planHash,
          issuerDid: link.addedBy.principalDid,
        });
        stagedInserts.push({
          delta: { relationId: LINK_REL_ID, tuple: linkTuple, weight: 1 },
          actorDid: link.addedBy.principalDid,
        });
      }
      if (linkMap.size > 0) {
        this.#linksByEntityId.set(entityId, linkMap);
        this.#linksArrayCache.set(entityId, [...linkMap.values()]);
      }

      const bodyMentions = extractAllTopMentionsWithWasm(
        this.#wasmEngine,
        item.body,
      );
      this.#bodyMentionsByEntityId.set(entityId, bodyMentions);
      const proseTargets = new Map<
        string,
        {
          readonly targetDisplayId: string;
          readonly issuerDid: string;
          readonly excerpt: string;
        }
      >();
      for (const ref of bodyMentions) {
        const targetEntityId = this.#resolveOrMintMentionEntityId(ref);
        if (
          targetEntityId !== entityId &&
          !proseTargets.has(targetEntityId)
        ) {
          proseTargets.set(targetEntityId, {
            targetDisplayId: this.#displayIdOf(targetEntityId, ref),
            issuerDid: item.author.principalDid,
            excerpt: item.body.slice(0, 120),
          });
        }
      }

      let topicActiveComments = 0;
      const commentMap = new Map<string, TopicComment>();
      for (const comment of item.comments) {
        importedComments += 1;
        totalMarkdownBytes += UTF8_ENCODER.encode(comment.body).byteLength;
        if (comment.removedAt) {
          retractedComments += 1;
        } else {
          activeComments += 1;
          topicActiveComments += 1;
        }
        commentMap.set(comment.id, comment);
        this.#commentSeq += 1;

        const commentMentions = extractAllTopMentionsWithWasm(
          this.#wasmEngine,
          comment.body,
        );
        this.#commentMentionsById.set(comment.id, commentMentions);
        if (!comment.removedAt) {
          for (const ref of commentMentions) {
            const targetEntityId = this.#resolveOrMintMentionEntityId(ref);
            if (
              targetEntityId !== entityId &&
              !proseTargets.has(targetEntityId)
            ) {
              proseTargets.set(targetEntityId, {
                targetDisplayId: this.#displayIdOf(targetEntityId, ref),
                issuerDid: comment.author.principalDid,
                excerpt: comment.body.slice(0, 120),
              });
            }
          }
        }

        const cIntegId = getAuthoredIntegId(comment.author.principalDid);
        const cHeader = createRowLabelHeader({
          declaredConfId: PUBLIC_CONF_ID,
          declaredIntegId: cIntegId,
          derivedConfId: PUBLIC_CONF_ID,
          derivedIntegId: cIntegId,
          shapeConfId: PUBLIC_CONF_ID,
          linkCarriedConfId: PUBLIC_CONF_ID,
        });
        const commentTuple = buildTopicEncodedTuple({
          relationId: COMMENT_REL_ID,
          primaryKey: comment.id,
          values: [
            comment.id,
            entityId,
            comment.body,
            JSON.stringify(comment.author),
            comment.createdAt,
            comment.editedAt ?? "",
            comment.removedAt ?? "",
          ],
          seq: simulatedSeq + 1,
          confId: PUBLIC_CONF_ID,
          integId: cIntegId,
          header: cHeader,
          writerPlanHash: this.#detailBundle.planHash,
          issuerDid: comment.author.principalDid,
        });
        stagedInserts.push({
          delta: { relationId: COMMENT_REL_ID, tuple: commentTuple, weight: 1 },
          actorDid: comment.author.principalDid,
        });
      }
      if (commentMap.size > 0) {
        this.#commentsByEntityId.set(entityId, commentMap);
        this.#commentsArrayCache.set(entityId, [...commentMap.values()]);
      }

      this.#summariesByEntityId.set(entityId, {
        entityId,
        ...(shortName !== undefined ? { shortName } : {}),
        numericId: item.numericId,
        title: item.title,
        lastActivityAt: item.lastActivityAt,
        commentCount: topicActiveComments,
        linkCount: topicActiveLinks,
        confidentiality: conf,
      });

      const sourceDisplayId = shortName !== undefined
        ? `top/${shortName}`
        : entityId;
      const explicitSet = new Set<string>();
      for (const rawTarget of item.mentions) {
        const targetEntityId = this.#resolveOrMintMentionEntityId(rawTarget);
        if (targetEntityId === entityId || explicitSet.has(targetEntityId)) {
          continue;
        }
        explicitSet.add(targetEntityId);
        explicitCrossrefs += 1;
        const targetDisplayId = this.#displayIdOf(targetEntityId, rawTarget);
        const statementId = `explicit:${entityId}->${targetEntityId}`;
        const record: TopicCrossrefRecord = {
          statementId,
          sourceTopicId: sourceDisplayId,
          sourceEntityId: entityId,
          sourceTitle: item.title,
          targetTopicId: targetDisplayId,
          targetEntityId,
          issuerDid: item.author.principalDid,
          kind: "explicit-mention",
          confidentiality: conf,
          excerpt: item.title,
        };
        crossrefInputs.push({
          universeId: TOPICS_UNIVERSE_ID,
          relationId: CROSSREF_REL_ID,
          subject: topicCapRef(
            this.#store.spaceDid,
            entityId,
            confId,
            authorIntegId,
          ),
          target: topicCapRef(this.#store.spaceDid, targetEntityId),
          issuerDid: item.author.principalDid,
          statementId,
          payload: JSON.stringify(record),
          payloadConfId: confId,
          payloadIntegId: authorIntegId,
          pcConfId: confId,
          pcIntegId: authorIntegId,
          actorContext: makeTopicActorContext(item.author.principalDid, nowSec),
          writerPlanHash: this.#detailBundle.planHash,
        });
      }
      if (explicitSet.size > 0) {
        this.#explicitMentions.set(entityId, explicitSet);
      }

      for (const [targetEntityId, info] of proseTargets) {
        proseCrossrefs += 1;
        const issuerIntegId = getAuthoredIntegId(info.issuerDid);
        const statementId = `prose:${entityId}->${targetEntityId}`;
        const record: TopicCrossrefRecord = {
          statementId,
          sourceTopicId: sourceDisplayId,
          sourceEntityId: entityId,
          sourceTitle: item.title,
          targetTopicId: info.targetDisplayId,
          targetEntityId,
          issuerDid: info.issuerDid,
          kind: "prose-mention",
          confidentiality: conf,
          excerpt: info.excerpt,
        };
        crossrefInputs.push({
          universeId: TOPICS_UNIVERSE_ID,
          relationId: CROSSREF_REL_ID,
          subject: topicCapRef(
            this.#store.spaceDid,
            entityId,
            confId,
            issuerIntegId,
          ),
          target: topicCapRef(this.#store.spaceDid, targetEntityId),
          issuerDid: info.issuerDid,
          statementId,
          payload: JSON.stringify(record),
          payloadConfId: confId,
          payloadIntegId: issuerIntegId,
          pcConfId: confId,
          pcIntegId: issuerIntegId,
          actorContext: makeTopicActorContext(info.issuerDid, nowSec),
          writerPlanHash: this.#detailBundle.planHash,
        });
      }
    }

    this.#counterTuple = this.#buildCounterTuple(
      BigInt(maxNumericId),
      simulatedSeq + 1,
      ALICE_DID,
    );
    stagedInserts.push({
      delta: {
        relationId: TOPIC_COUNTER_REL_ID,
        tuple: this.#counterTuple,
        weight: 1,
      },
      actorDid: ALICE_DID,
    });

    stagedInserts.sort((a, b) => {
      if (a.delta.relationId !== b.delta.relationId) {
        return a.delta.relationId - b.delta.relationId;
      }
      return a.delta.tuple.primaryKey < b.delta.tuple.primaryKey
        ? -1
        : a.delta.tuple.primaryKey > b.delta.tuple.primaryKey
        ? 1
        : 0;
    });
    for (const entry of stagedInserts) {
      pushSpaceDelta(entry.delta, entry.actorDid);
    }

    this.#clockMs = maxActivityMs;
    this.#sortedSummariesCache = undefined;

    if (waves.length > 0) {
      this.#store.commitGroup(waves, workCounters);
    }
    if (crossrefInputs.length > 0) {
      this.#universe.commitStatementBatch(crossrefInputs, workCounters);
    }

    const elapsedMs = performance.now() - t0;
    const importedTopics = snapshot.topics.length;
    return {
      importedTopics,
      maxNumericId,
      nextSeqNumber: this.nextSeqNumber,
      importedComments,
      activeComments,
      retractedComments,
      importedLinks,
      activeLinks,
      retractedLinks,
      explicitCrossrefs,
      proseCrossrefs,
      totalCrossrefs: explicitCrossrefs + proseCrossrefs,
      totalMarkdownBytes,
      elapsedMs,
      perTopicUs: importedTopics > 0 ? (elapsedMs * 1000) / importedTopics : 0,
      counters: workCounters,
    };
  }

  /** Seeds `count` synthetic topics via `commitGroup` for scale benchmarks. */
  seedBulkTopics(
    count: number,
    counters?: WorkCounters,
    options?: { readonly archived?: boolean },
  ): number {
    if (count <= 0) return 0;
    const waves: CommitWaveInput[] = [];
    let currentDeltas: ZSetDelta[] = [];
    let simulatedSeq = this.#store.headSeq();
    let archiveClockMs = Date.UTC(2024, 0, 1, 0, 0, 0);
    const aliceIntegId = this.#internAuthoredBy(ALICE_DID);
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: aliceIntegId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: aliceIntegId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });

    const pushDelta = (delta: ZSetDelta): void => {
      if (currentDeltas.length === 0 || currentDeltas.length >= 512) {
        simulatedSeq += 1;
        currentDeltas = [];
        waves.push({
          eventId: `ev-topic-bulk-${this.#eventSeq++}`,
          actorDid: ALICE_DID,
          timeSec: Math.floor(this.#clockMs / 1000),
          partition: { kind: "space" },
          deltas: currentDeltas,
          stagedOutboxIntents: [],
        });
      }
      currentDeltas.push(delta);
    };

    const prevCounter = this.#counterTuple;
    let nextNum = slotNum(prevCounter, 1);

    for (let i = 0; i < count; i++) {
      nextNum += 1;
      const shortName = String(nextNum);
      const entityId = mintEntityId(
        this.#wasmEngine,
        this.#store.spaceDid,
        "topic:bulk",
        this.#topicMintSeq++,
      );
      this.#entityIdByShortName.set(shortName, entityId);
      this.#shortNameByEntityId.set(entityId, shortName);

      const ts = options?.archived
        ? new Date(archiveClockMs).toISOString()
        : new Date(this.#clockMs).toISOString();
      if (options?.archived) {
        archiveClockMs += 1000;
      } else {
        this.#clockMs += 1000;
      }

      const displayId = `top/${shortName}`;
      const title = `Scale Topic ${displayId}`;
      const body = `Synthetic scale benchmark body for ${displayId}`;
      const fullTuple = buildTopicEncodedTuple({
        relationId: TOPIC_REL_ID,
        primaryKey: entityId,
        values: [
          entityId,
          BigInt(nextNum),
          title,
          body,
          "agent",
          "bench-bot",
          ALICE_DID,
          ts,
          ts,
          "public",
          "{}",
        ],
        seq: simulatedSeq + 1,
        confId: PUBLIC_CONF_ID,
        integId: aliceIntegId,
        header,
        writerPlanHash: this.#boardBundle.planHash,
        issuerDid: ALICE_DID,
      });
      pushDelta({
        relationId: TOPIC_REL_ID,
        tuple: fullTuple,
        weight: 1,
      });

      const nameTuple = this.#buildNameTuple(
        shortName,
        entityId,
        simulatedSeq + 1,
        ALICE_DID,
        aliceIntegId,
      );
      pushDelta({
        relationId: TOPIC_NAMES_REL_ID,
        tuple: nameTuple,
        weight: 1,
      });

      this.#summariesByEntityId.set(entityId, {
        entityId,
        shortName,
        numericId: nextNum,
        title,
        lastActivityAt: ts,
        commentCount: 0,
        linkCount: 0,
        confidentiality: "public",
      });
      this.#bodyMentionsByEntityId.set(entityId, []);
    }

    const nextCounter = this.#buildCounterTuple(
      BigInt(nextNum),
      simulatedSeq + 1,
      ALICE_DID,
    );
    pushDelta({
      relationId: TOPIC_COUNTER_REL_ID,
      tuple: prevCounter,
      weight: -1,
    });
    pushDelta({
      relationId: TOPIC_COUNTER_REL_ID,
      tuple: nextCounter,
      weight: 1,
    });
    this.#counterTuple = nextCounter;

    this.#sortedSummariesCache = undefined;
    this.#store.commitGroup(waves, counters ?? createWorkCounters());
    return count;
  }

  #internAuthoredBy(principalDid: string): IntegRecordId {
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [authoredByAtom(principalDid)],
    });
  }

  #buildCounterTuple(
    seqValue: bigint,
    seq: number,
    actorDid: string,
  ): StoredTuple {
    const integId = this.#internAuthoredBy(actorDid);
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    return buildTopicEncodedTuple({
      relationId: TOPIC_COUNTER_REL_ID,
      primaryKey: NAMES_COUNTER_KEY,
      values: [NAMES_COUNTER_KEY, seqValue],
      seq,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#boardBundle.planHash,
      issuerDid: actorDid,
    });
  }

  #buildNameTuple(
    shortName: string,
    entityId: string,
    seq: number,
    actorDid: string,
    integId: IntegRecordId,
  ): StoredTuple {
    const memberCap = topicCapRef(
      this.#store.spaceDid,
      entityId,
      PUBLIC_CONF_ID,
      integId,
    );
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    return buildTopicEncodedTuple({
      relationId: TOPIC_NAMES_REL_ID,
      primaryKey: shortName,
      values: [shortName, memberCap],
      seq,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#boardBundle.planHash,
      issuerDid: actorDid,
    });
  }

  #displayIdOf(entityId: string, fallbackRef?: string): string {
    const shortName = this.#shortNameByEntityId.get(entityId);
    if (shortName !== undefined) {
      return `top/${shortName}`;
    }
    if (fallbackRef !== undefined && fallbackRef.startsWith("top/")) {
      return fallbackRef;
    }
    return entityId;
  }

  #resolveOrMintMentionEntityId(ref: string): string {
    const resolved = this.resolveTopicEntityId(ref);
    if (resolved !== undefined) {
      return resolved;
    }
    const clean = ref.startsWith("@") ? ref.slice(1).trim() : ref.trim();
    if (isOpaqueEntityId(clean)) {
      return normalizeEntityId(clean);
    }
    return mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      `dangling-mention:${clean}`,
      0,
    );
  }

  #getSortedSummaries(): readonly IndexedTopicSummary[] {
    if (this.#sortedSummariesCache === undefined) {
      this.#sortedSummariesCache = [...this.#summariesByEntityId.values()].sort(
        (a, b) =>
          b.lastActivityAt !== a.lastActivityAt
            ? b.lastActivityAt.localeCompare(a.lastActivityAt)
            : b.numericId !== a.numericId
            ? b.numericId - a.numericId
            : b.entityId.localeCompare(a.entityId),
      );
    }
    return this.#sortedSummariesCache;
  }

  #getLinksArray(entityId: string): readonly TopicLink[] {
    const cached = this.#linksArrayCache.get(entityId);
    if (cached !== undefined) return cached;
    const map = this.#linksByEntityId.get(entityId);
    if (!map || map.size === 0) return [];
    const arr = [...map.values()];
    this.#linksArrayCache.set(entityId, arr);
    return arr;
  }

  #getCommentsArray(entityId: string): readonly TopicComment[] {
    const cached = this.#commentsArrayCache.get(entityId);
    if (cached !== undefined) return cached;
    const map = this.#commentsByEntityId.get(entityId);
    if (!map || map.size === 0) return [];
    const arr = [...map.values()];
    this.#commentsArrayCache.set(entityId, arr);
    return arr;
  }

  #getActiveMentionsArray(entityId: string): readonly string[] {
    const cached = this.#activeMentionsCache.get(entityId);
    if (cached !== undefined) return cached;
    const set = new Set<string>();
    for (const targetEntityId of this.#explicitMentions.get(entityId) ?? []) {
      set.add(this.#displayIdOf(targetEntityId));
    }
    for (const ref of this.#bodyMentionsByEntityId.get(entityId) ?? []) {
      set.add(ref);
    }
    const commentsMap = this.#commentsByEntityId.get(entityId);
    if (commentsMap) {
      for (const comment of commentsMap.values()) {
        if (comment.removedAt) continue;
        for (const ref of this.#commentMentionsById.get(comment.id) ?? []) {
          set.add(ref);
        }
      }
    }
    const arr = [...set];
    this.#activeMentionsCache.set(entityId, arr);
    return arr;
  }

  #hydrateIndexesFromStore(): void {
    this.#entityIdByShortName.clear();
    this.#shortNameByEntityId.clear();
    let maxIntegId = 0;
    const principalByIntegId = new Map<IntegRecordId, string>();

    for (const nt of this.#store.scanRelation(TOPIC_NAMES_REL_ID)) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(nt, undefined, principalByIntegId),
      );
      const shortName = slotStr(nt, 0);
      const cap = slotCap(nt, 1);
      if (shortName.length > 0 && cap !== undefined) {
        this.#entityIdByShortName.set(shortName, cap.handleId);
        this.#shortNameByEntityId.set(cap.handleId, shortName);
      }
    }

    let maxNum = 0;
    for (const lt of this.#store.scanRelation(LINK_REL_ID)) {
      const entityId = slotStr(lt, 1);
      const removedAt = slotOptStr(lt, 7);
      const addedBy = parseTopicAuthor(slotStr(lt, 5));
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(lt, addedBy.principalDid, principalByIntegId),
      );
      const link: TopicLink = {
        id: slotStr(lt, 0),
        kind: slotStr(lt, 2),
        url: slotStr(lt, 3),
        label: slotStr(lt, 4),
        addedBy,
        addedAt: slotStr(lt, 6),
        ...(removedAt !== undefined ? { removedAt } : {}),
      };
      const map = this.#linksByEntityId.get(entityId) ?? new Map();
      map.set(link.id, link);
      this.#linksByEntityId.set(entityId, map);
      this.#linkSeq += 1;
    }

    for (const ct of this.#store.scanRelation(COMMENT_REL_ID)) {
      const entityId = slotStr(ct, 1);
      const editedAt = slotOptStr(ct, 5);
      const removedAt = slotOptStr(ct, 6);
      const author = parseTopicAuthor(slotStr(ct, 3));
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(ct, author.principalDid, principalByIntegId),
      );
      const comment: TopicComment = {
        id: slotStr(ct, 0),
        body: slotStr(ct, 2),
        author,
        createdAt: slotStr(ct, 4),
        ...(editedAt !== undefined ? { editedAt } : {}),
        ...(removedAt !== undefined ? { removedAt } : {}),
      };
      const map = this.#commentsByEntityId.get(entityId) ?? new Map();
      map.set(comment.id, comment);
      this.#commentsByEntityId.set(entityId, map);
      this.#commentMentionsById.set(
        comment.id,
        extractAllTopMentionsWithWasm(this.#wasmEngine, comment.body),
      );
      this.#commentSeq += 1;
    }

    for (const tt of this.#store.scanRelation(TOPIC_REL_ID)) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(tt, slotStr(tt, 6), principalByIntegId),
      );
      const entityId = slotStr(tt, 0);
      const numericId = slotNum(tt, 1);
      if (numericId > maxNum) maxNum = numericId;
      const shortName = this.#shortNameByEntityId.get(entityId) ??
        (numericId > 0 ? String(numericId) : undefined);
      if (shortName !== undefined) {
        this.#entityIdByShortName.set(shortName, entityId);
        this.#shortNameByEntityId.set(entityId, shortName);
      }

      const body = slotStr(tt, 3);
      this.#bodyMentionsByEntityId.set(
        entityId,
        extractAllTopMentionsWithWasm(this.#wasmEngine, body),
      );
      const metaRaw = slotStr(tt, 10);
      if (metaRaw && metaRaw !== "{}") {
        try {
          const parsedMeta: unknown = JSON.parse(metaRaw);
          if (isObjectNotArray(parsedMeta)) {
            this.#topicMetaByEntityId.set(entityId, {
              ...(parsedMeta.titleUpdatedBy !== undefined
                ? {
                  titleUpdatedBy: parseSnapshotAuthor(
                    parsedMeta.titleUpdatedBy,
                  ),
                  titleUpdatedAt: typeof parsedMeta.titleUpdatedAt === "string"
                    ? parsedMeta.titleUpdatedAt
                    : undefined,
                }
                : {}),
              ...(parsedMeta.bodyUpdatedBy !== undefined
                ? {
                  bodyUpdatedBy: parseSnapshotAuthor(parsedMeta.bodyUpdatedBy),
                  bodyUpdatedAt: typeof parsedMeta.bodyUpdatedAt === "string"
                    ? parsedMeta.bodyUpdatedAt
                    : undefined,
                }
                : {}),
            });
          }
        } catch {
          // Ignore malformed persisted metadata JSON.
        }
      }
      let activeCommentCount = 0;
      for (const c of this.#commentsByEntityId.get(entityId)?.values() ?? []) {
        if (!c.removedAt) activeCommentCount += 1;
      }
      let activeLinkCount = 0;
      for (const l of this.#linksByEntityId.get(entityId)?.values() ?? []) {
        if (!l.removedAt) activeLinkCount += 1;
      }
      this.#summariesByEntityId.set(entityId, {
        entityId,
        ...(shortName !== undefined ? { shortName } : {}),
        numericId,
        title: slotStr(tt, 2),
        lastActivityAt: slotStr(tt, 8),
        commentCount: activeCommentCount,
        linkCount: activeLinkCount,
        confidentiality: toConfidentiality(slotStr(tt, 9)),
      });
    }

    for (const xt of this.#store.scanRelation(CROSSREF_REL_ID)) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(xt, xt.issuerDid, principalByIntegId),
      );
    }

    const storedCounter = this.#store.getTuple(
      TOPIC_COUNTER_REL_ID,
      NAMES_COUNTER_KEY,
    );
    if (storedCounter) {
      maxIntegId = Math.max(
        maxIntegId,
        recordTupleIntegPrincipal(
          storedCounter,
          storedCounter.issuerDid,
          principalByIntegId,
        ),
      );
      this.#counterTuple = storedCounter;
    } else {
      this.#counterTuple = this.#buildCounterTuple(
        BigInt(maxNum),
        this.#store.headSeq(),
        ALICE_DID,
      );
    }
    hydratePersistedIntegTable(
      this.#cfcEngine.integTable,
      maxIntegId,
      principalByIntegId,
    );
    this.#sortedSummariesCache = undefined;
  }

  #displayBoundaryFor(principalDid: string): BoundaryProfile {
    const atoms = [
      cfcAtom.user(principalDid),
      cfcAtom.personalSpace(principalDid),
      ...(this.#hasTeamEngClearance(principalDid)
        ? [cfcAtom.concept(TEAM_ENG_CONCEPT)]
        : []),
    ];
    const ceilingConfId = this.#cfcEngine.confInterner.intern(atoms);
    return {
      boundaryProfileId: `topics:display:${principalDid}:${ceilingConfId}`,
      sinkClass: "display",
      sinkName: "render",
      fieldRole: "content",
      ceilingConfId,
    };
  }

  #hasTeamEngClearance(principalDid: string): boolean {
    if (this.#profiles) {
      return this.#profiles.hasTeamEngClearance(principalDid);
    }
    return principalDid === ALICE_DID || principalDid === BOB_DID;
  }

  #resolveAuthor(actorDid: string, agentName?: string): TopicAuthor {
    const face = this.#profiles?.profileFace(actorDid);
    if (agentName && agentName.trim().length > 0) {
      return {
        kind: "agent",
        name: `${agentName.trim()} (${face?.name ?? actorDid})`,
        principalDid: actorDid,
        ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
      };
    }
    return {
      kind: face ? "person" : "legacy",
      name: face?.name ?? actorDid,
      principalDid: actorDid,
      ...(face?.avatar !== undefined ? { avatar: face.avatar } : {}),
    };
  }

  #createTopicInternal(input: {
    readonly title: string;
    readonly body: string;
    readonly author: TopicAuthor;
    readonly confidentiality: "public" | "team-eng";
    readonly numbered: boolean;
    readonly explicitEntityId?: string;
    readonly skipProseCommit?: boolean;
    readonly counters?: WorkCounters;
  }): TopicRecord {
    const entityId = input.explicitEntityId !== undefined
      ? normalizeEntityId(input.explicitEntityId)
      : mintEntityId(
        this.#wasmEngine,
        this.#store.spaceDid,
        "topic",
        this.#topicMintSeq++,
      );

    let shortName: string | undefined;
    let numericId = 0;
    const extraDeltas: ZSetDelta[] = [];
    const nextSeq = this.#store.headSeq() + 1;
    const authorIntegId = this.#internAuthoredBy(input.author.principalDid);

    if (input.numbered) {
      const allocOut = this.#wasmEngine.executeFunction({
        func: NEXT_TOPIC_SEQ_SSA,
        eventId: `ev-topic-seq-${this.#eventSeq}`,
        commitSeq: nextSeq,
        args: [],
        baseTuples: [this.#counterTuple],
      });
      if (!allocOut.ok || allocOut.writtenTuples.length !== 1) {
        throw new Error(
          allocOut.fault?.message ?? "WASM transactional counter alloc failed",
        );
      }
      const nextVal = allocOut.returnValue?.value;
      numericId = typeof nextVal === "bigint" ? Number(nextVal) : 0;
      shortName = String(numericId);

      const updatedCounter = this.#buildCounterTuple(
        BigInt(numericId),
        nextSeq,
        input.author.principalDid,
      );
      extraDeltas.push(
        {
          relationId: TOPIC_COUNTER_REL_ID,
          tuple: this.#counterTuple,
          weight: -1,
        },
        {
          relationId: TOPIC_COUNTER_REL_ID,
          tuple: updatedCounter,
          weight: 1,
        },
      );
      this.#counterTuple = updatedCounter;

      const nameTuple = this.#buildNameTuple(
        shortName,
        entityId,
        nextSeq,
        input.author.principalDid,
        authorIntegId,
      );
      extraDeltas.push({
        relationId: TOPIC_NAMES_REL_ID,
        tuple: nameTuple,
        weight: 1,
      });
      this.#entityIdByShortName.set(shortName, entityId);
      this.#shortNameByEntityId.set(entityId, shortName);
    }

    const nowIso = this.#tickIso();
    const bodyMentions = extractAllTopMentionsWithWasm(
      this.#wasmEngine,
      input.body,
    );
    this.#bodyMentionsByEntityId.set(entityId, bodyMentions);

    this.#writeTopicTuple({
      entityId,
      shortName,
      numericId,
      title: input.title,
      body: input.body,
      authorKind: input.author.kind,
      authorName: input.author.name,
      authorDid: input.author.principalDid,
      createdAt: nowIso,
      lastActivityAt: nowIso,
      confidentiality: input.confidentiality,
      actorDid: input.author.principalDid,
      extraDeltas,
      counters: input.counters,
    });

    if (!input.skipProseCommit) {
      this.#commitProseMentions({
        sourceEntityId: entityId,
        sourceTitle: input.title,
        issuerDid: input.author.principalDid,
        targets: bodyMentions,
        excerptText: input.body,
        confidentiality: input.confidentiality,
        counters: input.counters,
      });
    }
    return this.getTopic(entityId, input.author.principalDid)!;
  }

  #commitProseMentions(input: {
    readonly sourceEntityId: string;
    readonly sourceTitle: string;
    readonly issuerDid: string;
    readonly targets: readonly string[];
    readonly excerptText: string;
    readonly confidentiality: "public" | "team-eng";
    readonly counters?: WorkCounters;
  }): void {
    for (const rawTargetRef of input.targets) {
      const targetEntityId = this.#resolveOrMintMentionEntityId(rawTargetRef);
      if (targetEntityId === input.sourceEntityId) continue;
      this.#commitMentionStatement({
        sourceEntityId: input.sourceEntityId,
        sourceTitle: input.sourceTitle,
        targetEntityId,
        targetDisplayOverride: rawTargetRef,
        issuerDid: input.issuerDid,
        statementId: `prose:${input.sourceEntityId}->${targetEntityId}`,
        kind: "prose-mention",
        confidentiality: input.confidentiality,
        excerpt: input.excerptText.slice(0, 120),
        counters: input.counters,
      });
    }
  }

  #commitMentionStatement(input: {
    readonly sourceEntityId: string;
    readonly sourceDisplayOverride?: string;
    readonly sourceTitle: string;
    readonly targetEntityId: string;
    readonly targetDisplayOverride?: string;
    readonly issuerDid: string;
    readonly statementId: string;
    readonly kind: TopicCrossrefRecord["kind"];
    readonly confidentiality: TopicCrossrefRecord["confidentiality"];
    readonly excerpt: string;
    readonly counters?: WorkCounters;
  }): void {
    const payloadConfId = input.confidentiality === "private"
      ? this.#alicePrivateConfId
      : input.confidentiality === "team-eng"
      ? this.#teamEngConfId
      : PUBLIC_CONF_ID;
    const authoredIntegId = this.#internAuthoredBy(input.issuerDid);
    const sourceTopicId = input.sourceDisplayOverride ??
      this.#displayIdOf(input.sourceEntityId);
    const targetTopicId = this.#displayIdOf(
      input.targetEntityId,
      input.targetDisplayOverride,
    );
    const record: TopicCrossrefRecord = {
      statementId: input.statementId,
      sourceTopicId,
      sourceEntityId: input.sourceEntityId,
      sourceTitle: input.sourceTitle,
      targetTopicId,
      targetEntityId: input.targetEntityId,
      issuerDid: input.issuerDid,
      kind: input.kind,
      confidentiality: input.confidentiality,
      excerpt: input.excerpt,
    };
    const res = this.#universe.commitStatement({
      universeId: TOPICS_UNIVERSE_ID,
      relationId: CROSSREF_REL_ID,
      subject: topicCapRef(
        this.#store.spaceDid,
        input.sourceEntityId,
        payloadConfId,
        authoredIntegId,
      ),
      target: topicCapRef(this.#store.spaceDid, input.targetEntityId),
      issuerDid: input.issuerDid,
      statementId: input.statementId,
      payload: JSON.stringify(record),
      payloadConfId,
      payloadIntegId: authoredIntegId,
      pcConfId: payloadConfId,
      pcIntegId: authoredIntegId,
      actorContext: makeTopicActorContext(
        input.issuerDid,
        Math.floor(this.#clockMs / 1000),
      ),
      writerPlanHash: this.#detailBundle.planHash,
      counters: input.counters,
    });
    if (!res.permitted) {
      throw new Error(`Statement commit refused: ${res.reason}`);
    }
  }

  #requireTopicTuple(topicRef: string): StoredTuple {
    const entityId = this.resolveTopicEntityId(topicRef);
    if (!entityId) {
      throw new Error(`Topic ${topicRef} not found`);
    }
    const tuple = this.#store.getTuple(TOPIC_REL_ID, entityId);
    if (!tuple) {
      throw new Error(`Topic ${topicRef} not found`);
    }
    return tuple;
  }

  #tickIso(): string {
    const iso = new Date(this.#clockMs).toISOString();
    this.#clockMs += 1000;
    return iso;
  }

  #touchTopicActivity(
    existing: StoredTuple,
    lastActivityAt: string,
    actorDid: string,
    counters?: WorkCounters,
  ): void {
    const entityId = existing.primaryKey;
    this.#writeTopicTuple({
      entityId,
      shortName: this.#shortNameByEntityId.get(entityId),
      numericId: slotNum(existing, 1),
      title: slotStr(existing, 2),
      body: slotStr(existing, 3),
      authorKind: toAuthorKind(slotStr(existing, 4)),
      authorName: slotStr(existing, 5),
      authorDid: slotStr(existing, 6),
      createdAt: slotStr(existing, 7),
      lastActivityAt,
      confidentiality: toConfidentiality(slotStr(existing, 9)),
      actorDid,
      counters,
    });
  }

  #writeTopicTuple(input: {
    readonly entityId: string;
    readonly shortName?: string;
    readonly numericId: number;
    readonly title: string;
    readonly body: string;
    readonly authorKind: TopicAuthor["kind"];
    readonly authorName: string;
    readonly authorDid: string;
    readonly createdAt: string;
    readonly lastActivityAt: string;
    readonly confidentiality: "public" | "team-eng";
    readonly actorDid: string;
    readonly extraDeltas?: readonly ZSetDelta[];
    readonly counters?: WorkCounters;
  }): void {
    const confId = input.confidentiality === "team-eng"
      ? this.#teamEngConfId
      : PUBLIC_CONF_ID;
    const integId = this.#internAuthoredBy(input.authorDid);
    const values = [
      input.entityId,
      BigInt(input.numericId),
      input.title,
      input.body,
      input.authorKind,
      input.authorName,
      input.authorDid,
      input.createdAt,
      input.lastActivityAt,
      input.confidentiality,
      JSON.stringify(this.#topicMetaByEntityId.get(input.entityId) ?? {}),
    ];
    const header = createRowLabelHeader({
      declaredConfId: confId,
      declaredIntegId: integId,
      derivedConfId: confId,
      derivedIntegId: integId,
      shapeConfId: confId,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildTopicEncodedTuple({
      relationId: TOPIC_REL_ID,
      primaryKey: input.entityId,
      values,
      seq: this.#store.headSeq() + 1,
      confId,
      integId,
      header,
      writerPlanHash: this.#boardBundle.planHash,
      issuerDid: input.actorDid,
    });
    const existing = this.#store.getTuple(TOPIC_REL_ID, input.entityId);
    const deltas: ZSetDelta[] = existing
      ? [
        ...(input.extraDeltas ?? []),
        { relationId: TOPIC_REL_ID, tuple: existing, weight: -1 },
        { relationId: TOPIC_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [
        ...(input.extraDeltas ?? []),
        { relationId: TOPIC_REL_ID, tuple: fullTuple, weight: 1 },
      ];

    this.#store.commitWave(
      {
        eventId: `ev-topic-${this.#eventSeq++}`,
        actorDid: input.actorDid,
        timeSec: Math.floor(this.#clockMs / 1000),
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      input.counters ?? createWorkCounters(),
    );

    const prevSummary = this.#summariesByEntityId.get(input.entityId);
    this.#summariesByEntityId.set(input.entityId, {
      entityId: input.entityId,
      ...(input.shortName !== undefined ? { shortName: input.shortName } : {}),
      numericId: input.numericId,
      title: input.title,
      lastActivityAt: input.lastActivityAt,
      commentCount: prevSummary?.commentCount ?? 0,
      linkCount: prevSummary?.linkCount ?? 0,
      confidentiality: input.confidentiality,
    });
    this.#sortedSummariesCache = undefined;
  }

  #writeLinkTuple(entityId: string, link: TopicLink, actorDid: string): void {
    const integId = this.#internAuthoredBy(actorDid);
    const values = [
      link.id,
      entityId,
      link.kind,
      link.url,
      link.label,
      JSON.stringify(link.addedBy),
      link.addedAt,
      link.removedAt ?? "",
    ];
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildTopicEncodedTuple({
      relationId: LINK_REL_ID,
      primaryKey: link.id,
      values,
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#detailBundle.planHash,
      issuerDid: actorDid,
    });
    const existing = this.#store.getTuple(LINK_REL_ID, link.id);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: LINK_REL_ID, tuple: existing, weight: -1 },
        { relationId: LINK_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: LINK_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave({
      eventId: `ev-topic-link-${this.#eventSeq++}`,
      actorDid,
      timeSec: Math.floor(this.#clockMs / 1000),
      partition: { kind: "space" },
      deltas,
      stagedOutboxIntents: [],
    });

    const map = this.#linksByEntityId.get(entityId) ?? new Map();
    map.set(link.id, link);
    this.#linksByEntityId.set(entityId, map);
    this.#linksArrayCache.delete(entityId);
    const summary = this.#summariesByEntityId.get(entityId);
    if (summary) {
      let activeLinkCount = 0;
      for (const l of map.values()) {
        if (!l.removedAt) activeLinkCount += 1;
      }
      this.#summariesByEntityId.set(entityId, {
        ...summary,
        linkCount: activeLinkCount,
      });
      this.#sortedSummariesCache = undefined;
    }
  }

  #writeCommentTuple(
    entityId: string,
    comment: TopicComment,
    actorDid: string,
    counters?: WorkCounters,
  ): void {
    const integId = this.#internAuthoredBy(actorDid);
    const values = [
      comment.id,
      entityId,
      comment.body,
      JSON.stringify(comment.author),
      comment.createdAt,
      comment.editedAt ?? "",
      comment.removedAt ?? "",
    ];
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildTopicEncodedTuple({
      relationId: COMMENT_REL_ID,
      primaryKey: comment.id,
      values,
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#detailBundle.planHash,
      issuerDid: actorDid,
    });
    const existing = this.#store.getTuple(COMMENT_REL_ID, comment.id);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: COMMENT_REL_ID, tuple: existing, weight: -1 },
        { relationId: COMMENT_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: COMMENT_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave(
      {
        eventId: `ev-topic-comment-${this.#eventSeq++}`,
        actorDid,
        timeSec: Math.floor(this.#clockMs / 1000),
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      counters ?? createWorkCounters(),
    );

    const map = this.#commentsByEntityId.get(entityId) ?? new Map();
    map.set(comment.id, comment);
    this.#commentsByEntityId.set(entityId, map);
    this.#commentsArrayCache.delete(entityId);
    const summary = this.#summariesByEntityId.get(entityId);
    if (summary) {
      let activeCommentCount = 0;
      for (const c of map.values()) {
        if (!c.removedAt) activeCommentCount += 1;
      }
      this.#summariesByEntityId.set(entityId, {
        ...summary,
        commentCount: activeCommentCount,
      });
      this.#sortedSummariesCache = undefined;
    }
  }

  #seedInitialTopics(): void {
    const seeds: readonly {
      readonly actorDid: string;
      readonly title: string;
      readonly body: string;
      readonly confidentiality: "public" | "team-eng";
    }[] = [
      {
        actorDid: ALICE_DID,
        title: "RFC: Compiled Relational Runtime for Common Fabric",
        body: [
          "Track compiler lowering, binary tuple storage, and incremental views.",
          "",
          "- See @top/7 for audited §8.17 backlinks.",
          "- Related UI surface rules in @top/5.",
        ].join("\n"),
        confidentiality: "public",
      },
      {
        actorDid: BOB_DID,
        title: "Lunch Poll: Three-Color Voting & Keyed Tuple Recast",
        body:
          "Green / yellow / red votes keyed per (profile, option) with timezone day rollover.",
        confidentiality: "public",
      },
      {
        actorDid: ALICE_DID,
        title: "FabriChat: Verified Group Rooms & Same-Name Disambiguation",
        body: "Covers #fabrichat-general, TeamEng group rooms, and 1:1 DMs.",
        confidentiality: "public",
      },
      {
        actorDid: ALICE_DID,
        title: "CFC §8.17 Confidentiality Lattice & Cleared Strata Audit",
        body:
          "TeamEng design memo referencing @top/7 and cross-space capabilities.",
        confidentiality: "team-eng",
      },
      {
        actorDid: CHARLIE_DID,
        title: "cf-* Lit Design Tokens & Editorial Light Theme",
        body:
          "Tokens shared across ProfileHome, Topics, Lunch Poll, and FabriChat.",
        confidentiality: "public",
      },
      {
        actorDid: BOB_DID,
        title: "ProfileHome: Owner-Protected Writes & ShareInbox",
        body:
          "Validates profileFace writer-principal integrity and per-user inbox isolation.",
        confidentiality: "public",
      },
      {
        actorDid: ALICE_DID,
        title: "Target: Cross-Space Backlinks & Audited Skip Demo",
        body:
          "Target topic referenced by @top/1 (public), @top/4 (TeamEng), and Alice's private note.",
        confidentiality: "public",
      },
    ];

    const createdSeeds: TopicRecord[] = [];
    for (const seed of seeds) {
      createdSeeds.push(
        this.#createTopicInternal({
          title: seed.title,
          body: seed.body,
          author: {
            kind: "person",
            name: this.#profiles?.profileFace(seed.actorDid)?.name ??
              seed.actorDid,
            principalDid: seed.actorDid,
          },
          confidentiality: seed.confidentiality,
          numbered: true,
          skipProseCommit: true,
        }),
      );
    }

    // Commit prose mentions once all 7 seeded topics are registered in NamesMap.
    for (const rec of createdSeeds) {
      const mentions = this.#bodyMentionsByEntityId.get(rec.entityId) ?? [];
      if (mentions.length > 0) {
        this.#commitProseMentions({
          sourceEntityId: rec.entityId,
          sourceTitle: rec.title,
          issuerDid: rec.author.principalDid,
          targets: mentions,
          excerptText: rec.body,
          confidentiality: rec.confidentiality,
        });
      }
    }

    this.addLink({
      actorDid: ALICE_DID,
      topicId: "top/1",
      kind: "pr",
      url: "https://github.com/commonfabric/labs/pull/101",
      label: "PR #101: Compiled Runtime Architecture",
    });
    this.addComment({
      actorDid: BOB_DID,
      topicId: "top/1",
      body: "Confirmed keyed tuple writes stay O(1) at N=10,000 in @top/2!",
    });

    const top7EntityId = this.resolveTopicEntityId("top/7")!;
    const aliceDraftEntityId = mintEntityId(
      this.#wasmEngine,
      this.#store.spaceDid,
      "topic:alice-private-draft",
      0,
    );
    this.#commitMentionStatement({
      sourceEntityId: aliceDraftEntityId,
      sourceTitle: "Alice's Private Security Audit Draft",
      targetEntityId: top7EntityId,
      issuerDid: ALICE_DID,
      statementId: `private:${aliceDraftEntityId}-${this
        .#stmtSeq++}->${top7EntityId}`,
      kind: "private-note",
      confidentiality: "private",
      excerpt: "Private review checklist targeting @top/7 before release.",
    });
  }
}
