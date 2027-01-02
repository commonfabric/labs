/**
 * The page behind the usage tile, the most important first: whether clients are
 * served, what needs somebody, how trouble and one client's load went together
 * in each hour, how each part of the system stands, and the last events. The
 * details are on pages of their own (`usage-page.ts`, `router-usage-page.ts`).
 *
 * Everybody on the tailnet can open it, so it shows only what names nobody.
 */

import { maxOf } from "@commonfabric/collections/math";

import { aiToday } from "./ai-usage.ts";
import {
  ROUTER_USAGE_HOURS,
  USAGE_COMPARE_ANSWERS,
  USAGE_COMPARE_HOURS,
  USAGE_FEW_ANSWERS,
  USAGE_HEAVY_PART,
  USAGE_SLOWER,
} from "./config.ts";
import type { LivePageContent } from "./live-page.ts";
import {
  type Held,
  HOUR_MS,
  humanBytes,
  lastWritten,
  settingsHeld,
  type Totals,
} from "./router-usage.ts";
import { ROUTER_USAGE_PATH } from "./router-usage-page.ts";
import { type End, ENDS } from "./router-minutes.ts";
import { sparkline } from "./lib.ts";
import { statusDotRules } from "./status-dot.ts";
import {
  compactSpan,
  escapeHtml,
  groupDigits,
  STATUS_DOT,
} from "./tile-render-values.ts";
import { themedChartSeries } from "./theme.ts";
import type { Status } from "./types.ts";
import { usageEvents, utc } from "./usage-events.ts";
import {
  GROUP_NAMES,
  groupName,
  highest,
  kindLast,
  kindsOf,
  lastRefusals,
  ofClients,
  type RefusalKind,
  refusalHours,
  type Refusals,
  refusedText,
  trend,
} from "./usage-refusals.ts";
import { routersOf, usageFindings, type UsageRead } from "./usage-findings.ts";
import {
  type ReasonSum,
  reasonSums,
  reasonText,
  saidBy,
  withReasons,
} from "./usage-reasons.ts";
import {
  busiestIn,
  lastTimes,
  type Request,
  REQUESTS,
  type Waits,
  waitsIn,
  waitText,
} from "./usage-times.ts";
import { LEVELS, USAGE_DETAILS_PATH } from "./usage-page.ts";
import {
  atLeast,
  busiestPart,
  datedHour,
  hourText,
  isHeavy,
  lastOfEach,
  lastReported,
  nearestLimit,
  plural,
  type Problem,
  problems,
  reportedHours,
  usageStatus,
  verdict,
} from "./usage-problems.ts";

/** Where the page lives, and what the tile links to. */
export const USAGE_PATH = "/usage";

/** How many events the page shows of the history. */
const LATELY = 5;

const dot = (status: Status) =>
  `<span class="dot ${STATUS_DOT[status]}"></span>`;

const percent = (share: number) =>
  share > 0 && share < 0.01 ? "under 1%" : `${Math.floor(100 * share)}%`;

function figure(name: string, value: string, about: string): string {
  return `<div class="figure"><small>${escapeHtml(name)}</small><b>${
    escapeHtml(value)
  }</b><span>${escapeHtml(about)}</span></div>`;
}

/** At least how many clients an hour had. One router alone counts exactly. */
const leastOf = ({ clients, clientsLeast }: Totals) =>
  `${clients > clientsLeast ? "at least " : ""}${groupDigits(clientsLeast)}`;

/** What the answers to one kind of request are called. */
const SEVERAL: Record<Request, string> = { save: "saves", read: "reads" };

/** How long nearly all saves took, or reads if nobody saved anything. */
function responseFigure(read: UsageRead, now: number): string {
  const name = "response time";
  const routers = routersOf(read);
  const last = lastTimes(routers);
  const [first] = last
    ? REQUESTS.flatMap((request) => {
      const waits = waitsIn(routers, request, "all", last.start);
      return waits && waits.answered > 0 ? [{ request, waits }] : [];
    })
    : [];
  if (!last) return figure(name, "—", "no reports yet");
  const when = datedHour(last.start, now);
  if (!first) return figure(name, "—", `nothing was answered, ${when}`);
  const { waits, request } = first;
  const many = waits.timed >= USAGE_FEW_ANSWERS;
  return figure(
    name,
    waitText(many ? waits.p95 : waits.longest),
    `${
      many
        ? `or less for 95 of 100 ${SEVERAL[request]}`
        : `the longest of ${
          plural(waits.answered, request, SEVERAL[request])
        }`
    }, ${when}`,
  );
}

