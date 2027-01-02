/**
 * Works out what the usage page says first: what is wrong for how many clients,
 * its probable cause and what to do about it, which limit is about to be
 * passed, and how each part of the system stands.
 *
 * The routers count keys, and call each a client. A person can have several,
 * and a client of two routers counts at each. No report names one.
 */

import { maxOf, minOf } from "@commonfabric/collections/math";

import {
  type AiTotal,
  aiToday,
  type AiUsage,
  ALERT_TEST,
  DAY_MS,
  serviceName,
} from "./ai-usage.ts";
import {
  ROUTER_USAGE_HOURS,
  USAGE_BROKEN_PART,
  USAGE_HEAVY_PART,
  USAGE_MANY_CLIENTS,
  USAGE_PERCENT_CLIENTS,
  USAGE_PROJECT_HOURS,
} from "./config.ts";
import {
  type Count,
  COUNTS_MS,
  type Finding,
  type FindingKind,
  findingStatus,
  HOUR_MS,
  lastHour,
  lastReports,
  lastWritten,
  limitsNow,
  resourceName,
  type Topic,
  type Totals,
  totals,
  usageKey,
} from "./router-usage.ts";
import {
  groupDigits,
  STATUS_RANK,
  worstStatus,
} from "./tile-render-values.ts";
import { type RefusalLine, TEN_MINUTES_MS } from "./router-minutes.ts";
import type { Status } from "./types.ts";
import { clock, dayOf, utc, WHICH_SERVICE } from "./usage-events.ts";
import { routersOf, usageFindings, type UsageRead } from "./usage-findings.ts";
import {
  reasonText,
  unitsOf,
} from "./usage-reasons.ts";
import {
  didText,
  type Group,
  GROUPS,
  highest,
  lastRefusals,
  type Met,
  ofClients,
  REFUSAL_KINDS,
  type RefusalKind,
  refusalHours,
  type Refusals,
  refusedText,
  runsOf,
  worstOf,
} from "./usage-refusals.ts";

/** The counter says its totals with the first call in each ten minutes. */
const COUNTER_MS = 10 * 60_000;

const README = "https://github.com/commonfabric/infra/blob/main/";
const ROUTER_README = `${README}memory-router/README.md`;

export interface Problem {
  status: Status;

  /** One plain sentence. */
  title: string;

  /** The same in a word or two, for the tile. */
  short: string;

  /** How many clients or addresses it affects, where the reports say it. */
  clients?: number;

  /** Whether the page's first sentence tells it. */
  told?: boolean;

  /** When the time began that it is about, if it is about one. */
  from?: number;

  /** The first of the hours in a row that had it, if they are several. */
  since?: number;

  /** Whether that time is over, and the routers have reported a later hour. */
  earlier?: boolean;

  /** Whether it needs somebody before the hour is reported. */
  urgent?: boolean;

  /** Who is affected and since when, the probable cause, and what to do. */
  who: string;
  cause: string;
  todo: string;

  /** Commands that show more, and where to run them. */
  commands?: string[];
  link: { href: string; text: string };
}

export const plural = (count: number, one: string, several = `${one}s`) =>
  `${groupDigits(count)} ${count === 1 ? one : several}`;

/**
 * `count` clients of `hour`, as "at least 7 clients (29% of one router's)". The
 * part is left out when the router has too few clients for one, or has not reported
 * how many.
 */
export const atLeast = (
  { least, of, partly }: Count,
  hour: Pick<Totals, "clients" | "clientsLeast">,
): string =>
  `at least ${plural(least, "client")}${
    partly || of < USAGE_PERCENT_CLIENTS
      ? ""
      : ` (${Math.floor(100 * least / of)}%${
        hour.clients > hour.clientsLeast ? " of one router's" : ""
      })`
  }`;

const capital = (text: string) => text[0].toUpperCase() + text.slice(1);

export const hourText = (hour: number): string =>
  `${clock(hour)} to ${clock(hour + HOUR_MS)} UTC`;

