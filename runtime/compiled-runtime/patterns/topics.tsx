/**
 * Pure untrusted `Topics` board pattern module compiled ahead-of-time via
 * `compilePatternSource()` into a zero-legacy `PlanBundle` executed inside
 * `PlanBundleRuntime`, Safe-Rust `.wasm` `SsaVm`, and `DemandIvmEngine`.
 */

import {
  assert,
  type CapHandle,
  capHandleId,
  defineHandler,
  defineRelation,
  defineStatement,
  defineView,
  i64ToUtf8,
  isNull,
  mintCap,
  NAME,
  pattern,
  regexExtract,
  regexExtractAll,
  scan,
  strSplitAt,
  strSplitCount,
  strTrim,
  UI,
  wish,
} from "../src/stdlib/pattern-dsl.ts";

const CROSSREF_FIELD_SEP = "||CF||";
const NAMES_COUNTER_KEY = "names_counter";
const TOP_MENTION_NFA = "^@?top/[0-9]+|[^A-Za-z0-9_/]@?top/[0-9]+";

/** Primary `Topics` relation keyed by opaque `of:fid1:...` `entityId`. */
export const Topics = defineRelation("topics", {
  relationId: 10,
  primaryKey: "entityId",
  confidentiality: "team-eng",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    entityId: "utf8",
    numericId: "i64",
    title: "utf8",
    body: "utf8",
    authorKind: "utf8",
    authorName: "utf8",
    authorDid: "utf8",
    createdAt: "utf8",
    lastActivityAt: "utf8",
    confidentiality: "utf8",
    shortName: { kind: "utf8", nullable: true },
    topicCap: "cap_read",
    lastActivitySeq: "i64",
    archived: "bool",
    titleUpdatedByJson: "utf8",
    titleUpdatedAt: "utf8",
    bodyUpdatedByJson: "utf8",
    bodyUpdatedAt: "utf8",
  },
});

/** Attached `TopicLinks` relation supporting soft retraction via `removedAt`. */
export const TopicLinks = defineRelation("topicLinks", {
  relationId: 11,
  primaryKey: "id",
  confidentiality: "team-eng",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    id: "utf8",
    topicEntityId: "utf8",
    kind: "utf8",
    url: "utf8",
    label: "utf8",
    authorJson: "utf8",
    addedAt: "utf8",
    removedAt: { kind: "utf8", nullable: true },
  },
});

/** Thread `TopicComments` relation supporting edits and soft retraction. */
export const TopicComments = defineRelation("topicComments", {
  relationId: 12,
  primaryKey: "id",
  confidentiality: "team-eng",
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    id: "utf8",
    topicEntityId: "utf8",
    body: "utf8",
    authorJson: "utf8",
    createdAt: "utf8",
    editedAt: { kind: "utf8", nullable: true },
    removedAt: { kind: "utf8", nullable: true },
  },
});

/** Audited stand-off `TopicCrossrefs` statement table for CFC §8.17 backlinks. */
export const TopicCrossrefs = defineStatement("crossrefs", {
  relationId: 13,
  primaryKey: "stmtId",
  skipPolicy: "audited",
  confidentiality: "team-eng",
  announcedAcrossSpaces: true,
  writeAuthorizedPrincipals: ["*"],
  stampAuthoredByCaller: true,
  columns: {
    stmtId: "utf8",
    subjectCap: "cap_read",
    targetCap: "cap_read",
    payload: "utf8",
    issuerDid: "utf8",
  },
  statementKeyColumns: {
    subject: "subjectCap",
    target: "targetCap",
    issuer: "issuerDid",
    id: "stmtId",
    payload: "payload",
  },
});

/** Userland `NamesMap` binding decimal `shortName` (`"42"`) to `CapabilityRef`. */
export const TopicNames = defineRelation("names", {
  relationId: 14,
  primaryKey: "shortName",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    shortName: "utf8",
    memberCap: "cap_read",
  },
});

/** Transactional counter relation allocating sequential `top/N` numbers. */
export const Counters = defineRelation("counters", {
  relationId: 15,
  primaryKey: "counterKey",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    counterKey: "utf8",
    seqValue: "i64",
  },
});

/** Sparse public target-anchor relation indexing crossref target handles. */
export const TopicTargets = defineRelation("topicTargets", {
  relationId: 16,
  primaryKey: "entityId",
  writeAuthorizedPrincipals: ["*"],
  columns: {
    entityId: "utf8",
    topicCap: "cap_read",
  },
});

