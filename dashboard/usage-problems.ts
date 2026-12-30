/**
 * Works out what the usage page says first: what is wrong for how many clients,
 * its probable cause and what to do about it, which limit is about to be
 * passed, and how each part of the system stands.
 *
 * The routers count keys, and call each a client. A person can have several,
 * and a client of two routers counts at each. No report names one.
 */

import {
  type AiTotal,
  aiToday,
  type AiUsage,
  ALERT_TEST,
  DAY_MS,
  serviceName,
} from "./ai-usage.ts";
import {
  type Count,
  type Finding,
  FINDING_STATUS,
  HOUR_MS,
  lastHour,
  limitsNow,
  REFUSALS,
  resourceName,
  type Router,
  type Totals,
  totals,
  type Trouble,
} from "./router-usage.ts";
import { groupDigits, STATUS_RANK } from "./tile-render-values.ts";
import type { Status } from "./types.ts";
import { clock, dayOf, utc, WHICH_SERVICE } from "./usage-events.ts";
import { usageFindings, type UsageRead } from "./usage-page.ts";

/** Below this many clients, a part of them says less than their number. */
export const FEW_CLIENTS = 20;

/** The part of the clients, and the least number, that make trouble bad. */
const MANY_PART = 0.1;
const MANY_LEAST = 3;

/** The part of the clients whose connections break in an hour with a fault. */
const BROKEN_PART = 0.25;

/** The part of all traffic from which one client is said to load the system. */
export const HEAVY_PART = 0.5;

/** How much of a day the counter must have seen before its use is projected. */
const PROJECT_FROM_MS = 2 * HOUR_MS;

/** The counter says its totals with the first call in each ten minutes. */
const COUNTER_MS = 10 * 60_000;

const README = "https://github.com/commonfabric/infra/blob/main/";
const ROUTER_README = `${README}memory-router/README.md`;

export interface Problem {
  status: Status;

  /** One plain sentence. */
  title: string;

  /** How many clients it affects, where the reports say it. */
  clients?: number;

  /** Who is affected and since when, the probable cause, and what to do. */
  who: string;
  cause: string;
  todo: string;

  /** A command that shows more, and the text that explains it. */
  command?: string;
  link: { href: string; text: string };
}

export const plural = (count: number, one: string, several = `${one}s`) =>
  `${groupDigits(count)} ${count === 1 ? one : several}`;

/** How many clients an hour had, as nearly as the routers' numbers say it. */
export const clientsText = ({ clients, clientsLeast }: Totals): string =>
  clients === clientsLeast
    ? groupDigits(clients)
    : `${groupDigits(clientsLeast)} to ${groupDigits(clients)}`;

/** Out of how many clients `count` is, with the part when they are enough. */
export const outOf = (hour: Totals, count: Count): string =>
  `of ${clientsText(hour)}${
    hour.clientsLeast < FEW_CLIENTS || count.added === 0
      ? ""
      : `, about ${Math.round(100 * count.added / hour.clients)}%`
  }`;

export const hourText = (hour: number): string =>
  `${clock(hour)} to ${clock(hour + HOUR_MS)} UTC`;

const routersOf = ({ routers }: UsageRead): Router[] =>
  routers?.deployments.flatMap((one) => one.routers) ?? [];

/** The last hour that the routers of `read` reported, all taken together. */
export const lastReported = (read: UsageRead, now: number) =>
  lastHour(routersOf(read), now);

/** Every hour that the routers of `read` reported, oldest first. */
export const reportedHours = (read: UsageRead): Totals[] =>
  totals(routersOf(read));

/** The first of the reported hours up to `last` that all hold `is`. */
function sinceHour(
  hours: readonly Totals[],
  last: number,
  is: (hour: Totals) => boolean,
): number {
  let first = last;
  for (const one of hours.filter(({ hour }) => hour < last).reverse()) {
    if (one.hour + HOUR_MS !== first || !is(one)) break;
    first = one.hour;
  }
  return first;
}

/** What each kind of refusal is, where it comes from, and what shows more. */
const TROUBLE_CARDS: Record<
  Trouble,
  Pick<Problem, "cause" | "todo" | "link"> & {
    title: string;
    unit: string;
    grep: string;
  }
