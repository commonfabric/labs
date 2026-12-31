import type { Status, TileView } from "./types.ts";
import { ciDurationSub, SPARKLINE_HEIGHT } from "./tile-render-values.ts";
import { detailList } from "./detail-list.ts";
import { stepChart } from "./onboarding-chart.ts";
import {
  CI_RUNS_MAX,
  DUR_MAX_AGE_HOURS,
  DUR_MIN_RUNS,
} from "./ci-run-limits.ts";

export interface TileLayoutFixture {
  label: string;
  view: TileView;
  subSelector?: string;
}

const DAY = 86_400_000;
const history = () =>
  `<svg viewBox="0 0 220 26" width="100%" height="${SPARKLINE_HEIGHT}" preserveAspectRatio="none" style="display:block;margin-top:9px"><polyline points="0,20 55,12 110,16 165,4 220,8" fill="none" stroke="var(--chart-line)" stroke-width="2"></polyline></svg>`;
const twoLines = () =>
  `<div style="position:relative;margin-top:9px;height:${SPARKLINE_HEIGHT}px"><svg viewBox="0 0 220 34" width="calc(100% - 24px)" height="${SPARKLINE_HEIGHT}" preserveAspectRatio="none" style="display:block"><polyline points="0,20 55,12 110,16 165,4 220,8" fill="none" stroke="#7aa2ff" stroke-width="2"></polyline><polyline points="0,24 55,20 110,16 165,20 220,12" fill="none" stroke="#be95ff" stroke-width="2"></polyline></svg></div>`;