/** Browser `TopicsBoard` topic creation handler executing 100% in `.wasm`. */
export const submitTopic = defineHandler(
  "submitTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "title", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "authorName", kind: "utf8" },
      { name: "confidentiality", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
      { name: "seedCap", kind: "cap_read", optional: true },
      { name: "publicSeedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    trustedSurface: {
      surfaceId: "TopicsBoard",
      actionId: "AddTopic",
    },
  },
  ({
    callerDid,
    spaceDid,
    title,
    body,
    authorName,
    confidentiality,
    nowIso,
    lastActivitySeq,
    seedCap,
    publicSeedCap,
  }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );

    let nextSeq = 1;
    if (Counters.has(NAMES_COUNTER_KEY)) {
      const cur = Counters.get(NAMES_COUNTER_KEY);
      nextSeq = cur.seqValue + 1;
    }
    Counters.set(NAMES_COUNTER_KEY, {
      counterKey: NAMES_COUNTER_KEY,
      seqValue: nextSeq,
    });

    const shortName = i64ToUtf8(nextSeq);
    const sourceDisplayId = "top/" + shortName;

    let topicCap: CapHandle<"read" | "write"> = mintCap(
      spaceDid,
      "topic",
      "read",
    );
    if (!isNull(seedCap)) {
      topicCap = seedCap;
    }
    let nameCap: CapHandle<"read" | "write"> = topicCap;
    if (!isNull(publicSeedCap)) {
      nameCap = publicSeedCap;
    }
    const entityId = capHandleId(topicCap);

    TopicNames.set(shortName, {
      shortName,
      memberCap: nameCap,
    });

    Topics.set(
      entityId,
      {
        entityId,
        numericId: nextSeq,
        title: cleanTitle,
        body,
        authorKind: "person",
        authorName,
        authorDid: callerDid,
        createdAt: nowIso,
        lastActivityAt: nowIso,
        confidentiality,
        shortName,
        topicCap,
        lastActivitySeq,
        archived: false,
        titleUpdatedByJson: "",
        titleUpdatedAt: "",
        bodyUpdatedByJson: "",
        bodyUpdatedAt: "",
      },
      1,
    );

    const excerpt = body.slice(0, 120);
    const allMentions = regexExtractAll(body, TOP_MENTION_NFA);
    const count = strSplitCount(allMentions, "\n");
    for (let i = 0; i < count; i++) {
      const rawToken = strSplitAt(allMentions, "\n", i);
      const numStr = regexExtract(rawToken, "[0-9]+");
      if (numStr.length > 0 && numStr !== shortName && TopicNames.has(numStr)) {
        const targetCap = TopicNames.get(numStr).memberCap;
        const targetEntityId = capHandleId(targetCap);
        const targetDisplayId = "top/" + numStr;
        const stmtId = "prose:" + entityId + "->" + targetEntityId;
        const payload = stmtId +
          CROSSREF_FIELD_SEP +
          sourceDisplayId +
          CROSSREF_FIELD_SEP +
          entityId +
          CROSSREF_FIELD_SEP +
          cleanTitle +
          CROSSREF_FIELD_SEP +
          targetDisplayId +
          CROSSREF_FIELD_SEP +
          targetEntityId +
          CROSSREF_FIELD_SEP +
          callerDid +
          CROSSREF_FIELD_SEP +
          "prose-mention" +
          CROSSREF_FIELD_SEP +
          confidentiality +
          CROSSREF_FIELD_SEP +
          excerpt;
        TopicTargets.set(targetEntityId, {
          entityId: targetEntityId,
          topicCap: targetCap,
        });
        TopicCrossrefs.set(
          stmtId,
          {
            stmtId,
            subjectCap: topicCap,
            targetCap,
            payload,
            issuerDid: callerDid,
          },
          1,
        );
      }
    }

    return shortName;
  },
);

