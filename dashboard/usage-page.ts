/**
 * The details behind the usage page (`usage-overview.ts`): what is near a limit
 * or past one now, the AI use of each service against its daily ceiling, and a
 * history of usage events, which links in the page filter by level and by kind.
 *
 * Everybody on the tailnet can open it, so it shows only what names nobody.
 */

import { maxOf } from "@commonfabric/collections/math";

import {
  aiDays,
  type AiToday,
  aiToday,
  type AiUsage,
  ALERT_TEST,
  DAY_MS,
  EVERYTHING,
  serviceName,
} from "./ai-usage.ts";
import { USAGE_HISTORY_DAYS, USAGE_NEAR } from "./config.ts";
import type { LivePageContent } from "./live-page.ts";
import {
  type AllUsage,
  type Blocks,
  type DeploymentHeld,
  type Finding,
  FINDING_KINDS,
  findings,
  findingStatus,
  HOUR_MS,
  humanBytes,
  limitsNow,
  reportedLately,
  resourceName,
  settingsHeld,
} from "./router-usage.ts";
import { ROUTER_USAGE_PATH, type ReadFailure } from "./router-usage-page.ts";
import { statusDotRules } from "./status-dot.ts";
import {
  compactSpan,
  escapeHtml,
  groupDigits,
  STATUS_DOT,
} from "./tile-render-values.ts";
import { themedChartSeries } from "./theme.ts";
import type { Status } from "./types.ts";
import {
  GROUP_NAMES,
  REFUSAL_KINDS,
  refusedLast,
  refusedText,
  refuses,
} from "./usage-refusals.ts";
import {
  clock,
  dayOf,
  EVENT_KINDS,
  EVENT_LEVELS,
  type EventLevel,
  type UsageEvent,
  usageEvents,
  utc,
} from "./usage-events.ts";

/** Where the page lives. */
export const USAGE_DETAILS_PATH = "/usage-details";

/** How many events one page of the history holds. */
const EVENTS_SHOWN = 100;

export const LEVELS: Record<EventLevel, { name: string; status: Status }> = {
  look: { name: "needs a look", status: "bad" },
  notable: { name: "notable", status: "warn" },
  routine: { name: "routine", status: "unknown" },
};

const KINDS: Record<string, string> = {
  limit: "router limits",
  ai: "AI",
  settings: "settings",
  router: "routers",
};

/** What the tile last read, and why it could not read the rest. */
export interface UsageRead {
  routers?: AllUsage;
  ai?: AiUsage;
  routersFailure?: ReadFailure;
  aiFailure?: ReadFailure;
}

/**
 * What the AI counter's totals say is near a ceiling now, or past one. The
 * counter compares a ceiling with its present run. A ceiling that an earlier run
 * reached today still counts, unless the day's tokens are below the present one.
 */
export function aiFindings(usage: AiUsage, now: number): Finding[] {
  const { ends, run, totals } = aiToday(usage, now);
  const day = aiDays(usage).find((one) => one.ends === ends);
  const found: Finding[] = [];
  for (const [service, spent] of day?.tokens ?? []) {
    if (service === ALERT_TEST) continue;
    const who = `AI: ${serviceName(service)}`;
    const again = "The count starts again at 00:00 UTC";
    const total = totals.find((one) => one.service === service);
    const { tokens = 0, ceiling, refusing, reached } = total ?? {};
    const earlier = day?.runs.findLast((one) =>
      one.run !== run && one.totals.get(service)?.reached
    )?.totals.get(service)?.reached;
    if (ceiling !== undefined && tokens >= ceiling) {
      const at = reached ? ` at ${clock(reached.at)} UTC` : "";
      const effect = refusing
        ? "and further calls are refused"
        : "and calls go on, because the limit only reports";
      const what = `${who} passed the daily limit of ${
        groupDigits(ceiling)
      } tokens${at}, ${effect}. ${again}`;
      found.push({ kind: "past", topic: "ai", what, service, refusing });
    } else if (earlier && spent >= (ceiling ?? earlier.ceiling)) {
      const what = `${who} passed the daily limit of ${
        groupDigits(earlier.ceiling)
      } tokens at ${
        clock(earlier.at)
      } UTC. The counter has started again since, and counts from zero`;
      found.push({ kind: "past", topic: "ai", what, service, refusing: false });
    } else if (ceiling !== undefined && tokens >= USAGE_NEAR * ceiling) {
      const share = Math.floor(100 * tokens / ceiling);
      const what = `${who} used ${share}% of the daily limit. ${again}`;
      found.push({ kind: "near", topic: "ai", what, service, refusing });
    }
  }
  return found;
}

