/**
 * Self-contained Common Fabric `Topics` board and living-document detail
 * pattern module compiled ahead-of-time via `compilePatternSource()` into a
 * verified `PlanBundle` executed inside `SpaceHost`, Safe-Rust `.wasm`
 * `SsaVm`, and `DemandIvmEngine`.
 */

import {
  assert,
  bindUiState,
  callerHasClearance,
  type CapHandle,
  capHandleId,
  type CompiledViewRef,
  defineConfClass,
  defineHandler,
  defineRelation,
  defineStatement,
  defineView,
  defineWishRelation,
  i64ToUtf8,
  isNull,
  mintCap,
  NAME,
  pattern,
  regexExtract,
  regexExtractAll,
  scan,
  setUiState,
  strCodepointSlice,
  strSplitAt,
  strSplitCount,
  strTrim,
  UI,
  uiState,
  viewCount,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

/** Engineering team confidentiality class (`team-eng`). */
export const TEAM_CONF = defineConfClass(1, ["team-eng"]);

/** Personal isolated `.uhot` note confidentiality class (`owner-private`). */
export const PRIVATE_NOTE_CONF = defineConfClass(2, ["owner-private"]);

/** Combined team and personal `.uhot` note confidentiality class. */
export const TEAM_PRIVATE_NOTE_CONF = defineConfClass(3, [
  "team-eng",
  "owner-private",
]);

const TOPIC_SEQ_KEY = "topic_seq";
const LINK_SEQ_KEY = "link_seq";
const COMMENT_SEQ_KEY = "comment_seq";
const SNAPSHOT_NAMES_COUNTER_KEY = "names_counter";

type ViewRow<V> = V extends CompiledViewRef<infer R> ? R : never;

const TeamGate = defineRelation("teamGate", {
  primaryKey: "gateKey",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: 0,
  writeAuthorizedPrincipals: ["*"],
  columns: {
    gateKey: "utf8",
    mark: { kind: "utf8", declaredConfId: TEAM_CONF },
  },
});

const PrivateGate = defineRelation("privateGate", {
  primaryKey: "gateKey",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: 0,
  writeAuthorizedPrincipals: ["*"],
  columns: {
    gateKey: "utf8",
    mark: { kind: "utf8", declaredConfId: PRIVATE_NOTE_CONF },
  },
});

/** Cross-space `#profile` face directory imported from `profile-home.tsx`. */
export const WishedProfiles = defineWishRelation("wishedProfiles", {
  spaceAlias: "#profile",
  wishQuery: "#profile",
  viewName: "profileFaces",
  primaryKey: "principalDid",
  columns: {
    profileId: "utf8",
    principalDid: "utf8",
    name: "utf8",
    avatar: "utf8",
    bio: "utf8",
  },
});

/** Primary `Topics` relation keyed by opaque `of:fid1:...` `entityId`. */
export const Topics = defineRelation("topics", {
  relationId: 10,
  primaryKey: "entityId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    entityId: "utf8",
    numericId: "i64",
    shortName: "utf8",
    topicCap: "cap_read",
    title: "utf8",
    body: "utf8",
    authorDid: "utf8",
    authorName: "utf8",
    authorKind: "utf8",
    createdAt: "utf8",
    lastActivityAt: "utf8",
    lastActivitySeq: "i64",
    titleUpdatedBy: "utf8",
    titleUpdatedAt: "utf8",
    bodyUpdatedBy: "utf8",
    bodyUpdatedAt: "utf8",
    commentCount: "i64",
    linkCount: "i64",
    isTeamOnly: "bool",
    archived: "bool",
  },
});

/** Shorthand `top/N` name table mapping decimal `shortName` to `entityId`. */
export const TopicNames = defineRelation("names", {
  relationId: 14,
  primaryKey: "shortName",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    shortName: "utf8",
    entityId: "utf8",
    numericId: "i64",
  },
});

/** Monotonic sequence counters (`topic_seq`, `link_seq`, `comment_seq`). */
export const Counters = defineRelation("counters", {
  relationId: 15,
  primaryKey: "counterKey",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    counterKey: "utf8",
    nextValue: "i64",
  },
});

/** Team-confidential monotonic sequence counters (`team-eng`). */
export const TeamCounters = defineRelation("teamCounters", {
  relationId: 17,
  primaryKey: "counterKey",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  declaredConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  columns: {
    counterKey: "utf8",
    nextValue: "i64",
  },
});

/** Attached `TopicLinks` relation supporting soft removal (`removed: true`). */
export const TopicLinks = defineRelation("topicLinks", {
  relationId: 11,
  primaryKey: "linkId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    linkId: "utf8",
    topicEntityId: "utf8",
    kind: "utf8",
    url: "utf8",
    label: "utf8",
    addedByDid: "utf8",
    addedByName: "utf8",
    addedAt: "utf8",
    removed: "bool",
  },
});

/** Thread `TopicComments` relation supporting author edits and soft removal. */
export const TopicComments = defineRelation("topicComments", {
  relationId: 12,
  primaryKey: "commentId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    commentId: "utf8",
    topicEntityId: "utf8",
    body: "utf8",
    authorDid: "utf8",
    authorName: "utf8",
    authorKind: "utf8",
    createdAt: "utf8",
    createdMs: "i64",
    editedAt: "utf8",
    removed: "bool",
  },
});

/** Sparse public target-anchor relation indexing crossref target capabilities. */
export const TopicTargets = defineRelation("topicTargets", {
  relationId: 16,
  primaryKey: "entityId",
  skipPolicy: "audited",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    entityId: "utf8",
    topicCap: "cap_read",
  },
});

/**
 * Audited stand-off `TopicCrossrefs` statement table for CFC §8.17 backlinks
 * and `.uhot`-isolated `private-note` cross-references.
 */
export const TopicCrossrefs = defineStatement("crossrefs", {
  relationId: 13,
  primaryKey: "stmtId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: TEAM_CONF,
  announcedAcrossSpaces: true,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  statementKeyColumns: {
    subject: "subjectCap",
    target: "targetCap",
    issuer: "issuerDid",
    id: "stmtId",
    payload: "payload",
  },
  columns: {
    stmtId: "utf8",
    subjectCap: "cap_read",
    targetCap: "cap_read",
    sourceTopicId: "utf8",
    sourceEntityId: "utf8",
    sourceTitle: "utf8",
    targetTopicId: "utf8",
    targetEntityId: "utf8",
    issuerDid: "utf8",
    stmtKind: "utf8",
    confidentialityTag: "utf8",
    excerpt: "utf8",
    payload: "utf8",
  },
});

/**
 * Helper for confidential writes, which ensures the single-row `TeamGate` and
 * `PrivateGate` label anchors exist in storage.
 */
function ensureConfGates(): void {
  if (!TeamGate.has("init")) {
    TeamGate.set("init", { gateKey: "init", mark: "" }, 0);
  }
  if (!PrivateGate.has("init")) {
    PrivateGate.set("init", { gateKey: "init", mark: "" }, 0);
  }
}

/**
 * Helper for `submitTopic()`, `addTopic()`, `addLink()`, and `addComment()`,
 * which increments and returns the public monotonic counter at `counterKey`.
 */
function allocCounter(counterKey: string): number {
  let nextValue = 1;
  if (Counters.has(counterKey)) {
    nextValue = Counters.get(counterKey).nextValue + 1;
  } else if (
    counterKey === TOPIC_SEQ_KEY &&
    Counters.has(SNAPSHOT_NAMES_COUNTER_KEY)
  ) {
    nextValue = Counters.get(SNAPSHOT_NAMES_COUNTER_KEY).nextValue + 1;
  }
  Counters.set(counterKey, { counterKey, nextValue }, 0);
  return nextValue;
}

/**
 * Helper for `addLink()` and `addComment()` on `team-eng` topics, which
 * increments `TeamCounters` without mutating public `Counters`.
 */
