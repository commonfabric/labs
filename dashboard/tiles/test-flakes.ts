/**
 * Reports how many tests are too noisy to judge a change by: the ones the
 * publisher measured disagreeing with themselves often enough to be held
 * back from pull requests. A flake list derived from measurement rather
 * than from anybody's judgement at one moment, which is what makes it
 * reverse on its own once a test is fixed. That takes hundreds of passing
 * runs, so a test that an agent has marked as fixed is tentatively fixed, and
 * left out of the count, until it fails with the fix (`flaky-fixes.ts`).
 *
 * The line under the count says how much history the publisher measured over
 * and how long ago it measured, or how many are tentatively fixed in place of
 * the span. The chart shows how many tests every available manifest held
 * back, with gaps for missing measurements. The tests are a page away,
 * and served as JSON, with the runs each disagreed across, at
 * `/test-selection/flaky.json`.
 *
 * Following the dashboard's values (README.md): it reports on the system.
 * Neither the count nor the page behind it is aggregated per person, and
 * that page names tests, never the people who wrote or touched them.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { Manifest } from "@commonfabric/test-support/records";

import {
  type FixStates,
  type FlakyFixes,
  isTentative,
  sharedFlakyFixes,
} from "../flaky-fixes.ts";
import {
  FLAKY_FIXES_PATH,
  FLAKY_TESTS_JSON_PATH,
  flakyFixesResponse,
  flakyTestsResponse,
} from "../flaky-tests-json.ts";
import { compactSpan, groupDigits } from "../lib.ts";
import {
  collectSelectionTile,
  sharedTestSelection,
  type TestSelectionSource,
} from "../test-selection-history.ts";
import {
  FLAKE_WINDOW_FALLBACK_DAYS,
  flakyCount,
  MANIFEST_SHARE_MS,
  numberDial,
} from "../test-selection-manifest.ts";
import {
  FLAKY_SECTION_ID,
  TENTATIVE_SECTION_ID,
  TEST_SELECTION_PATH,
} from "../test-selection-page.ts";
import { REPO } from "../config.ts";
import { publisherRunning } from "../test-selection-activity.ts";
import type { Status, Tile, TileView } from "../types.ts";

/** How many flaky tests turn the dashboard amber. */
export const FLAKES_WARN = 1;

/** How many turn it red. */
export const FLAKES_BAD = 10;

/** Builds the tile against a data source and a clock. */
export function makeTestFlakes(
  options: {
    source?: TestSelectionSource;
    fixes?: FlakyFixes;
    now?: () => number;
  } = {},
): Tile {
  const source = options.source ?? sharedTestSelection;
  const fixes = options.fixes ?? sharedFlakyFixes;
  const now = options.now ?? Date.now;
  return {
    label: "flaky tests",
    repo: REPO,
    intervalMs: MANIFEST_SHARE_MS,
    routes: [{
      path: FLAKY_TESTS_JSON_PATH,
      handler: () => flakyTestsResponse(source.latest, now, fixes),
    }, {
      path: FLAKY_FIXES_PATH,
      handler: (request) =>
        flakyFixesResponse(request, source.latest, now, fixes),
    }],
    collectActivity: publisherRunning,
    collect: (_ctx, publish) =>
      collectSelectionTile(
        source,
        "flaky",
        async (manifest) => {
          let states: FixStates;
          try {
            states = manifest === undefined
              ? new Map()
              : await fixes.states(manifest);
          } catch (error) {
            console.error("flaky fixes:", describeFailure(error));
            return {
              status: "unknown",
              value: "—",
              sub: "marks of fixes unreadable",
            };
          }
          return flakesView(manifest, states, now);
        },
        publish,
      ),
  };
}

function flakesView(
  manifest: Manifest | undefined,
  fixes: FixStates,
  clock: () => number,
): TileView {
  if (manifest === undefined || manifest.entries.length === 0) {
    return {
      status: "unknown",
      value: "—",
      sub: manifest === undefined
        ? "no selection manifest yet"
        : "selection manifest has no tests",
    };
  }
  const tentative = [...fixes.values()].filter(isTentative).length;
  const open = flakyCount(manifest) - tentative;
  const status: Status = open >= FLAKES_BAD
    ? "bad"
    : open >= FLAKES_WARN
    ? "warn"
    : "good";
  // The headline names what it counts, so the figure still means
  // something to somebody who read it before the label above it.
  const headline = open > 0
    ? `${groupDigits(open)} flaky test${open === 1 ? "" : "s"}`
    : tentative > 0
    ? "no unfixed flakes"
    : "no flaky tests";
  const days = numberDial(
    manifest.dials,
    "FLAKE_WINDOW_DAYS",
    FLAKE_WINDOW_FALLBACK_DAYS,
  );
  const age = compactSpan(
    clock() - Date.parse(manifest.generatedAt),
  );
  return {
    status,
    value: headline,
    valueLabel: headline,
    // What the count was drawn from: the span of history a flake share is
    // measured over, and how long ago the publisher measured it. The tests
    // the headline leaves out take the span's place.
    sub: `${
      tentative > 0
        ? `${groupDigits(tentative)} tentatively fixed`
        : `${days} days of runs`
    } · ${age} old`,
    href: `${TEST_SELECTION_PATH}#${
      open === 0 && tentative > 0 ? TENTATIVE_SECTION_ID : FLAKY_SECTION_ID
    }`,
    hint: `flakes ↗ · as JSON at ${FLAKY_TESTS_JSON_PATH}`,
  };
}

export const testFlakes = makeTestFlakes();