/**
 * Everything that is near a limit now, past one, or wrong with the reports, the
 * worst first.
 */
export function usageFindings(
  { routers, ai }: UsageRead,
  now: number,
): Finding[] {
  return [
    ...(routers ? findings(routers, now) : []),
    ...(ai ? aiFindings(ai, now) : []),
  ].sort((a, b) =>
    Number(findingStatus(b) === "bad") - Number(findingStatus(a) === "bad") ||
    FINDING_KINDS.indexOf(a.kind) - FINDING_KINDS.indexOf(b.kind)
  );
}

/**
 * The status of what was `read`, and the finding that gives it. While a source
 * cannot be read the status is unknown, unless the other one says that a limit
 * is passed.
 */
export function usageStatus(
  read: UsageRead,
  now: number,
): { status: Status; worst?: Finding } {
  const { routers, ai, routersFailure, aiFailure } = read;
  const [worst] = usageFindings({
    routers: routersFailure ? undefined : routers,
    ai: aiFailure ? undefined : ai,
  }, now);
  const whole = routers && !routersFailure && !aiFailure;
  if (!whole && worst?.kind !== "past") return { status: "unknown" };
  return { status: worst ? findingStatus(worst) : "good", worst };
}

const dot = (status: Status) =>
  `<span class="dot ${STATUS_DOT[status]}"></span>`;

const item = (status: Status, text: string) =>
  `<li>${dot(status)}<span>${escapeHtml(text)}</span></li>`;

/** The hourly limits start again when their hour ends. */
function findingItem(finding: Finding, now: number) {
  const { kind, what, router, hour } = finding;
  const again = hour === undefined ? 0 : hour + HOUR_MS;
  const when = hour === undefined || (kind !== "past" && kind !== "near")
    ? ""
    : again > now
    ? `. The count starts again at ${clock(again)} UTC`
    : `, in the hour from ${clock(hour)} UTC. The count has started again since`;
  const where = router === undefined ? "" : `${router}: `;
  return item(findingStatus(finding), `${where}${what}${when}.`);
}

/** A bar that shows how much of a limit is used. Red says that it refuses. */
function meter(used: number, limit: number, refusing = false): string {
  const share = used / limit;
  const status: Status = share >= 1 && refusing
    ? "bad"
    : share >= USAGE_NEAR
    ? "warn"
    : "good";
  const percent = share > 0 && share < 0.01
    ? "under 1%"
    : `${Math.floor(100 * share)}%`;
  return `<td class="meter"><i><b class="${STATUS_DOT[status]}" style="width:${
    Math.min(100, 100 * share).toFixed(1)
  }%"></b></i></td><td class="number">${
    status === "good" ? "" : dot(status)
  }${percent}</td>`;
}

const cells = (...texts: string[]) =>
  texts.map((text) => `<td>${escapeHtml(text)}</td>`).join("");

const numberCell = (text: string) =>
  `<td class="number">${escapeHtml(text)}</td>`;

function routerLimits(routers: AllUsage, now: number): string {
  const uses = limitsNow(routers, now)
    .sort((a, b) => b.used / b.ceiling - a.used / a.ceiling);
  if (uses.length === 0) {
    return `<p class="note">${
      reportedLately(routers, now)
        ? "The routers that reported in the last two hours have no hourly limit."
        : "No router reported in the last two hours. An idle router reports late."
    }</p>`;
  }
  const rows = uses.map((use) => {
    const show = use.resource.startsWith("bytes") ? humanBytes : groupDigits;
    return `<tr>${
      cells(use.deployment, `${use.who}, ${resourceName(use.resource)}`)
    }${meter(use.used, use.ceiling)}${
      numberCell(`${show(use.used)} of ${show(use.ceiling)}`)
    }${cells(`${clock(use.hour)} to ${clock(use.hour + HOUR_MS)} UTC`)}</tr>`;
  });
  return `<div class="wide"><table><thead><tr><th>routers</th><th>hourly limit</th><th colspan="2">used</th><th class="number">amount</th><th>last hour reported</th></tr></thead><tbody>${
    rows.join("")
  }</tbody></table></div>`;
}