function allocTeamCounter(counterKey: string): number {
  let nextValue = 1;
  if (TeamCounters.has(counterKey)) {
    nextValue = TeamCounters.get(counterKey).nextValue + 1;
  }
  const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
  TeamCounters.set(counterKey + tm, { counterKey, nextValue }, TEAM_CONF);
  return nextValue;
}

/**
 * Helper for views and `resolveTopicEntityId()`, which resolves an opaque
 * `entityId` or shorthand (`"top/N"`, `"@top/N"`, `"#N"`, `"N"`) to its
 * canonical `entityId`, or `""` when unmatched.
 */
function tryResolveTopicEntityId(ref: string): string {
  let resolved = "";
  const trimmed = strTrim(ref);
  if (trimmed.length > 0 && TopicTargets.has(trimmed)) {
    resolved = trimmed;
  } else if (trimmed.length > 0 && Topics.has(trimmed)) {
    resolved = trimmed;
  } else {
    let stripped = trimmed;
    if (stripped.startsWith("@") || stripped.startsWith("#")) {
      stripped = stripped.slice(1);
    }
    if (stripped.startsWith("top/")) {
      stripped = stripped.slice(4);
    }
    if (stripped.length > 0 && TopicNames.has(stripped)) {
      resolved = TopicNames.get(stripped).entityId;
    }
  }
  return resolved;
}

/**
 * Helper for topic mutation handlers, which resolves `ref` via `Topics` or
 * `TopicNames` and faults with `TOPIC_NOT_FOUND` if missing.
 */
function resolveTopicEntityId(ref: string): string {
  const resolved = tryResolveTopicEntityId(ref);
  assert(
    resolved.length > 0 && Topics.has(resolved),
    "TOPIC_NOT_FOUND",
    "Topic not found",
  );
  return resolved;
}

/**
 * Helper for `submitTopic()`, `addTopic()`, `setBody()`, `addComment()`, and
 * `editComment()`, which retracts stale stand-off mentions for
 * `(sourceEntityId, tagPrefix)`, extracts boundary-delimited `@top/N` mentions
 * in `.wasm`, and records updated `TopicCrossrefs` statements.
 */
function syncProseMentions(
  sourceEntityId: string,
  sourceShortId: string,
  sourceTitle: string,
  sourceCap: CapHandle<"read" | "write">,
  isTeam: boolean,
  callerDid: string,
  proseText: string,
  tagPrefix: string,
): void {
  const retractPrefix = "prose:" + tagPrefix + ":" + sourceEntityId + "->";
  for (let pass = 0; pass < 4; pass++) {
    let oldKeys = "";
    if (pass === 0) {
      oldKeys = TopicCrossrefs.keys(retractPrefix, 250);
    } else if (pass === 1) {
      oldKeys = TopicCrossrefs.keys(retractPrefix, 500);
    } else if (pass === 2) {
      oldKeys = TopicCrossrefs.keys(retractPrefix, 750);
    } else {
      oldKeys = TopicCrossrefs.keys(retractPrefix, 1000);
    }
    const oldCount = strSplitCount(oldKeys, "\n");
    if (oldCount === 0) {
      break;
    }
    for (let k = 0; k < oldCount; k++) {
      const oldKey = strSplitAt(oldKeys, "\n", k);
      if (oldKey.length > 0) {
        if (isTeam) {
          TopicCrossrefs.delete(oldKey, TEAM_CONF);
        } else {
          TopicCrossrefs.delete(oldKey, 0);
        }
      }
    }
    if (oldCount < 250) {
      break;
    }
  }

  const matches = regexExtractAll(
    proseText,
    "(^|[^A-Za-z0-9_/])@?top/[1-9][0-9]*",
  );
  const count = strSplitCount(matches, "\n");
  const excerpt = strCodepointSlice(proseText, 0, 120);
  const sourceTopicId = sourceShortId.length > 0
    ? "top/" + sourceShortId
    : sourceEntityId;

  for (let i = 0; i < count; i++) {
    const token = strSplitAt(matches, "\n", i);
    const numStr = regexExtract(token, "[1-9][0-9]*");
    if (
      numStr.length > 0 &&
      numStr !== sourceShortId &&
      TopicNames.has(numStr)
    ) {
      const targetEntityId = TopicNames.get(numStr).entityId;
      if (
        targetEntityId !== sourceEntityId &&
        TopicTargets.has(targetEntityId)
      ) {
        const targetCap = TopicTargets.get(targetEntityId).topicCap;
        const targetTopicId = "top/" + numStr;
        const stmtId = "prose:" +
          tagPrefix +
          ":" +
          sourceEntityId +
          "->" +
          targetEntityId;
        if (isTeam) {
          const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
          TopicCrossrefs.set(
            stmtId + tm,
            {
              stmtId,
              subjectCap: sourceCap,
              targetCap,
              sourceTopicId,
              sourceEntityId,
              sourceTitle: sourceTitle + tm,
              targetTopicId,
              targetEntityId,
              issuerDid: callerDid,
              stmtKind: "prose-mention",
              confidentialityTag: "team-eng",
              excerpt: excerpt + tm,
              payload: excerpt + tm,
            },
            TEAM_CONF,
          );
        } else {
          TopicCrossrefs.set(
            stmtId,
            {
              stmtId,
              subjectCap: sourceCap,
              targetCap,
              sourceTopicId,
              sourceEntityId,
              sourceTitle,
              targetTopicId,
              targetEntityId,
              issuerDid: callerDid,
              stmtKind: "prose-mention",
              confidentialityTag: "public",
              excerpt,
              payload: excerpt,
            },
            0,
          );
        }
      }
    }
  }
}

/** Browser `<TrustedSurface>` topic creation handler executing in `.wasm`. */
export const submitTopic = defineHandler(
  "submitTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "title", kind: "utf8" },
      { name: "body", kind: "utf8", optional: true },
      { name: "isTeamOnly", kind: "bool", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    trustedSurface: {
      surfaceId: "TopicsBoard",
      actionId: "AddTopic",
    },
  },
  ({ callerDid, spaceDid, nowMs, nowIso, title, body, isTeamOnly }) => {
    ensureConfGates();
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );
    assert(
      WishedProfiles.has(callerDid),
      "PROFILE_REQUIRED",
      "Caller must have a registered #profile to submit a topic",
    );
    const profile = WishedProfiles.get(callerDid);
    const authorName = strTrim(profile.name).length > 0
      ? profile.name
      : callerDid;

    const isTeam = !isNull(isTeamOnly) && isTeamOnly;
    if (isTeam) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance is required to create a team-only topic",
      );
    }

    const rawBody = isNull(body) ? "" : body;
    const numericId = allocCounter(TOPIC_SEQ_KEY);
    const shortName = i64ToUtf8(numericId);
    const topicCap = mintCap(spaceDid, "topic", "read");
    const entityId = capHandleId(topicCap);
    const lastActivitySeq = nowMs * 1000 + numericId;

    TopicNames.set(
      shortName,
      {
        shortName,
        entityId,
        numericId,
      },
      0,
    );
    TopicTargets.set(
      entityId,
      {
        entityId,
        topicCap,
      },
      0,
    );

    if (isTeam) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      Topics.set(
        entityId + tm,
        {
          entityId,
          numericId,
          shortName,
          topicCap,
          title: cleanTitle + tm,
          body: rawBody + tm,
          authorDid: callerDid,
          authorName,
          authorKind: "person",
          createdAt: nowIso,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedBy: "",
          titleUpdatedAt: "",
          bodyUpdatedBy: "",
          bodyUpdatedAt: "",
          commentCount: 0,
          linkCount: 0,
          isTeamOnly: true,
          archived: false,
        },
        TEAM_CONF,
      );
    } else {
      Topics.set(
        entityId,
        {
          entityId,
          numericId,
          shortName,
          topicCap,
          title: cleanTitle,
          body: rawBody,
          authorDid: callerDid,
          authorName,
          authorKind: "person",
          createdAt: nowIso,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedBy: "",
          titleUpdatedAt: "",
          bodyUpdatedBy: "",
          bodyUpdatedAt: "",
          commentCount: 0,
          linkCount: 0,
          isTeamOnly: false,
          archived: false,
        },
        0,
      );
    }

    syncProseMentions(
      entityId,
      shortName,
      cleanTitle,
      topicCap,
      isTeam,
      callerDid,
      rawBody,
      "body",
    );
    return entityId;
  },
);