/** The same, with its day unless that is today. */
export const datedHour = (hour: number, now: number): string =>
  `${dayOf(hour) === dayOf(now) ? "" : `${dayOf(hour)}, `}${hourText(hour)}`;

/** The last hour that the routers of `read` reported, all taken together. */
export const lastReported = (read: UsageRead, now: number) =>
  lastHour(routersOf(read), now);

/** When a router of `read` last wrote an hourly report. */
const reportWritten = ({ routers }: UsageRead): number | undefined =>
  routers && lastWritten(routers);

/** Whether no router has written an hourly report in the last two hours. */
export const isOld = (read: UsageRead, now: number): boolean =>
  now - (reportWritten(read) ?? 0) > COUNTS_MS;

/** Every hour that the routers of `read` reported, oldest first. */
export const reportedHours = (read: UsageRead): Totals[] =>
  totals(routersOf(read));

/** The card for streams that broke for many clients in one hour. */
const BROKEN = {
  resource: "broken-streams",
  scope: "principal",
  did: "had a stream to a host that broke",
  meaning:
    "A host failed or started again. A client that leaves without closing its connection counts too, so some of these may be no fault.",
  todo:
    "See whether a host started again in this hour. If none did, look at the network between the routers and the hosts. The journal shows only the requests that waited for the stream, so it can show nothing.",
  units: ["memory-router-directory"],
  grep: "stream-lost|link-lost",
  link: { href: `${ROUTER_README}#usage-counts`, text: "what is counted" },
} as const;

/**
 * The commands that open a shell on the host of `router`, and that read there
 * what `units` logged from then until then.
 */
const journal = (
  project: string | undefined,
  router: string,
  units: readonly string[],
  text: string,
  from: number,
  until: number,
): string[] => {
  const of = `--project ${project ?? "PROJECT"}`;
  return [
    `gcloud compute ssh ${router} ${of} --tunnel-through-iap --zone "$(gcloud compute instances list ${of} --filter name=${router} --format 'value(zone.basename())')"`,
    `sudo journalctl ${
      units.map((unit) => `-u ${unit}`).join(" ")
    } --since @${from / 1000} --until @${
      until / 1000
    } | grep -E '${text}'`,
  ];
};

/** Whether one of several clients had most of the traffic in an hour. */
export const isHeavy = ({ busiestShare, clientsLeast }: Totals): boolean =>
  clientsLeast >= USAGE_MANY_CLIENTS && (busiestShare ?? 0) >= USAGE_HEAVY_PART;

/** What the busiest client received, of which the reports know the least. */
export const busiestPart = (share: number): string =>
  share >= 1
    ? "all data"
    : share > 0 && share < 0.01
    ? "under 1% of all data"
    : `${Math.floor(100 * share)}% or more of all data`;

/** Says so when `isHeavy()` holds in an hour of trouble. */
const besides = (hour: Totals): string =>
  isHeavy(hour)
    ? ` In the same hour, one client received ${
      busiestPart(hour.busiestShare ?? 0)
    }. The hours agree. That does not show that it is the cause.`
    : "";

/** What to say of a kind of refusal that needs a card. */
const REFUSED_BY: Record<Group, string> = {
  ours: "This is a fault of ours, not of the clients.",
  moved: "When a space moves as planned, this ends by itself.",
  unknown: "It can be a fault of ours, or a limit that did its work.",
  limit:
    "A limit that turns many away at once is probably wrong. The clients are not.",
};