const failed = (what: string, { since, reason }: ReadFailure) =>
  item(
    "unknown",
    `${what} cannot be read since ${utc(since)} UTC: ${reason}. ` +
      `This page shows what was read before.`,
  );

function nowSection(read: UsageRead, now: number): string {
  const { routers, routersFailure, aiFailure } = read;
  const problems = [
    routersFailure ? failed("The routers' reports", routersFailure) : "",
    aiFailure ? failed("The AI counter's lines", aiFailure) : "",
  ].join("");
  const found = usageFindings(read, now)
    .map((one) => findingItem(one, now)).join("");
  const nothing = found || problems || !routers
    ? ""
    : item("good", "Nothing is near a limit or past one.");
  const unread = !routers && !problems
    ? item("unknown", "The dashboard has not read the routers' reports.")
    : "";
  return `<section id="limits"><h2>limits and blocks</h2><ul class="found">${problems}${found}${nothing}${unread}</ul>${
    routers ? routerLimits(routers, now) : ""
  }${routers ? blocks(routers, now) : ""}
  <p class="note"><a href="${ROUTER_USAGE_PATH}">Hourly charts of each router</a></p></section>`;
}

/** How many blocks hold, and when each ends. */
function blocksText(blocks: Blocks | undefined): string {
  if (!blocks) return "the reports do not say how many there are";
  const { held, ends } = blocks;
  if (held === 0) return "none";
  if (ends.length === 0) return `at most ${held}`;
  const times = ends.map((end) => `${utc(end)} UTC`).join(", ");
  return held > ends.length
    ? `${held}, of which the first end ${times}`
    : `${held}, until ${times}`;
}

/** The blocks that hold: one row for routers that agree, or one for each. */
function blocks({ history }: AllUsage, now: number): string {
  const row = (name: string, text: string) => `<tr>${cells(name, text)}</tr>`;
  const rowsOf = ({ deployment, held }: DeploymentHeld): string[] => {
    if (held.length === 0) {
      return [row(deployment, "no router is known to run")];
    }
    const settings = new Set(
      held.map(({ file, blocks }) => JSON.stringify([file, blocks])),
    );
    if (settings.size === 1) return [row(deployment, blocksText(held[0].blocks))];
    return [
      row(deployment, "its routers hold different settings"),
      ...held.map(({ router, blocks }) => row(router, blocksText(blocks))),
    ];
  };
  const rows = settingsHeld(history, now).flatMap((one) => [
    ...rowsOf(one),
    ...one.silent.map(({ router, last }) =>
      row(
        router,
        `left out: silent since ${utc(last)} UTC, and probably replaced`,
      )
    ),
  ]);
  if (rows.length === 0) return "";
  return `<div class="wide"><table class="blocks"><thead><tr><th>routers</th><th>blocks in force</th></tr></thead><tbody>${
    rows.join("")
  }</tbody></table></div>`;
}

/** What each kind of refusal means, and how to judge and look into it. */
function refusalSection({ routers }: UsageRead, now: number): string {
  if (!routers) return "";
  const all = routers.deployments.flatMap((one) => one.routers);
  const rows = REFUSAL_KINDS.map((kind) => {
    const last = refusedLast(kind, all, now);
    const row = (name: string, text: string) =>
      `<dt>${name}</dt><dd>${text}</dd>`;
    return `<article id="${kind.resource}"><h3>${escapeHtml(kind.name)}</h3><dl>${
      row(
        "It says",
        refuses(kind, all)
          ? GROUP_NAMES[kind.group]
          : `${GROUP_NAMES[kind.group]}, or would have: it only reports`,
      )
    }${
      row(
        "Last hour",
        last && last.count.least > 0
          ? `at least ${refusedText(kind, last.count.least)}, up to ${
            groupDigits(last.most)
          } by one of them`
          : "none",
      )
    }${row("Meaning", escapeHtml(kind.meaning))}${
      row("Right when", escapeHtml(kind.right))
    }${row("Wrong when", escapeHtml(kind.wrong))}${
      row(
        "Look into it",
        `${escapeHtml(kind.todo)} <a href="${escapeHtml(kind.link.href)}">${
          escapeHtml(kind.link.text)
        }</a>`,
      )
    }</dl></article>`;
  });
  return `<section id="refusals"><h2>kinds of refusal</h2>${
    rows.join("")
  }<p class="note">The reports do not count the clients that a block turned away.</p></section>`;
}