/** CLI/agent topic creation handler executing 100% in `.wasm`. */
export const cliAddTopic = defineHandler(
  "cliAddTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "title", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "agentName", kind: "utf8" },
      { name: "authorName", kind: "utf8" },
      { name: "confidentiality", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
      { name: "seedCap", kind: "cap_read", optional: true },
      { name: "publicSeedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({
    callerDid,
    spaceDid,
    title,
    body,
    agentName,
    authorName,
    confidentiality,
    nowIso,
    lastActivitySeq,
    seedCap,
    publicSeedCap,
  }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );
    const cleanAgent = strTrim(agentName);
    assert(
      cleanAgent.length > 0,
      "EMPTY_AGENT_NAME",
      "addTopic requires explicit non-empty agentName",
    );

    let nextSeq = 1;
    if (Counters.has(NAMES_COUNTER_KEY)) {
      const cur = Counters.get(NAMES_COUNTER_KEY);
      nextSeq = cur.seqValue + 1;
    }
    Counters.set(NAMES_COUNTER_KEY, {
      counterKey: NAMES_COUNTER_KEY,
      seqValue: nextSeq,
    });

    const shortName = i64ToUtf8(nextSeq);
    const sourceDisplayId = "top/" + shortName;

    let topicCap: CapHandle<"read" | "write"> = mintCap(
      spaceDid,
      "topic",
      "read",
    );
    if (!isNull(seedCap)) {
      topicCap = seedCap;
    }
    let nameCap: CapHandle<"read" | "write"> = topicCap;
    if (!isNull(publicSeedCap)) {
      nameCap = publicSeedCap;
    }
    const entityId = capHandleId(topicCap);

    TopicNames.set(shortName, {
      shortName,
      memberCap: nameCap,
    });

    Topics.set(
      entityId,
      {
        entityId,
        numericId: nextSeq,
        title: cleanTitle,
        body,
        authorKind: "agent",
        authorName,
        authorDid: callerDid,
        createdAt: nowIso,
        lastActivityAt: nowIso,
        confidentiality,
        shortName,
        topicCap,
        lastActivitySeq,
        archived: false,
        titleUpdatedByJson: "",
        titleUpdatedAt: "",
        bodyUpdatedByJson: "",
        bodyUpdatedAt: "",
      },
      1,
    );

    const excerpt = body.slice(0, 120);
    const allMentions = regexExtractAll(body, TOP_MENTION_NFA);
    const count = strSplitCount(allMentions, "\n");
    for (let i = 0; i < count; i++) {
      const rawToken = strSplitAt(allMentions, "\n", i);
      const numStr = regexExtract(rawToken, "[0-9]+");
      if (numStr.length > 0 && numStr !== shortName && TopicNames.has(numStr)) {
        const targetCap = TopicNames.get(numStr).memberCap;
        const targetEntityId = capHandleId(targetCap);
        const targetDisplayId = "top/" + numStr;
        const stmtId = "prose:" + entityId + "->" + targetEntityId;
        const payload = stmtId +
          CROSSREF_FIELD_SEP +
          sourceDisplayId +
          CROSSREF_FIELD_SEP +
          entityId +
          CROSSREF_FIELD_SEP +
          cleanTitle +
          CROSSREF_FIELD_SEP +
          targetDisplayId +
          CROSSREF_FIELD_SEP +
          targetEntityId +
          CROSSREF_FIELD_SEP +
          callerDid +
          CROSSREF_FIELD_SEP +
          "prose-mention" +
          CROSSREF_FIELD_SEP +
          confidentiality +
          CROSSREF_FIELD_SEP +
          excerpt;
        TopicTargets.set(targetEntityId, {
          entityId: targetEntityId,
          topicCap: targetCap,
        });
        TopicCrossrefs.set(
          stmtId,
          {
            stmtId,
            subjectCap: topicCap,
            targetCap,
            payload,
            issuerDid: callerDid,
          },
          1,
        );
      }
    }

    return shortName;
  },
);

