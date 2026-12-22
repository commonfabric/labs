/**
 * Unit tests for `tasks/m1-tracker/sync-m1.ts` Astra, Cubic, CI check
 * classification, head-freshness, operator allowlist, snapshot atomicity,
 * and Compiled Row Runtime v2 lexical record encoding.
 */

import { test } from "@commonfabric/test-support/test";
import { assertEquals, assertRejects, assertStringIncludes } from "@std/assert";
import {
  buildAllowedRepos,
  buildRepoPullRequestsGraphQlQuery,
  classifyAstraFromNodes,
  classifyChecksFromNodes,
  classifyCubicFromNodes,
  encodeLexicalRecord,
  encodePublishGitHubSnapshotArgs,
  encodePublishTopicsSnapshotArgs,
  extractWindowRecordArray,
  extractWindowSingletonValue,
  filterWatchedPrsByAllowlist,
  isSessionSelfNote,
  normalizePrNode,
  type RawGraphQlPr,
  runGitHubSync,
  runTopicsSync,
} from "./sync-m1.ts";

test("isSessionSelfNote filters session notes but preserves Astra reviews", () => {
  assertEquals(isSessionSelfNote("Pushed fix.\n<!-- session-note -->"), true);
  assertEquals(isSessionSelfNote("a1b2c3d fixed the scorer edge case."), true);
  assertEquals(
    isSessionSelfNote("## Re-review\nI support merging this PR."),
    false,
  );
  assertEquals(
    isSessionSelfNote("I would hold until the race under store lock is fixed."),
    false,
  );
  assertEquals(
    isSessionSelfNote("I do not support merging this revision."),
    false,
  );
});

test("normalizePrNode classifies Astra verdict, Cubic threads, head identity, and failed checks", () => {
  const raw: RawGraphQlPr = {
    number: 12970,
    title: "Story 3 participant mode",
    url: "https://github.com/commonfabric/cfs/pull/12970",
    state: "OPEN",
    isDraft: false,
    createdAt: "2026-12-16T08:00:00Z",
    updatedAt: "2026-12-16T20:00:00Z",
    headRefName: "neon/m1-s3-participant",
    baseRefName: "main",
    mergeable: "MERGEABLE",
    author: { login: "mathpirate" },
    comments: {
      nodes: [
        {
          author: { login: "mathpirate" },
          createdAt: "2026-12-16T19:00:00Z",
          url: "https://github.com/commonfabric/cfs/pull/12970#issuecomment-1",
          body: "I would hold until P1 is fixed.",
        },
        {
          author: { login: "mathpirate" },
          createdAt: "2026-12-16T19:30:00Z",
          url: "https://github.com/commonfabric/cfs/pull/12970#issuecomment-2",
          body: "Pushed 23694681c3 addressing P1.\n<!-- session-note -->",
        },
        {
          author: { login: "mathpirate" },
          createdAt: "2026-12-16T20:00:00Z",
          url: "https://github.com/commonfabric/cfs/pull/12970#issuecomment-3",
          body: "## Re-review\nI support merging this branch now.",
        },
      ],
    },
    reviews: {
      nodes: [
        {
          author: { login: "cubic-dev-ai[bot]" },
          createdAt: "2026-12-16T19:45:00Z",
          url:
            "https://github.com/commonfabric/cfs/pull/12970#pullrequestreview-1",
          body: "**No issues found** in this revision.",
          state: "COMMENTED",
        },
      ],
    },
    reviewThreads: {
      totalCount: 2,
      pageInfo: { hasNextPage: false, hasPreviousPage: false },
      nodes: [
        {
          isResolved: true,
          comments: { nodes: [{ author: { login: "cubic-dev-ai[bot]" } }] },
        },
        {
          isResolved: false,
          comments: { nodes: [{ author: { login: "cubic-dev-ai[bot]" } }] },
        },
      ],
    },
    commits: {
      nodes: [{
        commit: {
          oid: "23694681c3",
          committedDate: "2026-12-16T19:25:00Z",
          statusCheckRollup: {
            state: "FAILURE",
            contexts: {
              nodes: [
                {
                  __typename: "CheckRun",
                  name: "ci / unit",
                  status: "COMPLETED",
                  conclusion: "SUCCESS",
                },
                {
                  __typename: "CheckRun",
                  name: "ci / guards",
                  status: "COMPLETED",
                  conclusion: "FAILURE",
                },
              ],
            },
          },
        },
      }],
    },
  };

  assertEquals(classifyAstraFromNodes(raw, "mathpirate").verdict, "supports");
  assertEquals(classifyCubicFromNodes(raw), {
    signedOff: false,
    unresolvedThreads: 1,
    threadsUnknown: false,
    lastReviewAt: "2026-12-16T19:45:00Z",
  });
  assertEquals(classifyChecksFromNodes(raw), {
    rollup: "failure",
    total: 2,
    failed: ["ci / guards"],
    pendingCount: 0,
  });

  const normalized = normalizePrNode("commonfabric/cfs", raw, "mathpirate");
  assertEquals(normalized.track, "s3");
  assertEquals(normalized.astraVerdict, "supports");
  assertEquals(normalized.headSha, "23694681c3");
  assertEquals(normalized.headCommittedAt, "2026-12-16T19:25:00Z");
  assertEquals(normalized.cubicThreadsUnknown, false);
  assertEquals(normalized.failedChecks, ["ci / guards"]);
});