/** Who met it and when, what to do, and the commands that show more. */
function placed(
  kind: Pick<RefusalKind, "todo" | "atFirst" | "units" | "grep" | "link">,
  { router, record, since, before, group, reasons = [] }:
    & Pick<Met, "router" | "record" | "since" | "before">
    & Partial<Pick<Met, "group" | "reasons">>,
  project?: string,
): Pick<Problem, "who" | "todo" | "commands" | "link" | "from" | "since"> {
  const { hour, until } = record;
  const hours = (hour - since) / HOUR_MS + 1;
  const times = reasons.map(({ from }) => from);
  const from = times.length > 0 ? minOf(times) : hour;
  const end = times.length > 0 ? maxOf(times) + TEN_MINUTES_MS : hour + HOUR_MS;
  const last = `${hours > 1 ? "one" : "hour"} from ${
    until === undefined
      ? hourText(hour)
      : `${clock(hour)} UTC, which is counted until ${clock(until)} UTC`
  }`;
  return {
    who: (hours > 1
      ? `In every hour since ${utc(since)} UTC, up to the ${last}.`
      : `In the ${last}${
        before
          ? ", and not in the hour before."
          : ". The hour before was not reported."
      }`) +
      (times.length > 0
        ? ` In that hour, from ${clock(from)} to ${clock(end)} UTC.`
        : ""),
    todo: group === "moved" && kind.atFirst ||
      (hours > 1 ? `It has gone on for ${hours} hours. ` : "") + kind.todo,
    commands: journal(project, router, kind.units, kind.grep, from, end),
    link: kind.link,
    from,
    since: hours > 1 ? since : undefined,
  };
}

/** How many reasons a card names. */
const REASONS_NAMED = 3;

/** The reasons of `lines`, the one that the most requests met first. */
function byRequests(lines: readonly RefusalLine[]) {
  const sums = new Map<string, { requests: number; came: number }>();
  for (const { reason, requests, ends } of lines) {
    const { requests: sum, came } = sums.get(reason) ?? { requests: 0, came: 0 };
    sums.set(reason, {
      requests: sum + requests,
      came: came + ends.came_through,
    });
  }
  return [...sums].sort(([, a], [, b]) => b.requests - a.requests);
}

const others = (count: number) =>
  count > 0 ? `and ${plural(count, "other reason")}` : "";

/** The reasons of `lines` with the most requests, each with its number. */
function reasonsText(lines: readonly RefusalLine[]): string {
  const most = byRequests(lines);
  if (most.length === 0) return "";
  const named = most.slice(0, REASONS_NAMED).map(([reason, one]) =>
    `${reasonText(reason)} (${plural(one.requests, "request")}${
      one.came > 0 ? `, ${groupDigits(one.came)} came through later` : ""
    })`
  );
  return ` In that hour: ${
    [...named, others(most.length - named.length)].filter(Boolean).join("; ")
  }.`;
}

/** The kind of `met`, with the journal lines of the reasons that were met. */
function lookedInto({ kind, reasons, urgent }: Met): RefusalKind {
  const words = [...new Set(reasons.map(({ reason }) => reason))].sort();
  if (words.length === 0 || kind.id === "no-answer") return kind;
  return {
    ...kind,
    units: [...new Set(words.flatMap(unitsOf))].sort(),
    grep: words.join("|"),
    ...(urgent
      ? {
        meaning: "A space that moves does not cause it.",
        todo:
          "See on this router's host what failed, and whether it goes on. If the router or a host is full, move spaces to others, or raise the limit.",
      }
      : {}),
  };
}

/** "at least 5 addresses had …", and whether anybody was served besides. */
const signInText = ({ kind, count }: Met, served: number): string =>
  `${served === 0 ? "no client was served, and " : ""}at least ${
    refusedText(kind, count.least)
  } ${kind.did}`;

/** What addresses met, which the first sentence tells when no client met any. */
const ofAddresses = ({ met }: Refusals): Met | undefined =>
  worstOf(met.filter(({ kind, status }) =>
    kind.scope === "address" && status !== "good"
  ));

/** What one card says of `met`, which are of one kind, urgent or not. */
function refusedTitle(worst: Met, count: Count, refusals: Refusals): string {
  const { kind, reasons, urgent } = worst;
  if (urgent && kind.didAtOnce) {
    const [[first], ...more] = byRequests(reasons);
    return `at least ${
      refusedText(kind, count.least)
    } ${kind.didAtOnce}: ${reasonText(first)} ${others(more.length)}`.trimEnd();
  }
  return kind.scope === "principal"
    ? `${atLeast(count, refusals)} ${didText(worst)}`
    : signInText({ ...worst, count }, refusals.clientsLeast);
}

