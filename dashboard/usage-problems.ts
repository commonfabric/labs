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
  usageKey,
} from "./router-usage.ts";
import { compactSpan, groupDigits, STATUS_RANK } from "./tile-render-values.ts";
import type { Status } from "./types.ts";
import { clock, dayOf, utc, WHICH_SERVICE } from "./usage-events.ts";
import {
  type Group,
  GROUPS,
  REFUSAL_KINDS,
  type RefusalKind,
  refusalStatus,
  refusedHours,
  refusedLast,
  refuses,
} from "./usage-refusals.ts";
import { usageFindings, type UsageRead } from "./usage-page.ts";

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
      : ` (${Math.round(100 * least / of)}%${
        hour.clients > hour.clientsLeast ? " of one router's" : ""
      })`
  }`;

const capital = (text: string) => text[0].toUpperCase() + text.slice(1);

export const hourText = (hour: number): string =>
  `${clock(hour)} to ${clock(hour + HOUR_MS)} UTC`;

export const routersOf = ({ routers }: UsageRead): Router[] =>
  routers?.deployments.flatMap((one) => one.routers) ?? [];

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

/** The first of the reported hours up to `last` that all hold `is`. */
function sinceHour(
  hours: readonly { hour: number; count: Count }[],
  last: number,
  is: (hour: { count: Count }) => boolean,
): number {
  let first = last;
  for (const one of hours.filter(({ hour }) => hour < last).reverse()) {
    if (one.hour + HOUR_MS !== first || !is(one)) break;
    first = one.hour;
  }
  return first;
}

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
  hour: number,
): string[] => {
  const of = `--project ${project ?? "PROJECT"}`;
  return [
    `gcloud compute ssh ${router} ${of} --tunnel-through-iap --zone "$(gcloud compute instances list ${of} --filter name=${router} --format 'value(zone.basename())')"`,
    `sudo journalctl ${
      units.map((unit) => `-u ${unit}`).join(" ")
    } --since @${hour / 1000} --until @${
      (hour + HOUR_MS) / 1000
    } | grep -E '${text}'`,
  ];
};

/** Says so when one client had most of the traffic in an hour of trouble. */
function besides({ busiestShare, clients }: Totals): string {
  if (
    busiestShare === undefined || busiestShare < USAGE_HEAVY_PART ||
    clients < 2
  ) {
    return "";
  }
  return ` In the same hour, one client received ${
    Math.floor(100 * busiestShare)
  }% of all data. The hours agree. That does not show that it is the cause.`;
}

/** What to say of a kind of refusal that needs a card. */
const REFUSED_BY: Record<Group, string> = {
  ours: "This is a fault of ours, not of the clients.",
  unknown: "It can be a fault of ours, or a limit that did its work.",
  limit:
    "A limit that turns many away at once is probably wrong. The clients are not.",
};

/**
 * What went wrong for clients in the last hour reported. As with a limit, it
 * counts for two hours after the report. A limit that turns few away is no
 * problem, and has no card.
 */
function clientProblems(read: UsageRead, now: number): Problem[] {
  const last = lastReported(read, now);
  if (!last || isOld(read, now)) return [];
  const routers = routersOf(read);
  const reports = lastReports(routers, now);
  const card = (
    kind: Pick<
      RefusalKind,
      | "resource"
      | "scope"
      | "did"
      | "todo"
      | "atFirst"
      | "units"
      | "grep"
      | "link"
    >,
    status: Status,
    count: Count,
    cause: string,
    before: readonly { hour: number; count: Count }[],
  ): Problem => {
    const { hour } = last;
    const first = sinceHour(before, hour, (one) => one.count.least > 0);
    const of = ({ report }: typeof reports[number]) =>
      report.usage.get(usageKey(kind.scope, kind.resource))?.scopes ?? 0;
    const [most] = reports.toSorted((a, b) => of(b) - of(a));
    return {
      status,
      title: `${capital(atLeast(count, last))} ${kind.did}`,
      clients: count.least,
      who: first === hour
        ? `In the last hour reported, ${hourText(hour)}, and not in the hour before.`
        : `In every hour since ${utc(first)} UTC, up to the last one reported, ${
          hourText(hour)
        }.`,
      cause: cause + besides(last),
      todo: first === hour
        ? kind.atFirst ?? kind.todo
        : `It has gone on for ${(hour - first) / HOUR_MS + 1} hours. ${kind.todo}`,
      commands: journal(
        read.routers?.project,
        most.router,
        kind.units,
        kind.grep,
        most.report.hour,
      ),
      link: kind.link,
    };
  };
  const refused = clientRefusals(routers).flatMap((kind) => {
    const count = refusedLast(kind, routers, now)!.count;
    const status = refusalStatus(kind.group, count);
    if (status === "good") return [];
    const cause = `${kind.meaning} ${REFUSED_BY[kind.group]}`;
    return [card(kind, status, count, cause, refusedHours(kind, routers))];
  });
  const broken = last.troubled["broken-streams"];
  if (
    broken.least < USAGE_MANY_CLIENTS ||
    broken.least < USAGE_BROKEN_PART * broken.of
  ) return refused;
  const before = reportedHours(read).map(({ hour, troubled }) => ({
    hour,
    count: troubled["broken-streams"],
  }));
  return [...refused, card(BROKEN, "warn", broken, BROKEN.meaning, before)];
}

/** The kinds that turn clients away. Those that only report have findings. */
const clientRefusals = (routers: readonly Router[]): RefusalKind[] =>
  REFUSAL_KINDS.filter((kind) =>
    kind.scope === "principal" && refuses(kind, routers)
  );

/**
 * At least how many clients the last hour turned away, by what it says. A group
 * without any is left out.
 */
export function refusedBy(
  read: UsageRead,
  now: number,
): { group: Group; count: Count }[] {
  const routers = routersOf(read);
  return GROUPS.flatMap((group) => {
    const kinds = clientRefusals(routers).filter((one) => one.group === group);
    const [most] = kinds.flatMap((kind) =>
      refusedLast(kind, routers, now)?.count ?? []
    ).sort((a, b) => b.least - a.least);
    return most && most.least > 0 ? [{ group, count: most }] : [];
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
    title: router === undefined ? capital(what) : `${capital(what)} (${router})`,
    ...advice(finding),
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

/** What needs somebody, those that affect the most clients first. */
export function problems(read: UsageRead, now: number): Problem[] {
  const track = read.ai ? onTrack(read.ai, now) : [];
  // A service that is near its limit and on track to pass it has one card.
  const told = new Set(track.map(({ total }) => total.service));
  const others = lastOfEach(usageFindings(read, now)).filter(({ kind, service }) =>
    kind !== "near" || service === undefined || !told.has(service)
  );
  return [
    ...clientProblems(read, now),
    ...others.map((one) => findingProblem(one, read.routers?.project)),
    ...track.map(trackProblem),
  ].sort((a, b) =>
    STATUS_RANK[b.status] - STATUS_RANK[a.status] ||
    (b.clients ?? 0) - (a.clients ?? 0)
  );
}

/** Whether a fault of ours turned many clients away in the last hour. */
export const turnsManyAway = (read: UsageRead, now: number): boolean =>
  clientProblems(read, now).some(({ status }) => status === "bad");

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

const BY: Record<Group, string> = {
  ours: "through a fault of ours",
  unknown: "for a reason not known here",
  limit: "by a limit",
};

/** The page's first sentence, and what it is made from. */
export function verdict(
  read: UsageRead,
  found: readonly Problem[],
  now: number,
): { status: Status; text: string; about: string } {
  const last = lastReported(read, now);
  const worst = found[0]?.status ?? "good";
  const unless = (status: Status) => worst === "bad" ? worst : status;
  if (!last) {
    return {
      status: unless("unknown"),
      text: read.routersFailure
        ? "The routers' reports cannot be read"
        : `No router has reported in ${ROUTER_USAGE_HOURS} hours`,
      about: "So this page cannot say how clients are served.",
    };
  }
  const { hour } = last;
  const groups = refusedBy(read, now);
  const requests = groups.length === 0
    ? "no requests were refused"
    : groups.length === 1
    ? `${atLeast(groups[0].count, last)} had requests refused ${
      BY[groups[0].group]
    }`
    : `at least ${
      plural(groups[0].count.least, "client")
    } had requests refused ${
      groups.map(({ group, count }, index) =>
        index === 0
          ? BY[group]
          : `${index === groups.length - 1 ? "and " : ""}${
            groupDigits(count.least)
          } ${BY[group]}`
      ).join(", ")
    }`;
  const day = dayOf(hour) === dayOf(now) ? "" : `${dayOf(hour)}, `;
  const when = `The last hour reported is ${day}${hourText(hour)}.`;
  if (isOld(read, now)) {
    const span = compactSpan(now - (reportWritten(read) ?? hour));
    return {
      status: unless("unknown"),
      text: `No report for ${span}. In the last one, ${requests}`,
      about: `${when} A router that nobody uses does not report, so this is no fault by itself.`,
    };
  }
  const others = found.filter(({ clients }) => clients === undefined).length;
  const attention = others === 0 || groups.length > 0
    ? ""
    : `, but ${plural(others, "thing needs", "things need")} attention`;
  return {
    status: read.routersFailure || read.aiFailure ? unless("unknown") : worst,
    text: capital(requests) + attention,
    about: `${when} A router reports an hour with the first use after it.`,
  };
}