test("classifyCubicFromNodes strips HTML comment headers and flags truncated or missing thread windows as unknown", () => {
  const base: RawGraphQlPr = {
    number: 12817,
    title: "Table-top contract test",
    url: "https://github.com/commonfabric/cfs/pull/12817",
    state: "MERGED",
    isDraft: false,
    createdAt: "2026-12-16T00:00:00Z",
    updatedAt: "2026-12-16T20:00:00Z",
    headRefName: "opus/m1-s1-contract",
    baseRefName: "main",
    reviewThreads: {
      totalCount: 0,
      pageInfo: { hasNextPage: false, hasPreviousPage: false },
      nodes: [],
    },
    reviews: {
      nodes: [{
        author: { login: "cubic-dev-ai" },
        createdAt: "2026-12-16T00:29:18Z",
        body:
          "<!-- cubic:review-summary:start -->\n**No issues found** across 4 files\n<!-- cubic:review-summary:end -->",
        state: "COMMENTED",
      }],
    },
  };
  assertEquals(classifyCubicFromNodes(base), {
    signedOff: true,
    unresolvedThreads: 0,
    threadsUnknown: false,
    lastReviewAt: "2026-12-16T00:29:18Z",
  });

  const followUp: RawGraphQlPr = {
    ...base,
    reviews: {
      nodes: [{
        author: { login: "cubic-dev-ai[bot]" },
        createdAt: "2026-12-16T01:00:00Z",
        body:
          "<!-- cubic:review-summary:start -->\n**All reported issues were addressed** across 4 files\n<!-- cubic:review-summary:end -->",
        state: "COMMENTED",
      }],
    },
  };
  assertEquals(classifyCubicFromNodes(followUp).signedOff, true);

  // Truncated via hasNextPage -> threadsUnknown: true and signedOff: false.
  const truncatedPage: RawGraphQlPr = {
    ...base,
    reviewThreads: {
      totalCount: 100,
      pageInfo: { hasNextPage: true, hasPreviousPage: false },
      nodes: [],
    },
  };
  assertEquals(classifyCubicFromNodes(truncatedPage).threadsUnknown, true);
  assertEquals(classifyCubicFromNodes(truncatedPage).signedOff, false);

  // Truncated via totalCount > nodes.length -> threadsUnknown: true and signedOff: false.
  const truncatedCount: RawGraphQlPr = {
    ...base,
    reviewThreads: {
      totalCount: 120,
      pageInfo: { hasNextPage: false, hasPreviousPage: false },
      nodes: [],
    },
  };
  assertEquals(classifyCubicFromNodes(truncatedCount).threadsUnknown, true);
  assertEquals(classifyCubicFromNodes(truncatedCount).signedOff, false);

  // Missing reviewThreads connection -> threadsUnknown: true and signedOff: false.
  const missingThreads: RawGraphQlPr = {
    ...base,
    reviewThreads: undefined,
  };
  assertEquals(classifyCubicFromNodes(missingThreads).threadsUnknown, true);
  assertEquals(classifyCubicFromNodes(missingThreads).signedOff, false);
});

