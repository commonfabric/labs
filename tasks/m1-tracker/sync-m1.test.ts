/**
 * Unit tests for `tasks/m1-tracker/sync-m1.ts` Astra, Cubic, CI check
 * classification, and Compiled Row Runtime v2 lexical record encoding.
 */

import { test } from "@commonfabric/test-support/test";
import { assertEquals } from "@std/assert";
import {
  classifyAstraFromNodes,
  classifyChecksFromNodes,
  classifyCubicFromNodes,
  encodeLexicalRecord,
  encodePublishGitHubSnapshotArgs,
  encodePublishTopicsSnapshotArgs,
  extractWindowRecordArray,
  extractWindowSingletonValue,
  isSessionSelfNote,
  normalizePrNode,
  type RawGraphQlPr,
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
});

test("normalizePrNode classifies Astra verdict, Cubic threads, and failed checks", () => {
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
  assertEquals(normalized.failedChecks, ["ci / guards"]);
});

test("classifyCubicFromNodes strips HTML comment header and recognizes clean follow-ups", () => {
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
    reviewThreads: { nodes: [] },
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
  assertEquals(classifyCubicFromNodes(base).signedOff, true);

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
});

test("classifyAstraFromNodes handles CI-is-green approvals, curly apostrophes, and opening-verdict precedence", () => {
  const makePr = (bodies: string[]): RawGraphQlPr => ({
    number: 12817,
    title: "Test PR",
    url: "https://github.com/commonfabric/cfs/pull/12817",
    state: "MERGED",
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
});

test("encodeLexicalRecord encodes nested records in lexical key order for bin/cf call", () => {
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
  }, "mathpirate");
  const snapArgs = encodePublishGitHubSnapshotArgs(
    "2026-12-21T08:00:00Z",
    "test",
    [pr],
  );
  assertEquals(snapArgs.generatedAt, "2026-12-21T08:00:00Z");
  assertEquals(snapArgs.pullRequests.length, 1);
  // Key 15 is "key" and key 24 is "track" in lexical order of the 27 SnapshotPrInput fields.
  assertEquals(snapArgs.pullRequests[0]["15"], "commonfabric/cfs#13510");
  assertEquals(snapArgs.pullRequests[0]["24"], "s3");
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