function top(read: UsageRead, found: readonly Problem[], now: number): string {
  const { text, about } = verdict(read, found, now);
  const status = usageStatus(read, now, found);
  const last = lastReported(read, now);
  const nearest = nearestLimit(read, now);
  const broken = last?.broken.least ?? 0;
  const age = last ? now - last.hour - HOUR_MS : 0;
  const refusals = lastRefusals(routersOf(read), now);
  const refused = refusals ? highest(ofClients(refusals))?.least ?? 0 : 0;
  const signInsFail = refusals?.met.some(({ kind, status }) =>
    kind.scope === "address" && status !== "good"
  );
  return `<section class="verdict ${STATUS_DOT[status]}"><h1>${dot(status)}${
    escapeHtml(text)
  }</h1><p>${escapeHtml(about)}</p></section>
  <div class="figures">${
    figure(
      "clients served",
      last ? leastOf(last) : "—",
      last
        ? age > HOUR_MS
          ? `in an hour that ended ${compactSpan(age)} ago`
          : "in the last hour reported"
        : "no hour reported",
    )
  }${
    figure(
      refused === 0 && signInsFail
        ? "had requests refused after sign-in"
        : "had requests refused",
      refused > 0 ? `at least ${groupDigits(refused)}` : last ? "none" : "—",
      !last
        ? ""
        : broken === 0
        ? "no stream broke"
        : `a stream broke for ${atLeast(last.broken, last)}`,
    )
  }${responseFigure(read, now)}${
    figure(
      "nearest limit",
      nearest ? percent(nearest.share) : "—",
      nearest ? `${nearest.what}: ${nearest.when}` : "no limit was reported in the last two hours",
    )
  }</div>`;
}

function card(one: Problem): string {
  const [login, read] = one.commands ?? [];
  const command = login && read
    ? `<small>Open a shell on the router's host:</small><code>${
      escapeHtml(login)
    }</code><small>Then, on that host:</small><code>${escapeHtml(read)}</code>`
    : "";
  const row = (name: string, text: string) =>
    `<dt>${name}</dt><dd>${text}</dd>`;
  return `<article class="${STATUS_DOT[one.status]}"><h3>${dot(one.status)}${
    escapeHtml(one.title)
  }</h3><dl>${row("Who and when", escapeHtml(one.who))}${
    row("Probable cause", escapeHtml(one.cause))
  }${
    row(
      "What to do",
      `${escapeHtml(one.todo)} <a href="${escapeHtml(one.link.href)}">${
        escapeHtml(one.link.text)
      }</a>${command}`,
    )
  }</dl></article>`;
}

const attention = (found: readonly Problem[]) =>
  found.length === 0
    ? ""
    : `<section><h2>needs attention</h2>${found.map(card).join("")}</section>`;

const SHARE_COLOR = themedChartSeries("#6ea8fe").color;
const OTHER_COLOR = themedChartSeries("#b18cf0").color;
const WIDTH = 720;
const HIGH = 96;
const LOW = 64;
const GAP = 30;

const NONE: Refusals = { hour: 0, clients: 0, clientsLeast: 0, met: [] };

/**
 * What the hours together show of one client's load and others' trouble. The
 * two are compared only with enough hours of either kind.
 */
function together(
  hours: readonly Totals[],
  refusals: ReadonlyMap<number, Refusals>,
): string {
  const refused = ({ hour }: Totals) =>
    ofClients(refusals.get(hour) ?? NONE).length > 0;
  const trouble = hours.filter(refused);
  const calm = hours.filter((hour) => !refused(hour));
  const heavy = (some: readonly Totals[]) => some.filter(isHeavy).length;
  const said = trouble.length === 0
    ? `No client had requests refused in the ${
      plural(hours.length, "hour")
    } that the routers reported.`
    : `Clients had requests refused in ${trouble.length} of the ${
      plural(hours.length, "hour")
    } that the routers reported.`;
  if (Math.min(trouble.length, calm.length) < USAGE_COMPARE_HOURS) return said;
  return `${said} One client received at least ${
    Math.round(100 * USAGE_HEAVY_PART)
  }% of all data in ${heavy(trouble)} of these ${trouble.length} hours, and in ${
    heavy(calm)
  } of the ${calm.length} others. Hours that agree do not show that one is the cause of the other.`;
}

/** How much the clients of the last hour differ in what they received. */
function spread(read: UsageRead, now: number): string {
  const last = lastReported(read, now);
  if (!last || last.clientMax === 0) return "";
  return ` In the last hour reported, half of the clients received ${
    humanBytes(last.clientMedian)
  } or less${
    last.clientsLeast < 100
      ? ""
      : `, 99 of 100 received ${humanBytes(last.clientP99)} or less`
  }, and the busiest received ${
    humanBytes(last.clientMax)
  }.`;
}