test("classifyAstraFromNodes handles negation, bodyless approvals, curly apostrophes, and opening precedence", () => {
  const makePr = (bodies: string[]): RawGraphQlPr => ({
    number: 12817,
    title: "Test PR",
    url: "https://github.com/commonfabric/cfs/pull/12817",
    state: "OPEN",
    isDraft: false,
    createdAt: "2026-12-16T00:00:00Z",
    updatedAt: "2026-12-16T20:00:00Z",
    headRefName: "opus/m1-s1-test",
    baseRefName: "main",
    comments: {
      nodes: bodies.map((body, idx) => ({
        author: { login: "mathpirate" },
        createdAt: `2026-12-16T20:0${idx}:00Z`,
        url:
          `https://github.com/commonfabric/cfs/pull/12817#issuecomment-${idx}`,
        body,
      })),
    },
  });

  // Exact Astra negation cases MUST classify as holds, NEVER supports.
  assertEquals(
    classifyAstraFromNodes(
      makePr(["I do not support merging this revision."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["This is not ready to merge."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["I don't support merging until tests pass."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["I cannot support merging this change."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["Not yet ready to merge."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["Doesn't look good to merge."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["LGTM\nBlocking finding remains."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["I would hold for a P1.", "LGTM\n<!-- session-note -->"]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  assertEquals(
    classifyAstraFromNodes(
      {
        ...makePr([]),
        comments: {
          nodes: [{
            author: { login: "other-reviewer" },
            createdAt: "2026-12-16T20:05:00Z",
            url:
              "https://github.com/commonfabric/cfs/pull/12817#issuecomment-99",
            body: "Review by Astra: LGTM",
          }],
        },
      },
      "mathpirate",
    ).verdict,
    "none",
  );

  // Positive approvals & opening precedence still work.
  assertEquals(
    classifyAstraFromNodes(
      makePr([
        "I would hold `bb81aefbad` for one P2.",
        "Final review of the merged head. I supported merging `0dcc0c5b36`. CI is green.",
      ]),
      "mathpirate",
    ).verdict,
    "supports",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["**I’d merge this once CI is green.** I found no M0 blocker."]),
      "mathpirate",
    ).verdict,
    "supports",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr([
        "**Review by Astra on behalf of Gideon at [`88c5566775`](https://example.com). I recommend merging after #11554.**\n\nPreviously I would hold for the lock race; that is resolved.",
      ]),
      "mathpirate",
    ).verdict,
    "supports",
  );
  assertEquals(
    classifyAstraFromNodes(
      makePr(["**Hold `abc1234` for a write-path race.**"]),
      "mathpirate",
    ).verdict,
    "holds",
  );

  // Bodyless APPROVED review by Astra login is preserved.
  const bodylessPr: RawGraphQlPr = {
    ...makePr([]),
    reviews: {
      nodes: [{
        author: { login: "mathpirate" },
        createdAt: "2026-12-16T20:10:00Z",
        url:
          "https://github.com/commonfabric/cfs/pull/12817#pullrequestreview-9",
        body: "",
        state: "APPROVED",
        commit: { oid: "deadbeef01" },
      }],
    },
  };
  const bodyless = classifyAstraFromNodes(bodylessPr, "mathpirate");
  assertEquals(bodyless.verdict, "supports");
  assertEquals(bodyless.commitId, "deadbeef01");

  // Round-3 common regression fixtures (matched 1:1 in pr-readiness.test.tsx):
  // 1. Intervening-word refusal must be holds, never supports.
  assertEquals(
    classifyAstraFromNodes(
      makePr(["Review by Astra. I do not currently support merging."]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  // 2. Single-line resolved-historical clause followed by an active hold + historical support.
  assertEquals(
    classifyAstraFromNodes(
      makePr([
        "Previous issue fixed. I would hold for another blocker. Do not merge. Earlier I supported merging.",
      ]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  // 3. Historical past-tense support alone (without active current support) is reviewed, not supports.
  assertEquals(
    classifyAstraFromNodes(
      makePr(["Previous issue fixed. Earlier I supported merging."]),
      "mathpirate",
    ).verdict,
    "reviewed",
  );
  // 4. Quoted or later-paragraph LGTM with neutral opening is reviewed, not supports.
  assertEquals(
    classifyAstraFromNodes(
      makePr([
        "Review summary for this revision.\n\n> I support merging this once checks land.\n\nAnother paragraph mentioning LGTM.",
      ]),
      "mathpirate",
    ).verdict,
    "reviewed",
  );
  // 5. Retracted change request ("No longer requesting changes") on APPROVED is supports.
  const retractedPr: RawGraphQlPr = {
    ...makePr([]),
    reviews: {
      nodes: [{
        author: { login: "mathpirate" },
        createdAt: "2026-12-16T20:12:00Z",
        url:
          "https://github.com/commonfabric/cfs/pull/12817#pullrequestreview-10",
        body: "No longer requesting changes. I support merging.",
        state: "APPROVED",
        commit: { oid: "deadbeef01" },
      }],
    },
  };
  assertEquals(
    classifyAstraFromNodes(retractedPr, "mathpirate").verdict,
    "supports",
  );
  // 6. Negated P1/P2 finding ("No P1 finding remains") is supports, not holds.
  assertEquals(
    classifyAstraFromNodes(
      makePr(["No P1 finding remains. I support merging this revision."]),
      "mathpirate",
    ).verdict,
    "supports",
  );
  // 7. Active hold mentioning a previously noted/resolved issue stays holds.
  assertEquals(
    classifyAstraFromNodes(
      makePr([
        "I would hold until the previously noted issue is resolved.",
      ]),
      "mathpirate",
    ).verdict,
    "holds",
  );
  // 8. Short opening line mentioning "Earlier" preserves newline boundary before support line.
  assertEquals(
    classifyAstraFromNodes(
      makePr(["Earlier I had concerns\nI support merging."]),
      "mathpirate",
    ).verdict,
    "supports",
  );
});

test("normalizePrNode downgrades stale Astra approvals when head commit advances", () => {
  const staleBySha: RawGraphQlPr = {
    number: 13520,
    title: "Stale approval test",
    url: "https://github.com/commonfabric/cfs/pull/13520",
    state: "OPEN",
    isDraft: false,
    createdAt: "2026-12-01T08:00:00Z",
    updatedAt: "2026-12-02T12:05:00Z",
    headRefName: "neon/m1-s1-stale",
    baseRefName: "main",
    reviews: {
      nodes: [{
        author: { login: "mathpirate" },
        createdAt: "2026-12-01T12:00:00Z",
        body: "I support merging oldhead1.",
        state: "APPROVED",
        commit: { oid: "oldhead1234" },
      }],
    },
    commits: {
      nodes: [{
        commit: {
          oid: "newhead5678",
          committedDate: "2026-12-02T12:00:00Z",
        },
      }],
    },
  };
  const normalized = normalizePrNode(
    "commonfabric/cfs",
    staleBySha,
    "mathpirate",
  );
  assertEquals(normalized.headSha, "newhead5678");
  assertEquals(normalized.headCommittedAt, "2026-12-02T12:00:00Z");
  assertEquals(normalized.astraCommitId, "oldhead1234");
  assertEquals(normalized.astraVerdict, "reviewed");

  // Two distinct 40-char SHAs sharing a 7-char prefix MUST downgrade to reviewed.
  const collision: RawGraphQlPr = {
    ...staleBySha,
    reviews: {
      nodes: [{
        author: { login: "mathpirate" },
        createdAt: "2026-12-02T12:05:00Z",
        body: "I support merging.",
        state: "APPROVED",
        commit: { oid: "abc1234000000000000000000000000000000001" },
      }],
    },
    commits: {
      nodes: [{
        commit: {
          oid: "abc1234000000000000000000000000000000002",
          committedDate: "2026-12-02T12:00:00Z",
        },
      }],
    },
  };
  assertEquals(
    normalizePrNode("commonfabric/cfs", collision, "mathpirate").astraVerdict,
    "reviewed",
  );
});

test("encodeLexicalRecord encodes all 31 SnapshotPrPayload fields in lexical key order", () => {
  assertEquals(encodeLexicalRecord({ zeta: 2, alpha: "a", mid: true }), {
    "0": "a",
    "1": true,
    "2": 2,
  });

  const topicArgs = encodePublishTopicsSnapshotArgs(7, [
    {
      author: "Gideon",
      bodySnippet: "Hub notes",
      commentCount: 3,
      lastActivityMs: 1_766_200_000_000,
      number: 4271,
      title: "Artifacts M1 Hub",
    },
  ]);
  assertEquals(topicArgs, {
    revision: 7,
    topics: [
      {
        "0": "Gideon",
        "1": "Hub notes",
        "2": 3,
        "3": 1_766_200_000_000,
        "4": 4271,
        "5": "Artifacts M1 Hub",
      },
    ],
  });

  const pr = normalizePrNode("commonfabric/cfs", {
    number: 13510,
    title: "Row github store",
    url: "https://github.com/commonfabric/cfs/pull/13510",
    state: "OPEN",
    isDraft: false,
    createdAt: "2026-12-21T07:00:00Z",
    updatedAt: "2026-12-21T07:55:00Z",
    headRefName: "neon/row-github-store",
    baseRefName: "row-runtime",
    author: { login: "mathpirate" },
    reviewThreads: {
      totalCount: 0,
      pageInfo: { hasNextPage: false, hasPreviousPage: false },
      nodes: [],
    },
    commits: {
      nodes: [{
        commit: {
          oid: "980ab52e57",
          committedDate: "2026-12-21T07:50:00Z",
        },
      }],
    },
  }, "mathpirate");
  const snapArgs = encodePublishGitHubSnapshotArgs(
    "2026-12-21T08:00:00Z",
    "test",
    [pr],
  );
  assertEquals(snapArgs.generatedAt, "2026-12-21T08:00:00Z");
  assertEquals(snapArgs.pullRequests.length, 1);
  // Lexical indices across the 31 SnapshotPrInput fields:
  // 12 = cubicThreadsUnknown, 15 = headCommittedAt, 17 = headSha, 19 = key, 28 = track.
  assertEquals(snapArgs.pullRequests[0]["12"], false);
  assertEquals(snapArgs.pullRequests[0]["15"], "2026-12-21T07:50:00Z");
  assertEquals(snapArgs.pullRequests[0]["17"], "980ab52e57");
  assertEquals(snapArgs.pullRequests[0]["19"], "commonfabric/cfs#13510");
  assertEquals(snapArgs.pullRequests[0]["28"], "s3");
});

test("operator allowlist blocks unapproved watched repos from any GitHub fetch or publication", async () => {
  const allowedRepos = buildAllowedRepos();
  const { allowed, skipped } = filterWatchedPrsByAllowlist(
    [
      {
        key: "CommonFabric/CFS#12852",
        repo: "CommonFabric/CFS",
        number: 12852,
        track: "overlap",
      },
      {
        key: "secret-org/private-repo#9",
        repo: "secret-org/private-repo",
        number: 9,
        track: "overlap",
      },
    ],
    allowedRepos,
  );
  assertEquals(allowed.length, 1);
  assertEquals(allowed[0].repo, "commonfabric/cfs");
  assertEquals(allowed[0].key, "commonfabric/cfs#12852");
  assertEquals(skipped.length, 1);
  assertEquals(skipped[0].repo, "secret-org/private-repo");

  // Extended allowlist via CLI / env accepts explicit operator-approved repo.
  const extended = buildAllowedRepos(["partner-org/shared-repo"], "foo/bar");
  assertEquals(extended.has("partner-org/shared-repo"), true);
  assertEquals(extended.has("foo/bar"), true);

  // GraphQL query uses variables ($owner, $name) instead of interpolated repo strings.
  const gql = buildRepoPullRequestsGraphQlQuery([42]);
  assertStringIncludes(gql, "query($owner: String!, $name: String!)");
  assertStringIncludes(gql, "repository(owner: $owner, name: $name)");

  // End-to-end sync with an unapproved watched PR in shared tracker state:
  // ZERO fetches and ZERO publications for `secret-org/private-repo`.
  const fetchedRepos: string[] = [];
  const warnings: string[] = [];
  let publishedCount = 0;

  const res = await runGitHubSync(
    {
      instance: "cf://watershed.saga-castor.ts.net/did:peer:3zQmSpace/cfrow1:" +
        "a".repeat(64),
      login: "mathpirate",
      mergedDays: 7,
      dryRun: false,
      cliWatches: [],
      allowedRepos,
      defaultRepos: [],
      nowIso: "2026-12-21T10:00:00Z",
    },
    {
      readWatchedPrs: () =>
        Promise.resolve([
          { repo: "secret-org/private-repo", number: 9, track: "overlap" },
        ]),
      listAuthoredPrNumbers: (o, n) => {
        fetchedRepos.push(`${o}/${n}`);
        return Promise.resolve([]);
      },
      fetchRepoPullRequests: (o, n) => {
        fetchedRepos.push(`${o}/${n}`);
        return Promise.resolve([]);
      },
      publishSnapshot: (_inst, args) => {
        publishedCount = args.pullRequests.length;
        return Promise.resolve();
      },
      warn: (msg) => warnings.push(msg),
    },
  );

  assertEquals(fetchedRepos, []);
  assertEquals(res.effectiveWatches, []);
  assertEquals(res.skippedWatches.length, 1);
  assertEquals(publishedCount, 0);
  assertEquals(warnings.length, 1);
});

test("runGitHubSync aborts without publishing when watchedPrs read fails", async () => {
  let published = false;
  let fetched = false;

  await assertRejects(
    () =>
      runGitHubSync(
        {
          instance:
            "cf://watershed.saga-castor.ts.net/did:peer:3zQmSpace/cfrow1:" +
            "a".repeat(64),
          login: "mathpirate",
          mergedDays: 7,
          dryRun: false,
          cliWatches: [],
          allowedRepos: buildAllowedRepos(),
        },
        {
          readWatchedPrs: () => Promise.reject(new Error("watershed offline")),
          listAuthoredPrNumbers: () => {
            fetched = true;
            return Promise.resolve([]);
          },
          fetchRepoPullRequests: () => {
            fetched = true;
            return Promise.resolve([]);
          },
          publishSnapshot: () => {
            published = true;
            return Promise.resolve();
          },
        },
      ),
    Error,
    "watershed offline",
  );

  assertEquals(fetched, false);
  assertEquals(published, false);
});

test("runTopicsSync preserves prior 4-topic snapshot and revision when any discussion or rollup read fails", async () => {
  const instance =
    "cf://watershed.saga-castor.ts.net/did:peer:3zQmSpace/cfrow1:" +
    "a".repeat(64);
  let lastPublishedRevision = 0;
  let lastPublishedCount = 0;

  // Initial complete 4-topic snapshot succeeds at revision 10.
  const ok = await runTopicsSync(instance, false, {
    readTrackedTopicRows: () =>
      Promise.resolve([
        { number: 4271 },
        { number: 4554 },
        { number: 4480 },
        { number: 4616 },
      ]),
    readBoardRevision: () => Promise.resolve(10),
    readDiscussion: (num) =>
      Promise.resolve({
        title: `Topic ${num}`,
        body: `Body for ${num}`,
        createdBy: "Gideon",
        comments: [],
        lastActivityAt: 1_766_200_000_000,
      }),
    publishTopicsSnapshot: (_inst, args) => {
      lastPublishedRevision = args.revision;
      lastPublishedCount = args.topics.length;
      return Promise.resolve();
    },
  });
  assertEquals(ok.published, true);
  assertEquals(lastPublishedRevision, 10);
  assertEquals(lastPublishedCount, 4);

  // Next sync at revision 11 has 1 failed discussion read: MUST abort WITHOUT
  // calling publishTopicsSnapshot so prior 4-topic snapshot and rev 10 remain intact.
  await assertRejects(
    () =>
      runTopicsSync(instance, false, {
        readTrackedTopicRows: () =>
          Promise.resolve([
            { number: 4271 },
            { number: 4554 },
            { number: 4480 },
            { number: 4616 },
          ]),
        readBoardRevision: () => Promise.resolve(11),
        readDiscussion: (num) => {
          if (num === 4554) {
            return Promise.reject(new Error("transient read failure"));
          }
          return Promise.resolve({
            title: `Topic ${num}`,
            body: `Body for ${num}`,
            createdBy: "Gideon",
            comments: [],
            lastActivityAt: 1_766_200_000_000,
          });
        },
        publishTopicsSnapshot: (_inst, args) => {
          lastPublishedRevision = args.revision;
          lastPublishedCount = args.topics.length;
          return Promise.resolve();
        },
      }),
    Error,
    "transient read failure",
  );
  assertEquals(lastPublishedRevision, 10);
  assertEquals(lastPublishedCount, 4);

  // Failed topicRollups read also aborts without falling back to hardcoded 4 topics.
  await assertRejects(
    () =>
      runTopicsSync(instance, false, {
        readTrackedTopicRows: () =>
          Promise.reject(new Error("topicRollups read failed")),
        readBoardRevision: () => Promise.resolve(12),
        readDiscussion: () => Promise.reject(new Error("should not be called")),
        publishTopicsSnapshot: (_inst, args) => {
          lastPublishedRevision = args.revision;
          lastPublishedCount = args.topics.length;
          return Promise.resolve();
        },
      }),
    Error,
    "topicRollups read failed",
  );
  assertEquals(lastPublishedRevision, 10);
  assertEquals(lastPublishedCount, 4);
});

test("extractWindowSingletonValue and extractWindowRecordArray decode Watershed cf read deliveries", () => {
  const rowAddr =
    "cf://watershed.saga-castor.ts.net/did:peer:3zQmSpace/cfrow1:" +
    "a".repeat(64);
  const scalarReply = {
    status: "first",
    edits: [
      { op: "place", address: rowAddr, at: 0 },
      { op: "update", address: rowAddr, fields: { "1340696417": 1340 } },
    ],
  };
  assertEquals(extractWindowSingletonValue(scalarReply), 1340);

  const arrayReply = {
    status: "first",
    edits: [
      { op: "place", address: rowAddr, at: 0 },
      {
        op: "update",
        address: rowAddr,
        fields: {
          "1847756900": [
            { "6": "top/4271", "7": 4271 },
            { "6": "top/4554", "7": 4554 },
          ],
        },
      },
    ],
  };
  assertEquals(extractWindowRecordArray(arrayReply), [
    { "6": "top/4271", "7": 4271 },
    { "6": "top/4554", "7": 4554 },
  ]);
});

test("classifyAstraFromNodes blocks retracted support, comma-separated prohibitions, and dismissed approvals", () => {
  const basePr: RawGraphQlPr = {
    number: 13504,
    title: "Round 4 regression PR",
    url: "https://github.com/commonfabric/cfs/pull/13504",
    state: "OPEN",
    isDraft: false,
    createdAt: "2026-12-22T09:00:00Z",
    updatedAt: "2026-12-22T10:05:00Z",
    headRefName: "neon/row-github-store",
    baseRefName: "main",
  };

  assertEquals(
    classifyAstraFromNodes(
      {
        ...basePr,
        comments: {
          nodes: [{
            author: { login: "mathpirate" },
            createdAt: "2026-12-22T10:04:00Z",
            url:
              "https://github.com/commonfabric/cfs/pull/13504#issuecomment-1",
            body: "Review by Astra. I no longer support merging this PR.",
          }],
        },
      },
      "mathpirate",
    ).verdict,
    "holds",
  );

  assertEquals(
    classifyAstraFromNodes(
      {
        ...basePr,
        comments: {
          nodes: [{
            author: { login: "mathpirate" },
            createdAt: "2026-12-22T10:04:00Z",
            url:
              "https://github.com/commonfabric/cfs/pull/13504#issuecomment-2",
            body:
              "Review by Astra. I support merging. Previous blockers are fixed, but do not merge until the new regression is fixed.",
          }],
        },
      },
      "mathpirate",
    ).verdict,
    "holds",
  );

  assertEquals(
    classifyAstraFromNodes(
      {
        ...basePr,
        reviews: {
          nodes: [
            {
              author: { login: "mathpirate" },
              createdAt: "2026-12-22T10:01:00Z",
              url:
                "https://github.com/commonfabric/cfs/pull/13504#pullrequestreview-1",
              body: "Review by Astra. I support merging.",
              state: "APPROVED",
            },
            {
              author: { login: "mathpirate" },
              createdAt: "2026-12-22T10:02:00Z",
              url:
                "https://github.com/commonfabric/cfs/pull/13504#pullrequestreview-2",
              body: "Review by Astra. I support merging.",
              state: "DISMISSED",
            },
          ],
        },
      },
      "mathpirate",
    ).verdict,
    "reviewed",
  );

  assertEquals(
    classifyAstraFromNodes(
      {
        ...basePr,
        reviews: {
          nodes: [
            {
              author: { login: "mathpirate" },
              createdAt: "2026-12-22T10:01:00Z",
              url:
                "https://github.com/commonfabric/cfs/pull/13504#pullrequestreview-3",
              body: "I support merging.",
              state: "APPROVED",
            },
            {
              author: { login: "mathpirate" },
              createdAt: "2026-12-22T10:02:00Z",
              url:
                "https://github.com/commonfabric/cfs/pull/13504#pullrequestreview-4",
              body: "",
              state: "DISMISSED",
            },
          ],
        },
      },
      "mathpirate",
    ).verdict,
    "reviewed",
  );
});
