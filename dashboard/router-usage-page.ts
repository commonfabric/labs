/**
 * The hourly charts behind the usage tile: for each deployment, and for each of
 * its routers, a chart of every hour the tile last read (`router-usage.ts`).
 *
 * The reports name nobody, so the page cannot either. It says where an
 * operator finds the names.
 */

import { maxOf } from "@commonfabric/collections/math";

import { ROUTER_USAGE_HOURS } from "./config.ts";
import type { LivePageContent } from "./live-page.ts";
import {
  type Deployment,
  type Finding,
  findings,
  findingStatus,
  humanBytes,
  lastWritten,
  type RecentUsage,
  RESOURCES,
  type Router,
  type Totals,
  totals,
  WHOLE_HOUR_SECS,
} from "./router-usage.ts";
import { statusDotRules } from "./status-dot.ts";
import {
  compactSpan,
  escapeHtml,
  groupDigits,
  STATUS_DOT,
} from "./tile-render-values.ts";
import { themedChartSeries } from "./theme.ts";
import type { Status } from "./types.ts";

/** Where the page lives. */
export const ROUTER_USAGE_PATH = "/router-usage";

const HOUR_MS = 3_600_000;
const COLORS = ["#6ea8fe", "#f0a35e", "#b18cf0"].map((color) =>
  themedChartSeries(color).color
);

interface Line {
  label: string;
  value: (hour: Totals) => number;
}

interface Chart {
  title: string;
  show: (value: number) => string;
  lines: Line[];
}

const CHARTS: Chart[] = [
  {
    title: "bytes",
    show: humanBytes,
    lines: [
      { label: "to clients", value: (hour) => hour.bytesToClients },
      { label: "from clients", value: (hour) => hour.bytesFromClients },
    ],
  },
  {
    title: "requests",
    show: groupDigits,
    lines: [{ label: "requests", value: (hour) => hour.requests }],
  },
  {
    title: "clients",
    show: groupDigits,
    lines: [{ label: "clients", value: (hour) => hour.clients }],
  },
  {
    title: "bytes to one client",
    show: humanBytes,
    lines: [
      { label: "largest", value: (hour) => hour.clientMax },
      { label: "99th percentile", value: (hour) => hour.clientP99 },
      { label: "median", value: (hour) => hour.clientMedian },
    ],
  },
  {
    title: "connections past the limit",
    show: groupDigits,
    lines: [
      { label: "keys past it", value: (hour) => hour.keysPastLimit },
      { label: "most by one key", value: (hour) => hour.connectionsPastLimit },
    ],
  },
  {
    title: "failed sign-ins",
    show: groupDigits,
    lines: [
      { label: "addresses", value: (hour) => hour.addressesFailing },
      { label: "most from one address", value: (hour) => hour.signInsFailed },
    ],
  },
];

const utc = (time: number) =>
  new Date(time).toISOString().slice(0, 16).replace("T", " ");

/** Says so when less than the whole hour was counted. */
const counted = ({ covered }: Totals) =>
  covered >= WHOLE_HOUR_SECS
    ? ""
    : `, ${Math.floor(covered / 60)} minutes counted`;

const WIDTH = 320;
const HEIGHT = 90;

/** One chart of `hours`, over the `ROUTER_USAGE_HOURS` that end at `end`. */
function chart(
  { title, show, lines }: Chart,
  reported: readonly Totals[],
  end: number,
): string {
  const start = end - ROUTER_USAGE_HOURS * HOUR_MS;
  const hours = reported.filter(({ hour }) => hour >= start);
  const highest = maxOf([
    0,
    ...hours.flatMap((hour) => lines.map((line) => line.value(hour))),
  ]);
  const step = WIDTH / ROUTER_USAGE_HOURS;
  const x = (hour: Totals) => (hour.hour - start) / HOUR_MS * step;
  const y = (value: number) =>
    HEIGHT - 2 - value / (highest || 1) * (HEIGHT - 6);

  // A line breaks where an hour has no report. A lone hour is a short stroke.
  const path = (line: Line) =>
    hours.map((hour, index) => {
      const follows = index > 0 &&
        hour.hour - hours[index - 1].hour === HOUR_MS;
      const at = `${(x(hour) + step / 2).toFixed(1)},${
        y(line.value(hour)).toFixed(1)
      }`;
      return follows ? `L${at}` : `M${at}h0.1`;
    }).join("");
  const strokes = lines.map((line, index) =>
    `<path d="${path(line)}" fill="none" stroke="${
      COLORS[index]
    }" stroke-width="2" stroke-linecap="round" vector-effect="non-scaling-stroke"/>`
  );
  const columns = hours.map((hour) =>
    `<rect x="${x(hour).toFixed(1)}" y="0" width="${
      step.toFixed(1)
    }" height="${HEIGHT}"><title>${utc(hour.hour)} UTC${counted(hour)}\n${
      lines.map((line) => `${line.label}: ${show(line.value(hour))}`).join("\n")
    }</title></rect>`
  );
  const legend = lines.map((line, index) =>
    `<span><i style="background:${COLORS[index]}"></i>${line.label}</span>`
  );
  return `<figure><figcaption><b>${title}</b><span>highest ${
    show(highest)
  }</span></figcaption>
    <svg viewBox="0 0 ${WIDTH} ${HEIGHT}" preserveAspectRatio="none" role="img" aria-label="${title}">${
    strokes.join("")
  }<g>${columns.join("")}</g></svg>
    <div class="axis"><span>${utc(start)}</span><span>${
    utc(end)
  }</span></div><div class="legend">${legend.join("")}</div></figure>`;
}

const charts = (routers: readonly Router[], end: number): string => {
  const hours = totals(routers);
  return `<div class="charts">${
    CHARTS.map((one) => chart(one, hours, end)).join("")
  }</div>`;
};