/** Unnumbered legacy topic creation handler omitting `NamesMap` / `Counters`. */
export const createUnnumberedTopic = defineHandler(
  "createUnnumberedTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "title", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "authorKind", kind: "utf8" },
      { name: "authorName", kind: "utf8" },
      { name: "confidentiality", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
      { name: "seedCap", kind: "cap_read", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({
    callerDid,
    spaceDid,
    title,
    body,
    authorKind,
    authorName,
    confidentiality,
    nowIso,
    lastActivitySeq,
    seedCap,
  }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );

    let topicCap: CapHandle<"read" | "write"> = mintCap(
      spaceDid,
      "topic",
      "read",
    );
    if (!isNull(seedCap)) {
      topicCap = seedCap;
    }
    const entityId = capHandleId(topicCap);

    Topics.set(
      entityId,
      {
        entityId,
        numericId: 0,
        title: cleanTitle,
        body,
        authorKind,
        authorName,
        authorDid: callerDid,
        createdAt: nowIso,
        lastActivityAt: nowIso,
        confidentiality,
        shortName: null,
        topicCap,
        lastActivitySeq,
        archived: false,
        titleUpdatedByJson: "",
        titleUpdatedAt: "",
        bodyUpdatedByJson: "",
        bodyUpdatedAt: "",
      },
      1,
    );

    const excerpt = body.slice(0, 120);
    const allMentions = regexExtractAll(body, TOP_MENTION_NFA);
    const count = strSplitCount(allMentions, "\n");
    for (let i = 0; i < count; i++) {
      const rawToken = strSplitAt(allMentions, "\n", i);
      const numStr = regexExtract(rawToken, "[0-9]+");
      if (numStr.length > 0 && TopicNames.has(numStr)) {
        const targetCap = TopicNames.get(numStr).memberCap;
        const targetEntityId = capHandleId(targetCap);
        if (targetEntityId !== entityId) {
          const targetDisplayId = "top/" + numStr;
          const stmtId = "prose:" + entityId + "->" + targetEntityId;
          const payload = stmtId +
            CROSSREF_FIELD_SEP +
            entityId +
            CROSSREF_FIELD_SEP +
            entityId +
            CROSSREF_FIELD_SEP +
            cleanTitle +
            CROSSREF_FIELD_SEP +
            targetDisplayId +
            CROSSREF_FIELD_SEP +
            targetEntityId +
            CROSSREF_FIELD_SEP +
            callerDid +
            CROSSREF_FIELD_SEP +
            "prose-mention" +
            CROSSREF_FIELD_SEP +
            confidentiality +
            CROSSREF_FIELD_SEP +
            excerpt;
          TopicTargets.set(targetEntityId, {
            entityId: targetEntityId,
            topicCap: targetCap,
          });
          TopicCrossrefs.set(
            stmtId,
            {
              stmtId,
              subjectCap: topicCap,
              targetCap,
              payload,
              issuerDid: callerDid,
            },
            1,
          );
        }
      }
    }

    return entityId;
  },
);

/** Updates a topic's title and `titleUpdatedBy` attribution in `.wasm`. */
export const setTitle = defineHandler(
  "setTitle",
  {
    params: [
      { name: "topicEntityId", kind: "utf8" },
      { name: "title", kind: "utf8" },
      { name: "authorJson", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
    ],
    returnType: "utf8",
  },
  ({ topicEntityId, title, authorJson, nowIso, lastActivitySeq }) => {
    const cleanTitle = strTrim(title);
    assert(
      cleanTitle.length > 0,
      "EMPTY_TOPIC_TITLE",
      "Topic title cannot be empty",
    );
    assert(
      Topics.has(topicEntityId),
      "TOPIC_NOT_FOUND",
      "Topic not found",
    );
    const row = Topics.get(topicEntityId);
    if (!isNull(row.shortName)) {
      const sn = row.shortName;
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: sn,
          title: cleanTitle,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedByJson: authorJson,
          titleUpdatedAt: nowIso,
        },
        1,
      );
    } else {
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: null,
          title: cleanTitle,
          lastActivityAt: nowIso,
          lastActivitySeq,
          titleUpdatedByJson: authorJson,
          titleUpdatedAt: nowIso,
        },
        1,
      );
    }
    return cleanTitle;
  },
);

