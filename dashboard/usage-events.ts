/**
 * Turns what the Memory routers and the AI gateway's token counter logged into
 * one list of events, for the history on the usage page.
 *
 * The operators' page for usage limits, in the infra repository, lists events
 * of the same form. No event here names or stands for a client, an address or
 * a space.
 */

import {
  type AiTotal,
  type AiUsage,
  EVERYTHING,
  serviceName,
} from "./ai-usage.ts";
import {
  blocksAt,
  HOUR_MS,
  type HourFinding,
  hourFindings,
  lastLine,
  type Router,
  type RouterUsage,
  type SettingsRead,
} from "./router-usage.ts";
import { ROUTER_USAGE_PATH } from "./router-usage-page.ts";
import { groupDigits } from "./tile-render-values.ts";
import { refusalFindings } from "./usage-refusals.ts";

/** How much an event matters, the most first. */
export const EVENT_LEVELS = ["look", "notable", "routine"] as const;
export type EventLevel = typeof EVENT_LEVELS[number];

/** The kinds that this page has. A list may hold others. */
export const EVENT_KINDS = ["limit", "ai", "settings", "router"] as const;

export interface UsageEvent {
  /** Milliseconds since 1970. */
  at: number;
  kind: string;
  level: EventLevel;

  /** One plain sentence. */
  text: string;

  /** The router or the service. */
  where?: string;
  link?: string;
}

export const WHICH_SERVICE =
  "https://github.com/commonfabric/infra/blob/main/tofu/core-budget/README.md#which-service-used-the-tokens";

export const utc = (time: number): string =>
  new Date(time).toISOString().slice(0, 16).replace("T", " ");
export const clock = (time: number): string => utc(time).slice(11);
export const dayOf = (time: number): string => utc(time).slice(0, 10);

const capital = (text: string) => text[0].toUpperCase() + text.slice(1);

/** `items` by the day (UTC) of the time that `at` gives. */
function byDay<T>(items: readonly T[], at: (item: T) => number): T[][] {
  const days = new Map<string, T[]>();
  for (const item of items) {
    const day = dayOf(at(item));
    const others = days.get(day);
    if (others) others.push(item);
    else days.set(day, [item]);
  }
  return [...days.values()];
}

/** One finding in each of several hours, one after another. */
interface Stretch {
  first: number;
  last: HourFinding;
}

/** `findings` of one router, with those of consecutive hours taken together. */
function stretches(findings: readonly HourFinding[]): Stretch[] {
  const found: Stretch[] = [];
  const open = new Map<string, Stretch>();
  for (const finding of findings) {
    const key = `${finding.kind} ${finding.about}`;
    const before = open.get(key);
    if (before && before.last.hour + HOUR_MS === finding.hour) {
      before.last = finding;
      continue;
    }
    const stretch = { first: finding.hour, last: finding };
    open.set(key, stretch);
    found.push(stretch);
  }
  return found;
}

function stretchEvent({ first, last }: Stretch, where: string): UsageEvent {
  const { kind, hour, written, what, always, number } = last;
  const end = last.until ?? hour + HOUR_MS;
  const count = (hour - first) / HOUR_MS + 1;
  const time = dayOf(first) === dayOf(hour) ? clock : utc;
  const when = `from ${time(first)} to ${time(end)} UTC`;
  const text = count === 1
    ? `${what}, ${when}`
    : `${always} ${kind === "near" ? "for" : "in each of"} ${count} hours, ${when}${
      number ? ` (${number} in the last hour)` : ""
    }`;
  return {
    at: written,
    kind: kind === "fault" ? "router" : "limit",
    level: kind === "near" ? "notable" : "look",
    text: `${capital(text)}.`,
    where,
    link: ROUTER_USAGE_PATH,
  };
}

/** What a router calls the limits on connections. */
const CONNECTIONS: Record<string, string> = {
  per_second: "new connections of a key in a second",
  burst: "new connections of a key at once",
  open: "open connections of a key",
};

/**
 * What the lines say of the difference between two settings. The first line
 * that is kept of a router has none before it.
 */
function changes(before: SettingsRead | undefined, now: SettingsRead): string {
  if (!before) return "";
  const limited = (read: SettingsRead) =>
    Object.keys(read.connections).length > 0;
  const said = !limited(now) ? [] : Object.entries(CONNECTIONS).flatMap(([field, name]) => {
    const [old, next] = [before.connections[field], now.connections[field]];
    if (old === next) return [];
    return `the limit on ${name} went from ${old ?? "none"} to ${next ?? "none"}`;
  });
  const enforce = now.connections.enforce === true;
  if (!limited(now)) {
    if (limited(before)) said.push("no limit on connections holds");
  } else if (enforce !== (before.connections.enforce === true)) {
    said.push(`limits on connections now ${enforce ? "refuse" : "only report"}`);
  }
  const held = before.blocks && blocksAt(before.blocks, now.written).held;
  if (now.blocks && held !== undefined && now.blocks.held !== held) {
    said.push(`the blocks in force went from ${held} to ${now.blocks.held}`);
  }
  return said.length === 0 ? "" : ` ${capital(said.join("; "))}.`;
}

/** How many starts of one router in a day need a look. */
const MANY_STARTS = 3;

/**
 * What the lines on the settings file say: when the router started, and each
 * change. A router says the same of its file again only after a start. One that
 * starts says that the file is missing until it arrives.
 */