/** CLI and autonomous agent topic creation handler executing in `.wasm`. */
export const addTopic = defineHandler(
  "addTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "title", kind: "utf8" },
      { name: "body", kind: "utf8", optional: true },
      { name: "agentName", kind: "utf8", optional: true },
      { name: "isTeamOnly", kind: "bool", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({
    callerDid,
    spaceDid,
    nowMs,
    nowIso,
    title,
    body,
    agentName,
    isTeamOnly,
  }) => {
    ensureConfGates();
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );

    let authorKind = "person";
    let authorName = callerDid;
    if (!isNull(agentName) && strTrim(agentName).length > 0) {
      authorKind = "agent";
      authorName = strTrim(agentName);
    } else {
      assert(
        WishedProfiles.has(callerDid),
        "PROFILE_REQUIRED",
        "Caller must supply agentName or have a registered #profile",
      );
      const profile = WishedProfiles.get(callerDid);
      if (strTrim(profile.name).length > 0) {
        authorName = profile.name;
      }
    }

    const isTeam = !isNull(isTeamOnly) && isTeamOnly;
    if (isTeam) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance is required to create a team-only topic",
      );
    }

    const rawBody = isNull(body) ? "" : body;
    const numericId = allocCounter(TOPIC_SEQ_KEY);
    const shortName = i64ToUtf8(numericId);
    const topicCap = mintCap(spaceDid, "topic", "read");
    const entityId = capHandleId(topicCap);
    const lastActivitySeq = nowMs * 1000 + numericId;

    TopicNames.set(
      shortName,
      {
        shortName,
        entityId,
        numericId,
      },
      0,
    );
    TopicTargets.set(
      entityId,
      {
        entityId,
        topicCap,
      },
      0,
    );

    if (isTeam) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      Topics.set(
        entityId + tm,
        {
          entityId,
          numericId,
          shortName,
          topicCap,
          title: cleanTitle + tm,
          body: rawBody + tm,
          authorDid: callerDid,
          authorName,
          authorKind,
          createdAt: nowIso,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedBy: "",
          titleUpdatedAt: "",
          bodyUpdatedBy: "",
          bodyUpdatedAt: "",
          commentCount: 0,
          linkCount: 0,
          isTeamOnly: true,
          archived: false,
        },
        TEAM_CONF,
      );
    } else {
      Topics.set(
        entityId,
        {
          entityId,
          numericId,
          shortName,
          topicCap,
          title: cleanTitle,
          body: rawBody,
          authorDid: callerDid,
          authorName,
          authorKind,
          createdAt: nowIso,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedBy: "",
          titleUpdatedAt: "",
          bodyUpdatedBy: "",
          bodyUpdatedAt: "",
          commentCount: 0,
          linkCount: 0,
          isTeamOnly: false,
          archived: false,
        },
        0,
      );
    }

    syncProseMentions(
      entityId,
      shortName,
      cleanTitle,
      topicCap,
      isTeam,
      callerDid,
      rawBody,
      "body",
    );
    return entityId;
  },
);

/** Renames a topic and stamps unforgeable `titleUpdatedBy` attribution. */
export const setTitle = defineHandler(
  "setTitle",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "title", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowMs, nowIso, topicId, title }) => {
    ensureConfGates();
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    if (row.isTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance required",
      );
    }
    const updaterName = WishedProfiles.has(callerDid) &&
        strTrim(WishedProfiles.get(callerDid).name).length > 0
      ? WishedProfiles.get(callerDid).name
      : callerDid;
    const lastActivitySeq = nowMs * 1000 + row.numericId;

    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      Topics.set(
        entityId + tm,
        {
          ...row,
          title: cleanTitle + tm,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedBy: updaterName,
          titleUpdatedAt: nowIso,
        },
        TEAM_CONF,
      );
    } else {
      Topics.set(
        entityId,
        {
          ...row,
          title: cleanTitle,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedBy: updaterName,
          titleUpdatedAt: nowIso,
        },
        0,
      );
    }
    return entityId;
  },
);

/** Updates a topic's Markdown body verbatim and refreshes `@top/N` mentions. */
export const setBody = defineHandler(
  "setBody",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "body", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({ callerDid, nowMs, nowIso, topicId, body }) => {
    ensureConfGates();
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    if (row.isTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance required",
      );
    }
    const updaterName = WishedProfiles.has(callerDid) &&
        strTrim(WishedProfiles.get(callerDid).name).length > 0
      ? WishedProfiles.get(callerDid).name
      : callerDid;
    const lastActivitySeq = nowMs * 1000 + row.numericId;

    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      Topics.set(
        entityId + tm,
        {
          ...row,
          body: body + tm,
          lastActivityAt: nowIso,
          lastActivitySeq,
          bodyUpdatedBy: updaterName,
          bodyUpdatedAt: nowIso,
        },
        TEAM_CONF,
      );
    } else {
      Topics.set(
        entityId,
        {
          ...row,
          body,
          lastActivityAt: nowIso,
          lastActivitySeq,
          bodyUpdatedBy: updaterName,
          bodyUpdatedAt: nowIso,
        },
        0,
      );
    }

    syncProseMentions(
      entityId,
      row.shortName,
      row.title,
      row.topicCap,
      row.isTeamOnly,
      callerDid,
      body,
      "body",
    );
    return entityId;
  },
);

/** Validates an `http(s)://` URL, attaches a link, and increments `linkCount`. */
export const addLink = defineHandler(
  "addLink",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "kind", kind: "utf8", optional: true },
      { name: "url", kind: "utf8" },
      { name: "label", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, spaceDid, nowMs, nowIso, topicId, kind, url, label }) => {
    ensureConfGates();
    const cleanUrl = strTrim(url);
    assert(
      cleanUrl.startsWith("http://") || cleanUrl.startsWith("https://"),
      "INVALID_LINK_URL",
      "Topic link URL must use http:// or https://",
    );
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    if (row.isTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance required",
      );
    }

    const seq = row.isTeamOnly
      ? allocTeamCounter(LINK_SEQ_KEY)
      : allocCounter(LINK_SEQ_KEY);
    const linkId = capHandleId(mintCap(spaceDid, "topic-link", "read")) +
      "-" +
      i64ToUtf8(seq);
    assert(
      !TopicLinks.has(linkId),
      "DUPLICATE_LINK_ID",
      "Link ID already exists",
    );

    const effectiveKind = !isNull(kind) && strTrim(kind).length > 0
      ? strTrim(kind)
      : "web";
    const effectiveLabel = !isNull(label) && strTrim(label).length > 0
      ? strTrim(label)
      : cleanUrl;
    const addedByName = WishedProfiles.has(callerDid) &&
        strTrim(WishedProfiles.get(callerDid).name).length > 0
      ? WishedProfiles.get(callerDid).name
      : callerDid;
    const lastActivitySeq = nowMs * 1000 + row.numericId;

    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      TopicLinks.set(
        linkId + tm,
        {
          linkId,
          topicEntityId: entityId,
          kind: effectiveKind,
          url: cleanUrl + tm,
          label: effectiveLabel + tm,
          addedByDid: callerDid,
          addedByName,
          addedAt: nowIso,
          removed: false,
        },
        TEAM_CONF,
      );
      Topics.set(
        entityId + tm,
        {
          ...row,
          linkCount: row.linkCount + 1,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        TEAM_CONF,
      );
    } else {
      TopicLinks.set(
        linkId,
        {
          linkId,
          topicEntityId: entityId,
          kind: effectiveKind,
          url: cleanUrl,
          label: effectiveLabel,
          addedByDid: callerDid,
          addedByName,
          addedAt: nowIso,
          removed: false,
        },
        0,
      );
      Topics.set(
        entityId,
        {
          ...row,
          linkCount: row.linkCount + 1,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        0,
      );
    }
    return linkId;
  },
);