/** Updates a topic's Markdown body verbatim and refreshes `@top/N` crossrefs. */
export const setBody = defineHandler(
  "setBody",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "topicEntityId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "authorJson", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({
    callerDid,
    topicEntityId,
    body,
    authorJson,
    nowIso,
    lastActivitySeq,
  }) => {
    assert(
      Topics.has(topicEntityId),
      "TOPIC_NOT_FOUND",
      "Topic not found",
    );
    const row = Topics.get(topicEntityId);
    let sourceDisplayId = topicEntityId;
    if (!isNull(row.shortName)) {
      const sn = row.shortName;
      sourceDisplayId = "top/" + sn;
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: sn,
          body,
          lastActivityAt: nowIso,
          lastActivitySeq,
          bodyUpdatedByJson: authorJson,
          bodyUpdatedAt: nowIso,
        },
        1,
      );
    } else {
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: null,
          body,
          lastActivityAt: nowIso,
          lastActivitySeq,
          bodyUpdatedByJson: authorJson,
          bodyUpdatedAt: nowIso,
        },
        1,
      );
    }

    const excerpt = body.slice(0, 120);
    const allMentions = regexExtractAll(body, TOP_MENTION_NFA);
    const count = strSplitCount(allMentions, "\n");
    for (let i = 0; i < count; i++) {
      const rawToken = strSplitAt(allMentions, "\n", i);
      const numStr = regexExtract(rawToken, "[0-9]+");
      if (numStr.length > 0 && TopicNames.has(numStr)) {
        const targetCap = TopicNames.get(numStr).memberCap;
        const targetEntityId = capHandleId(targetCap);
        if (targetEntityId !== topicEntityId) {
          const targetDisplayId = "top/" + numStr;
          const stmtId = "prose:" + topicEntityId + "->" + targetEntityId;
          const payload = stmtId +
            CROSSREF_FIELD_SEP +
            sourceDisplayId +
            CROSSREF_FIELD_SEP +
            topicEntityId +
            CROSSREF_FIELD_SEP +
            row.title +
            CROSSREF_FIELD_SEP +
            targetDisplayId +
            CROSSREF_FIELD_SEP +
            targetEntityId +
            CROSSREF_FIELD_SEP +
            callerDid +
            CROSSREF_FIELD_SEP +
            "prose-mention" +
            CROSSREF_FIELD_SEP +
            row.confidentiality +
            CROSSREF_FIELD_SEP +
            excerpt;
          TopicTargets.set(targetEntityId, {
            entityId: targetEntityId,
            topicCap: targetCap,
          });
          TopicCrossrefs.set(
            stmtId,
            {
              stmtId,
              subjectCap: row.topicCap,
              targetCap,
              payload,
              issuerDid: callerDid,
            },
            1,
          );
        }
      }
    }

    return topicEntityId;
  },
);

/** Appends a comment to a topic, bumps activity, and indexes `@top/N` mentions. */
export const addComment = defineHandler(
  "addComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "topicEntityId", kind: "utf8" },
      { name: "commentId", kind: "utf8", optional: true },
      { name: "body", kind: "utf8" },
      { name: "authorJson", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
  },
  ({
    callerDid,
    spaceDid,
    topicEntityId,
    commentId,
    body,
    authorJson,
    nowIso,
    lastActivitySeq,
  }) => {
    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0,
      "EMPTY_COMMENT_BODY",
      "Comment body cannot be empty",
    );
    assert(
      Topics.has(topicEntityId),
      "TOPIC_NOT_FOUND",
      "Topic not found",
    );
    const row = Topics.get(topicEntityId);

    const mintedCommentCap = mintCap(spaceDid, "topic-comment", "read");
    let resolvedCommentId = capHandleId(mintedCommentCap);
    if (!isNull(commentId)) {
      resolvedCommentId = commentId;
    }

    TopicComments.set(
      resolvedCommentId,
      {
        id: resolvedCommentId,
        topicEntityId,
        body: cleanBody,
        authorJson,
        createdAt: nowIso,
        editedAt: null,
        removedAt: null,
      },
      1,
    );

    let sourceDisplayId = topicEntityId;
    if (!isNull(row.shortName)) {
      const sn = row.shortName;
      sourceDisplayId = "top/" + sn;
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: sn,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        1,
      );
    } else {
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: null,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        1,
      );
    }

    const excerpt = cleanBody.slice(0, 120);
    const allMentions = regexExtractAll(cleanBody, TOP_MENTION_NFA);
    const count = strSplitCount(allMentions, "\n");
    for (let i = 0; i < count; i++) {
      const rawToken = strSplitAt(allMentions, "\n", i);
      const numStr = regexExtract(rawToken, "[0-9]+");
      if (numStr.length > 0 && TopicNames.has(numStr)) {
        const targetCap = TopicNames.get(numStr).memberCap;
        const targetEntityId = capHandleId(targetCap);
        if (targetEntityId !== topicEntityId) {
          const targetDisplayId = "top/" + numStr;
          const stmtId = "prose:" + topicEntityId + "->" + targetEntityId;
          const payload = stmtId +
            CROSSREF_FIELD_SEP +
            sourceDisplayId +
            CROSSREF_FIELD_SEP +
            topicEntityId +
            CROSSREF_FIELD_SEP +
            row.title +
            CROSSREF_FIELD_SEP +
            targetDisplayId +
            CROSSREF_FIELD_SEP +
            targetEntityId +
            CROSSREF_FIELD_SEP +
            callerDid +
            CROSSREF_FIELD_SEP +
            "prose-mention" +
            CROSSREF_FIELD_SEP +
            row.confidentiality +
            CROSSREF_FIELD_SEP +
            excerpt;
          TopicTargets.set(targetEntityId, {
            entityId: targetEntityId,
            topicCap: targetCap,
          });
          TopicCrossrefs.set(
            stmtId,
            {
              stmtId,
              subjectCap: row.topicCap,
              targetCap,
              payload,
              issuerDid: callerDid,
            },
            1,
          );
        }
      }
    }

    return resolvedCommentId;
  },
);