/** Clients in trouble, and the busiest client's part, hour by hour. */
function effect(read: UsageRead, now: number): string {
  const end = Math.ceil(now / HOUR_MS) * HOUR_MS;
  const start = end - ROUTER_USAGE_HOURS * HOUR_MS;
  const hours = reportedHours(read).filter(({ hour }) => hour >= start);
  if (hours.length === 0) return "";
  const refusals = new Map(
    refusalHours(routersOf(read)).map((one) => [one.hour, one]),
  );
  const most = maxOf([1, ...hours.map(({ clientsLeast }) => clientsLeast)]);
  const step = WIDTH / ROUTER_USAGE_HOURS;
  const third = (step - 2) / 3;
  const rect = (
    kind: string,
    x: number,
    width: number,
    base: number,
    height: number,
  ) =>
    height <= 0
      ? ""
      : `<rect class="${kind}" x="${x.toFixed(1)}" y="${
        (base - Math.max(height, 1.5)).toFixed(1)
      }" width="${width.toFixed(1)}" height="${
        Math.max(height, 1.5).toFixed(1)
      }"/>`;
  const columns = hours.map((one) => {
    const x = (one.hour - start) / HOUR_MS * step;
    const tall = (count: number) => (HIGH - 6) * count / most;
    const broken = one.broken.least;
    const met = ofClients(refusals.get(one.hour) ?? NONE);
    const least = (ours: boolean) =>
      highest(met.filter(({ group }) => (group === "ours") === ours))?.least ??
        0;
    const [ours, others] = [least(true), least(false)];
    const share = one.busiestShare;
    const text = [
      `${utc(one.hour)} UTC`,
      `clients: ${leastOf(one)}`,
      `refused by a fault of ours: at least ${groupDigits(ours)}`,
      `refused by a limit, as a space moved, or not known why: at least ${groupDigits(others)}`,
      `with a stream that broke: at least ${groupDigits(broken)}`,
      share === undefined
        ? "nothing was sent"
        : `the busiest client received ${percent(share)} of all data`,
    ].join("\n");
    return rect("all", x + 1, step - 2, HIGH, tall(one.clientsLeast)) +
      rect("ours", x + 1, third, HIGH, tall(ours)) +
      rect("refused", x + 1 + third, third, HIGH, tall(others)) +
      rect("broken", x + 1 + 2 * third, third, HIGH, tall(broken)) +
      rect(
        met.length > 0 ? "share also" : "share",
        x + 1,
        step - 2,
        HIGH + GAP + LOW,
        LOW * (share ?? 0),
      ) +
      `<rect class="over" x="${x.toFixed(1)}" y="0" width="${
        step.toFixed(1)
      }" height="${HIGH + GAP + LOW}"><title>${text}</title></rect>`;
  });
  const half = HIGH + GAP + LOW * (1 - USAGE_HEAVY_PART);
  const legend = [
    ["all", "clients"],
    ["ours", "refused by a fault of ours"],
    ["refused", "refused by a limit, as a space moved, or not known why"],
    ["broken", "had a stream that broke, or left without closing"],
    ["share", "the busiest client's part of all data sent"],
  ].map(([kind, text]) => `<span><i class="${kind}"></i>${text}</span>`);
  return `<section><h2>effect on clients, hour by hour</h2>
    <p class="said">${together(hours, refusals)}${escapeHtml(spread(read, now))}</p>
    <figure><div class="scale"><span>clients in each hour, at least · highest ${
    groupDigits(most)
  }</span></div><div class="plot"><span>the busiest client's part of all data sent, at least</span><svg viewBox="0 0 ${WIDTH} ${
    HIGH + GAP + LOW
  }" preserveAspectRatio="none" role="img" aria-label="clients, those in trouble, and the busiest client's part of all data, in each hour"><line x1="0" x2="${WIDTH}" y1="${HIGH}" y2="${HIGH}"/><line class="half" x1="0" x2="${WIDTH}" y1="${half}" y2="${half}"/>${
    columns.join("")
  }</svg></div><div class="axis"><span>${utc(start)}</span><span>dashed line: one client receives ${
    Math.round(100 * USAGE_HEAVY_PART)
  }% of all data</span><span>${utc(end)} UTC</span></div><div class="legend">${
    legend.join("")
  }</div></figure>
    <p class="note">A client is a key. A person can have several, and a client of two routers counts at each, so each number is the highest of one router: at least so many. A gap is an hour that no router reported, as when nobody used it. The reports do not say whether the busiest client is among those in trouble.</p></section>`;
}