/** Soft-removes a topic link and decrements `linkCount`. */
export const removeLink = defineHandler(
  "removeLink",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "linkId", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowMs, nowIso, topicId, linkId }) => {
    ensureConfGates();
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    assert(TopicLinks.has(linkId), "LINK_NOT_FOUND", "Link not found");
    const lnk = TopicLinks.get(linkId);
    assert(
      lnk.topicEntityId === entityId,
      "LINK_TOPIC_MISMATCH",
      "Link does not belong to topic",
    );
    assert(!lnk.removed, "LINK_ALREADY_REMOVED", "Link was already removed");
    assert(
      TopicLinks.authorOf(linkId) === callerDid ||
        Topics.authorOf(entityId) === callerDid ||
        row.authorDid === callerDid,
      "CFC_AUTHORSHIP_VIOLATION",
      "Only the link author or topic author may remove a link",
    );

    const nextLinks = row.linkCount > 0 ? row.linkCount - 1 : 0;
    const lastActivitySeq = nowMs * 1000 + row.numericId;
    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      TopicLinks.set(linkId + tm, { ...lnk, removed: true }, TEAM_CONF);
      Topics.set(
        entityId + tm,
        {
          ...row,
          linkCount: nextLinks,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        TEAM_CONF,
      );
    } else {
      TopicLinks.set(linkId, { ...lnk, removed: true }, 0);
      Topics.set(
        entityId,
        {
          ...row,
          linkCount: nextLinks,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        0,
      );
    }
    return linkId;
  },
);

/** Appends a comment, prevents overwrites, bumps count, and syncs `@top/N`. */
export const addComment = defineHandler(
  "addComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "agentName", kind: "utf8", optional: true },
      { name: "commentId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({
    callerDid,
    spaceDid,
    nowMs,
    nowIso,
    topicId,
    body,
    agentName,
    commentId,
  }) => {
    ensureConfGates();
    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0,
      "EMPTY_COMMENT_BODY",
      "Comment body cannot be empty",
    );
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    if (row.isTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance required",
      );
    }

    let authorKind = "person";
    let authorName = callerDid;
    if (!isNull(agentName) && strTrim(agentName).length > 0) {
      authorKind = "agent";
      authorName = strTrim(agentName);
    } else {
      assert(
        WishedProfiles.has(callerDid),
        "PROFILE_REQUIRED",
        "Caller must supply agentName or have a registered #profile",
      );
      const profile = WishedProfiles.get(callerDid);
      if (strTrim(profile.name).length > 0) {
        authorName = profile.name;
      }
    }

    const seq = row.isTeamOnly
      ? allocTeamCounter(COMMENT_SEQ_KEY)
      : allocCounter(COMMENT_SEQ_KEY);
    const mintedId = capHandleId(mintCap(spaceDid, "topic-comment", "read"));
    const resolvedId = !isNull(commentId) && strTrim(commentId).length > 0
      ? strTrim(commentId)
      : mintedId;
    assert(
      !TopicComments.has(resolvedId),
      "DUPLICATE_COMMENT_ID",
      "Comment ID already exists",
    );

    const createdMs = nowMs * 1000 + seq;
    const lastActivitySeq = nowMs * 1000 + row.numericId;

    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      TopicComments.set(
        resolvedId + tm,
        {
          commentId: resolvedId,
          topicEntityId: entityId,
          body: cleanBody + tm,
          authorDid: callerDid,
          authorName,
          authorKind,
          createdAt: nowIso,
          createdMs,
          editedAt: "",
          removed: false,
        },
        TEAM_CONF,
      );
      Topics.set(
        entityId + tm,
        {
          ...row,
          commentCount: row.commentCount + 1,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        TEAM_CONF,
      );
    } else {
      TopicComments.set(
        resolvedId,
        {
          commentId: resolvedId,
          topicEntityId: entityId,
          body: cleanBody,
          authorDid: callerDid,
          authorName,
          authorKind,
          createdAt: nowIso,
          createdMs,
          editedAt: "",
          removed: false,
        },
        0,
      );
      Topics.set(
        entityId,
        {
          ...row,
          commentCount: row.commentCount + 1,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        0,
      );
    }

    syncProseMentions(
      entityId,
      row.shortName,
      row.title,
      row.topicCap,
      row.isTeamOnly,
      callerDid,
      cleanBody,
      "cmt:" + resolvedId,
    );
    return resolvedId;
  },
);

/** Edits a live comment after verifying `authored-by` ownership in `.wasm`. */
export const editComment = defineHandler(
  "editComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "commentId", kind: "utf8" },
      { name: "body", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    authoredByTupleChecks: [
      { relation: TopicComments, keyParam: "commentId" },
    ],
  },
  ({ callerDid, nowIso, topicId, commentId, body }) => {
    ensureConfGates();
    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0,
      "EMPTY_COMMENT_BODY",
      "Edited comment body cannot be empty",
    );
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    assert(
      TopicComments.has(commentId),
      "COMMENT_NOT_FOUND",
      "Comment not found",
    );
    assert(
      TopicComments.authorOf(commentId) === callerDid,
      "CFC_AUTHORSHIP_VIOLATION",
      "Only the comment author may edit a comment",
    );
    const cmt = TopicComments.get(commentId);
    assert(
      cmt.topicEntityId === entityId,
      "COMMENT_TOPIC_MISMATCH",
      "Comment does not belong to topic",
    );
    assert(!cmt.removed, "COMMENT_REMOVED", "Cannot edit a removed comment");

    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      TopicComments.set(
        commentId + tm,
        {
          ...cmt,
          body: cleanBody + tm,
          editedAt: nowIso,
        },
        TEAM_CONF,
      );
    } else {
      TopicComments.set(
        commentId,
        {
          ...cmt,
          body: cleanBody,
          editedAt: nowIso,
        },
        0,
      );
    }

    syncProseMentions(
      entityId,
      row.shortName,
      row.title,
      row.topicCap,
      row.isTeamOnly,
      callerDid,
      cleanBody,
      "cmt:" + commentId,
    );
    return commentId;
  },
);

/** Soft-removes a comment (by comment author or topic author) and decrements count. */
export const removeComment = defineHandler(
  "removeComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "commentId", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({ callerDid, nowMs, nowIso, topicId, commentId }) => {
    ensureConfGates();
    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    assert(
      TopicComments.has(commentId),
      "COMMENT_NOT_FOUND",
      "Comment not found",
    );
    const cmt = TopicComments.get(commentId);
    assert(
      cmt.topicEntityId === entityId,
      "COMMENT_TOPIC_MISMATCH",
      "Comment does not belong to topic",
    );
    assert(!cmt.removed, "COMMENT_REMOVED", "Comment was already removed");
    assert(
      TopicComments.authorOf(commentId) === callerDid ||
        Topics.authorOf(entityId) === callerDid ||
        row.authorDid === callerDid,
      "CFC_AUTHORSHIP_VIOLATION",
      "Only the comment author or topic author may remove a comment",
    );

    const nextCount = row.commentCount > 0 ? row.commentCount - 1 : 0;
    const lastActivitySeq = nowMs * 1000 + row.numericId;
    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      TopicComments.set(commentId + tm, { ...cmt, removed: true }, TEAM_CONF);
      Topics.set(
        entityId + tm,
        {
          ...row,
          commentCount: nextCount,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        TEAM_CONF,
      );
    } else {
      TopicComments.set(commentId, { ...cmt, removed: true }, 0);
      Topics.set(
        entityId,
        {
          ...row,
          commentCount: nextCount,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        0,
      );
    }
    return commentId;
  },
);

/**
 * Commits an `"explicit-mention"` or `"private-note"` stand-off statement in
 * `TopicCrossrefs`, routing `"private-note"` into `callerDid`'s `.uhot` store.
 */