/** Edits a non-retracted comment after kernel `authored-by` verification. */
export const editComment = defineHandler(
  "editComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "topicEntityId", kind: "utf8" },
      { name: "commentId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    authoredByTupleChecks: [{ relation: TopicComments, keyParam: "commentId" }],
  },
  ({ callerDid, topicEntityId, commentId, body, nowIso }) => {
    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0,
      "EMPTY_COMMENT_BODY",
      "Edited comment body cannot be empty",
    );
    assert(
      Topics.has(topicEntityId),
      "TOPIC_NOT_FOUND",
      "Topic not found",
    );
    assert(
      TopicComments.has(commentId),
      "COMMENT_NOT_FOUND",
      "Comment not found",
    );
    const cmt = TopicComments.get(commentId);
    assert(
      cmt.topicEntityId === topicEntityId,
      "COMMENT_TOPIC_MISMATCH",
      "Comment does not belong to topic",
    );
    assert(
      isNull(cmt.removedAt),
      "COMMENT_RETRACTED",
      "Cannot edit a retracted comment",
    );

    TopicComments.set(
      commentId,
      {
        ...cmt,
        body: cleanBody,
        editedAt: nowIso,
        removedAt: null,
      },
      1,
    );

    const row = Topics.get(topicEntityId);
    let sourceDisplayId = topicEntityId;
    if (!isNull(row.shortName)) {
      sourceDisplayId = "top/" + row.shortName;
    }

    const excerpt = cleanBody.slice(0, 120);
    const allMentions = regexExtractAll(cleanBody, TOP_MENTION_NFA);
    const count = strSplitCount(allMentions, "\n");
    for (let i = 0; i < count; i++) {
      const rawToken = strSplitAt(allMentions, "\n", i);
      const numStr = regexExtract(rawToken, "[0-9]+");
      if (numStr.length > 0 && TopicNames.has(numStr)) {
        const targetCap = TopicNames.get(numStr).memberCap;
        const targetEntityId = capHandleId(targetCap);
        if (targetEntityId !== topicEntityId) {
          const targetDisplayId = "top/" + numStr;
          const stmtId = "prose:" + topicEntityId + "->" + targetEntityId;
          const payload = stmtId +
            CROSSREF_FIELD_SEP +
            sourceDisplayId +
            CROSSREF_FIELD_SEP +
            topicEntityId +
            CROSSREF_FIELD_SEP +
            row.title +
            CROSSREF_FIELD_SEP +
            targetDisplayId +
            CROSSREF_FIELD_SEP +
            targetEntityId +
            CROSSREF_FIELD_SEP +
            callerDid +
            CROSSREF_FIELD_SEP +
            "prose-mention" +
            CROSSREF_FIELD_SEP +
            row.confidentiality +
            CROSSREF_FIELD_SEP +
            excerpt;
          TopicTargets.set(targetEntityId, {
            entityId: targetEntityId,
            topicCap: targetCap,
          });
          TopicCrossrefs.set(
            stmtId,
            {
              stmtId,
              subjectCap: row.topicCap,
              targetCap,
              payload,
              issuerDid: callerDid,
            },
            1,
          );
        }
      }
    }

    return commentId;
  },
);

