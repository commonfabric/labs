/**
 * Gathers the dashboard's configuration in one place: the environment
 * variables it reads at startup, the repositories and workflows its CI tiles
 * follow, and the thresholds that decide when a tile turns orange or red. A
 * threshold is tuned here rather than in the tile that applies it.
 */

import {
  commonfabricStore,
  type RecordStore,
} from "@commonfabric/ci/record-store";
import { currentRepoName } from "./repository-names.ts";

export { TRUST_RUNS_MAX } from "./ci-trust-layout.ts";
export {
  CI_RUNS_MAX,
  CI_RUNS_MAX_AGE_DAYS,
  DUR_MAX_AGE_HOURS,
  DUR_MIN_RUNS,
} from "./ci-run-limits.ts";

export const PORT = Number(Deno.env.get("DASHBOARD_PORT") ?? "8731");
export const REPO = Deno.env.get("DASHBOARD_REPO") ?? "commonfabric/labs";
export const CI_WORKFLOW = "deno.yml";
export const TEST_SELECTION_WORKFLOW = "test-selection.yml";

// How often the server looks for tiles that are due and tells every open page
// it is still there.
export const TICK_MS = 15_000;

// The service.name production reports under in SigNoz. The tiles that read traces
// scope to it by name: the same SigNoz also holds staging and one-off perf runs,
// whose spans are not production's and whose error rates are nothing like it.
// Override with PROD_SERVICE.
export const PROD_SERVICE = "toolshed-production";

// The cfs repo and its main CI workflow ("Tests (fast)"), for the cfs-repo CI
// tiles and the recent commits tile. DASHBOARD_CFS_REPO names it, and
// DASHBOARD_LOOM_REPO is read when that is unset. A name the repository had
// before it was renamed, given in the environment, is taken as the name it has
// now, here and for the weaver repo below.
export const CFS_REPO = currentRepoName(
  Deno.env.get("DASHBOARD_CFS_REPO") ?? Deno.env.get("DASHBOARD_LOOM_REPO") ??
    "commonfabric/cfs",
);
export const CFS_CI_WORKFLOW = "test-fast.yml";

// The branch each repository's CI moves to the newest commit of main whose
// tests passed, by repository. Every view of a run on main marks a commit the
// branch is or was at (green-branch.ts).
export const GREEN_BRANCHES: Readonly<Record<string, string>> = {
  [CFS_REPO]: "main-green",
};

export type { RecordStore };

/**
 * Where one repository's continuous integration keeps its test records and
 * selection manifests in the public record store, which of its workflows write
 * them, and where the dashboard serves and keeps what it reads of them. The
 * flaky tests, test selection, and coverage debt tiles each take one, so each
 * repository's tiles are the same code reading a different entry.
 */
export interface CiDataset {
  /**
   * The repository's short name, which starts the labels of its tiles, the
   * paths of its pages and routes, and the names of its cache files.
   */
  name: string;

  /** The repository, as `owner/name`. */
  repo: string;

  /** Where the repository's records and manifests are. */
  store: RecordStore;

  /**
   * The branch whose head the repository's full run tests, whose runs are
   * the ones its figures come from.
   */
  defaultBranch: string;

  /** The workflow whose runs on `defaultBranch` upload coverage measurements. */
  coverageWorkflow: string;

  /**
   * The workflow that publishes the repository's selection manifests, or
   * `undefined` while it has none, which leaves its tiles without a running
   * badge.
   */
  selectionWorkflow?: string;
}

/** The labs repository's dataset. */
export const LABS_DATASET: CiDataset = {
  name: "labs",
  repo: "commonfabric/labs",
  store: commonfabricStore("commonfabric/labs"),
  defaultBranch: "main",
  coverageWorkflow: CI_WORKFLOW,
  selectionWorkflow: TEST_SELECTION_WORKFLOW,
};

/** The cfs repository's dataset. */
export const CFS_DATASET: CiDataset = {
  name: "cfs",
  repo: "commonfabric/cfs",
  store: commonfabricStore("commonfabric/cfs"),
  defaultBranch: "main",
  coverageWorkflow: CFS_CI_WORKFLOW,
};

// The weaver repo and its CI workflow, for the weaver-repo CI tiles and the
// recent commits tile.
export const WEAVER_REPO = currentRepoName(
  Deno.env.get("DASHBOARD_WEAVER_REPO") ?? "commonfabric/weaver",
);
export const WEAVER_CI_WORKFLOW = "ci.yml";

