/**
 * Names every tile the dashboard runs, and is the only place any of them is
 * registered. A tile is added by importing it here and listing it below, and
 * removed by deleting its line.
 */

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
import { placeholder } from "./tiles/placeholder.ts";
import { prodErrors } from "./tiles/prod-errors.ts";
import { prodUptime } from "./tiles/prod-uptime.ts";
import { recentCommits } from "./tiles/recent-commits.ts";
import {
  cfsSelectionTiles,
  labsSelectionTiles,
} from "./tiles/test-selection.ts";

/**
 * Tiles in grid order, followed by the tiles shown on pages of their own. The
 * grid is laid out for four tiles across. Down its first five rows, the
 * second column holds labs' tiles and the third cfs'. The fourth holds
 * weaver's, then the placeholder, then production's. The first holds what
 * spans repositories, with the spend at its foot.
 */
export const TILES: Tile[] = [
  ciHealth,
  labsCiTrust,
  cfsCiTrust,
  weaverCiTrust,

  keyBenchmarks,
  labsCiDuration,
  cfsCiDuration,
  weaverCiDuration,

  benchmark,
  labsSelectionTiles.flakes,
  cfsSelectionTiles.flakes,
  placeholder,

  githubCiSpend,
  labsSelectionTiles.selection,
  cfsSelectionTiles.selection,
  prodUptime,

  gcpSpend,
  labsCoverageDebt,
  cfsCoverageDebt,
  prodErrors,

  modelSpend,
  dau,
  githubMembers,
  discordOnline,

  recentCommits,
];

/**
 * The ci tile's latest collection, which the repository pages list each
 * repository's jobs from.
 */
export const latestCiJobs = (): CiJobs | undefined => ciHealth.jobs();