const trustStrip = (prefix: string, badEvery: number) =>
  `<div class="cells labeled">${
    Array.from(
      { length: 160 },
      (_, index) =>
        `<a class="cell" href="https://example.com/${prefix}/${index}" style="background:var(--status-${
          index % badEvery === 0 ? "bad" : "good"
        })"></a>`,
    ).join("")
  }</div>`;
const jobList = (rows: readonly (readonly [Status, string, string])[]) =>
  detailList(
    rows.map(([status, name, detail]) => ({
      status,
      name,
      detail,
    })),
    { subject: "Failing job details", focusKey: "jobs" },
  );
const spendSub = (text: string) =>
  `<p class="sub" title="${text}"><span class="swatch" style="background:#7aa2ff"></span> ${text}</p>`;

// These are maximum-content loaded states expressed through the renderer's
// public TileView contract. The registry test keeps the list complete and in
// dashboard order. The browser test supplies these views to renderTile().
const TILE_LAYOUT_FIXTURE_INPUTS: readonly TileLayoutFixture[] = [
  {
    label: "ci",
    view: {
      status: "bad",
      value: "3 failing",
      valueLabel: "3 failing",
      aside: `<span class="hfacet" title="42 jobs · 33 repos">42 jobs · 33 repos</span>`,
      hint: "every job ↗",
      href: "/ci",
      extra: jobList([
        ["bad", "cfs · Benchmarks", "failure · 3h ago"],
        ["bad", "labs · CFC properties audit", "failure · 6h ago"],
        ["bad", "infra · Terraform plan", "timed_out · 1d ago"],
        ["warn", "gvisor · workflows", "unreadable"],
      ]),
    },
  },
  {
    label: "labs ci trust",
    view: {
      status: "good",
      value: "90.4%",
      sub: "first-try green · 156 of last 160 runs",
      extra: trustStrip("runs", 10),
      duration: 30 * DAY,
      alignChartBottom: true,
      href: "/repos?name=labs",
      hint: "repository ↗",
    },
  },
  {
    label: "cfs ci trust",
    view: {
      status: "warn",
      value: "73.8%",
      sub: "first-try green · last 160 runs",
      extra: trustStrip("cfs-runs", 4),
      duration: 30 * DAY,
      alignChartBottom: true,
      href: "/repos?name=cfs",
      hint: "repository ↗",
    },
  },
  {
    label: "weaver ci trust",
    view: {
      status: "good",
      value: "95.0%",
      sub: "first-try green · last 160 runs",
      extra: trustStrip("weaver-runs", 20),
      duration: 30 * DAY,
      alignChartBottom: true,
      href: "/repos?name=weaver",
      hint: "repository ↗",
    },
  },
  {
    label: "key benchmarks",
    subSelector: ".benchmark-count",
    view: {
      status: "warn",
      value: "▲6%",
      extra:
        `<div class="benchmark-count" style="font-size:13px;color:var(--text-muted);margin:5px 0 0">2 benchmarks · last 10 days</div>${twoLines()}`,
      duration: 30 * DAY,
      hint: "metrics ↗ · as JSON at /bench/tiles.json",
      href: "/bench?view=runtime&repo=labs",
    },
  },
  {
    label: "labs ci duration",
    view: {
      status: "good",
      value: "17m",
      sub: ciDurationSub(CI_RUNS_MAX, DUR_MAX_AGE_HOURS),
      extra: history(),
      duration: 30 * DAY,
      hint: "jobs ↗",
      href: "/bench?repo=labs",
    },
  },
  {
    label: "cfs ci duration",
    view: {
      status: "good",
      value: "6m",
      sub: ciDurationSub(DUR_MIN_RUNS),
      extra: history(),
      duration: 30 * DAY,
      hint: "jobs ↗",
      href: "/bench?repo=cfs",
    },
  },
  {
    label: "weaver ci duration",
    view: {
      status: "good",
      value: "4m",
      sub: ciDurationSub(DUR_MIN_RUNS),
      extra: history(),
      duration: 3 * DAY,
    },
  },
  {
    label: "all benchmarks",
    subSelector: ".benchmark-count",
    view: {
      status: "warn",
      value: "▲6%",
      extra:
        `<div class="benchmark-count" style="font-size:13px;color:var(--text-muted);margin:5px 0 0">544 benchmarks · last 10 days</div>${twoLines()}`,
      duration: 30 * DAY,
      hint: "details ↗",
      href: "/bench",
    },
  },
  {
    label: "labs flakes",
    view: {
      status: "good",
      value: "no unfixed flakes",
      valueLabel: "no unfixed flakes",
      sub: "25 tentatively fixed · 23h old",
      extra: history(),
      duration: 18 * DAY,
      aside: `<span class="running"><span class="rdot"></span>running</span>`,
      hint: "flakes ↗ · as JSON at /labs/test-selection/flaky.json",
      href: "/labs/test-selection#tentatively-fixed",
    },
  },
  {
    label: "cfs flakes",
    view: {
      status: "good",
      value: "no unfixed flakes",
      valueLabel: "no unfixed flakes",
      sub: "25 tentatively fixed · 23h old",
      extra: history(),
      duration: 18 * DAY,
      aside: `<span class="running"><span class="rdot"></span>running</span>`,
      hint: "flakes ↗ · as JSON at /cfs/test-selection/flaky.json",
      href: "/cfs/test-selection#tentatively-fixed",
    },
  },
  {
    label: "github spend",
    subSelector: ".sub",
    view: {
      status: "good",
      value: "~$3059/mo",
      valueLabel: "~$3059/mo",
      aside: `<span class="hfacet" title="$1644 MTD">$1644 MTD</span>`,
      extra: spendSub("GitHub · Budget $3100") + history(),
      duration: 30 * DAY,
      hint: "billing ↗",
      href: "https://example.com/billing",
    },
  },
  {
    label: "production",
    view: {
      status: "bad",
      value: "commonfabric.com down",
      valueLabel: "commonfabric.com down",
      extra: detailList(
        [
          "commonfabric.com",
          "estuary",
          "rapids",
          "bastion",
          "prod shell",
          "stage shell",
          "LLM",
          "sandbox",
        ].map((name) => ({
          status: "bad" as Status,
          name,
          detail: "connection refused",
          href: `https://example.com/${name}`,
        })),
        { subject: "Production target details", focusKey: "targets" },
      ),
    },
  },
  {
    label: "labs selection",
    view: {
      status: "good",
      value: "3.8%<small> tests · </small>0.5%<small> time</small>",
      valueLabel: "3.8% of tests, 0.5% of test time",
      sub: "2,833 of 74,547 · 7m of 24h",
      extra: history(),
      duration: 18 * DAY,
      aside: `<span class="running"><span class="rdot"></span>running</span><span class="hfacet" title="12h old">12h old</span>`,
      hint: "lanes ↗",
      href: "/labs/test-selection",
    },
  },
  {
    label: "cfs selection",
    view: {
      status: "good",
      value: "3.8%<small> tests · </small>0.5%<small> time</small>",
      valueLabel: "3.8% of tests, 0.5% of test time",
      sub: "2,833 of 74,547 · 7m of 24h",
      extra: history(),
      duration: 18 * DAY,
      aside: `<span class="running"><span class="rdot"></span>running</span><span class="hfacet" title="12h old">12h old</span>`,
      hint: "lanes ↗",
      href: "/cfs/test-selection",
    },
  },
  {
    label: "cloud spend",
    view: {
      status: "good",
      value: "~$410/mo",
      valueLabel: "~$410/mo",
      aside: `<span class="hfacet" title="$220 MTD">$220 MTD</span>`,
      sub: "billing account spend",
      extra: history(),
      duration: 30 * DAY,
    },
  },
  {
    label: "prod errors",
    view: {
      status: "good",
      value: "0.24%",
      sub: "12 err / 5000 spans · last 12h",
      extra: history(),
      duration: 30 * DAY,
      hint: "traces ↗",
      href: "https://example.com/traces",
    },
  },
  {
    label: "labs coverage debt",
    view: {
      status: "warn",
      value: "78,101 lines",
      valueLabel: "78,101 lines",
      sub: "+214 per day, doubles in 12mo",
      extra: history(),
      duration: 56 * DAY,
    },
  },
  {
    label: "cfs coverage debt",
    view: {
      status: "warn",
      value: "78,101 lines",
      valueLabel: "78,101 lines",
      sub: "+214 per day, doubles in 12mo",
      extra: history(),
      duration: 56 * DAY,
    },
  },
  {
    label: "model spend",
    subSelector: ".sub",
    view: {
      status: "good",
      value: "~$820/mo",
      valueLabel: "~$820/mo",
      aside: `<span class="hfacet" title="$440 MTD">$440 MTD</span>`,
      extra: spendSub("OpenAI • Anthropic • OR $0") + twoLines(),
      duration: 30 * DAY,
    },
  },
  {
    label: "usage",
    view: {
      status: "good",
      value: "23 clients",
      sub: "1.7 GB an hour · report 25m ago",
      extra: history(),
      hint: "problems, limits, AI use and history",
      href: "/usage",
    },
  },
  {
    label: "onboarding",
    view: {
      status: "bad",
      value: "10 need staff",
      valueLabel: "10 need staff",
      sub: "for 12d · 4 problems",
      extra: stepChart({
        steps: Object.fromEntries(
          ["tailnet", "github", "discord", "apple", "email", "host", "index"]
            .map((id) => [
              id,
              { failed: 1, waiting: 20, invited: 1, working: 1, done: 20 },
            ]),
        ),
        failing: ["github", "discord", "apple"],
        notSetUp: [],
        live: { github: "down" },
      }),
      hint: "testers ↗",
      href: "https://example.com/onboarding",
    },
  },
  {
    label: "dau",
    view: {
      status: "good",
      value: "244",
      sub: "active identities · toolshed-production",
      extra: history(),
      duration: 30 * DAY,
      hint: "traces ↗",
      href: "https://example.com/identities",
    },
  },
  {
    label: "github users",
    subSelector: ".sub",
    view: {
      status: "good",
      value: "14",
      extra: spendSub("members · collaborators") + twoLines(),
      duration: 30 * DAY,
      hint: "people ↗",
      href: "https://example.com/people",
    },
  },
  {
    label: "discord online",
    subSelector: ".sub",
    view: {
      status: "good",
      value: "37",
      extra: spendSub("team + visitors") + twoLines(),
      duration: 30 * DAY,
    },
  },
  {
    label: "your metric here",
    view: {
      status: "unknown",
      value: "—",
      sub: "see dashboard/README.md",
    },
  },
] as const;

export const TILE_LAYOUT_FIXTURES: readonly TileLayoutFixture[] =
  TILE_LAYOUT_FIXTURE_INPUTS;