/** The card for what is worst of one kind of refusal. */
interface Card {
  worst: Met;
  problem: Problem;
}

/** Whether both are faults of one router in the same ten minutes. */
const sameFault = (a: Met, b: Met): boolean =>
  a.group === "ours" && b.group === "ours" && a.router === b.router &&
  a.reasons.some(({ from }) => b.reasons.some((line) => line.from === from));

/**
 * `cards` as problems, with one for both when clients waited without an answer and
 * had requests refused by the same fault. The refusals say its reason.
 */
function joinedCards(cards: readonly Card[]): Problem[] {
  const isWait = ({ worst }: Card) => worst.kind.id === "no-answer";
  const wait = cards.find(isWait);
  const refusal = wait && cards.find((card) =>
    !isWait(card) && card.worst.kind.scope === "principal" &&
    sameFault(card.worst, wait.worst)
  );
  if (!wait || !refusal) return cards.map(({ problem }) => problem);
  const { least } = wait.worst.count;
  const both: Problem = {
    ...refusal.problem,
    status: worstStatus([refusal.problem.status, wait.problem.status]),
    short: wait.problem.short,
    title: `${refusal.problem.title}, and at least ${groupDigits(least)} ${
      didText(wait.worst)
    }`,
    clients: Math.max(refusal.worst.count.least, least),
    urgent: true,
    told: false,
    from: minOf([refusal, wait].map(({ problem }) => problem.from ?? Infinity)),
  };
  return cards.filter((card) => card !== wait)
    .map((card) => card === refusal ? both : card.problem);
}

/**
 * What went wrong for clients in the last hour reported and since. As with a
 * limit, it counts for two hours after it was written. So does a fault that needs
 * somebody at once, also after a later hour was reported. A limit that turns few
 * away is no problem, and has no card. Neither have a few failed sign-ins.
 */
function clientProblems(read: UsageRead, now: number): Problem[] {
  const last = lastReported(read, now);
  const routers = routersOf(read);
  const refusals = lastRefusals(routers, now);
  if (!refusals) return [];
  const project = read.routers?.project;
  const apart = (of: readonly Met[]) =>
    of.flatMap((one) => one.parts.length > 0 ? one.parts : [one]);
  const met = [
    ...apart(refusals.met).filter(({ urgent }) => !urgent),
    ...refusalHours(routers).flatMap((hour) => apart(hour.met))
      .filter(({ urgent }) => urgent),
  ].filter(({ record }) => now - record.written <= COUNTS_MS);
  const clientsRefused = ofClients(refusals).length > 0;
  const addresses = clientsRefused ? undefined : ofAddresses(refusals);
  const cards = REFUSAL_KINDS.flatMap((kind) =>
    [true, false].map((urgent) =>
      met.filter((one) => one.kind === kind && one.urgent === urgent)
    )
  );
  const refused = joinedCards(cards.flatMap((met): Card[] => {
    const worst = worstOf(met);
    if (!worst || worst.status === "good") return [];
    const { urgent, group, record, reasons } = worst;
    const kind = lookedInto(worst);
    const count = highest(met.filter((one) =>
      one.acts === worst.acts && one.status === worst.status &&
      one.record.hour === record.hour
    )) ?? worst.count;
    const problem: Problem = {
      status: worst.status,
      short: urgent
        ? "our own fault"
        : kind.scope === "principal" || !kind.strangers
        ? "requests refused"
        : "sign-ins fail",
      title: capital(refusedTitle(worst, count, refusals)),
      clients: count.least,
      urgent,
      told: !urgent &&
        (kind.scope === "principal" || worst.kind === addresses?.kind),
      cause: `${kind.meaning} ${REFUSED_BY[group]}${
        kind.id === "no-answer" ? "" : reasonsText(reasons)
      }${
        group === "ours" && kind.coarse && worst.since === record.hour - HOUR_MS
          ? " A planned move from one full hour into the next looks the same."
          : ""
      }${last?.hour === record.hour ? besides(last) : ""}`,
      ...placed(kind, worst, project),
    };
    return [{ worst, problem }];
  }));
  if (
    !last || isOld(read, now) || last.broken.least < USAGE_MANY_CLIENTS ||
    last.broken.least < USAGE_BROKEN_PART * last.broken.of
  ) return refused;
  const { broken } = last;
  const reports = lastReports(routers, now).map(({ report }) => report);
  const [most] = routers.flatMap((router) =>
    runsOf(
      BROKEN.scope,
      ({ report }) =>
        report?.usage.get(usageKey(BROKEN.scope, BROKEN.resource))?.scopes ?? 0,
      router.records,
    ).filter(({ record, count }) =>
      record.report && reports.includes(record.report) &&
      count.least === broken.least
    ).map((run) => ({ router: router.name, ...run }))
  );
  return [...refused, {
    status: "warn",
    short: "streams broke",
    title: `${capital(atLeast(broken, last))} ${BROKEN.did}`,
    clients: broken.least,
    cause: BROKEN.meaning + besides(last),
    ...placed(BROKEN, most, project),
  }];
}

