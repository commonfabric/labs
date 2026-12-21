/** Minimal compiled-row fixture matching CFS's `cf-github-store` contract. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
} from "@commonfabric/pattern-language";
import type { GithubStorePr, GithubStoreReview } from "./types.ts";

interface StoredPr {
  author: string;
  baseRef: string;
  checkRollup: string;
  checkTotal: number;
  cubicLastReviewAt: string;
  cubicSignedOff: boolean;
  cubicThreadsUnknown: boolean;
  cubicUnresolvedThreads: number;
  draft: boolean;
  failedChecks: string[];
  headCommittedAt: string;
  headRef: string;
  headSha: string;
  htmlUrl: string;
  key: string;
  merged: boolean;
  mergedAt: string;
  number: number;
  pendingCheckCount: number;
  repo: string;
  requestedReviewers: string[];
  reviews: GithubStoreReview[];
  state: string;
  title: string;
  unresolvedThreads: number;
  updatedAt: string;
}

interface FixtureState {
  available: PerSpace<Default<boolean, false>>;
  rows: PerSpace<Default<StoredPr[], []>>;
}

const publish = handler<{ rows: GithubStorePr[] }, FixtureState>(
  ({ rows }, state) => {
    for (const existing of state.rows) state.rows.remove(existing);
    for (const row of rows) {
      state.rows.push({
        author: row.author,
        baseRef: row.baseRef,
        checkRollup: row.checkRollup,
        checkTotal: row.checkTotal,
        cubicLastReviewAt: row.cubicLastReviewAt,
        cubicSignedOff: row.cubicSignedOff,
        cubicThreadsUnknown: row.cubicThreadsUnknown,
        cubicUnresolvedThreads: row.cubicUnresolvedThreads,
        draft: row.draft,
        failedChecks: row.failedChecks,
        headCommittedAt: row.headCommittedAt,
        headRef: row.headRef,
        headSha: row.headSha,
        htmlUrl: row.htmlUrl,
        key: row.key,
        merged: row.merged,
        mergedAt: row.mergedAt,
        number: row.number,
        pendingCheckCount: row.pendingCheckCount,
        repo: row.repo,
        requestedReviewers: row.requestedReviewers,
        reviews: row.reviews,
        state: row.state,
        title: row.title,
        unresolvedThreads: row.unresolvedThreads,
        updatedAt: row.updatedAt,
      });
    }
    state.available = true;
  },
);

export const GithubStoreFixture = pattern(
  (state: PatternState<FixtureState>) => {
    // Shared computation before return exports a singleton Array value that
    // late-bound `InstanceRef<GithubStoreView>` consumers can project directly.
    const pullRequests = state.rows.map((row) => ({
      author: row.author,
      baseRef: row.baseRef,
      checkRollup: row.checkRollup,
      checkTotal: row.checkTotal,
      cubicLastReviewAt: row.cubicLastReviewAt,
      cubicSignedOff: row.cubicSignedOff,
      cubicThreadsUnknown: row.cubicThreadsUnknown,
      cubicUnresolvedThreads: row.cubicUnresolvedThreads,
      draft: row.draft,
      failedChecks: row.failedChecks,
      headCommittedAt: row.headCommittedAt,
      headRef: row.headRef,
      headSha: row.headSha,
      htmlUrl: row.htmlUrl,
      key: row.key,
      merged: row.merged,
      mergedAt: row.mergedAt,
      number: row.number,
      pendingCheckCount: row.pendingCheckCount,
      repo: row.repo,
      requestedReviewers: row.requestedReviewers,
      reviews: row.reviews,
      state: row.state,
      title: row.title,
      unresolvedThreads: row.unresolvedThreads,
      updatedAt: row.updatedAt,
    }));
    return {
      publish: publish(state),
      available: state.available,
      pullRequests,
      prCount: pullRequests.length,
    };
  },
);