/** One line on one kind of refusal, which links to what it means. */
function kindRow(
  kind: RefusalKind,
  read: UsageRead,
  hours: readonly Refusals[],
  now: number,
): string {
  const routers = routersOf(read);
  const last = lastRefusals(routers, now);
  const { acts, count, group, status } = kindLast(kind, last, routers);
  const counts = hours.map(({ met }) =>
    highest(met.filter((one) => one.kind === kind))?.least ?? 0
  );
  return `<tr><td class="part">${
    dot(status)
  }<a href="${USAGE_DETAILS_PATH}#${kind.id}">${
    escapeHtml(kind.name)
  }</a></td><td>${
    !acts
      ? "would have been refused"
      : group
      ? GROUP_NAMES[group]
      : groupName(kind)
  }</td><td>${
    count === 0 ? "none" : `at least ${refusedText(kind, count)}`
  }</td><td class="trend">${
    sparkline(counts, SHARE_COLOR, undefined, true)
  }</td><td>${trend(counts)}</td></tr>`;
}

/** Every kind of refusal that occurred, and the names of the others. */
function refusals(read: UsageRead, now: number): string {
  const routers = routersOf(read);
  const kinds = kindsOf(routers);
  const hours = refusalHours(routers);
  if (hours.length === 0) return "";
  const occurred = new Set(
    hours.flatMap(({ met }) => met.map(({ kind }) => kind)),
  );
  const seen = kinds.filter((kind) => occurred.has(kind));
  const others = kinds.filter((kind) => !occurred.has(kind))
    .map(({ name }) => name.toLowerCase());
  const table = seen.length === 0
    ? ""
    : `<div class="wide"><table class="kinds"><thead><tr><th>kind</th><th>what it says</th><th>last hour reported, and since</th><th colspan="2">the last ${ROUTER_USAGE_HOURS} hours</th></tr></thead><tbody>${
      seen.map((kind) => kindRow(kind, read, hours, now)).join("")
    }</tbody></table></div>`;
  const none = others.length === 0
    ? ""
    : `<p class="note">Not in ${ROUTER_USAGE_HOURS} hours: ${
      escapeHtml(others.join("; "))
    }.</p>`;
  return `<section><h2>refusals by kind</h2><p class="said">Limits refuse requests in normal use, so a refusal is no fault by itself.</p>${table}${none}</section>`;
}

const END_NAMES: Record<End, string> = {
  came_through: "came through later",
  refused_for_good: "refused for good",
  end_unknown: "the client left first",
  not_followed: "end not seen",
};

/** One bar of what became of the requests that one reason met. */
function endsBar({ ends }: ReasonSum): string {
  const all = ENDS.reduce((sum, end) => sum + ends[end], 0);
  if (all === 0) return "no end yet";
  const said = ENDS.filter((end) => ends[end] > 0)
    .map((end) => `${groupDigits(ends[end])} ${END_NAMES[end]}`).join(", ");
  return `<i class="ends" role="img" aria-label="${said}" title="${said}">${
    ENDS.map((end) =>
      ends[end] === 0
        ? ""
        : `<b class="${end}" style="flex:${ends[end]}"></b>`
    ).join("")
  }</i>`;
}

function reasonRow(sum: ReasonSum): string {
  const { reason, scope, clients } = sum;
  const [one, several] = scope === "address"
    ? ["address", "addresses"]
    : ["client", "clients"];
  return `<tr><td>${escapeHtml(reasonText(reason))}</td><td>${
    saidBy(sum)
  }</td><td class="number">${groupDigits(sum.lately)}</td><td class="number">${
    groupDigits(sum.requests)
  }</td><td>${endsBar(sum)}</td><td class="number">${
    sum.longestMs === undefined ? "—" : waitText(sum.longestMs)
  }</td><td class="number">${plural(clients, one, several)}</td></tr>`;
}

/** Why requests were refused, and what became of them. */
function reasons(read: UsageRead): string {
  const routers = routersOf(read);
  if (routers.length === 0) return "";
  const title = "<h2>refusals by reason, and what became of the requests</h2>";
  const saying = withReasons(routers);
  if (saying === 0) {
    return `<section id="reasons">${title}<p class="empty">No reports yet. The routers that run do not say the reasons.</p></section>`;
  }
  const sums = reasonSums(routers);
  const refusing = sums.filter(({ outcome }) =>
    outcome === "refused" || outcome === "would-refuse"
  );
  const aside = sums.filter((sum) => !refusing.includes(sum)).map((sum) =>
    `${reasonText(sum.reason)}, for ${plural(sum.requests, "request")}`
  );
  const table = refusing.length === 0
    ? `<p class="empty">No request was refused in ${ROUTER_USAGE_HOURS} hours.</p>`
    : `<div class="wide"><table class="reasons"><thead><tr><th>because</th><th>what it says</th><th class="number">requests, last hour</th><th class="number">requests, ${ROUTER_USAGE_HOURS} hours</th><th>what became of them</th><th class="number">longest until it came through</th><th class="number">most in ten minutes</th></tr></thead><tbody>${
      refusing.map(reasonRow).join("")
    }</tbody></table></div><div class="legend">${
      ENDS.map((end) => `<span><i class="${end}"></i>${END_NAMES[end]}</span>`)
        .join("")
    }</div>`;
  const notes = [
    "A bar counts requests, not people. A request that two reasons refused is in both lines, so the lines do not add up.",
    ...(aside.length === 0
      ? []
      : [`Not refused, and not in the table: ${aside.join("; ")}.`]),
    ...(saying < routers.length
      ? [`${saying} of ${plural(routers.length, "router")} say the reasons.`]
      : []),
  ];
  return `<section id="reasons">${title}${table}<p class="note">${
    escapeHtml(notes.join(" "))
  }</p></section>`;
}