/**
 * At least how many clients one hour turned away, by what it says. A group
 * without any is left out.
 */
export const refusedBy = (
  met: readonly Met[],
): { group: Group; count: Count }[] =>
  GROUPS.flatMap((group) => {
    const count = highest(met.filter((one) => one.group === group));
    return count ? [{ group, count }] : [];
  });

/** When a service passes its daily limit if its use goes on as it has. */
export interface Projection {
  total: AiTotal;
  ceiling: number;

  /** The time that the rate is made of. */
  from: number;
  until: number;

  /** When the limit is reached. It may be after the day has ended. */
  at: number;
}

/** What each service's use so far today leads to, the first to pass first. */
export function projections(ai: AiUsage, now: number): Projection[] {
  const { ends, totals, written, restarted } = aiToday(ai, now);
  if (written === undefined) return [];
  const from = Math.max(ends - DAY_MS, restarted ?? 0);
  // Without a line in ten minutes, there was no call.
  const until = now - written > COUNTER_MS ? now : written;
  if (until - from < USAGE_PROJECT_HOURS * HOUR_MS) return [];
  return totals.flatMap((total) => {
    const { service, tokens, ceiling } = total;
    if (service === ALERT_TEST || !ceiling || tokens === 0) return [];
    if (tokens >= ceiling) return [];
    const at = from + (until - from) * ceiling / tokens;
    return [{ total, ceiling, from, until, at }];
  }).sort((a, b) => a.at - b.at);
}

/** Those of `projections()` that pass the limit before the day ends. */
export const onTrack = (ai: AiUsage, now: number): Projection[] =>
  projections(ai, now).filter(({ at }) => at < aiToday(ai, now).ends);

const AI_LINK = { href: WHICH_SERVICE, text: "which service used the tokens" };
const AI_TODO =
  "Find what the service is doing. If the use is wanted, raise its limit. If it is not, stop the program, or let the gateway refuse its calls.";

function trackProblem(
  { total, ceiling, from, until, at }: Projection,
): Problem {
  const name = serviceName(total.service);
  const time = `at about ${clock(at)} UTC`;
  return {
    status: "warn",
    short: SHORT.near,
    title: total.refusing
      ? `On track to fail: AI calls of ${name} are refused from about ${clock(at)} UTC`
      : `On track to pass a limit: AI use of ${name}, ${time}`,
    who: total.refusing
      ? "Nobody yet. Then everybody who uses this service, until 00:00 UTC."
      : "Nobody is cut off, because this limit only reports.",
    cause: `${groupDigits(total.tokens)} of ${
      groupDigits(ceiling)
    } tokens are used. The time comes from the average rate from ${
      clock(from)
    } to ${clock(until)} UTC, so it moves when the use does.`,
    todo: AI_TODO,
    link: AI_LINK,
  };
}