// How long a job's failure stays red on the ci tile. A job that has been
// failing for longer than this is still failing, and still listed, but it is
// no longer the thing that just broke, so it goes orange and leaves the red
// for a failure somebody can still act on.
export const CI_FAILURE_FRESH_HOURS = 48;

// How long a tester can wait for someone at Common Fabric to act before the
// onboarding tile turns from orange to red.
export const ONBOARDING_STUCK_HOURS = 24;

// How long the onboarding app can be busy with one step of a tester's before
// the onboarding tile says that the app is stuck, and turns orange. Making a
// cloud host is the longest of them, and the app rounds its times down to the
// hour, so a wait can look an hour longer than it is.
export const ONBOARDING_APP_STUCK_HOURS = 3;

// How many hours of the routers' usage reports the usage tile reads in full, how
// many days its history goes back, which is how long the reports are kept, and
// what share of a limit can be used before the tile turns orange.
export const ROUTER_USAGE_HOURS = 72;
export const USAGE_HISTORY_DAYS = 90;
export const USAGE_NEAR = 0.8;

// When the usage page calls trouble of clients bad: from this many clients, and
// from this part of one router's. Below that it is only a warning.
export const USAGE_MANY_CLIENTS = 3;
export const USAGE_MANY_PART = 0.1;

// A refusal of unknown cause is bad from this part of one router's clients.
export const USAGE_UNKNOWN_PART = 0.5;

// From how many addresses failing sign-ins need attention. Anybody on the
// internet can cause a few.
export const USAGE_MANY_ADDRESSES = 5;

// While there are few users, every kind of refusal that occurs needs a look in the
// history, to see that nobody is refused by mistake. Without this, only a fault
// of ours that reaches many clients does.
export const USAGE_EARLY_USERS = true;

// How many hours of refusals are compared with the same number before them.
export const USAGE_TREND_HOURS = 6;

// The part of one router's clients whose streams break in one hour before the page has a
// card for it. A client that leaves without closing counts among them.
export const USAGE_BROKEN_PART = 0.25;

// The page gives a part of the clients in percent from this many of them on.
export const USAGE_PERCENT_CLIENTS = 20;

// The part of all data from which one client is said to load the system, and how
// many hours with refusals, and how many without, it takes to compare the two.
export const USAGE_HEAVY_PART = 0.5;
export const USAGE_COMPARE_HOURS = 5;

// From how many answers on the usage page gives percentiles of response times.
export const USAGE_FEW_ANSWERS = 20;

// The other clients are slower when 95 of 100 of their answers take this many times
// as long as before. Of 100 answers, six have to be slow
// for that. Of 20, two are enough, which one client can have by chance.
export const USAGE_SLOWER = 2;
export const USAGE_COMPARE_ANSWERS = 100;

// How many hours of a day's AI use it takes to say where the use is going.
export const USAGE_PROJECT_HOURS = 2;

// Tile display windows and status thresholds (tune here).
export const TRUST_GOOD = 90, TRUST_WARN = 75; // first-try-green %
export const DUR_GOOD = 12, DUR_WARN = 20; // median CI minutes
// benchmark trend window — the same "larger of the two" idea, but in days: the
// benchmarks.yml job runs about four-hourly, and the daily-median trend fit needs
// several distinct days, so the recent slice is measured in days, not hours.
export const BENCH_TREND_MIN_RUNS = 20;
export const BENCH_TREND_MAX_AGE_DAYS = 14;
// A processor contributes to the benchmark headline only while the collection
// has measured it recently. This keeps an old processor-specific regression
// from setting the tile after the runner has moved to other processors.
export const BENCH_HEADLINE_MAX_AGE_HOURS = 12;
// The trend reads one run per bucket of this length, matching the
// benchmarks.yml cron. The collection keeps every run, for the drill-down's
// shortest view; the trend does not want that resolution, because runs closer
// together than the cadence are one moment in wall clock, and counting them
// separately lets one moment supply a whole level of the fit.
export const BENCH_TREND_BUCKET_MS = 4 * 60 * 60_000;
export const RECENT_WINDOW = 10; // recent completed runs scanned for the recent commits status
export const RECENT_DISPLAY = 50; // rows the recent commits tile shows