/** Percentiles say nothing of a few answers, so those have only the longest. */
function waitsRow(name: string, waits: Waits | undefined, trend = ""): string {
  const cells = (texts: string[]) =>
    texts.map((text) => `<td class="number">${text}</td>`).join("");
  if (!waits) {
    return `<tr><td>${name}</td><td colspan="7">nobody else asked</td></tr>`;
  }
  const { answered, timed, p50, p95, p99, longest, unanswered, waited } = waits;
  const from = (least: number, ms: number) =>
    timed >= least ? waitText(ms) : "—";
  return `<tr><td>${name}</td>${
    cells([
      groupDigits(answered),
      from(USAGE_FEW_ANSWERS, p50),
      from(USAGE_FEW_ANSWERS, p95),
      from(USAGE_COMPARE_ANSWERS, p99),
      answered > 0 ? waitText(longest) : "—",
      `${waited.clients} of ${waited.of}${
        unanswered > 0
          ? `, and ${plural(unanswered, "request")} without an answer`
          : ""
      }`,
    ])
  }<td class="trend">${trend}</td></tr>`;
}

/** How long clients waited, all of them and without the busiest. */
function responses(read: UsageRead, now: number): string {
  const routers = routersOf(read);
  if (routers.length === 0) return "";
  const title = "<h2>response times</h2>";
  const last = lastTimes(routers);
  if (!last) {
    return `<section id="times">${title}<p class="empty">No reports yet. The routers that run do not measure them.</p></section>`;
  }
  const { start, end } = last;
  const first = now - ROUTER_USAGE_HOURS * HOUR_MS;
  const hours = Array.from(
    { length: ROUTER_USAGE_HOURS },
    (_, index) => end - (ROUTER_USAGE_HOURS - index) * HOUR_MS,
  ).filter((from) => from >= first);
  let overMs = 0;
  const rows = REQUESTS.flatMap((request) => {
    const all = waitsIn(routers, request, "all", start);
    if (!all) return [];
    overMs = all.waited.overMs;
    const trend = (who: "all" | "others") =>
      sparkline(
        hours.flatMap((from) => {
          const waits = waitsIn(routers, request, who, from, from + HOUR_MS);
          return waits && waits.timed >= USAGE_FEW_ANSWERS
            ? [waits.p95]
            : [];
        }),
        SHARE_COLOR,
        undefined,
        true,
      );
    const name = SEVERAL[request];
    return [
      waitsRow(`${name}, everybody`, all, trend("all")),
      waitsRow(
        `${name}, without the busiest clients`,
        waitsIn(routers, request, "others", start),
        trend("others"),
      ),
    ];
  });
  const busiest = busiestIn(routers, start);
  const timing = routers.filter(({ minutes }) => minutes.times.length > 0);
  const partial = timing.length < routers.length
    ? ` ${timing.length} of ${plural(routers.length, "router")} measure them.`
    : "";
  return `<section id="times">${title}<p class="said">From ${
    datedHour(start, now)
  }. In ten minutes, one client made up to ${busiest.requests}% of a router's requests and carried up to ${busiest.bytes}% of its data.</p>
    <div class="wide"><table class="waits"><thead><tr><th></th><th class="number">answers</th><th class="number">half within</th><th class="number">95 of 100 within</th><th class="number">99 of 100 within</th><th class="number">longest</th><th class="number">clients that waited over ${
    waitText(overMs)
  }</th><th>95 of 100, ${ROUTER_USAGE_HOURS} hours</th></tr></thead><tbody>${
    rows.join("")
  }</tbody></table></div>
    <p class="note">The time is measured at the router, from the whole request to its answer. An answer to try again does not end it. Each percentile is the end of a range, so it can be up to a quarter too high. The clients that waited are those of the ten minutes with the most of them, because the same client can wait again.${partial}</p></section>`;
}