function todayTable(today: AiToday): string {
  const all = today.totals.find(({ service }) => service === EVERYTHING);
  const services = today.totals.filter((total) => total !== all);
  const rows = [...(all ? [all] : []), ...services].map((total) => {
    const { ceiling } = total;
    const used = ceiling === undefined
      ? `<td></td><td class="number">—</td>`
      : meter(total.tokens, ceiling, total.refusing);
    const at = total.refusing === undefined
      ? "—"
      : total.refusing
      ? `refuses calls, ${groupDigits(total.refused)} so far`
      : "only reports";
    return `<tr>${cells(serviceName(total.service))}${used}${
      numberCell(
        ceiling === undefined
          ? groupDigits(total.tokens)
          : `${groupDigits(total.tokens)} of ${groupDigits(ceiling)}`,
      )
    }${cells(at)}</tr>`;
  });
  return `<div class="wide"><table><thead><tr><th>service</th><th colspan="2">used today</th><th class="number">tokens</th><th>at the limit</th></tr></thead><tbody>${
    rows.join("")
  }</tbody></table></div>`;
}

const DAY_COLOR = themedChartSeries("#6ea8fe").color;

/** A bar for each of the last 30 days, and the numbers of the last seven. */
function dayHistory(usage: AiUsage, now: number): string {
  const days = new Map(aiDays(usage).map((day) => [day.ends, day]));
  if (days.size === 0) return "";
  const end = (Math.floor(now / DAY_MS) + 1) * DAY_MS;
  const shown = Array.from({ length: 30 }, (_, back) => end - (29 - back) * DAY_MS);
  const total = (ends: number) => days.get(ends)?.tokens.get(EVERYTHING);
  const highest = maxOf([1, ...shown.map((ends) => total(ends) ?? 0)]);
  const bars = shown.map((ends, index) => {
    const tokens = total(ends);
    const height = 84 * (tokens ?? 0) / highest;
    const label = tokens === undefined
      ? "no total"
      : `${groupDigits(tokens)} tokens`;
    return `<rect x="${index * 10 + 1}" y="${
      (88 - height).toFixed(1)
    }" width="8" height="${
      height.toFixed(1)
    }" fill="${DAY_COLOR}"/><rect class="over" x="${
      index * 10
    }" y="0" width="10" height="88"><title>${
      dayOf(ends - 1)
    }: ${label}</title></rect>`;
  });
  const services = [
    ...new Set([...days.values()].flatMap((day) => [...day.tokens.keys()])),
  ].filter((service) => service !== EVERYTHING).sort();
  const recent = shown.slice(-8).reverse();
  const row = (ends: number) => {
    const day = days.get(ends);
    const parts = (day?.runs.length ?? 0) > 1
      ? `counted in ${day!.runs.length} parts`
      : day
      ? ""
      : ends === end
      ? "not reported yet"
      : "no total";
    return `<tr>${cells(ends === end ? `${dayOf(ends - 1)} (today)` : dayOf(ends - 1))}${
      [EVERYTHING, ...services].map((service) => {
        const tokens = day?.tokens.get(service);
        return numberCell(tokens === undefined ? "—" : groupDigits(tokens));
      }).join("")
    }${cells(parts)}</tr>`;
  };
  return `<h3>tokens of all services in each day</h3>
    <figure><svg viewBox="0 0 300 88" preserveAspectRatio="none" role="img" aria-label="tokens of all services in each of 30 days">${
    bars.join("")
  }</svg><div class="axis"><span>${dayOf(shown[0] - 1)}</span><span>highest ${
    groupDigits(highest)
  }</span><span>${dayOf(end - 1)}</span></div></figure>
    <div class="wide"><table><thead><tr><th>day (UTC)</th>${
    [EVERYTHING, ...services].map((service) =>
      `<th class="number">${escapeHtml(serviceName(service))}</th>`
    ).join("")
  }<th></th></tr></thead><tbody>${
    recent.map(row).join("")
  }</tbody></table></div>`;
}