function router(one: Router, now: number, end: number): string {
  const last = one.hours.at(-1);
  const about = last === undefined
    ? "no hourly report"
    : `last report ${compactSpan(now - last.written)} ago, on the hour from ${
      utc(last.hour)
    } UTC`;
  const settings = one.settings ? `, settings ${one.settings.result}` : "";
  return `<h3>${escapeHtml(one.name)}<small>${
    escapeHtml(about + settings)
  }</small></h3>${charts([one], end)}`;
}

function deployment(one: Deployment, now: number, end: number): string {
  const ceilings = one.routers.some(({ hours }) =>
    hours.some(({ usage }) =>
      [...usage.values()].some(({ ceiling }) => ceiling !== undefined)
    )
  );
  const note = ceilings
    ? ""
    : `<p class="note">No report of these routers gives an hourly limit, so nothing here says what is near one.</p>`;
  return `<section><h2>${escapeHtml(one.name)}</h2>${note}
    <h3>all routers<small>bytes, requests, clients, keys and addresses are added up; the other numbers are the highest of any router</small></h3>
    ${charts(one.routers, end)}
    ${
    one.routers.map((member) => router(member, now, end)).join("")
  }</section>`;
}

const STYLES = `
  ${statusDotRules()}
  h3{font-size:14px;font-weight:600;margin:16px 0 8px}
  h3 small{font-size:12px;font-weight:400;color:var(--text-muted);margin-left:10px}
  .found{list-style:none;margin:0;padding:0;font-size:13px}
  .found li{display:flex;align-items:center;gap:8px;padding:3px 0}
  .charts{display:grid;grid-template-columns:repeat(auto-fill,minmax(300px,1fr));gap:12px}
  figure{margin:0;background:var(--surface);border:1px solid var(--border);border-radius:10px;padding:10px 12px}
  figcaption{display:flex;justify-content:space-between;font-size:12px;color:var(--text-muted);margin-bottom:6px}
  figcaption b{color:var(--text);font-weight:600}
  figure svg{display:block;width:100%;height:90px;border-bottom:1px solid var(--border-strong)}
  figure rect{fill:transparent}figure rect:hover{fill:var(--divider)}
  .axis,.legend{display:flex;font-size:10px;color:var(--text-faint);margin-top:4px}
  .axis{justify-content:space-between}
  .legend{gap:12px;font-size:11px;color:var(--text-muted);flex-wrap:wrap}
  .legend i{display:inline-block;width:8px;height:8px;border-radius:2px;margin-right:5px}
  code{font-size:11px}`;

/** The names in the journal of what this page calls otherwise. */
const JOURNAL_NAMES = Object.entries(RESOURCES)
  .map(([resource, name]) => `${name} are <code>${resource}</code>`)
  .join(", ");

const WHO = `<div class="note">The reports name nobody. The journal of the
  router's host does (<code>journalctl -u memory-router-link</code>). For an
  hourly limit, look for <code>memory-router-usage-ceiling</code> with the same
  hour, scope and resource. There, ${JOURNAL_NAMES}. For a limit on connections, look for
  <code>memory-router-client</code> with the reason
  <code>key-connection-rate</code> or <code>key-connections-open</code>. The
  infra repository's <a href="https://github.com/commonfabric/infra/blob/main/memory-router/README.md#reading-the-usage-reports">memory-router/README.md</a>
  says how to read both. Hours are in UTC. A router that is idle reports its
  last hour late, so a gap or an old report is no fault by itself.</div>`;

/** A dashboard that cannot read the reports: since when, and why. */
export interface ReadFailure {
  since: number;
  reason: string;
}

const item = (status: Status, text: string) =>
  `<li><span class="dot ${STATUS_DOT[status]}"></span>${escapeHtml(text)}</li>`;

const itemFor = (finding: Finding) => {
  const { what, router, hour } = finding;
  const when = hour === undefined ? "" : `, hour from ${utc(hour)} UTC`;
  const where = router === undefined ? "" : `${router}${when}: `;
  return item(findingStatus(finding), where + what);
};

/** The page for `usage`, or for no reading yet, as it stands at `now`. */
export function routerUsagePage(
  usage: RecentUsage | undefined,
  now: number,
  failure?: ReadFailure,
): LivePageContent {
  const title = "Router usage";
  const failed = failure === undefined ? "" : item(
    "unknown",
    `The reports cannot be read since ${utc(failure.since)} UTC: ` +
      `${failure.reason}. This page shows what was read before.`,
  );
  if (usage === undefined) {
    const why = failed ||
      item("unknown", "The dashboard has not read any usage report yet.");
    const body = `<ul class="found">${why}</ul>${WHO}`;
    return { title, styles: STYLES, status: "unknown", body };
  }
  const found = findings(usage, now);
  const end = Math.ceil(now / HOUR_MS) * HOUR_MS;
  const nothing = failure ? "" : item(
    "good",
    "No limit was passed in the reports of the last two hours.",
  );
  const list = found.length > 0 ? found.map(itemFor).join("") : nothing;
  const damaged = usage.damaged.length === 0
    ? ""
    : `<p class="note">Damaged lines that were left out: ${usage.damaged.length}.</p>`;
  const written = lastWritten(usage);
  return {
    title,
    styles: STYLES,
    head: `the last ${ROUTER_USAGE_HOURS} hours · ${
      written === undefined
        ? "no report"
        : `last report ${compactSpan(now - written)} ago`
    }`,
    status: failure
      ? "unknown"
      : found.length > 0
      ? findingStatus(found[0])
      : "good",
    body: `<ul class="found">${failed}${list}</ul>${damaged}${
      usage.deployments.map((one) => deployment(one, now, end)).join("")
    }${WHO}`,
  };
}
