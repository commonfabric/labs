/**
 * Pure untrusted `Topic` detail pattern module compiled ahead-of-time via
 * `compilePatternSource()` into a zero-legacy `PlanBundle` with `<TrustedSurface>`
 * `TopicDetail` and audited CFC §8.17 stand-off `TopicCrossrefs` backlinks.
 */

import {
  assert,
  capHandleId,
  defineHandler,
  defineRelation,
  defineStatement,
  defineView,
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

/** Appends a comment from the `TopicDetail` `<TrustedSurface>` in `.wasm`. */
export const detailAddComment = defineHandler(
  "detailAddComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "topicEntityId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "authorJson", kind: "utf8" },
      { name: "nowIso", kind: "utf8" },
      { name: "lastActivitySeq", kind: "i64" },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    trustedSurface: {
      surfaceId: "TopicDetail",
      actionId: "AddComment",
    },
  },
  ({
    callerDid,
    spaceDid,
    topicEntityId,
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
    const commentId = capHandleId(mintCap(spaceDid, "topic-comment", "read"));

    TopicComments.set(
      commentId,
      {
        id: commentId,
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
          const stmtId = "prose:" + topicEntityId + "->" + targetEntityId;
          const payload = stmtId +
            CROSSREF_FIELD_SEP +
            sourceDisplayId +
            CROSSREF_FIELD_SEP +
            topicEntityId +
            CROSSREF_FIELD_SEP +
            row.title +
            CROSSREF_FIELD_SEP +
            "top/" +
            numStr +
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

/** Bounded active comments view (`K = 100`) on `TopicComments`. */
export const activeTopicComments = defineView(
  "activeTopicComments",
  scan(TopicComments)
    .filter((row) => isNull(row.removedAt))
    .topK("createdAt", "asc", 100),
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

export default pattern(() => {
  const profileWish = wish({ query: "#profile" });

  return {
    [NAME]: "Topic",
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern="TopicDetail"
          data-ui-action="AddComment"
        >
          <cf-profile-badge $profile={profileWish.result} />
          <cf-button onClick={detailAddComment()}>Comment</cf-button>
          <section
            aria-label="Referenced by"
            data-view={topicBacklinks ? "topicBacklinks" : ""}
          />
          <section
            data-view={activeTopicComments ? "activeTopicComments" : ""}
          />
        </cf-screen>
      </cf-theme>
    ),
    topicBacklinks,
    activeTopicComments,
  };
});