function settingsEvents(router: Router): UsageEvent[] {
  const { name: where, started, settingsRead } = router;
  const starts: number[] = [];
  const events: UsageEvent[] = [];
  const soon = (one: SettingsRead, until: number) =>
    until < one.written + HOUR_MS;
  settingsRead.forEach((read, index) => {
    const { result, written, file } = read;
    const [before, next] = [settingsRead[index - 1], settingsRead[index + 1]] as (
      | SettingsRead
      | undefined
    )[];
    const add = (level: EventLevel, text: string) =>
      events.push({ at: written, kind: "settings", level, text, where });
    const missing = result === "missing";
    const arrived = !missing && before?.result === "missing" &&
      soon(before, written);
    const held: SettingsRead | undefined = arrived
      ? settingsRead[index - 2]
      : before;
    const same = held?.result === result && held.file === file;
    const awaits = missing && next !== undefined &&
      next.result !== "missing" && soon(read, next.written);
    // A router that runs keeps its settings while the file is away.
    if (
      written === started || (same && !arrived) || (awaits && !read.inForce)
    ) starts.push(written);
    if (awaits) return;
    const changed = changes(held, read);
    if (missing) {
      if (!same && !soon(read, next?.written ?? lastLine(router))) {
        add("look", `The settings file is missing.${changed}`);
      }
      return;
    }
    const level = result === "applied" ? "notable" : "look";
    if (same) {
      if (changed) {
        add(level, `The router started again with the same file.${changed}`);
      }
      return;
    }
    if (result !== "applied") {
      add(
        level,
        (result === "refused"
          ? "The router refused its settings file, which has a fault."
          : `The settings file is ${result}.`) + changed,
      );
      return;
    }
    if (written === started || (arrived && !held)) return;
    add(level, `The router took new settings.${changed}`);
  });
  const days = byDay(starts, (at) => at).map((times): UsageEvent => {
    const at = times[times.length - 1];
    const often = times.length === 1
      ? ""
      : ` ${times.length} times on this day, the last time at ${clock(at)} UTC`;
    return {
      at,
      kind: "router",
      level: times.length < MANY_STARTS ? "notable" : "look",
      text: `The router started${often}. Its counts of the hour begin at zero.`,
      where,
    };
  });
  return [...days, ...events];
}

const routerEvents = (router: Router): UsageEvent[] => [
  ...stretches([...hourFindings(router), ...refusalFindings(router)])
    .map((stretch) => stretchEvent(stretch, router.name)),
  ...settingsEvents(router),
];

const tokens = (count: number) => `${groupDigits(count)} tokens`;

/** When a service came near its ceiling in one run and day, and reached it. */
function ceilingEvents({ service, near, reached }: AiTotal): UsageEvent[] {
  const who = capital(serviceName(service));
  const event = (at: number, level: EventLevel, text: string): UsageEvent => ({
    at,
    kind: "ai",
    level,
    text,
    where: "AI counter",
    link: WHICH_SERVICE,
  });
  return [
    ...near
      ? [event(
        near.at,
        "notable",
        `${who} used ${
          Math.floor(100 * near.tokens / near.ceiling)
        }% of the daily limit of ${tokens(near.ceiling)}.`,
      )]
      : [],
    ...reached
      ? [event(
        reached.at,
        "look",
        `${who} reached the daily limit of ${tokens(reached.ceiling)}. ${
          reached.refusing
            ? "Further calls are refused until 00:00 UTC."
            : "The limit only reports, so calls go on."
        }`,
      )]
      : [],
  ];
}

export function aiEvents(usage: AiUsage): UsageEvent[] {
  const events = usage.days.flatMap(({ totals }) =>
    [...totals.values()].flatMap(ceilingEvents)
  );
  const where = "AI counter";
  let previous = 0;
  for (const { run, at } of usage.starts) {
    events.push({
      at,
      kind: "ai",
      level: "notable",
      text: "The counter started. Its totals of the day begin at zero.",
      where,
    });
    const last = usage.days.findLast((day) => day.run === previous);
    previous = run;
    if (last && !last.final) {
      events.push({
        at,
        kind: "ai",
        level: "look",
        text: `The counter had stopped without its final totals. Use after ${
          clock(last.written)
        } UTC is missing.`,
        where,
      });
    }
  }
  for (const day of usage.days.filter(({ final }) => final)) {
    const all = day.totals.get(EVERYTHING);
    if (all) {
      const ended = day.written >= day.ends;
      const which = ended
        ? dayOf(day.ends - 1)
        : "the day so far";
      const refused = all.refused > 0
        ? ` ${groupDigits(all.refused)} calls were refused by the limit on all services.`
        : "";
      events.push({
        at: day.written,
        kind: "ai",
        level: "routine",
        text: `The counter gave its totals of ${which}: ${
          tokens(all.tokens)
        }.${refused}`,
        where,
      });
    }
    if (day.lostLines > 0) {
      events.push({
        at: day.written,
        kind: "ai",
        level: "look",
        text: `The counter lost ${groupDigits(day.lostLines)} of its log lines.`,
        where,
      });
    }
  }
  return events;
}

/** The events of the routers and of the AI counter, newest first. */
export function usageEvents(
  routers: RouterUsage | undefined,
  ai: AiUsage | undefined,
): UsageEvent[] {
  const damaged = (times: readonly number[], kind: string, where: string) =>
    byDay(times, (at) => at).map((day): UsageEvent => ({
      at: day[day.length - 1],
      kind,
      level: "look",
      text: day.length === 1
        ? "A line of a report arrived damaged and was left out."
        : `${groupDigits(day.length)} lines of reports arrived damaged on this day and were left out.`,
      where,
    }));
  return [
    ...(routers?.deployments ?? []).flatMap((one) =>
      one.routers.flatMap(routerEvents)
    ),
    ...(ai ? aiEvents(ai) : []),
    ...damaged(routers?.damaged ?? [], "router", "router reports"),
    ...damaged(ai?.damaged ?? [], "ai", "AI counter"),
  ].sort((a, b) => b.at - a.at);
}
