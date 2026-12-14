/**
 * Names every tile the dashboard runs, and is the only place any of them is
 * registered. A tile is added by importing it here and placing it in each of
 * the grid's arrangements below, beside the tiles it relates to, and removed
 * by deleting it from them.
 */

import type { Arrangement, Arrangements } from "./board-fit.ts";
import type { CiJobs } from "./ci-jobs-page.ts";
import type { Tile } from "./types.ts";

import { benchmark, keyBenchmarks } from "./tiles/benchmark.ts";
import {
  labsCiDuration,
  cfsCiDuration,
  weaverCiDuration,
} from "./tiles/ci-duration.ts";
import { labsCiTrust, cfsCiTrust, weaverCiTrust } from "./tiles/ci-trust.ts";
import { ciHealth } from "./tiles/ci-health.ts";
import { cfsCoverageDebt, labsCoverageDebt } from "./tiles/coverage-debt.ts";
import { dau } from "./tiles/dau.ts";
import { discordOnline } from "./tiles/discord-online.ts";
import { gcpSpend } from "./tiles/gcp-spend.ts";
import { githubCiSpend } from "./tiles/github-ci-spend.ts";
import { githubMembers } from "./tiles/github-members.ts";
import { modelSpend } from "./tiles/model-spend.ts";
import { onboarding } from "./tiles/onboarding.ts";
import { placeholder } from "./tiles/placeholder.ts";
import { prodErrors } from "./tiles/prod-errors.ts";
import { prodUptime } from "./tiles/prod-uptime.ts";
import { recentCommits } from "./tiles/recent-commits.ts";
import {
  cfsSelectionTiles,
  labsSelectionTiles,
} from "./tiles/test-selection.ts";

const { flakes: labsFlakes, selection: labsSelection } = labsSelectionTiles;
const { flakes: cfsFlakes, selection: cfsSelection } = cfsSelectionTiles;

/**
 * The grid four tiles across, which is also the order the page lists them in.
 * Down its first five rows, the second column holds labs' tiles and the third
 * cfs'. The fourth holds weaver's, then the onboarding tile, then production's.
 * The first holds what spans repositories, with the spend at its foot.
 */
const FOUR_ACROSS: Tile[][] = [
  [ciHealth,      labsCiTrust,      cfsCiTrust,      weaverCiTrust],
  [keyBenchmarks, labsCiDuration,   cfsCiDuration,   weaverCiDuration],
  [benchmark,     labsFlakes,       cfsFlakes,       onboarding],
  [githubCiSpend, labsSelection,    cfsSelection,    prodUptime],
  [gcpSpend,      labsCoverageDebt, cfsCoverageDebt, prodErrors],
  [modelSpend,    dau,              githubMembers,   discordOnline],
];

/**
 * Tiles in the order the page lists them, followed by the placeholder, which
 * only some arrangements show, and the tiles shown on pages of their own.
 */
export const TILES: Tile[] = [...FOUR_ACROSS.flat(), placeholder, recentCommits];

const THREE_ACROSS: Arrangement<Tile> = [
  [ciHealth,         keyBenchmarks,   prodUptime],
  [onboarding,       benchmark,       prodErrors],
  [labsCiTrust,      cfsCiTrust,      weaverCiTrust],
  [labsCiDuration,   cfsCiDuration,   weaverCiDuration],
  [labsFlakes,       cfsFlakes,       githubCiSpend],
  [labsSelection,    cfsSelection,    gcpSpend],
  [labsCoverageDebt, cfsCoverageDebt, modelSpend],
  [dau,              githubMembers,   discordOnline],
];

const FIVE_ACROSS: Arrangement<Tile> = [
  [labsCiTrust,      cfsCiTrust,      weaverCiTrust,    ciHealth,      githubCiSpend],
  [labsCiDuration,   cfsCiDuration,   weaverCiDuration, keyBenchmarks, gcpSpend],
  [labsFlakes,       cfsFlakes,       prodUptime,       benchmark,     modelSpend],
  [labsSelection,    cfsSelection,    prodErrors,       onboarding,    placeholder],
  [labsCoverageDebt, cfsCoverageDebt, dau,              githubMembers, discordOnline],
];

/** Four across turned on its side: a row for each of its columns. */
const SIX_ACROSS: Arrangement<Tile> = FOUR_ACROSS[0].map((_, column) =>
  FOUR_ACROSS.map((row) => row[column])
);

const EIGHT_ACROSS: Arrangement<Tile> = [
  [keyBenchmarks, benchmark,  ciHealth,    labsCiTrust,   labsCiDuration,   labsFlakes, labsSelection, labsCoverageDebt],
  [githubCiSpend, gcpSpend,   modelSpend,  cfsCiTrust,    cfsCiDuration,    cfsFlakes,  cfsSelection,  cfsCoverageDebt],
  [prodUptime,    prodErrors, onboarding,  weaverCiTrust, weaverCiDuration, dau,        githubMembers, discordOnline],
];

/**
 * A single column, which can keep each kind of tile across the repositories
 * together or each repository's tiles together, but not both. It keeps each
 * kind together: the ci tile, then trust, duration, flakes, selection and
 * coverage across the repositories, then the benchmarks, production, the
 * spend tiles, the counts of people, and the onboarding tile.
 */
const ONE_ACROSS: Arrangement<Tile> = [
  ciHealth,
  labsCiTrust,
  cfsCiTrust,
  weaverCiTrust,
  labsCiDuration,
  cfsCiDuration,
  weaverCiDuration,
  labsFlakes,
  cfsFlakes,
  labsSelection,
  cfsSelection,
  labsCoverageDebt,
  cfsCoverageDebt,
  keyBenchmarks,
  benchmark,
  prodUptime,
  prodErrors,
  githubCiSpend,
  gcpSpend,
  modelSpend,
  dau,
  githubMembers,
  discordOnline,
  onboarding,
].map((tile) => [tile]);

/**
 * The arrangements the dashboard's grid can take, of which the page shows the
 * one that fits its window best, as `board-fit.ts` describes. The page starts
 * in the first. Each keeps related tiles together, in a line across or down:
 * each repository's tiles, each kind of tile across the repositories, the
 * benchmarks, production, the spend tiles, and the counts of people; the
 * single column keeps all but each repository's tiles. The placeholder fills
 * the cell that five across has to spare, and the others leave it out.
 */
export const ARRANGEMENTS: Arrangements<Tile> = [
  FOUR_ACROSS,
  THREE_ACROSS,
  FIVE_ACROSS,
  SIX_ACROSS,
  EIGHT_ACROSS,
  ONE_ACROSS,
];

/**
 * The ci tile's latest collection, which the repository pages list each
 * repository's jobs from.
 */
export const latestCiJobs = (): CiJobs | undefined => ciHealth.jobs();