> = {
  "refusals": {
    title: "had a request refused, or had to try again",
    cause:
      "A space that is moving to another host, a host that is away, or a client past its limit of spaces. The reports do not say which.",
    todo:
      "Read the reasons in the journal of a router's host. Many with one reason point to a host or to the directory, not to a client.",
    unit: "memory-router-directory",
    grep: "memory-router-placement",
    link: {
      href: `${ROUTER_README}#placement-and-ownership`,
      text: "what each reason means",
    },
  },
  "route-limit-refusals": {
    title: "could not open a further stream to a host",
    cause:
      "One session, or the host of a space, has as many streams as the router permits.",
    todo:
      "See which limit it was. If it is a host's, spaces must move to other hosts, or the limit must rise.",
    unit: "memory-router-link",
    grep: "route-limit",
    link: { href: `${ROUTER_README}#bounds`, text: "the router's limits" },
  },
  "streams-refused-by-host": {
    title: "had a stream refused by the host of a space",
    cause:
      "In most cases the space moved to another host. The router sends the writes again, and asks the client to repeat the rest.",
    todo:
      "Nothing, if it ends within the hour. If it goes on, spaces move too often or a host refuses its own spaces.",
    unit: "memory-router-directory",
    grep: "memory-router-placement",
    link: {
      href: `${ROUTER_README}#placement-and-ownership`,
      text: "how spaces are placed",
    },
  },
  "broken-streams": {
    title: "had a stream to a host that broke",
    cause:
      "A host that failed or started again. A client that leaves without closing its connection counts too, so some of these may be no fault.",
    todo:
      "See whether a host started again in this hour. If none did, look at the network between the routers and the hosts.",
    unit: "memory-router-link",
    grep: "link-lost",
    link: { href: `${ROUTER_README}#usage-counts`, text: "what is counted" },
  },
};

const journal = (unit: string, grep: string, hour: number) =>
  `journalctl -u ${unit} --since @${hour / 1000} --until @${
    (hour + HOUR_MS) / 1000
  } | grep ${grep}`;

/** Says so when one client had most of the traffic in an hour of trouble. */
function besides({ busiestShare, clients }: Totals): string {
  if (busiestShare === undefined || busiestShare < HEAVY_PART || clients < 2) {
    return "";
  }
  return ` In the same hour, one client received ${
    Math.floor(100 * busiestShare)
  }% of all data. The hours agree. That does not show that it is the cause.`;
}