/** Whether the others waited longer than usual for their saves or reads. */
function othersSlower(
  read: UsageRead,
  heavy: boolean,
  now: number,
): [Status, string][] {
  const routers = routersOf(read);
  const last = lastTimes(routers);
  if (!last) {
    return [["unknown", "Whether others became slower: no reports yet."]];
  }
  const rows = REQUESTS.flatMap((request): [Status, string][] => {
    const waits = waitsIn(routers, request, "others", last.start);
    const usual = waitsIn(routers, request, "others", 0, last.start);
    if (!waits || waits.timed < USAGE_FEW_ANSWERS) return [];
    const took = `95 of 100 ${SEVERAL[request]} of the other clients took ${
      waitText(waits.p95)
    } or less, ${datedHour(last.start, now)}`;
    if (!usual || Math.min(waits.timed, usual.timed) < USAGE_COMPARE_ANSWERS) {
      return [[
        "unknown",
        `${took}. There are too few answers to say whether that is usual.`,
      ]];
    }
    const slower = waits.p95 >= USAGE_SLOWER * usual.p95;
    return [[
      slower ? "warn" : "good",
      `${took}. Before, it was ${waitText(usual.p95)}.${
        slower && heavy
          ? " That does not show that the busiest client is the cause."
          : ""
      }`,
    ]];
  });
  return rows.length > 0
    ? rows
    : [["unknown", "Whether others became slower: too few others asked."]];
}

/** What loads the system without being stopped by a limit. */
function heavyUse(read: UsageRead, now: number): string {
  const last = lastReported(read, now);
  if (!last || !read.routers) return "";
  const share = last.busiestShare;
  const near = lastOfEach(usageFindings({ routers: read.routers }, now))
    .filter(({ topic, kind }) =>
      (topic === "limit" || topic === "connections") &&
      (kind === "past" || kind === "near")
    );
  const rows: [Status, string][] = [
    [
      isHeavy(last) ? "warn" : "good",
      share === undefined
        ? "No data was sent in the last hour reported."
        : `The busiest client received ${
          busiestPart(share)
        } in the last hour reported.`,
    ],
    ...near.map(({ what, router }): [Status, string] => [
      "warn",
      `${what[0].toUpperCase()}${
        what.slice(1)
      } at ${router}. This limit only reports.`,
    ]),
    ...(near.length === 0
      ? [["good", "No client was near a limit in the last two hours."] as [
        Status,
        string,
      ]]
      : []),
    ...othersSlower(read, isHeavy(last), now),
  ];
  return `<section><h2>heavy use that nothing stops</h2><ul>${
    rows.map(([status, text]) =>
      `<li>${dot(status)}<span>${escapeHtml(text)}</span></li>`
    ).join("")
  }</ul></section>`;
}

/** How many clients the routers of one deployment block, and until when. */
function blocksHeld(held: readonly Held[]): [Status, string] {
  if (held.length === 0) return ["unknown", "No router says."];
  const said = new Set(held.map(({ blocks }) => JSON.stringify(blocks ?? null)));
  if (said.size > 1) {
    return ["warn", "The routers do not hold the same blocks. See the details."];
  }
  const { blocks } = held[0];
  if (!blocks) return ["unknown", "The routers do not report them yet."];
  if (blocks.held === 0) return ["good", "None in force."];
  const [first] = blocks.ends;
  return [
    "good",
    `${plural(blocks.held, "client is", "clients are")} blocked.${
      first === undefined ? "" : ` The first block ends ${utc(first)} UTC.`
    }`,
  ];
}