const REPORTS_LINK = {
  href: `${ROUTER_README}#reading-the-usage-reports`,
  text: "how to read the reports",
};

type Advice = Pick<Problem, "who" | "cause" | "todo" | "link">;

/** What a finding on each topic means, and what to do about it. */
function advice({ topic, kind, refusing, hour }: Finding): Advice {
  const when = hour === undefined
    ? ""
    : `In the hour from ${hourText(hour)}. The report does not name who.`;
  const block = {
    href: `${ROUTER_README}#how-to-block-a-client`,
    text: "how to block a client",
  };
  switch (topic) {
    case "limit":
      return {
        who: when,
        cause:
          "One client that loads much more than others, or a limit that is too low.",
        todo:
          "Find the client in the journal of this router's host. Then talk to the person, raise the limit, or block the client.",
        link: block,
      };
    case "connections":
      return {
        who: when,
        cause:
          "A program that opens connections again and again, or a person with many windows.",
        todo:
          "Find the key in the journal of this router's host. Then talk to the person, or block the client.",
        link: block,
      };
    case "ai":
      return {
        who: kind === "past" && refusing
          ? "Everybody who uses this service, until 00:00 UTC."
          : "Nobody is cut off.",
        cause:
          "The service made more calls, or longer ones, than its limit expects.",
        todo: AI_TODO,
        link: AI_LINK,
      };
    case "settings":
      return {
        who:
          "Nobody is cut off, but new blocks and limits do not reach this router.",
        cause: "A fault in the file, or a file that did not arrive at the host.",
        todo:
          "Correct the file on main, apply it, and check that every router took it.",
        link: {
          href: `${ROUTER_README}#client-settings`,
          text: "the settings file",
        },
      };
    case "reports":
      return {
        who:
          "Nobody is known to be affected, but this page can miss something.",
        cause:
          "Report lines were lost on their way, or nobody used the routers.",
        todo:
          "Read the reports in Cloud Logging, and compare them with the journal of the host.",
        link: REPORTS_LINK,
      };
  }
}

/** What the tile says of each kind of finding. */
const SHORT: Record<FindingKind, string> = {
  past: "past a limit",
  near: "near a limit",
  fault: "needs a look",
  silent: "report missing",
};

/** What the journal of a router's host says more of, by topic. */
const JOURNAL: Partial<Record<Topic, string>> = {
  limit: "memory-router-usage-ceiling",
  connections: "key-connection-rate|key-connections-open",
};

function findingProblem(finding: Finding, project?: string): Problem {
  const { kind, what, router, hour, topic } = finding;
  const text = JOURNAL[topic];
  return {
    status: findingStatus(finding),
    short: SHORT[kind],
    title: router === undefined ? capital(what) : `${capital(what)} (${router})`,
    ...advice(finding),
    from: hour,
    commands: text && router !== undefined && hour !== undefined &&
        kind === "past"
      ? journal(project, router, ["memory-router-link"], text, hour, hour + HOUR_MS)
      : undefined,
  };
}

/** `found` with the last hour alone of what holds in several of a router. */
export function lastOfEach(found: readonly Finding[]): Finding[] {
  const last = new Map<string, Finding>();
  for (const one of found) {
    const key = JSON.stringify([one.kind, one.router, one.what, one.service]);
    if ((one.hour ?? 0) >= (last.get(key)?.hour ?? 0)) last.set(key, one);
  }
  return [...last.values()];
}

/** `one`, which says first when it is about an hour before `last`. */
function aged(one: Problem, last: number): Problem {
  const { from, title, told } = one;
  if (from === undefined || from >= last || told) return one;
  const hour = Math.floor(from / HOUR_MS) * HOUR_MS;
  return {
    ...one,
    earlier: true,
    title: `In an earlier hour, ${hourText(hour)}: ${title}`,
  };
}

/**
 * What needs somebody, the worst first, of those what goes on now, and of those
 * what affects the most clients. What was read before a source failed may no longer
 * hold, so it is left out while the source cannot be read.
 */
