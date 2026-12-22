/**
 * Full-shape compiled-row fixture matching CFS's `cf-github-store` contract
 * (`available` + `pullRequestItems` singleton array projecting all 26
 * per-field `PerUser<Private<...>>` columns, plus `publish` and `unavailable`).
 * Using the full per-field projection keeps `labs` CI honest against the 4 MiB
 * flow-analysis work budget when binding to the real CFS `cf-github-store`.
 */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
} from "@commonfabric/pattern-language";
import type { GithubStorePr, GithubStoreReview } from "./types.ts";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface StoredPrRow {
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
  available: PerUser<Private<Default<boolean, false>>>;
  rows: PerUser<Private<Default<StoredPrRow[], []>>>;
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
        reviews: row.reviews.map((rev) => ({
          bodyExcerpt: rev.bodyExcerpt,
          commitId: rev.commitId,
          isBot: rev.isBot,
          login: rev.login,
          state: rev.state,
          submittedAt: rev.submittedAt,
        })),
        state: row.state,
        title: row.title,
        unresolvedThreads: row.unresolvedThreads,
        updatedAt: row.updatedAt,
      });
    }
    state.available = true;
  },
);

const unavailable = handler<void, FixtureState>((_, state) => {
  for (const existing of state.rows) state.rows.remove(existing);
  state.available = false;
});

export const GithubStoreFixture = pattern(
  (state: PatternState<FixtureState>) => {
    const pullRequestItems = state.rows.map((row) => ({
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
      available: state.available,
      prCount: pullRequestItems.length,
      publish: publish(state),
      pullRequestItems,
      unavailable: unavailable(state),
    };
  },
);
