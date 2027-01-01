// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Test harness wiring `isLatestScorecardForTrack`, `isEarlierScorecardForTrack`,
 * and `countEarlierScorecards` so `cf test` can assert rendered latest/history
 * selection and toggle behavior across mixed ISO + free-form dates.
 */

import {
  type AdmitsSender,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";
import {
  countEarlierScorecards,
  isEarlierScorecardForTrack,
  isLatestScorecardForTrack,
} from "./helpers.ts";
import type { MilestoneTrack, RunScorecardRow } from "./types.ts";

interface HarnessState {
  runScorecards: PerSpace<Default<RunScorecardRow[], []>>;
  expandedScorecardTrack: PerSession<Default<string, "">>;
}

const addScorecard = handler<
  {
    id: string;
    track: MilestoneTrack;
    runLabel: string;
    date: string;
    updatedAt: number;
  },
  HarnessState
>((ev, s) => {
  s.runScorecards.push({
    id: ev.id,
    track: ev.track,
    runLabel: ev.runLabel,
    date: ev.date,
    commit: "deadbeef",
    passed: 10,
    failed: 1,
    notReached: 0,
    notJudged: 0,
    durationMin: 10,
    costUsd: 1,
    summary: ev.runLabel,
    updatedAt: ev.updatedAt,
  });
});

const toggleHistory = handler<AdmitsSender<{ track: string }>, HarnessState>(
  ({ track }, s) => {
    s.expandedScorecardTrack = s.expandedScorecardTrack === track ? "" : track;
  },
);

export const MatrixScorecardsHarness = pattern(
  (s: PatternState<HarnessState>) => {
    const publishRunScorecard = addScorecard(s);
    const toggleScorecardHistory = toggleHistory(s);
    return {
      expandedScorecardTrack: s.expandedScorecardTrack,
      publishRunScorecard,
      toggleScorecardHistory,
      [UI]: (
        <div>
          {s.runScorecards
            .filter((sc) => isLatestScorecardForTrack(s.runScorecards, sc))
            .map((sc) => (
              <div>
                <span role="status" aria-label={`Latest ${sc.track} run`}>
                  {sc.runLabel} ({sc.date})
                </span>
                <cf-button
                  aria-label={`Toggle ${sc.track} run history`}
                  onClick={() => toggleScorecardHistory({ track: sc.track })}
                >
                  {s.expandedScorecardTrack === sc.track
                    ? "Hide earlier runs"
                    : `Earlier runs (${
                      countEarlierScorecards(s.runScorecards, sc.track)
                    })`}
                </cf-button>
              </div>
            ))}
          {s.runScorecards
            .filter((sc) =>
              isEarlierScorecardForTrack(
                s.runScorecards,
                sc,
                s.expandedScorecardTrack,
              )
            )
            .map((sc) => (
              <span role="note" aria-label={`Earlier ${sc.track} run`}>
                {sc.runLabel} ({sc.date})
              </span>
            ))}
        </div>
      ),
    };
  },
);
