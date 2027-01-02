/**
 * Works out what the usage page says first: what is wrong for how many clients,
 * its probable cause and what to do about it, which limit is about to be
 * passed, and how each part of the system stands.
 *
 * The routers count keys, and call each a client. A person can have several,
 * and a client of two routers counts at each. No report names one.
 */

import { maxOf } from "@commonfabric/collections/math";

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
  type Router,
  type Topic,
  type Totals,
  totals,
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
  turnedAway,
  unitsOf,
  type Urgent,
  urgentFaults,
  withoutUrgent,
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
  refusedText,
  runsOf,
  scopesOf,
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
 * part is left out when the router has too few clients for one.
 */
export const atLeast = ({ least, of }: Count, hour: Totals): string =>
  `at least ${plural(least, "client")}${
    of < USAGE_PERCENT_CLIENTS
      ? ""
      : ` (${Math.floor(100 * least / of)}%${
        hour.clients > hour.clientsLeast ? " of one router's" : ""
      })`
  }`;

const capital = (text: string) => text[0].toUpperCase() + text.slice(1);

export const hourText = (hour: number): string =>
  `${clock(hour)} to ${clock(hour + HOUR_MS)} UTC`;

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
 * what `units` logged in one hour.
 */
const journal = (
  project: string | undefined,
  router: string,
  units: readonly string[],
  text: string,
  from: number,
  until = from + HOUR_MS,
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

type Place =
  & Pick<Met, "router" | "report" | "since" | "before">
  & Partial<Pick<Met, "moves">>;

/** Who met it and when, what to do, and the commands that show more. */
function placed(
  kind: Pick<RefusalKind, "todo" | "atFirst" | "units" | "grep" | "link">,
  { router, report: { hour }, since, before, moves }: Place,
  project?: string,
): Pick<Problem, "who" | "todo" | "commands" | "link" | "from"> {
  const hours = (hour - since) / HOUR_MS + 1;
  return {
    who: hours > 1
      ? `In every hour since ${utc(since)} UTC, up to the last one reported, ${
        hourText(hour)
      }.`
      : `In the last hour reported, ${hourText(hour)}${
        before
          ? ", and not in the hour before."
          : ". The hour before was not reported."
      }`,
    todo: hours > 1
      ? `It has gone on for ${hours} hours. ${kind.todo}`
      : moves && kind.atFirst || kind.todo,
    commands: journal(project, router, kind.units, kind.grep, hour),
    link: kind.link,
    from: hour,
  };
}

/** How many reasons a card names. */
const REASONS_NAMED = 3;

/** The reasons of `lines` with the most requests, each with its number. */
function reasonsText(lines: readonly RefusalLine[]): string {
  const requests = new Map<string, number>();
  for (const line of lines) {
    requests.set(line.reason, (requests.get(line.reason) ?? 0) + line.requests);
  }
  const most = [...requests].sort(([, a], [, b]) => b - a);
  if (most.length === 0) return "";
  const named = most.slice(0, REASONS_NAMED).map(([reason, count]) =>
    `${reasonText(reason)} (${plural(count, "request")})`
  );
  const more = most.length - named.length;
  return ` In that hour: ${named.join("; ")}${
    more > 0 ? `; and ${plural(more, "other reason")}` : ""
  }.`;
}

/** `kind`, with the journal lines of the reasons that were met. */
function lookedInto(kind: RefusalKind, lines: readonly RefusalLine[]) {
  const reasons = [...new Set(lines.map(({ reason }) => reason))].sort();
  return reasons.length === 0 ? kind : {
    ...kind,
    units: [...new Set(reasons.flatMap(unitsOf))].sort(),
    grep: reasons.join("|"),
  };
}

/** How many requests met `reason` in the last hour reported, as a sentence. */
function inLastHour(
  reason: string,
  routers: readonly Router[],
  now: number,
): string {
  const last = lastReports(routers, now).map(({ report }) => report);
  const hour = maxOf([0, ...last.map((report) => report.hour)]);
  const requests = last.filter((report) => report.hour === hour)
    .flatMap(({ refusals = [] }) => refusals)
    .filter((line) => line.reason === reason && turnedAway(line))
    .reduce((sum, line) => sum + line.requests, 0);
  return requests === 0
    ? ""
    : ` In the whole of the last hour reported, ${hourText(hour)}: ${
      plural(requests, "request")
    }.`;
}

/** The card for a fault that needs somebody at once. */
function urgentProblem(
  { router, status, line }: Urgent,
  lastHourText: string,
  project?: string,
): Problem {
  const { reason, from, scope, clients, requests, ends } = line;
  const until = from + TEN_MINUTES_MS;
  const who = scope === "address"
    ? `${plural(clients, "address", "addresses")} could not connect`
    : `${plural(clients, "client")} had requests refused`;
  const came = ends.came_through;
  return {
    status,
    short: "our own fault",
    title: `At least ${who}: ${reasonText(reason)}`,
    clients,
    urgent: true,
    from,
    who: `In the ten minutes from ${clock(from)} to ${clock(until)} UTC, for ${
      plural(requests, "request")
    }. ${
      came > 0
        ? `${groupDigits(came)} came through later in them.`
        : "None is known to have come through in them."
    }${lastHourText}`,
    cause:
      "This is a fault of ours, not of the clients. A space that moves does not cause it.",
    todo:
      "See on this router's host what failed, and whether it goes on. If the router or a host is full, move spaces to others, or raise the limit.",
    commands: journal(project, router, unitsOf(reason), reason, from, until),
    link: { href: `${ROUTER_README}#refusals`, text: "what the reports count" },
  };
}

/** "at least 5 addresses had …", and whether anybody was served besides. */
const signInText = ({ kind, count }: Met, served: number): string =>
  `${served === 0 ? "no client was served, and " : ""}at least ${
    refusedText(kind, count.least)
  } ${kind.did}`;

/**
 * What went wrong for clients in the last hour reported. As with a limit, it
 * counts for two hours after the report. A limit that turns few away is no
 * problem, and has no card. Neither have a few failed sign-ins.
 */
function clientProblems(read: UsageRead, now: number): Problem[] {
  const last = lastReported(read, now);
  // Faults that need somebody at once have cards of their own.
  const routers = routersOf(read).map((router) => ({
    ...router,
    hours: router.hours.map(withoutUrgent),
  }));
  const refusals = lastRefusals(routers, now);
  if (!last || !refusals || isOld(read, now)) return [];
  const project = read.routers?.project;
  const refused = REFUSAL_KINDS.flatMap((kind): Problem[] => {
    const met = refusals.met.filter((one) => one.kind === kind);
    const worst = worstOf(met);
    if (!worst || worst.status === "good") return [];
    const clients = kind.scope === "principal";
    const count = highest(met.filter(({ acts }) => acts)) ?? worst.count;
    return [{
      status: worst.status,
      short: clients || kind.group === "ours"
        ? "requests refused"
        : "sign-ins fail",
      title: capital(
        clients
          ? `${atLeast(count, last)} ${didText(worst)}`
          : signInText({ ...worst, count }, refusals.served),
      ),
      clients: count.least,
      told: true,
      cause: `${kind.meaning} ${REFUSED_BY[worst.group]}${
        reasonsText(worst.reasons)
      }${
        worst.group === "ours" && worst.moves &&
          worst.since === worst.report.hour - HOUR_MS
          ? " A planned move from one full hour into the next looks the same."
          : ""
      }${besides(last)}`,
      ...placed(lookedInto(kind, worst.reasons), worst, project),
    }];
  });
  const { broken } = last;
  if (
    broken.least < USAGE_MANY_CLIENTS ||
    broken.least < USAGE_BROKEN_PART * broken.of
  ) return refused;
  const [most] = lastReports(routers, now).flatMap(({ router, report }) => {
    const of = routers.find(({ name }) => name === router);
    return runsOf(BROKEN, of?.hours ?? [])
      .filter((run) =>
        run.report === report && run.count.least === broken.least
      ).map((run) => ({ router, ...run }));
  });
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
      ? journal(project, router, ["memory-router-link"], text, hour)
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
 * What needs somebody, the worst first, and of those what affects the most
 * clients. What was read before a source failed may no longer hold, so it is
 * left out while the source cannot be read.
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
  return [
    ...urgentFaults(
      routersOf(read),
      (report) => scopesOf(report, "principal"),
      now,
    ).map((one) =>
      urgentProblem(
        one,
        isOld(read, now)
          ? ""
          : inLastHour(one.line.reason, routersOf(read), now),
        project,
      )
    ),
    ...clientProblems(read, now),
    ...others.map((one) => findingProblem(one, project)),
    ...track.map(trackProblem),
  ].map((one) => aged(one, last)).sort((a, b) =>
    STATUS_RANK[b.status] - STATUS_RANK[a.status] ||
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

/** What an hour says of clients that were turned away, as one sentence. */
function requestsText(read: UsageRead, last: Totals, now: number): string {
  const refusals = lastRefusals(routersOf(read), now);
  const groups = refusals ? refusedBy(ofClients(refusals)) : [];
  if (groups.length === 0) {
    const signIns = worstOf(
      refusals?.met.filter(({ kind, status }) =>
        kind.scope === "address" && status !== "good"
      ) ?? [],
    );
    return signIns
      ? signInText(signIns, refusals?.served ?? 0)
      : "no client had requests refused";
  }
  const [first, ...rest] = groups;
  if (rest.length === 0) {
    return `${atLeast(first.count, last)} had requests refused ${BY[first.group]}`;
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

/** The page's first sentence, and what it is made from. */
export function verdict(
  read: UsageRead,
  found: readonly Problem[],
  now: number,
): { text: string; about: string } {
  const last = lastReported(read, now);
  const urgent = found.find((one) =>
    one.urgent && !one.earlier && one.status === found[0].status
  );
  if (urgent?.from !== undefined) {
    const more = found.length - 1;
    return {
      text: `${urgent.title}, from ${clock(urgent.from)} UTC${
        more > 0
          ? `. ${plural(more, "more thing needs", "more things need")} attention`
          : ""
      }`,
      about: last
        ? `The last hour reported is ${hourText(last.hour)}. In it, ${
          requestsText(read, last, now)
        }.`
        : "No hour is reported yet.",
    };
  }
  if (!last) {
    return {
      text: read.routersFailure
        ? "The routers' reports cannot be read"
        : `No router has reported in ${ROUTER_USAGE_HOURS} hours`,
      about: "So this page cannot say how clients are served.",
    };
  }
  const { hour } = last;
  const requests = requestsText(read, last, now);
  const day = dayOf(hour) === dayOf(now) ? "" : `${dayOf(hour)}, `;
  const when = `${day}${hourText(hour)}.`;
  if (read.routersFailure) {
    return {
      text: `The routers' reports cannot be read. In the last hour read, ${requests}`,
      about: `The last hour read is ${when} What has happened since is not known.`,
    };
  }
  if (isOld(read, now)) {
    return {
      text: `No report since ${
        sinceText(reportWritten(read) ?? hour, now)
      }: nobody used the routers, or they do not report`,
      about: `The last hour reported is ${when} In it, ${requests}. A router that nobody uses does not report, so this is no fault by itself.`,
    };
  }
  const others = found.filter(({ told }) => !told).length;
  const earlier = found.filter((one) => one.earlier).length;
  const attention = others === 0 || found.length > others
    ? ""
    : earlier === others
    ? `. ${plural(others, "thing", "things")} from an earlier hour ${
      others === 1 ? "needs" : "need"
    } a look`
    : `, but ${plural(others, "thing needs", "things need")} attention${
      earlier > 0 ? `, ${earlier} of them from an earlier hour` : ""
    }`;
  return {
    text: capital(requests) + attention,
    about: `The last hour reported is ${when} A router reports an hour with the first use after it.`,
  };
}
