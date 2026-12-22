// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Test harness wiring `readGithubStoreLive`, `formatLiveStoreMarkdown`, and
 * `prStatusLineForRow` directly to a live `InstanceRef<GithubStoreView>` so
 * `cf test` can assert rendered PR Pipeline status badges for both owner
 * (with PerUser live rows) and reader (snapshot-only fallback).
 */

import {
  type Default,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
import type {
  GithubStorePr,
  GithubStoreView,
  PrAnnotationRow,
  SnapshotPrRow,
} from "./types.ts";
import {
  formatLiveStoreMarkdown,
  readGithubStoreLive,
} from "./view-helpers.ts";
import { prStatusLineForRow } from "./view-prs.tsx";

interface HarnessState {
  githubStore?: InstanceRef<GithubStoreView>;
  snapshotPrs: Default<SnapshotPrRow[], []>;
}

function livePrsForHarness(
  store: HarnessState["githubStore"],
): GithubStorePr[] {
  const empty: GithubStorePr[] = [];
  if (store === undefined) return empty;
  const avail = store.available;
  if (isUnavailable(avail) || avail !== true) return empty;
  const items = store.pullRequestItems;
  return isUnavailable(items) ? empty : items;
}

export const PrPipelineHarness = pattern(
  (state: PatternState<HarnessState>) => {
    const emptyAnn: PrAnnotationRow[] = [];
    return {
      [UI]: (
        <div>
          {state.snapshotPrs.map((row) => (
            <span role="status" aria-label={`Status for ${row.key}`}>
              {prStatusLineForRow(
                row,
                readGithubStoreLive(state.githubStore),
                formatLiveStoreMarkdown(livePrsForHarness(state.githubStore)),
                emptyAnn,
              )}
            </span>
          ))}
        </div>
      ),
    };
  },
);