export const mentionTopic = defineHandler(
  "mentionTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "sourceTopicId", kind: "utf8" },
      { name: "targetTopicId", kind: "utf8" },
      { name: "stmtKind", kind: "utf8", optional: true },
      { name: "note", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
  },
  ({ callerDid, sourceTopicId, targetTopicId, stmtKind, note }) => {
    ensureConfGates();
    const sourceEntityId = resolveTopicEntityId(sourceTopicId);
    const targetEntityId = resolveTopicEntityId(targetTopicId);
    assert(
      sourceEntityId !== targetEntityId,
      "SELF_MENTION_FORBIDDEN",
      "A topic cannot cross-reference itself",
    );

    const srcRow = Topics.get(sourceEntityId);
    const dstRow = Topics.get(targetEntityId);
    const involvesTeam = srcRow.isTeamOnly || dstRow.isTeamOnly;
    if (involvesTeam) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance required",
      );
    }
    const targetCap = TopicTargets.has(targetEntityId)
      ? TopicTargets.get(targetEntityId).topicCap
      : dstRow.topicCap;
    if (!TopicTargets.has(targetEntityId) && !involvesTeam) {
      TopicTargets.set(
        targetEntityId,
        { entityId: targetEntityId, topicCap: targetCap },
        0,
      );
    }

    const srcDisplay = srcRow.shortName.length > 0
      ? "top/" + srcRow.shortName
      : sourceEntityId;
    const dstDisplay = dstRow.shortName.length > 0
      ? "top/" + dstRow.shortName
      : targetEntityId;
    const kindRaw = isNull(stmtKind) || strTrim(stmtKind).length === 0
      ? "explicit-mention"
      : strTrim(stmtKind);
    const isPrivate = kindRaw === "private-note";
    const noteText = !isNull(note) && strTrim(note).length > 0
      ? strTrim(note)
      : strCodepointSlice(srcRow.body, 0, 120);

    let outStmtId = "explicit:" + sourceEntityId + "->" + targetEntityId;
    if (isPrivate) {
      outStmtId = "private:" +
        callerDid +
        ":" +
        sourceEntityId +
        "->" +
        targetEntityId;
      const pm = PrivateGate.has("init") ? PrivateGate.get("init").mark : "";
      if (involvesTeam) {
        const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
        TopicCrossrefs.set(
          outStmtId + pm + tm,
          {
            stmtId: outStmtId,
            subjectCap: srcRow.topicCap,
            targetCap,
            sourceTopicId: srcDisplay,
            sourceEntityId,
            sourceTitle: srcRow.title + pm + tm,
            targetTopicId: dstDisplay,
            targetEntityId,
            issuerDid: callerDid,
            stmtKind: "private-note",
            confidentialityTag: "owner-private",
            excerpt: noteText + pm + tm,
            payload: noteText + pm + tm,
          },
          TEAM_PRIVATE_NOTE_CONF,
        );
      } else {
        TopicCrossrefs.set(
          outStmtId + pm,
          {
            stmtId: outStmtId,
            subjectCap: srcRow.topicCap,
            targetCap,
            sourceTopicId: srcDisplay,
            sourceEntityId,
            sourceTitle: srcRow.title + pm,
            targetTopicId: dstDisplay,
            targetEntityId,
            issuerDid: callerDid,
            stmtKind: "private-note",
            confidentialityTag: "owner-private",
            excerpt: noteText + pm,
            payload: noteText + pm,
          },
          PRIVATE_NOTE_CONF,
        );
      }
    } else if (involvesTeam) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      TopicCrossrefs.set(
        outStmtId + tm,
        {
          stmtId: outStmtId,
          subjectCap: srcRow.topicCap,
          targetCap,
          sourceTopicId: srcDisplay,
          sourceEntityId,
          sourceTitle: srcRow.title + tm,
          targetTopicId: dstDisplay,
          targetEntityId,
          issuerDid: callerDid,
          stmtKind: "explicit-mention",
          confidentialityTag: "team-eng",
          excerpt: noteText + tm,
          payload: noteText + tm,
        },
        TEAM_CONF,
      );
    } else {
      TopicCrossrefs.set(
        outStmtId,
        {
          stmtId: outStmtId,
          subjectCap: srcRow.topicCap,
          targetCap,
          sourceTopicId: srcDisplay,
          sourceEntityId,
          sourceTitle: srcRow.title,
          targetTopicId: dstDisplay,
          targetEntityId,
          issuerDid: callerDid,
          stmtKind: "explicit-mention",
          confidentialityTag: "public",
          excerpt: noteText,
          payload: noteText,
        },
        0,
      );
    }
    return outStmtId;
  },
);

/** Retracts an explicit or private cross-reference after verifying `issuerDid`. */
export const unmentionTopic = defineHandler(
  "unmentionTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "sourceTopicId", kind: "utf8" },
      { name: "targetTopicId", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ callerDid, sourceTopicId, targetTopicId }) => {
    const sourceEntityId = resolveTopicEntityId(sourceTopicId);
    const targetEntityId = resolveTopicEntityId(targetTopicId);
    const explicitId = "explicit:" + sourceEntityId + "->" + targetEntityId;
    const privateId = "private:" +
      callerDid +
      ":" +
      sourceEntityId +
      "->" +
      targetEntityId;

    let deleted = false;
    if (TopicCrossrefs.has(explicitId)) {
      const existing = TopicCrossrefs.get(explicitId);
      assert(
        existing.issuerDid === callerDid,
        "ISSUER_MISMATCH",
        "Only the statement issuer may retract a cross-reference",
      );
      TopicCrossrefs.delete(explicitId, TEAM_CONF);
      deleted = true;
    } else if (TopicCrossrefs.has(privateId)) {
      const existingPriv = TopicCrossrefs.get(privateId);
      assert(
        existingPriv.issuerDid === callerDid,
        "ISSUER_MISMATCH",
        "Only the statement issuer may retract a private note",
      );
      TopicCrossrefs.delete(privateId, TEAM_PRIVATE_NOTE_CONF);
      deleted = true;
    }
    return deleted;
  },
);

/** Bounded `O(K)` active Topics board window joined with live `#profile` faces. */
export const activeTopicsWindow = defineView(
  "activeTopicsWindow",
  scan(Topics)
    .filter((r) => !r.archived)
    .leftJoin(WishedProfiles, "authorDid", "principalDid", {
      rightPrefix: "live",
    })
    .map((r) => ({
      entityId: r.entityId,
      displayId: "top/" + r.shortName,
      shortName: r.shortName,
      numericId: r.numericId,
      title: r.title,
      snippet: strCodepointSlice(r.body, 0, 140),
      authorName: r.authorKind === "person" && r.liveName.length > 0
        ? r.liveName
        : r.authorName,
      authorAvatar: r.liveAvatar,
      commentCount: r.commentCount,
      linkCount: r.linkCount,
      isTeamOnly: r.isTeamOnly,
      lastActivityAt: r.lastActivityAt,
      lastActivitySeq: r.lastActivitySeq,
    }))
    .topK("lastActivitySeq", "desc", 50),
);

/** `O(1)` board sequence watermark (`top/1..top/N`) backed by `Counters`. */
export const boardStatsView = defineView(
  "boardStatsView",
  scan(Counters)
    .filter((c) => c.counterKey === TOPIC_SEQ_KEY)
    .topK("nextValue", "desc", 1),
);

/** Zero-skip fast-path public-only Topics board window (`K = 50`). */
export const publicTopicsWindow = defineView(
  "publicTopicsWindow",
  scan(Topics)
    .filter((r) => !r.archived && !r.isTeamOnly)
    .topK("lastActivitySeq", "desc", 50),
);