/** Soft-retracts a comment by stamping `removedAt` under `authored-by` check. */
export const removeComment = defineHandler(
  "removeComment",
  {
    params: [
      { name: "topicEntityId", kind: "utf8" },
      { name: "commentId", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
    ],
    returnType: "utf8",
    authoredByTupleChecks: [{ relation: TopicComments, keyParam: "commentId" }],
  },
  ({ topicEntityId, commentId, nowIso }) => {
    assert(
      TopicComments.has(commentId),
      "COMMENT_NOT_FOUND",
      "Comment not found",
    );
    const cmt = TopicComments.get(commentId);
    assert(
      cmt.topicEntityId === topicEntityId,
      "COMMENT_TOPIC_MISMATCH",
      "Comment does not belong to topic",
    );
    if (!isNull(cmt.editedAt)) {
      const prevEdited = cmt.editedAt;
      TopicComments.set(
        commentId,
        {
          ...cmt,
          editedAt: prevEdited,
          removedAt: nowIso,
        },
        1,
      );
    } else {
      TopicComments.set(
        commentId,
        {
          ...cmt,
          editedAt: null,
          removedAt: nowIso,
        },
        1,
      );
    }
    return commentId;
  },
);

/** Validates `http(s)://` URL and attaches a `TopicLink` inside `.wasm`. */
export const addLink = defineHandler(
  "addLink",
  {
    params: [
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "topicEntityId", kind: "utf8" },
      { name: "linkId", kind: "utf8", optional: true },
      { name: "kind", kind: "utf8" },
      { name: "url", kind: "utf8" },
      { name: "label", kind: "utf8" },
      { name: "authorJson", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
    ],
    returnType: "utf8",
  },
  ({
    spaceDid,
    topicEntityId,
    linkId,
    kind,
    url,
    label,
    authorJson,
    nowIso,
    lastActivitySeq,
  }) => {
    const cleanUrl = strTrim(url);
    const proto = regexExtract(cleanUrl, "^https?://");
    assert(
      proto.length > 0,
      "INVALID_LINK_URL",
      "TopicLink url must use http(s)://",
    );
    assert(
      Topics.has(topicEntityId),
      "TOPIC_NOT_FOUND",
      "Topic not found",
    );
    const row = Topics.get(topicEntityId);

    const mintedLinkCap = mintCap(spaceDid, "topic-link", "read");
    let resolvedLinkId = capHandleId(mintedLinkCap);
    if (!isNull(linkId)) {
      resolvedLinkId = linkId;
    }

    const cleanKind = strTrim(kind);
    const effectiveKind = cleanKind.length > 0 ? cleanKind : "web";
    const cleanLabel = strTrim(label);
    const effectiveLabel = cleanLabel.length > 0 ? cleanLabel : cleanUrl;

    TopicLinks.set(
      resolvedLinkId,
      {
        id: resolvedLinkId,
        topicEntityId,
        kind: effectiveKind,
        url: cleanUrl,
        label: effectiveLabel,
        authorJson,
        addedAt: nowIso,
        removedAt: null,
      },
      1,
    );

    if (!isNull(row.shortName)) {
      const sn = row.shortName;
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: sn,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        1,
      );
    } else {
      Topics.set(
        topicEntityId,
        {
          ...row,
          shortName: null,
          lastActivityAt: nowIso,
          lastActivitySeq,
        },
        1,
      );
    }

    return resolvedLinkId;
  },
);

/** Soft-retracts a topic link by stamping `removedAt` under `authored-by` check. */
export const removeLink = defineHandler(
  "removeLink",
  {
    params: [
      { name: "topicEntityId", kind: "utf8" },
      { name: "linkId", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
    ],
    returnType: "utf8",
    authoredByTupleChecks: [{ relation: TopicLinks, keyParam: "linkId" }],
  },
  ({ topicEntityId, linkId, nowIso }) => {
    assert(TopicLinks.has(linkId), "LINK_NOT_FOUND", "Link not found");
    const lnk = TopicLinks.get(linkId);
    assert(
      lnk.topicEntityId === topicEntityId,
      "LINK_TOPIC_MISMATCH",
      "Link does not belong to topic",
    );
    TopicLinks.set(
      linkId,
      {
        ...lnk,
        removedAt: nowIso,
      },
      1,
    );
    return linkId;
  },
);

/** Commits an explicit or private stand-off `TopicCrossrefs` statement. */
export const mentionTopic = defineHandler(
  "mentionTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "sourceCap", kind: "cap_read" },
      { name: "targetCap", kind: "cap_read" },
      { name: "stmtKind", kind: "utf8" },
      { name: "sourceTopicId", kind: "utf8" },
      { name: "sourceTitle", kind: "utf8" },
      { name: "targetTopicId", kind: "utf8" },
      { name: "confidentiality", kind: "utf8" },
      { name: "excerpt", kind: "utf8" },
    ],
    returnType: "utf8",
  },
  ({
    callerDid,
    sourceCap,
    targetCap,
    stmtKind,
    sourceTopicId,
    sourceTitle,
    targetTopicId,
    confidentiality,
    excerpt,
  }) => {
    const sourceEntityId = capHandleId(sourceCap);
    const targetEntityId = capHandleId(targetCap);
    const prefix = stmtKind === "private-note"
      ? "private:"
      : stmtKind === "prose-mention"
      ? "prose:"
      : "explicit:";
    const stmtId = prefix + sourceEntityId + "->" + targetEntityId;
    const payload = stmtId +
      CROSSREF_FIELD_SEP +
      sourceTopicId +
      CROSSREF_FIELD_SEP +
      sourceEntityId +
      CROSSREF_FIELD_SEP +
      sourceTitle +
      CROSSREF_FIELD_SEP +
      targetTopicId +
      CROSSREF_FIELD_SEP +
      targetEntityId +
      CROSSREF_FIELD_SEP +
      callerDid +
      CROSSREF_FIELD_SEP +
      stmtKind +
      CROSSREF_FIELD_SEP +
      confidentiality +
      CROSSREF_FIELD_SEP +
      excerpt;

    TopicTargets.set(targetEntityId, {
      entityId: targetEntityId,
      topicCap: targetCap,
    });
    TopicCrossrefs.set(
      stmtId,
      {
        stmtId,
        subjectCap: sourceCap,
        targetCap,
        payload,
        issuerDid: callerDid,
      },
      2,
    );
    return stmtId;
  },
);

