/**
 * Self-contained `Topic` detail pattern module compiled ahead-of-time via
 * `compilePatternSource()` into a verified `PlanBundle` with
 * `<TrustedSurface>` `TopicDetail`, unforgeable `systemBinding` timestamps and
 * caller identity, `#profile` face joins, and audited CFC §8.17 backlinks.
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
  wish,
} from "../src/stdlib/pattern-dsl.ts";

/** Engineering team confidentiality class (`team-eng`). */
export const TEAM_CONF = defineConfClass(1, ["team-eng"]);

/** Personal isolated `.uhot` note confidentiality class (`owner-private`). */
export const PRIVATE_NOTE_CONF = defineConfClass(2, ["owner-private"]);

const COMMENT_SEQ_KEY = "comment_seq";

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

/** Monotonic sequence counters shared with `topics.tsx`. */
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

/** Audited stand-off `TopicCrossrefs` statement table for CFC §8.17 backlinks. */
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
 * Helper for views and `resolveTopicEntityId()`, which resolves an `entityId`
 * or `top/N` shorthand to its canonical `entityId`, or `""` when unmatched.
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
 * Helper for `detailAddComment()`, which resolves `ref` via `Topics` or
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
 * Helper for `detailAddComment()`, which retracts prior stand-off mentions for
 * `(sourceEntityId, tagPrefix)`, extracts boundary-delimited `@top/N` mentions
 * in `.wasm`, and writes updated `TopicCrossrefs` statements.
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