/** Parameterized single-topic detail view resolving `entityId` or `top/N`. */
export const selectedTopicView = defineView(
  "selectedTopicView",
  {
    params: [{ name: "topicId", kind: "utf8" }],
  },
  (env) =>
    scan(Topics)
      .filter((r) => {
        const q = strTrim(env.topicId);
        const resolved = tryResolveTopicEntityId(q);
        return (
          r.entityId === q ||
          "top/" + r.shortName === q ||
          r.shortName === q ||
          (resolved.length > 0 && r.entityId === resolved)
        );
      })
      .leftJoin(WishedProfiles, "authorDid", "principalDid", {
        rightPrefix: "live",
      })
      .map((r) => ({
        entityId: r.entityId,
        displayId: "top/" + r.shortName,
        shortName: r.shortName,
        numericId: r.numericId,
        title: r.title,
        body: r.body,
        authorDid: r.authorDid,
        authorName: r.authorKind === "person" && r.liveName.length > 0
          ? r.liveName
          : r.authorName,
        authorAvatar: r.liveAvatar,
        authorKind: r.authorKind,
        createdAt: r.createdAt,
        lastActivityAt: r.lastActivityAt,
        lastActivitySeq: r.lastActivitySeq,
        titleUpdatedBy: r.titleUpdatedBy,
        titleUpdatedAt: r.titleUpdatedAt,
        bodyUpdatedBy: r.bodyUpdatedBy,
        bodyUpdatedAt: r.bodyUpdatedAt,
        commentCount: r.commentCount,
        linkCount: r.linkCount,
        isTeamOnly: r.isTeamOnly,
      }))
      .topK("lastActivitySeq", "desc", 1),
);

/** Parameterized active links view for a selected topic (`entityId` or `top/N`). */
export const topicLinksView = defineView(
  "topicLinksView",
  {
    params: [{ name: "topicId", kind: "utf8" }],
  },
  (env) =>
    scan(TopicLinks)
      .filter((r) => {
        const resolvedEntityId = tryResolveTopicEntityId(env.topicId);
        return (
          !r.removed &&
          resolvedEntityId.length > 0 &&
          r.topicEntityId === resolvedEntityId
        );
      })
      .topK("addedAt", "asc", 100),
);