/** Retracts an explicit stand-off crossref statement enforcing `issuerDid`. */
export const unmentionTopic = defineHandler(
  "unmentionTopic",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "sourceCap", kind: "cap_read" },
      { name: "targetCap", kind: "cap_read" },
    ],
    returnType: "bool",
  },
  ({ callerDid, sourceCap, targetCap }) => {
    const sourceEntityId = capHandleId(sourceCap);
    const targetEntityId = capHandleId(targetCap);
    const stmtId = "explicit:" + sourceEntityId + "->" + targetEntityId;
    if (!TopicCrossrefs.has(stmtId)) {
      return false;
    }
    const existing = TopicCrossrefs.get(stmtId);
    assert(
      existing.issuerDid === callerDid,
      "ISSUER_MISMATCH",
      "Only the statement issuer may retract a mention",
    );
    TopicCrossrefs.delete(stmtId, 2);
    return true;
  },
);

/** Deletes a single persisted row by relation tag during snapshot replacement. */
export const purgeExistingRow = defineHandler(
  "purgeExistingRow",
  {
    params: [
      { name: "relationTag", kind: "utf8" },
      { name: "primaryKey", kind: "utf8" },
    ],
    returnType: "bool",
  },
  ({ relationTag, primaryKey }) => {
    if (relationTag === "topics") {
      Topics.delete(primaryKey, 1);
    } else if (relationTag === "topicLinks") {
      TopicLinks.delete(primaryKey, 1);
    } else if (relationTag === "topicComments") {
      TopicComments.delete(primaryKey, 1);
    } else if (relationTag === "crossrefs") {
      TopicCrossrefs.delete(primaryKey, 2);
    } else if (relationTag === "names") {
      TopicNames.delete(primaryKey);
    } else if (relationTag === "counters") {
      Counters.delete(primaryKey);
    } else if (relationTag === "topicTargets") {
      TopicTargets.delete(primaryKey);
    }
    return true;
  },
);

/** Bounded `O(K)` active board window view (`K = 50`) in `DemandIvmEngine`. */
export const activeTopicsWindow = defineView(
  "activeTopicsWindow",
  scan(Topics)
    .filter((row) => !row.archived)
    .topK("lastActivitySeq", "desc", 50),
);

/** Bounded `O(K)` public-only active board window view (`K = 50`). */
export const publicTopicsWindow = defineView(
  "publicTopicsWindow",
  scan(Topics)
    .filter((row) => !row.archived && row.confidentiality === "public")
    .topK("lastActivitySeq", "desc", 50),
);

/** Point-lookup view projecting one clearance-checked `Topics` row by key. */
export const topicByKey = defineView("topicByKey", scan(Topics), {
  keyLookupColumn: "entityId",
});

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
          <cf-profile-badge $profile={profileWish.result} />
          <cf-button onClick={submitTopic()}>New Topic</cf-button>
          <section data-view={activeTopicsWindow ? "activeTopicsWindow" : ""} />
        </cf-screen>
      </cf-theme>
    ),
    activeTopicsWindow,
    topicBacklinks,
  };
});