export function problems(all: UsageRead, now: number): Problem[] {
  const read: UsageRead = {
    routers: all.routersFailure ? undefined : all.routers,
    ai: all.aiFailure ? undefined : all.ai,
  };
  const track = read.ai ? onTrack(read.ai, now) : [];
  // A service that is near its limit and on track to pass it has one card.
  const told = new Set(track.map(({ total }) => total.service));
  const others = lastOfEach(usageFindings(read, now)).filter(({ kind, service }) =>
    kind !== "near" || service === undefined || !told.has(service)
  );
  const project = read.routers?.project;
  const last = lastReported(read, now)?.hour ?? 0;
  const hourOf = ({ from = last }: Problem) => Math.floor(from / HOUR_MS);
  return [
    ...clientProblems(read, now),
    ...others.map((one) => findingProblem(one, project)),
    ...track.map(trackProblem),
  ].map((one) => aged(one, last)).sort((a, b) =>
    STATUS_RANK[b.status] - STATUS_RANK[a.status] ||
    hourOf(b) - hourOf(a) ||
    (b.clients ?? 0) - (a.clients ?? 0)
  );
}

/**
 * The status of the tile and of both its pages: the worst of `found`, which is
 * `problems()` of the same. It is unknown at least while a source cannot be
 * read, or no router has written an hourly report for two hours.
 */
export function usageStatus(
  read: UsageRead,
  now: number,
  found: readonly Problem[] = problems(read, now),
): Status {
  const blind = read.routersFailure || read.aiFailure || isOld(read, now);
  return worstStatus([
    blind ? "unknown" : "good",
    ...found.map(({ status }) => status),
  ]);
}

/** The limit that is nearest to being passed. */
export interface Nearest {
  what: string;
  share: number;
  when: string;
}

/**
 * The limit that will be passed first at the present rate. When none will, the
 * one of which the largest part is used.
 */
export function nearestLimit(read: UsageRead, now: number): Nearest | undefined {
  const { ai, routers } = read;
  const projected = ai ? projections(ai, now) : [];
  const early = projected.find(({ at }) => at < aiToday(ai!, now).ends);
  const ofProjection = ({ total, ceiling, at }: Projection): Nearest => ({
    what: `AI use of ${serviceName(total.service)}`,
    share: total.tokens / ceiling,
    when: early
      ? `passed at about ${clock(at)} UTC at this rate`
      : "not passed today at this rate",
  });
  if (early) return ofProjection(early);
  const hourly = (routers ? limitsNow(routers, now) : []).map((
    { who, resource, used, ceiling, hour },
  ): Nearest => ({
    what: `${who}, ${resourceName(resource)}`,
    share: used / ceiling,
    when: `in the hour from ${hourText(hour)}; each hour starts at zero`,
  }));
  const { totals = [] } = ai && projected.length === 0 ? aiToday(ai, now) : {};
  const unprojected = totals.flatMap(({ service, tokens, ceiling }): Nearest[] =>
    service === ALERT_TEST || !ceiling || tokens >= ceiling ? [] : [{
      what: `AI use of ${serviceName(service)}`,
      share: tokens / ceiling,
      when: "too early to say whether it is passed today",
    }]
  );
  return [...hourly, ...projected.map(ofProjection), ...unprojected]
    .sort((a, b) => b.share - a.share)[0];
}

const BY: Record<Group, string> = {
  ours: "through a fault of ours",
  moved: "because a space probably moved",
  unknown: "for a reason not known here",
  limit: "by a limit",
};

/** What `refusals` say of clients that were turned away, as one sentence. */
function requestsText(refusals: Refusals | undefined): string {
  const groups = refusals ? refusedBy(ofClients(refusals)) : [];
  if (!refusals || groups.length === 0) {
    const addresses = refusals && ofAddresses(refusals);
    return addresses
      ? signInText(addresses, refusals.clientsLeast)
      : "no client had requests refused";
  }
  const [first, ...rest] = groups;
  if (rest.length === 0) {
    return `${atLeast(first.count, refusals)} had requests refused ${
      BY[first.group]
    }`;
  }
  const others = rest.map(({ group, count }, index) =>
    `${index === rest.length - 1 ? "and " : ""}${
      groupDigits(count.least)
    } ${BY[group]}`
  );
  return `at least ${
    plural(first.count.least, "client")
  } had requests refused ${[BY[first.group], ...others].join(", ")}`;
}