function aiSection({ ai, aiFailure }: UsageRead, now: number): string {
  if (!ai) {
    const why = aiFailure
      ? "The AI counter's lines cannot be read."
      : "The AI counter's lines are not set up for this dashboard. It needs AI_USAGE_TABLE.";
    return `<section id="ai"><h2>AI use</h2><p class="empty">${why}</p></section>`;
  }
  const today = aiToday(ai, now);
  const age = today.written === undefined
    ? `<p class="empty">Today's number is not reported yet.</p>`
    : `${todayTable(today)}<p class="note">Written ${
      compactSpan(now - today.written)
    } ago. The counter says its totals with the first call in each ten minutes.</p>`;
  const again = today.restarted === undefined
    ? ""
    : `<p class="note">The counter started again at ${
      clock(today.restarted)
    } UTC, and its totals began at zero. A limit is compared with what was used since then.${
      today.before > 0
        ? ` Before that, ${groupDigits(today.before)} tokens were used today.`
        : ""
    }</p>`;
  return `<section id="ai"><h2>AI use</h2>${age}${again}${dayHistory(ai, now)}</section>`;
}

/** Which events the history shows, as the page's address says. */
interface Filter {
  levels: ReadonlySet<string>;
  kinds: ReadonlySet<string>;
  before?: number;
}

const LEVELS_AT_FIRST = ["look", "notable"];

/** The names in one parameter, or `usual` without it. */
const chosen = (params: URLSearchParams, name: string, usual: string[]) => {
  const raw = params.get(name);
  return new Set(raw === null ? usual : raw.split(",").filter(Boolean));
};

function filterOf(params: URLSearchParams, kinds: string[]): Filter {
  const before = Number(params.get("before") || NaN);
  return {
    levels: chosen(params, "level", LEVELS_AT_FIRST),
    kinds: chosen(params, "kind", kinds),
    before: Number.isSafeInteger(before) ? before : undefined,
  };
}

function hrefOf({ levels, kinds, before }: Filter): string {
  const params = new URLSearchParams({
    level: [...levels].join(","),
    kind: [...kinds].join(","),
  });
  if (before !== undefined) params.set("before", String(before));
  return escapeHtml(`${USAGE_DETAILS_PATH}?${params}#history`);
}

/** `set` with `one` added, or without it. */
function toggled(set: ReadonlySet<string>, one: string): Set<string> {
  const next = new Set(set);
  if (!next.delete(one)) next.add(one);
  return next;
}

const chip = (
  on: boolean,
  href: string,
  mark: string,
  label: string,
  count: number,
) =>
  `<a class="chip${on ? " on" : ""}" aria-label="${on ? "hide" : "show"} ${
    escapeHtml(label)
  }" href="${href}">${on ? "✓ " : ""}${mark}${
    escapeHtml(label)
  } <small>${count}</small></a>`;

function eventRow({ at, kind, level, text, where, link }: UsageEvent): string {
  const { name, status } = LEVELS[level];
  const more = link ? ` <a href="${escapeHtml(link)}">more</a>` : "";
  return `<tr class="${level}"><td class="when">${
    clock(at)
  }</td><td class="level">${dot(status)}${name}</td>${
    cells(KINDS[kind] ?? kind)
  }<td>${escapeHtml(text)}${more}</td>${cells(where ?? "")}</tr>`;
}

function historySection(
  events: UsageEvent[],
  params: URLSearchParams,
): string {
  const kinds = [...new Set([...EVENT_KINDS, ...events.map(({ kind }) => kind)])];
  const filter = filterOf(params, kinds);
  const { levels, before } = filter;
  const count = (of: (event: UsageEvent) => boolean) =>
    events.filter(of).length;
  const chips = [
    ...EVENT_LEVELS.map((level) =>
      chip(
        levels.has(level),
        hrefOf({ ...filter, levels: toggled(levels, level), before: undefined }),
        dot(LEVELS[level].status),
        LEVELS[level].name,
        count((event) => event.level === level),
      )
    ),
    `<span class="gap"></span>`,
    ...kinds.map((kind) =>
      chip(
        filter.kinds.has(kind),
        hrefOf({
          ...filter,
          kinds: toggled(filter.kinds, kind),
          before: undefined,
        }),
        "",
        KINDS[kind] ?? kind,
        count((event) => event.kind === kind),
      )
    ),
  ];
  const matching = events.filter((event) =>
    levels.has(event.level) && filter.kinds.has(event.kind) &&
    (before === undefined || event.at < before)
  );
  // Events of one moment stay on one page, because the next one starts before
  // the time of the last event here.
  const cut = matching[EVENTS_SHOWN - 1]?.at ?? -Infinity;
  const shown = matching.filter(({ at }) => at >= cut);
  let day = "";
  const rows = shown.map((event) => {
    const its = dayOf(event.at);
    const heading = its === day
      ? ""
      : `<tr class="day"><th colspan="5">${its}</th></tr>`;
    day = its;
    return heading + eventRow(event);
  });
  const older = shown.length < matching.length
    ? `<a class="chip" href="${hrefOf({ ...filter, before: cut })}">older events</a>`
    : "";
  const newest = before === undefined
    ? ""
    : `<a class="chip" href="${
      hrefOf({ ...filter, before: undefined })
    }">newest events</a>`;
  const table = rows.length === 0
    ? `<p class="empty">No event matches.</p>`
    : `<div class="wide"><table class="events"><tbody>${
      rows.join("")
    }</tbody></table></div>`;
  return `<section id="history"><h2>history of ${USAGE_HISTORY_DAYS} days</h2><nav class="chips">${
    chips.join("")
  }</nav>${table}<nav class="chips">${newest}${older}</nav></section>`;
}