/** How each part of the system stands, and what the page cannot see. */
function parts(read: UsageRead, now: number): string {
  const { routers, routersFailure, ai, aiFailure } = read;
  const last = lastReported(read, now);
  const written = routers && lastWritten(routers);
  const rows: [string, Status, string][] = [];
  const reported = new Map(
    routersOf(read).map(({ name, hours }) => [name, hours.at(-1)?.written]),
  );
  for (const { deployment, held } of routers
    ? settingsHeld(routers.history, now)
    : []) {
    const name = deployment.replace("memory-router-", "");
    rows.push([
      `Routers of ${name}`,
      held.length > 0 ? "good" : "unknown",
      held.length > 0
        ? `${plural(held.length, "router")} known to run. ${
          held.map(({ router }) => {
            const at = reported.get(router);
            return `${router.slice(deployment.length + 1)} ${
              at === undefined
                ? `has sent no hourly report in ${ROUTER_USAGE_HOURS} hours`
                : `last reported ${compactSpan(now - at)} ago`
            }`;
          }).join(", ")
        }.`
        : "No router is known to run.",
    ]);
    const [status, text] = blocksHeld(held);
    rows.push([`Blocks in ${name}`, status, text]);
  }
  const hosts = last?.refusedByHost.least ?? 0;
  const broken = last?.broken.least ?? 0;
  rows.push([
    "Before sign-in",
    "unknown",
    withReasons(routersOf(read)) > 0
      ? "Connections that a router turns away are among the refusals by reason. A router that cannot start is not seen from here."
      : "Not seen from here: connections that a router closes before sign-in because too many are open, and a router that cannot start.",
  ]);
  rows.push([
    "Space hosts",
    "unknown",
    `Not seen from here, only what clients met. In the last hour reported, ${
      hosts + broken === 0
        ? "no host refused a stream and none broke."
        : [
          ...hosts > 0 ? [`a host refused a stream of at least ${plural(hosts, "client")}`] : [],
          ...broken > 0 ? [`a stream broke for at least ${plural(broken, "client")}`] : [],
        ].join(", and ") + "."
    }`,
  ]);
  rows.push([
    "AI gateway",
    "unknown",
    "Not seen from here. Only its token counter reports.",
  ]);
  const today = ai && aiToday(ai, now);
  const lost = ai?.days.at(-1)?.lostLines ?? 0;
  rows.push([
    "AI token counter",
    !ai || aiFailure || !today?.written ? "unknown" : lost > 0 ? "warn" : "good",
    aiFailure
      ? `Cannot be read: ${aiFailure.reason}.`
      : !ai
      ? "Its lines do not reach this dashboard yet."
      : !today?.written
      ? "No line yet today. It writes with the first AI call in each ten minutes, so nobody has called AI since 00:00 UTC, or it does not count."
      : `Last line ${compactSpan(now - today.written)} ago${
        today.restarted
          ? `. It started again at ${utc(today.restarted)} UTC`
          : ""
      }${lost > 0 ? `. It lost ${plural(lost, "line")}` : ""}.`,
  ]);
  const damaged = routers?.damaged.length ?? 0;
  const silent = routers?.silent.length ?? 0;
  rows.push([
    "Router reports",
    routersFailure || written === undefined
      ? "unknown"
      : damaged + silent > 0
      ? "warn"
      : "good",
    routersFailure
      ? `Cannot be read since ${utc(routersFailure.since)} UTC: ${routersFailure.reason}.`
      : written === undefined
      ? `None in ${ROUTER_USAGE_HOURS} hours.`
      : `Last one ${compactSpan(now - written)} ago. ${
        damaged === 0
          ? "None arrived damaged"
          : `${plural(damaged, "line")} arrived damaged`
      } in ${ROUTER_USAGE_HOURS} hours.`,
  ]);
  return `<section><h2>state of the system</h2><table>${
    rows.map(([name, status, text]) =>
      `<tr><td class="part">${dot(status)}${escapeHtml(name)}</td><td>${
        escapeHtml(text)
      }</td></tr>`
    ).join("")
  }</table></section>`;
}

function lately({ routers, ai }: UsageRead): string {
  const events = usageEvents(routers?.history, ai)
    .filter(({ level }) => level !== "routine").slice(0, LATELY);
  const rows = events.map(({ at, level, text, where }) =>
    `<tr><td class="when">${utc(at)}</td><td class="part">${
      dot(LEVELS[level].status)
    }${LEVELS[level].name}</td><td>${escapeHtml(text)}</td><td>${
      escapeHtml(where ?? "")
    }</td></tr>`
  );
  const table = rows.length === 0
    ? `<p class="empty">Nothing important happened.</p>`
    : `<table>${rows.join("")}</table>`;
  return `<section id="history"><h2>lately</h2>${table}<p class="more"><a href="${USAGE_DETAILS_PATH}#history">the whole history</a></p></section>`;
}