/** Appends a comment from the `TopicDetail` `<TrustedSurface>` in `.wasm`. */
export const detailAddComment = defineHandler(
  "detailAddComment",
  {
    params: [
      { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
      { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
      { name: "nowMs", kind: "i64", systemBinding: "nowMs" },
      { name: "nowIso", kind: "utf8", systemBinding: "nowIso" },
      { name: "topicId", kind: "utf8" },
      { name: "body", kind: "utf8" },
      { name: "commentId", kind: "utf8", optional: true },
    ],
    returnType: "utf8",
    maxFuel: 45_000,
    trustedSurface: {
      surfaceId: "TopicDetail",
      actionId: "AddComment",
    },
  },
  ({ callerDid, spaceDid, nowMs, nowIso, topicId, body, commentId }) => {
    if (!TeamGate.has("init")) {
      TeamGate.set("init", { gateKey: "init", mark: "" }, 0);
    }
    const cleanBody = strTrim(body);
    assert(
      cleanBody.length > 0,
      "EMPTY_COMMENT_BODY",
      "Comment body cannot be empty",
    );
    assert(
      WishedProfiles.has(callerDid),
      "PROFILE_REQUIRED",
      "Caller must have a registered #profile to post a comment",
    );
    const profile = WishedProfiles.get(callerDid);
    const authorName = strTrim(profile.name).length > 0
      ? profile.name
      : callerDid;

    const entityId = resolveTopicEntityId(topicId);
    const row = Topics.get(entityId);
    if (row.isTeamOnly) {
      assert(
        callerHasClearance(TEAM_CONF),
        "CFC_CLEARANCE_DENIED",
        "Team clearance required",
      );
    }

    const mintedId = capHandleId(mintCap(spaceDid, "topic-comment", "read"));
    const resolvedId = !isNull(commentId) && strTrim(commentId).length > 0
      ? strTrim(commentId)
      : mintedId;
    assert(
      !TopicComments.has(resolvedId),
      "DUPLICATE_COMMENT_ID",
      "Comment ID already exists",
    );

    const lastActivitySeq = nowMs * 1000 + row.numericId;

    if (row.isTeamOnly) {
      const tm = TeamGate.has("init") ? TeamGate.get("init").mark : "";
      let teamSeq = 1;
      if (TeamCounters.has(COMMENT_SEQ_KEY)) {
        teamSeq = TeamCounters.get(COMMENT_SEQ_KEY).nextValue + 1;
      }
      TeamCounters.set(
        COMMENT_SEQ_KEY + tm,
        {
          counterKey: COMMENT_SEQ_KEY,
          nextValue: teamSeq,
        },
        TEAM_CONF,
      );
      const createdMs = nowMs * 1000 + teamSeq;
      TopicComments.set(
        resolvedId + tm,
        {
          commentId: resolvedId,
          topicEntityId: entityId,
          body: cleanBody + tm,
          authorDid: callerDid,
          authorName,
          authorKind: "person",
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
      let pubSeq = 1;
      if (Counters.has(COMMENT_SEQ_KEY)) {
        pubSeq = Counters.get(COMMENT_SEQ_KEY).nextValue + 1;
      }
      Counters.set(
        COMMENT_SEQ_KEY,
        {
          counterKey: COMMENT_SEQ_KEY,
          nextValue: pubSeq,
        },
        0,
      );
      const createdMs = nowMs * 1000 + pubSeq;
      TopicComments.set(
        resolvedId,
        {
          commentId: resolvedId,
          topicEntityId: entityId,
          body: cleanBody,
          authorDid: callerDid,
          authorName,
          authorKind: "person",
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
      "cmt:" + callerDid + ":" + resolvedId,
    );
    return resolvedId;
  },
);

/**
 * Parameterized active comments view (`K = 100`) for `topicId` joined with live
 * `#profile` faces.
 */
export const activeTopicComments = defineView(
  "activeTopicComments",
  {
    params: [{ name: "topicId", kind: "utf8" }],
  },
  (env) =>
    scan(TopicComments)
      .filter((row) => {
        const resolvedEntityId = tryResolveTopicEntityId(env.topicId);
        return resolvedEntityId.length > 0 &&
          !row.removed &&
          row.topicEntityId === resolvedEntityId;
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
        createdAt: r.createdAt,
        createdMs: r.createdMs,
        editedAt: r.editedAt,
      }))
      .topK("createdMs", "asc", 100),
);

/** Parameterized inbound `"Referenced by"` backlink cards view. */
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
          <cf-hstack justify="between" align="center" gap="3">
            <cf-profile-badge $profile={profileWish.result} />
            <cf-badge variant="outline" color="neutral" size="sm">
              {uiState("topicId", "top/1")}
            </cf-badge>
          </cf-hstack>
          <cf-vstack gap="3">
            <cf-vstack gap="2">
              <cf-each
                view={activeTopicComments}
                params={{ topicId: uiState("topicId", "top/1") }}
                key="commentId"
                empty={<p className="cf-muted">No comments yet.</p>}
              >
                {(cmt: ViewRow<typeof activeTopicComments>) => (
                  <cf-card>
                    <cf-vstack gap="1">
                      <cf-hstack justify="between" align="center" gap="2">
                        <strong>
                          {(cmt.authorAvatar ? cmt.authorAvatar + " " : "") +
                            cmt.authorName}
                        </strong>
                        <span className="cf-muted">{cmt.createdAt}</span>
                      </cf-hstack>
                      <cf-markdown content={cmt.body} compact />
                    </cf-vstack>
                  </cf-card>
                )}
              </cf-each>
            </cf-vstack>

            <cf-hstack gap="2" align="end">
              <cf-textarea
                rows={2}
                placeholder="Write a comment..."
                value={uiState("commentBody", "")}
                oncf-input={bindUiState("commentBody")}
              />
              <cf-button
                color="primary"
                variant="solid"
                size="md"
                onClick={detailAddComment(
                  {
                    topicId: uiState("topicId", "top/1"),
                    body: uiState("commentBody", ""),
                  },
                  { clearUiState: ["commentBody"] },
                )}
              >
                Comment
              </cf-button>
            </cf-hstack>

            <section aria-label="Referenced by">
              <cf-card>
                <cf-vstack gap="2">
                  <h4>Referenced by</h4>
                  <cf-each
                    view={topicInboundRefsView}
                    params={{ topicId: uiState("topicId", "top/1") }}
                    key="stmtId"
                    empty={<p className="cf-muted">No backlinks.</p>}
                  >
                    {(ref: ViewRow<typeof topicInboundRefsView>) => (
                      <cf-hstack gap="2" align="center" wrap>
                        <cf-button
                          color="neutral"
                          variant="outline"
                          size="sm"
                          onClick={setUiState({ topicId: ref.sourceTopicId })}
                        >
                          {ref.sourceTopicId + " — " + ref.sourceTitle}
                        </cf-button>
                        <span className="cf-muted">{ref.excerpt}</span>
                      </cf-hstack>
                    )}
                  </cf-each>
                </cf-vstack>
              </cf-card>
            </section>
          </cf-vstack>
        </cf-screen>
      </cf-theme>
    ),
    topicBacklinks,
    topicInboundRefsView,
    activeTopicComments,
  };
});