/** The time `at`, with its day unless that is today. */
export const sinceText = (at: number, now: number): string =>
  `${dayOf(at) === dayOf(now) ? clock(at) : utc(at)} UTC`;

/** How many things need somebody besides those that the headline names. */
function restText(rest: readonly Problem[], named: boolean): string {
  const count = rest.length;
  if (count === 0) return "";
  if (named) {
    return `. ${
      plural(count, "more thing needs", "more things need")
    } attention`;
  }
  const earlier = rest.filter((one) => one.earlier).length;
  return earlier === count
    ? `. ${plural(count, "thing", "things")} from an earlier hour ${
      count === 1 ? "needs" : "need"
    } a look`
    : `, but ${plural(count, "thing needs", "things need")} attention${
      earlier > 0 ? `, ${earlier} of them from an earlier hour` : ""
    }`;
}

/**
 * The page's first sentence, and what it is made from. It says how many clients
 * were refused. When that leaves out a red fault, or the worst that needs somebody
 * at once, it has the titles of those cards in its place.
 */
export function verdict(
  read: UsageRead,
  found: readonly Problem[],
  now: number,
): { text: string; about: string } {
  const last = lastReported(read, now);
  const refusals = lastRefusals(routersOf(read), now);
  const reported = refusals && {
    ...refusals,
    met: refusals.met.filter(({ record }) => record.hour <= refusals.hour),
  };
  const inIt = requestsText(reported);
  const when = last ? `${datedHour(last.hour, now)}.` : "";
  const leads = ({ status, urgent, earlier }: Problem) =>
    status === "bad" || urgent && !earlier && status === found[0].status;
  const untold = found.some((one) => !one.told && leads(one));
  const named = untold ? found.filter(leads) : [];
  const told = found.filter((one) => one.told);
  const titles = named.map(({ title, urgent, earlier, from = 0, since }) =>
    title + (!urgent || earlier
      ? ""
      : since === undefined
      ? `, from ${clock(from)} UTC`
      : `, in each hour since ${sinceText(since, now)}`)
  );
  if (read.routersFailure && last) {
    return {
      text: [
        ...titles,
        `The routers' reports cannot be read. In the last hour read, ${inIt}`,
      ].join(". "),
      about: `The last hour read is ${when} What has happened since is not known.`,
    };
  }
  if (!untold && told.length === 0) {
    if (!last) {
      return {
        text: read.routersFailure
          ? "The routers' reports cannot be read"
          : `No router has reported in ${ROUTER_USAGE_HOURS} hours`,
        about: "So this page cannot say how clients are served.",
      };
    }
    if (isOld(read, now)) {
      return {
        text: `No report since ${
          sinceText(reportWritten(read) ?? last.hour, now)
        }: nobody used the routers, or they do not report`,
        about: `The last hour reported is ${when} In it, ${inIt}. A router that nobody uses does not report, so this is no fault by itself.`,
      };
    }
  }
  // Without a lead, the first sentence tells of the cards on refusals.
  const rest = found.filter((one) =>
    !named.includes(one) && (untold || !one.told)
  );
  const later = reported && refusals.met.length > reported.met.length
    ? " Since then, routers told of more refusals in an hour that is not over."
    : "";
  return {
    text: (untold ? titles.join(". ") : capital(requestsText(refusals))) +
      restText(rest, untold),
    about: !last
      ? "No hour is reported yet."
      : untold
      ? `The last hour reported is ${when} In it, ${inIt}.${later}`
      : `The last hour reported is ${when}${later} A router reports an hour with the first use after it.`,
  };
}