const DETAILS = `<section><h2>details</h2><nav>${
  [
    [`${USAGE_DETAILS_PATH}#limits`, "All limits and blocks in force"],
    [`${USAGE_DETAILS_PATH}#kinds`, "What each kind of refusal means"],
    [`${USAGE_DETAILS_PATH}#ai`, "AI use by service and day"],
    [`${USAGE_DETAILS_PATH}#history`, "History, with filters"],
    [ROUTER_USAGE_PATH, "Hourly charts of each router"],
  ].map(([href, text]) => `<a href="${href}">${text}</a>`).join("")
}</nav></section>`;

const STYLES = `
  ${statusDotRules(11)}
  section+section,.figures+section{margin-top:30px}
  .verdict{border-left:5px solid var(--status-unknown);background:var(--surface);border-radius:8px;padding:16px 20px}
  .verdict.green{border-color:var(--status-good)}.verdict.amber{border-color:var(--status-warn)}.verdict.red{border-color:var(--status-bad)}
  h1{font-size:26px;line-height:1.25;font-weight:650;margin:0;display:flex;align-items:baseline;gap:12px}
  .verdict p{margin:6px 0 0 23px;font-size:13px;color:var(--text-muted)}
  .figures{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:12px;margin-top:12px}
  .figure{background:var(--surface);border:1px solid var(--border);border-radius:8px;padding:12px 16px}
  .figure small,.figure span{display:block;font-size:12px;color:var(--text-muted)}
  .figure b{display:block;font-size:30px;font-weight:600;margin:2px 0;font-variant-numeric:tabular-nums}
  article{background:var(--surface);border:1px solid var(--border);border-left:4px solid var(--status-warn);border-radius:8px;padding:14px 18px}
  article.red{border-left-color:var(--status-bad)}article.gray{border-left-color:var(--status-unknown)}
  article+article{margin-top:10px}
  h3{font-size:16px;font-weight:600;margin:0 0 8px;display:flex;align-items:baseline;gap:9px}
  dl{display:grid;grid-template-columns:112px 1fr;gap:5px 14px;margin:0;font-size:13px;line-height:1.45}
  dt{color:var(--text-muted)}dd{margin:0;min-width:0}
  code{display:block;margin-top:7px;padding:7px 10px;background:var(--page);border:1px solid var(--border);border-radius:6px;font-size:12px;overflow-wrap:anywhere}
  dd small{display:block;margin-top:8px;color:var(--text-muted)}dd small+code{margin-top:3px}
  dd a,nav a,.more a{color:var(--accent);text-decoration:none}
  .said{font-size:14px;margin:0 0 10px;line-height:1.45}
  figure{margin:0;background:var(--surface);border:1px solid var(--border);border-radius:8px;padding:12px 14px}
  .plot{position:relative}.plot span{position:absolute;top:102px;font-size:11px;color:var(--text-faint)}
  figure svg{display:block;width:100%;height:190px;border-bottom:1px solid var(--border-strong)}
  line{stroke:var(--border-strong);vector-effect:non-scaling-stroke}line.half{stroke-dasharray:4 4}
  .scale,.axis{display:flex;justify-content:space-between;font-size:11px;color:var(--text-faint);margin:4px 0}
  .all{fill:var(--border-strong);background:var(--border-strong)}
  .ours{fill:var(--status-bad);background:var(--status-bad)}
  .refused{fill:${OTHER_COLOR};background:${OTHER_COLOR}}
  .broken{fill:var(--status-warn);background:var(--status-warn)}
  .share{fill:${SHARE_COLOR};background:${SHARE_COLOR};opacity:.55}.also{opacity:1}
  .over{fill:transparent}.over:hover{fill:var(--divider);fill-opacity:.5}
  .legend{display:flex;gap:16px;flex-wrap:wrap;font-size:12px;color:var(--text-muted);margin-top:8px}
  .legend i{display:inline-block;width:9px;height:9px;border-radius:2px;margin-right:6px}
  p.note{margin:8px 0 0}
  table{border-collapse:collapse;width:100%;font-size:13px}
  td{padding:7px 16px 7px 0;border-bottom:1px solid var(--divider);vertical-align:baseline}
  .part,.when{white-space:nowrap}.part .dot{margin-right:8px}
  .when{color:var(--text-muted);font-variant-numeric:tabular-nums}
  .wide{overflow-x:auto}
  th{font-size:11px;font-weight:600;color:var(--text-faint);text-align:left;padding:0 16px 6px 0}
  .kinds a{color:var(--accent);text-decoration:none}
  .trend{width:170px}.trend svg{display:block;width:150px;height:20px}
  ul{list-style:none;margin:0;padding:0;font-size:14px}li{display:flex;align-items:baseline;gap:9px;padding:4px 0}
  .more{font-size:13px;margin:8px 0 0}
  .number{text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums}th.number{white-space:normal;min-width:70px}
  .ends{display:flex;width:150px;height:10px;border-radius:3px;overflow:hidden;gap:1px}
  .came_through{background:var(--status-good)}.refused_for_good{background:${OTHER_COLOR}}
  .end_unknown{background:var(--status-warn)}.not_followed{background:var(--border-strong)}
  nav{display:flex;flex-wrap:wrap;gap:10px}
  nav a{font-size:13px;border:1px solid var(--border);border-radius:8px;padding:8px 14px;background:var(--surface)}
  @media(max-width:600px){dl{grid-template-columns:1fr}dd{margin-bottom:6px}h1{font-size:21px}}`;

/** The page for what was `read`, as it stands at `now`. */
export function usagePage(read: UsageRead, now: number): LivePageContent {
  const found = problems(read, now);
  const last = lastReported(read, now);
  return {
    title: "Usage and limits",
    styles: STYLES,
    head: last ? `last hour reported: ${hourText(last.hour)}` : "",
    status: usageStatus(read, now, found),
    body: top(read, found, now) + attention(found) + refusals(read, now) +
      reasons(read) + responses(read, now) + heavyUse(read, now) + effect(read, now) +
      parts(read, now) + lately(read) + DETAILS,
  };
}