/** Parameterized thread comments view joined with live `#profile` faces. */
export const topicCommentsView = defineView(
  "topicCommentsView",
  {
    params: [
      { name: "topicId", kind: "utf8" },
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) =>
    scan(TopicComments)
      .filter((r) => {
        const resolvedEntityId = tryResolveTopicEntityId(env.topicId);
        return (
          !r.removed &&
          resolvedEntityId.length > 0 &&
          r.topicEntityId === resolvedEntityId
        );
      })
      .leftJoin(WishedProfiles, "authorDid", "principalDid", {
        rightPrefix: "live",
      })
      .map((r) => ({
        commentId: r.commentId,
        topicEntityId: r.topicEntityId,
        body: r.body,
        authorDid: r.authorDid,
        authorName: r.authorKind === "person" && r.liveName.length > 0
          ? r.liveName
          : r.authorName,
        authorAvatar: r.liveAvatar,
        authorKind: r.authorKind,
        createdAt: r.createdAt,
        createdMs: r.createdMs,
        editedAt: r.editedAt,
        canEdit: r.authorDid === env.viewerDid,
      }))
      .topK("createdMs", "asc", 200),
);

/** Parameterized outbound references view projecting `canRetract` per viewer. */
export const topicOutboundRefsView = defineView(
  "topicOutboundRefsView",
  {
    params: [
      { name: "topicId", kind: "utf8" },
      { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
    ],
  },
  (env) =>
    scan(TopicCrossrefs)
      .filter((r) => {
        const resolvedEntityId = tryResolveTopicEntityId(env.topicId);
        return resolvedEntityId.length > 0 &&
          r.sourceEntityId === resolvedEntityId;
      })
      .map((r) => ({
        stmtId: r.stmtId,
        sourceTopicId: r.sourceTopicId,
        sourceEntityId: r.sourceEntityId,
        sourceTitle: r.sourceTitle,
        targetTopicId: r.targetTopicId,
        targetEntityId: r.targetEntityId,
        issuerDid: r.issuerDid,
        stmtKind: r.stmtKind,
        confidentialityTag: r.confidentialityTag,
        excerpt: r.excerpt,
        canRetract: r.issuerDid === env.viewerDid,
      }))
      .topK("targetTopicId", "asc", 100),
);

/** CFC §8.17 `fail` vs `cleared` + `SkipAuditRecord` stand-off backlinks view. */
export const topicBacklinks = defineView(
  "topicBacklinks",
  scan(TopicTargets).withAspect(TopicCrossrefs, {
    leftCapColumn: "topicCap",
    cardinality: "many",
    acceptScope: "anySpaceMember",
    rowMode: "fail",
  }),
  { keyLookupColumn: "entityId" },
);

/** Parameterized inbound `"Referenced by"` backlink cards view for the UI. */
export const topicInboundRefsView = defineView(
  "topicInboundRefsView",
  {
    params: [{ name: "topicId", kind: "utf8" }],
  },
  (env) =>
    scan(TopicCrossrefs)
      .filter((r) => {
        const resolvedEntityId = tryResolveTopicEntityId(env.topicId);
        return resolvedEntityId.length > 0 &&
          r.targetEntityId === resolvedEntityId;
      })
      .map((r) => ({
        stmtId: r.stmtId,
        sourceTopicId: r.sourceTopicId,
        sourceEntityId: r.sourceEntityId,
        sourceTitle: r.sourceTitle,
        targetTopicId: r.targetTopicId,
        targetEntityId: r.targetEntityId,
        issuerDid: r.issuerDid,
        stmtKind: r.stmtKind,
        confidentialityTag: r.confidentialityTag,
        excerpt: r.excerpt,
      }))
      .topK("sourceTopicId", "asc", 100),
);

export default pattern(() => {
  const profileWish = wish({ query: "#profile" });

  return {
    [NAME]: "Topics",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern="TopicsBoard"
          data-ui-action="AddTopic"
        >
          <cf-hstack justify="between" align="center" gap="3">
            <cf-profile-badge $profile={profileWish.result} />
            <cf-each
              view={boardStatsView}
              key="counterKey"
              empty={
                <cf-badge variant="outline" color="neutral" size="sm">
                  {"Showing " + viewCount(activeTopicsWindow) + " Topics"}
                </cf-badge>
              }
            >
              {(stats: ViewRow<typeof boardStatsView>) => (
                <cf-badge variant="outline" color="neutral" size="sm">
                  {"Showing " +
                    viewCount(activeTopicsWindow) +
                    " of " +
                    stats.nextValue +
                    " Topics"}
                </cf-badge>
              )}
            </cf-each>
          </cf-hstack>

          {uiState("viewMode", "board") === "board"
            ? (
              <cf-vstack gap="3">
                <cf-card>
                  <cf-vstack gap="3">
                    <h3>New Topic</h3>
                    <cf-input
                      placeholder="Topic title"
                      value={uiState("newTopicTitle", "")}
                      oncf-input={bindUiState("newTopicTitle")}
                    />
                    <cf-textarea
                      rows={3}
                      placeholder="Living-document Markdown body (mention @top/1 to cross-link)"
                      value={uiState("newTopicBody", "")}
                      oncf-input={bindUiState("newTopicBody")}
                    />
                    <cf-hstack justify="between" align="center" gap="2">
                      <cf-button
                        color={uiState("newTopicTeamOnly", "false") === "true"
                          ? "accent"
                          : "neutral"}
                        variant="outline"
                        size="sm"
                        onClick={setUiState({
                          newTopicTeamOnly:
                            uiState("newTopicTeamOnly", "false") === "true"
                              ? "false"
                              : "true",
                        })}
                      >
                        {uiState("newTopicTeamOnly", "false") === "true"
                          ? "Visibility: TeamEng Only"
                          : "Visibility: Public"}
                      </cf-button>
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="sm"
                        onClick={submitTopic(
                          {
                            title: uiState("newTopicTitle", ""),
                            body: uiState("newTopicBody", ""),
                            isTeamOnly:
                              uiState("newTopicTeamOnly", "false") === "true",
                          },
                          {
                            clearUiState: ["newTopicTitle", "newTopicBody"],
                            setUiStateAfter: { newTopicTeamOnly: "false" },
                          },
                        )}
                      >
                        Submit Topic
                      </cf-button>
                    </cf-hstack>
                  </cf-vstack>
                </cf-card>

                <cf-hstack gap="2" align="center">
                  <cf-input
                    placeholder="Jump to topic (e.g. top/1, top/500, top/4222)"
                    value={uiState("jumpTopicDraft", "")}
                    oncf-input={bindUiState("jumpTopicDraft")}
                  />
                  <cf-button
                    color="neutral"
                    variant="outline"
                    size="md"
                    onClick={setUiState({
                      selectedTopicId: uiState("jumpTopicDraft", "top/1"),
                      viewMode: "detail",
                      editingTitle: "",
                      editingBody: "",
                      editingCommentId: "",
                    })}
                  >
                    Open Topic
                  </cf-button>
                </cf-hstack>

                <div className="cf-feed-scroll">
                  <cf-vstack gap="3">
                    <cf-each
                      view={activeTopicsWindow}
                      key="entityId"
                      empty={<p className="cf-muted">No topics filed yet.</p>}
                    >
                      {(row: ViewRow<typeof activeTopicsWindow>) => (
                        <cf-card>
                          <cf-vstack gap="2">
                            <cf-hstack
                              justify="between"
                              align="center"
                              gap="2"
                            >
                              <cf-hstack gap="2" align="center">
                                <cf-badge
                                  variant="solid"
                                  color="neutral"
                                  size="sm"
                                >
                                  {row.displayId}
                                </cf-badge>
                                {row.isTeamOnly && (
                                  <cf-badge
                                    variant="outline"
                                    color="primary"
                                    size="xs"
                                  >
                                    TeamEng
                                  </cf-badge>
                                )}
                                <span className="cf-muted">
                                  {(row.authorAvatar
                                    ? row.authorAvatar + " "
                                    : "") + row.authorName}
                                </span>
                              </cf-hstack>
                            </cf-hstack>
                            <h4>{row.title}</h4>
                            {row.snippet && (
                              <p className="cf-muted">{row.snippet}</p>
                            )}
                            <cf-hstack
                              justify="between"
                              align="center"
                              gap="3"
                            >
                              <span className="cf-muted">
                                {row.commentCount +
                                  " comments · " +
                                  row.linkCount +
                                  " links"}
                              </span>
                              <cf-button
                                variant="outline"
                                color="neutral"
                                size="sm"
                                onClick={setUiState({
                                  selectedTopicId: row.displayId,
                                  viewMode: "detail",
                                  editingTitle: "",
                                  editingBody: "",
                                  editingCommentId: "",
                                })}
                              >
                                Open
                              </cf-button>
                            </cf-hstack>
                          </cf-vstack>
                        </cf-card>
                      )}
                    </cf-each>
                  </cf-vstack>
                </div>
              </cf-vstack>
            )
            : (
              <cf-vstack gap="3">
                <cf-hstack justify="between" align="center" gap="2">
                  <cf-button
                    color="neutral"
                    variant="outline"
                    size="sm"
                    onClick={setUiState({
                      viewMode: "board",
                      editingTitle: "",
                      editingBody: "",
                      editingCommentId: "",
                    })}
                  >
                    ← All Topics
                  </cf-button>
                  <cf-badge variant="solid" color="neutral" size="sm">
                    {uiState("selectedTopicId", "top/1")}
                  </cf-badge>
                </cf-hstack>

                <cf-each
                  view={selectedTopicView}
                  params={{ topicId: uiState("selectedTopicId", "top/1") }}
                  key="entityId"
                  empty={
                    <p className="cf-muted">
                      Topic not found or requires clearance.
                    </p>
                  }
                >
                  {(topic: ViewRow<typeof selectedTopicView>) => (
                    <cf-card>
                      <cf-vstack gap="3">
                        <cf-hstack gap="2" align="center" wrap>
                          <cf-badge variant="solid" color="neutral" size="sm">
                            {topic.displayId}
                          </cf-badge>
                          {topic.isTeamOnly && (
                            <cf-badge
                              variant="outline"
                              color="primary"
                              size="sm"
                            >
                              TeamEng
                            </cf-badge>
                          )}
                          <span className="cf-muted">
                            {(topic.authorAvatar
                              ? topic.authorAvatar + " "
                              : "") + topic.authorName}
                          </span>
                        </cf-hstack>
                        <h2>{topic.title}</h2>
                        <cf-hstack gap="2" align="center">
                          <cf-input
                            placeholder="Rename topic title"
                            value={uiState("renameTitleDraft", "")}
                            oncf-input={bindUiState("renameTitleDraft")}
                          />
                          <cf-button
                            color="neutral"
                            variant="outline"
                            size="md"
                            onClick={setTitle(
                              {
                                topicId: topic.entityId,
                                title: uiState("renameTitleDraft", ""),
                              },
                              { clearUiState: ["renameTitleDraft"] },
                            )}
                          >
                            Rename
                          </cf-button>
                        </cf-hstack>

                        <cf-markdown content={topic.body} />
                        <cf-vstack gap="2">
                          <cf-textarea
                            rows={4}
                            placeholder="Update living-document Markdown body..."
                            value={uiState("editBodyDraft", "")}
                            oncf-input={bindUiState("editBodyDraft")}
                          />
                          <cf-hstack justify="end" align="center">
                            <cf-button
                              color="primary"
                              variant="solid"
                              size="sm"
                              onClick={setBody(
                                {
                                  topicId: topic.entityId,
                                  body: uiState("editBodyDraft", ""),
                                },
                                { clearUiState: ["editBodyDraft"] },
                              )}
                            >
                              Save Body
                            </cf-button>
                          </cf-hstack>
                        </cf-vstack>
                      </cf-vstack>
                    </cf-card>
                  )}
                </cf-each>

                <cf-card>
                  <cf-vstack gap="3">
                    <h3>Attached Links</h3>
                    <cf-vstack gap="2">
                      <cf-each
                        view={topicLinksView}
                        params={{
                          topicId: uiState("selectedTopicId", "top/1"),
                        }}
                        key="linkId"
                        empty={<p className="cf-muted">No links attached.</p>}
                      >
                        {(lnk: ViewRow<typeof topicLinksView>) => (
                          <cf-hstack justify="between" align="center" gap="3">
                            <cf-hstack
                              gap="2"
                              align="center"
                              className="cf-grow"
                            >
                              <cf-badge
                                variant="outline"
                                color="neutral"
                                size="xs"
                              >
                                {lnk.kind}
                              </cf-badge>
                              <a href={lnk.url}>{lnk.label}</a>
                              <span className="cf-muted">
                                {"by " + lnk.addedByName}
                              </span>
                            </cf-hstack>
                            <cf-button
                              color="danger"
                              variant="outline"
                              size="xs"
                              onClick={removeLink({
                                topicId: uiState("selectedTopicId", "top/1"),
                                linkId: lnk.linkId,
                              })}
                            >
                              Remove
                            </cf-button>
                          </cf-hstack>
                        )}
                      </cf-each>
                    </cf-vstack>
                    <cf-hstack gap="2" align="center">
                      <cf-input
                        placeholder="Kind (pr, doc, web)"
                        value={uiState("newLinkKind", "")}
                        oncf-input={bindUiState("newLinkKind")}
                      />
                      <cf-input
                        placeholder="https://..."
                        value={uiState("newLinkUrl", "")}
                        oncf-input={bindUiState("newLinkUrl")}
                      />
                      <cf-input
                        placeholder="Label"
                        value={uiState("newLinkLabel", "")}
                        oncf-input={bindUiState("newLinkLabel")}
                      />
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="md"
                        onClick={addLink(
                          {
                            topicId: uiState("selectedTopicId", "top/1"),
                            kind: uiState("newLinkKind", ""),
                            url: uiState("newLinkUrl", ""),
                            label: uiState("newLinkLabel", ""),
                          },
                          {
                            clearUiState: [
                              "newLinkKind",
                              "newLinkUrl",
                              "newLinkLabel",
                            ],
                          },
                        )}
                      >
                        Attach Link
                      </cf-button>
                    </cf-hstack>
                  </cf-vstack>
                </cf-card>

                <cf-card>
                  <cf-vstack gap="3">
                    <h3>Thread Comments</h3>
                    <cf-vstack gap="2">
                      <cf-each
                        view={topicCommentsView}
                        params={{
                          topicId: uiState("selectedTopicId", "top/1"),
                        }}
                        key="commentId"
                        empty={<p className="cf-muted">No comments yet.</p>}
                      >
                        {(cmt: ViewRow<typeof topicCommentsView>) => (
                          <cf-card>
                            <cf-vstack gap="2">
                              <cf-hstack
                                justify="between"
                                align="center"
                                gap="2"
                              >
                                <strong>
                                  {(cmt.authorAvatar
                                    ? cmt.authorAvatar + " "
                                    : "") + cmt.authorName}
                                </strong>
                                <cf-hstack gap="2" align="center">
                                  <span className="cf-muted">
                                    {cmt.createdAt}
                                  </span>
                                  {cmt.editedAt !== "" && (
                                    <cf-badge
                                      variant="outline"
                                      color="neutral"
                                      size="xs"
                                    >
                                      edited
                                    </cf-badge>
                                  )}
                                </cf-hstack>
                              </cf-hstack>
                              <cf-markdown content={cmt.body} compact />
                              <cf-hstack gap="2" align="center">
                                {cmt.canEdit && (
                                  <cf-button
                                    color="neutral"
                                    variant="outline"
                                    size="sm"
                                    onClick={setUiState({
                                      editingCommentId: cmt.commentId,
                                      editCommentDraft: cmt.body,
                                    })}
                                  >
                                    Edit
                                  </cf-button>
                                )}
                                <cf-button
                                  color="danger"
                                  variant="ghost"
                                  size="sm"
                                  onClick={removeComment({
                                    topicId: uiState(
                                      "selectedTopicId",
                                      "top/1",
                                    ),
                                    commentId: cmt.commentId,
                                  })}
                                >
                                  Remove
                                </cf-button>
                              </cf-hstack>
                            </cf-vstack>
                          </cf-card>
                        )}
                      </cf-each>
                    </cf-vstack>

                    {uiState("editingCommentId", "") !== "" && (
                      <cf-hstack gap="2" align="center">
                        <cf-input
                          placeholder="Edited comment text"
                          value={uiState("editCommentDraft", "")}
                          oncf-input={bindUiState("editCommentDraft")}
                        />
                        <cf-button
                          color="primary"
                          variant="solid"
                          size="md"
                          onClick={editComment(
                            {
                              topicId: uiState("selectedTopicId", "top/1"),
                              commentId: uiState("editingCommentId", ""),
                              body: uiState("editCommentDraft", ""),
                            },
                            {
                              clearUiState: [
                                "editingCommentId",
                                "editCommentDraft",
                              ],
                            },
                          )}
                        >
                          Save Comment Edit
                        </cf-button>
                      </cf-hstack>
                    )}

                    <cf-hstack gap="2" align="end">
                      <cf-textarea
                        rows={2}
                        placeholder="Add a progress comment (supports @top/N mentions)..."
                        value={uiState("newCommentBody", "")}
                        oncf-input={bindUiState("newCommentBody")}
                      />
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="md"
                        onClick={addComment(
                          {
                            topicId: uiState("selectedTopicId", "top/1"),
                            body: uiState("newCommentBody", ""),
                          },
                          { clearUiState: ["newCommentBody"] },
                        )}
                      >
                        Post Comment
                      </cf-button>
                    </cf-hstack>
                  </cf-vstack>
                </cf-card>

                <cf-card>
                  <cf-vstack gap="3">
                    <h3>Outbound References</h3>
                    <cf-vstack gap="2">
                      <cf-each
                        view={topicOutboundRefsView}
                        params={{
                          topicId: uiState("selectedTopicId", "top/1"),
                        }}
                        key="stmtId"
                        empty={
                          <p className="cf-muted">No outbound references.</p>
                        }
                      >
                        {(ref: ViewRow<typeof topicOutboundRefsView>) => (
                          <cf-hstack justify="between" align="center" gap="3">
                            <cf-hstack
                              gap="2"
                              align="center"
                              className="cf-grow"
                            >
                              <cf-button
                                color="neutral"
                                variant="outline"
                                size="sm"
                                onClick={setUiState({
                                  selectedTopicId: ref.targetTopicId,
                                })}
                              >
                                {ref.targetTopicId}
                              </cf-button>
                              <span className="cf-muted">
                                {"(" + ref.stmtKind + ") " + ref.excerpt}
                              </span>
                            </cf-hstack>
                            {ref.canRetract && (
                              <cf-button
                                color="danger"
                                variant="ghost"
                                size="sm"
                                onClick={unmentionTopic({
                                  sourceTopicId: uiState(
                                    "selectedTopicId",
                                    "top/1",
                                  ),
                                  targetTopicId: ref.targetTopicId,
                                })}
                              >
                                Unmention
                              </cf-button>
                            )}
                          </cf-hstack>
                        )}
                      </cf-each>
                    </cf-vstack>
                    <cf-hstack gap="2" align="center">
                      <cf-input
                        placeholder="Target (e.g. top/1)"
                        value={uiState("mentionTargetDraft", "")}
                        oncf-input={bindUiState("mentionTargetDraft")}
                      />
                      <cf-input
                        placeholder="Note or excerpt"
                        value={uiState("mentionNoteDraft", "")}
                        oncf-input={bindUiState("mentionNoteDraft")}
                      />
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="md"
                        onClick={mentionTopic(
                          {
                            sourceTopicId: uiState("selectedTopicId", "top/1"),
                            targetTopicId: uiState("mentionTargetDraft", ""),
                            stmtKind: "explicit-mention",
                            note: uiState("mentionNoteDraft", ""),
                          },
                          {
                            clearUiState: [
                              "mentionTargetDraft",
                              "mentionNoteDraft",
                            ],
                          },
                        )}
                      >
                        Link Topic
                      </cf-button>
                      <cf-button
                        color="neutral"
                        variant="outline"
                        size="md"
                        onClick={mentionTopic(
                          {
                            sourceTopicId: uiState("selectedTopicId", "top/1"),
                            targetTopicId: uiState("mentionTargetDraft", ""),
                            stmtKind: "private-note",
                            note: uiState("mentionNoteDraft", ""),
                          },
                          {
                            clearUiState: [
                              "mentionTargetDraft",
                              "mentionNoteDraft",
                            ],
                          },
                        )}
                      >
                        Save Private Note
                      </cf-button>
                    </cf-hstack>
                  </cf-vstack>
                </cf-card>

                <cf-card aria-label="Referenced by">
                  <cf-vstack gap="2">
                    <h3>Referenced by</h3>
                    <cf-each
                      view={topicInboundRefsView}
                      params={{ topicId: uiState("selectedTopicId", "top/1") }}
                      key="stmtId"
                      empty={
                        <p className="cf-muted">
                          No cleared inbound backlinks yet.
                        </p>
                      }
                    >
                      {(ref: ViewRow<typeof topicInboundRefsView>) => (
                        <cf-hstack gap="2" align="center" wrap>
                          <cf-button
                            color="neutral"
                            variant="outline"
                            size="sm"
                            onClick={setUiState({
                              selectedTopicId: ref.sourceTopicId,
                            })}
                          >
                            {ref.sourceTopicId + " — " + ref.sourceTitle}
                          </cf-button>
                          <span className="cf-muted">
                            {"[" + ref.stmtKind + "] " + ref.excerpt}
                          </span>
                        </cf-hstack>
                      )}
                    </cf-each>
                  </cf-vstack>
                </cf-card>
              </cf-vstack>
            )}
        </cf-screen>
      </cf-theme>
    ),
    activeTopicsWindow,
    boardStatsView,
    publicTopicsWindow,
    selectedTopicView,
    topicLinksView,
    topicCommentsView,
    topicOutboundRefsView,
    topicInboundRefsView,
    topicBacklinks,
  };
});
