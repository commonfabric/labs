/**
 * The page behind the router usage tile: for each deployment, and for each of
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
  findings,
  humanBytes,
  lastWritten,
  type Router,
  type RouterUsage,
  type Totals,
  totals,
} from "./router-usage.ts";
import { statusDotRules } from "./status-dot.ts";
import {
  compactSpan,
  escapeHtml,
  groupDigits,
  STATUS_DOT,
  worstStatus,
} from "./tile-render-values.ts";
import { themedChartSeries } from "./theme.ts";

/** Where the page lives, and what the tile links to. */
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

const WIDTH = 320;
const HEIGHT = 90;

/** One chart of `hours`, over the `ROUTER_USAGE_HOURS` that end at `end`. */
function chart(
  { title, show, lines }: Chart,
  hours: readonly Totals[],
  end: number,
): string {
  const start = end - ROUTER_USAGE_HOURS * HOUR_MS;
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
    }" height="${HEIGHT}"><title>${utc(hour.hour)} UTC\n${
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
    } UTC${last.settings === undefined ? "" : `, settings ${last.settings}`}`;
  return `<h3>${escapeHtml(one.name)}<small>${
    escapeHtml(about)
  }</small></h3>${charts([one], end)}`;
}

function deployment(one: Deployment, now: number, end: number): string {
  return `<section><h2>${escapeHtml(one.name)}</h2>
    <h3>all routers<small>bytes, requests, clients, keys and addresses are added up; the other numbers are the highest of any router</small></h3>
    ${charts(one.routers, end)}
    ${one.routers.map((member) => router(member, now, end)).join("")}</section>`;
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

const WHO = `<div class="note">The reports name nobody. The journal of the
  router's host does (<code>journalctl -u memory-router-link</code>). For a
  ceiling, look for <code>memory-router-usage-ceiling</code> with the same
  hour, scope and resource. For a limit on connections, look for
  <code>memory-router-client</code> with the reason
  <code>key-connection-rate</code> or <code>key-connections-open</code>. The
  infra repository's <a href="https://github.com/commonfabric/infra/blob/main/memory-router/README.md#reading-the-usage-reports">memory-router/README.md</a>
  says how to read both. Hours are in UTC. A router that is idle reports its
  last hour late, so a gap or an old report is no fault by itself.</div>`;

/** The page for `usage`, or for no collection yet, as it stands at `now`. */
export function routerUsagePage(
  usage: RouterUsage | undefined,
  now: number,
): LivePageContent {
  const title = "Router usage";
  const written = usage && lastWritten(usage);
  if (usage === undefined || written === undefined) {
    const why = usage === undefined
      ? "The dashboard has not read any usage report yet."
      : `No router sent a usage report in the last ${ROUTER_USAGE_HOURS} hours.`;
    return {
      title,
      styles: STYLES,
      body: `<p class="empty">${why}</p>${WHO}`,
    };
  }
  const found = findings(usage, now);
  const end = Math.ceil(now / HOUR_MS) * HOUR_MS;
  const list = found.length === 0
    ? `<li><span class="dot ${STATUS_DOT.good}"></span>Nothing is near a limit or past one in the last reports.</li>`
    : found.map(({ router, hour, status, what }) =>
      `<li><span class="dot ${STATUS_DOT[status]}"></span>${
        escapeHtml(`${router}, hour from ${utc(hour)} UTC: ${what}`)
      }</li>`
    ).join("");
  const damaged = usage.damaged === 0
    ? ""
    : `<p class="note">${usage.damaged} damaged lines were left out.</p>`;
  return {
    title,
    styles: STYLES,
    head: `the last ${ROUTER_USAGE_HOURS} hours · last report ${
      compactSpan(now - written)
    } ago`,
    status: worstStatus(found.map(({ status }) => status)),
    body: `<ul class="found">${list}</ul>${damaged}${
      usage.deployments.map((one) => deployment(one, now, end)).join("")
    }${WHO}`,
  };
}