const STYLES = `
  ${statusDotRules()}
  h3{font-size:12px;font-weight:600;color:var(--text-muted);margin:16px 0 6px}
  section+section{margin-top:28px}
  .found{list-style:none;margin:0 0 12px;padding:0;font-size:14px}
  .found li{display:flex;align-items:baseline;gap:8px;padding:3px 0}
  .wide{overflow-x:auto}
  table{border-collapse:collapse;width:100%;font-size:13px}
  th{font-size:11px;font-weight:600;color:var(--text-faint);text-align:left}
  th,td{padding:6px 14px 6px 0;border-bottom:1px solid var(--divider);vertical-align:baseline}
  .number{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}
  .number .dot{margin-right:6px}
  .meter{width:24%;min-width:110px;vertical-align:middle}
  .meter i{display:block;height:8px;border-radius:4px;background:var(--divider);overflow:hidden}
  .meter b{display:block;height:100%;min-width:2px;background:var(--status-good)}
  .meter b.amber{background:var(--status-warn)}.meter b.red{background:var(--status-bad)}
  .wide+.wide{margin-top:14px}.blocks{width:auto}
  p.note{margin:8px 0 0}
  figure{margin:0 0 10px;background:var(--surface);border:1px solid var(--border);border-radius:10px;padding:10px 12px}
  figure svg{display:block;width:100%;height:88px;border-bottom:1px solid var(--border-strong)}
  .over{fill:transparent}.over:hover{fill:var(--divider)}
  .axis{display:flex;justify-content:space-between;font-size:10px;color:var(--text-faint);margin-top:4px}
  .chips{display:flex;flex-wrap:wrap;gap:6px;margin:0 0 10px;align-items:center}
  .chips+.wide{margin-bottom:10px}
  .chip{display:inline-flex;align-items:center;gap:5px;font-size:12px;padding:3px 10px;border:1px solid var(--border);border-radius:12px;color:var(--text-muted);text-decoration:none}
  .chip.on{color:var(--text);border-color:var(--border-strong);background:var(--surface)}
  .chip small{color:var(--text-faint)}.gap{width:10px}
  .events .day th{padding-top:14px;font-size:12px;color:var(--text)}
  .events td{white-space:nowrap}.events td:nth-child(4){white-space:normal;width:100%;min-width:260px}
  article{padding:12px 0;border-bottom:1px solid var(--divider)}article h3{font-size:14px;color:var(--text);margin:0 0 6px}
  article:target{background:var(--surface);box-shadow:-12px 0 0 var(--surface),12px 0 0 var(--surface)}
  dl{display:grid;grid-template-columns:96px 1fr;gap:3px 14px;margin:0;font-size:13px;line-height:1.45}
  dt{color:var(--text-muted)}dd{margin:0}dd a{color:var(--accent);text-decoration:none}
  .events a{color:var(--accent);text-decoration:none}
  .when{font-variant-numeric:tabular-nums;color:var(--text-muted)}
  .level .dot{margin-right:7px}
  .events tr.look .level{font-weight:600}
  .events tr.routine td{color:var(--text-muted)}`;

/** The page for what was `read`, as it stands at `now`. */
export function usageDetailsPage(
  read: UsageRead,
  now: number,
  params: URLSearchParams = new URLSearchParams(),
): LivePageContent {
  return {
    title: "Usage details",
    styles: STYLES,
    head: `routers and AI · times are in UTC`,
    status: usageStatus(read, now).status,
    body: nowSection(read, now) + refusalSection(read, now) +
      aiSection(read, now) +
      historySection(usageEvents(read.routers?.history, read.ai), params),
  };
}