/** What went wrong for clients in the last hour reported. */
function clientProblems(read: UsageRead, now: number): Problem[] {
  const last = lastReported(read, now);
  if (!last) return [];
  const hours = reportedHours(read);
  const { hour, clients, troubled } = last;
  const broken = troubled["broken-streams"];
  const kinds: Trouble[] = [
    ...REFUSALS,
    ...broken.least >= MANY_LEAST && broken.added >= BROKEN_PART * clients
      ? ["broken-streams" as const]
      : [],
  ];
  return kinds.filter((kind) => troubled[kind].least > 0).map((kind): Problem => {
    const count = troubled[kind];
    const card = TROUBLE_CARDS[kind];
    const first = sinceHour(hours, hour, (one) => one.troubled[kind].least > 0);
    const many = count.least >= MANY_LEAST &&
      count.added >= MANY_PART * clients;
    return {
      status: many ? "bad" : "warn",
      title: `At least ${plural(count.least, "client")} (${
        outOf(last, count)
      }) ${card.title}`,
      clients: count.least,
      who: first === hour
        ? `In the last hour reported, ${hourText(hour)}. Not in the hour before.`
        : `In every hour since ${utc(first)} UTC, up to the last one reported, ${
          hourText(hour)
        }.`,
      cause: card.cause + besides(last),
      todo: card.todo,
      command: journal(card.unit, card.grep, hour),
      link: card.link,
    };
  });
}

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
  if (until - from < PROJECT_FROM_MS) return [];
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
  return {
    status: "warn",
    title: `On track to fail: AI use of ${name} passes the daily limit at about ${
      clock(at)
    } UTC`,
    who: total.refusing
      ? "Nobody yet. From then on, the gateway refuses the calls until 00:00 UTC."
      : "Nobody. This limit only reports, so calls go on after it.",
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

/** The card for a finding that is about a limit, a settings file or a report. */
function findingProblem({ kind, what, router, hour }: Finding): Problem {
  const status = FINDING_STATUS[kind];
  const title = what[0].toUpperCase() + what.slice(1);
  const where = router === undefined ? "" : ` Router ${router}.`;
  if (what.startsWith("AI: ")) {
    return {
      status,
      title,
      who: what.includes("are refused")
        ? "Everybody who uses this service."
        : "Nobody is refused.",
      cause: "The service made more calls, or longer ones, than the limit expects.",
      todo: AI_TODO,
      link: AI_LINK,
    };
  }
  if (hour !== undefined && (kind === "past" || kind === "near")) {
    const connections = what.includes("connections");
    return {
      status,
      title,
      who: `In the hour from ${hourText(hour)}.${where} The report does not name who.`,
      cause: connections
        ? "A program that opens connections again and again, or a person with many windows."
        : "One client that loads much more than others, or a limit that is too low.",
      todo:
        "Find the client in the journal of this router's host. Then talk to the person, raise the limit, or block the client.",
      command: connections
        ? journal("memory-router-link", "key-connection", hour)
        : journal("memory-router-link", "memory-router-usage-ceiling", hour),
      link: {
        href: `${ROUTER_README}#how-to-block-a-client`,
        text: "how to block a client",
      },
    };
  }
  const settings = what.includes("settings file");
  return {
    status,
    title: title,
    who: settings
      ? `Nobody is cut off, but new blocks and limits do not reach this router.${where}`
      : `Nobody is known to be affected, but this page can miss something.${where}`,
    cause: settings
      ? "A fault in the file, or a file that did not arrive at the host."
      : "Report lines were lost on their way, or no router of the deployment was used.",
    todo: settings
      ? "Correct the file on main, apply it, and check that every router took it."
      : "Read the reports in Cloud Logging, and compare them with the journal of the host.",
    link: settings
      ? { href: `${ROUTER_README}#client-settings`, text: "the settings file" }
      : REPORTS_LINK,
  };
}

/** What needs somebody, those that affect the most clients first. */
export function problems(read: UsageRead, now: number): Problem[] {
  const track = read.ai ? onTrack(read.ai, now) : [];
  // A service that is near its limit and on track to pass it has one card.
  const told = track.map(({ total }) => `AI: ${serviceName(total.service)} `);
  const others = usageFindings(read, now).filter(({ kind, what }) =>
    kind !== "near" || !told.some((start) => what.startsWith(start))
  );
  return [
    ...clientProblems(read, now),
    ...others.map(findingProblem),
    ...track.map(trackProblem),
  ].sort((a, b) =>
    STATUS_RANK[b.status] - STATUS_RANK[a.status] ||
    (b.clients ?? 0) - (a.clients ?? 0)
  );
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
  return [...hourly, ...projected.map(ofProjection)]
    .sort((a, b) => b.share - a.share)[0];
}

/** The page's first sentence. */
export function verdict(
  read: UsageRead,
  found: readonly Problem[],
  now: number,
): { status: Status; text: string; about: string } {
  const last = lastReported(read, now);
  const { routersFailure, aiFailure } = read;
  const worst = found[0]?.status ?? "good";
  if (!last) {
    return {
      status: worst === "bad" ? "bad" : "unknown",
      text: "Nobody can say how clients are served",
      about: routersFailure
        ? "The dashboard cannot read the routers' reports."
        : "No router has reported an hour in three days.",
    };
  }
  const { hour, refused } = last;
  const day = dayOf(hour) === dayOf(now) ? "" : `${dayOf(hour)}, `;
  const about = `This is the last hour that the routers reported: ${day}${
    hourText(hour)
  }. A router reports an hour with the first use after it.`;
  const blind = routersFailure || aiFailure;
  if (refused.least > 0) {
    return {
      status: worst === "bad" ? "bad" : "warn",
      text: `At least ${plural(refused.least, "client")} ${
        refused.least === 1 ? "was" : "were"
      } refused something`,
      about,
    };
  }
  const attention = found.length === 0
    ? ""
    : `, but ${plural(found.length, "thing needs", "things need")} attention`;
  return {
    status: blind && worst !== "bad" ? "unknown" : worst,
    text: `No client was refused anything${attention}`,
    about,
  };
}
