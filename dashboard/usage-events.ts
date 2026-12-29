/**
 * Turns what the Memory routers and the AI gateway's token counter logged into
 * one list of events, for the history on the usage page.
 *
 * The operators' page for usage limits, in the infra repository, lists events
 * of the same form. No event here names or stands for a client, an address or
 * a space.
 */

import {
  type AiCeiling,
  type AiUsage,
  EVERYTHING,
  serviceName,
} from "./ai-usage.ts";
import {
  blocksAt,
  findingsIn,
  type HourFinding,
  resourceName,
  type Router,
  type RouterUsage,
  type SettingsRead,
} from "./router-usage.ts";
import { groupDigits } from "./tile-render-values.ts";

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

const HOUR_MS = 3_600_000;
const HOURLY_CHARTS = "/router-usage";
const WHICH_SERVICE =
  "https://github.com/commonfabric/infra/blob/main/tofu/core-budget/README.md#which-service-used-the-tokens";

const clock = (time: number) => new Date(time).toISOString().slice(11, 16);

const capital = (text: string) => text[0].toUpperCase() + text.slice(1);

/** One finding in each of several hours, one after another. */
interface Stretch {
  first: number;
  last: number;
  written: number;
  finding: HourFinding;
}

/** The findings of `router`, with those of consecutive hours taken together. */
function stretches({ hours }: Router): Stretch[] {
  const found: Stretch[] = [];
  const open = new Map<string, Stretch>();
  for (const report of hours) {
    const { hour, written } = report;
    for (const finding of findingsIn(report)) {
      const key = `${finding.kind} ${finding.about}`;
      const before = open.get(key);
      if (before && before.last + HOUR_MS === hour) {
        Object.assign(before, { last: hour, written, finding });
        continue;
      }
      const stretch = { first: hour, last: hour, written, finding };
      open.set(key, stretch);
      found.push(stretch);
    }
  }
  return found;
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
  const said = Object.entries(CONNECTIONS).flatMap(([field, name]) => {
    const [old, next] = [before.connections[field], now.connections[field]];
    if (old === next) return [];
    return `the limit on ${name} went from ${old ?? "none"} to ${next ?? "none"}`;
  });
  const enforce = now.connections.enforce === true;
  if (enforce !== (before.connections.enforce === true)) {
    said.push(`limits on connections now ${enforce ? "refuse" : "only report"}`);
  }
  const held = before.blocks && blocksAt(before.blocks, now.written).held;
  if (now.blocks && held !== undefined && now.blocks.held !== held) {
    said.push(`the blocks in force went from ${held} to ${now.blocks.held}`);
  }
  return said.length === 0 ? "" : ` ${capital(said.join("; "))}.`;
}

function routerEventsOf(router: Router): UsageEvent[] {
  const where = router.name;
  const events: UsageEvent[] = [];
  for (const { first, last, written, finding } of stretches(router)) {
    // A line of its own says when everything together passed a ceiling.
    const [scope, resource] = finding.about.split(" ");
    if (
      finding.kind === "past" && scope === "everything" &&
      router.ceilingsPassed.some((one) =>
        one.resource === resource && one.hour >= first && one.hour <= last
      )
    ) continue;
    const count = (last - first) / HOUR_MS + 1;
    const when = `from ${clock(first)} to ${clock(last + HOUR_MS)} UTC`;
    const number = finding.number ? ` (${finding.number} in the last hour)` : "";
    const text = count === 1
      ? `${finding.what}, ${when}`
      : `${finding.always} ${
        finding.kind === "near" ? "for" : "in each of"
      } ${count} hours, ${when}${number}`;
    events.push({
      at: written,
      kind: finding.kind === "fault" ? "router" : "limit",
      level: finding.kind === "near" ? "notable" : "look",
      text: `${capital(text)}.`,
      where,
      link: HOURLY_CHARTS,
    });
  }
  for (const { hour, written, resource } of router.ceilingsPassed) {
    events.push({
      at: written,
      kind: "limit",
      level: "look",
      text:
        `All clients together passed the limit on ${resourceName(resource)}. ` +
        `The count starts again at ${clock(hour + HOUR_MS)} UTC.`,
      where,
      link: HOURLY_CHARTS,
    });
  }
  const { started, settingsRead } = router;
  if (started !== undefined) {
    events.push({
      at: started,
      kind: "router",
      level: "notable",
      text: "The router started. Its counts of the hour begin at zero.",
      where,
    });
  }
  const heard = router.hours.at(-1)?.written ?? 0;
  settingsRead.forEach((read, index) => {
    const { result, written } = read;
    // A router that starts says that the file is missing until it arrives.
    const arrival = started !== undefined && written < started + HOUR_MS;
    const until = settingsRead[index + 1]?.written ?? heard;
    if (arrival && result === "applied") return;
    if (arrival && result === "missing" && until < written + HOUR_MS) return;
    const applied = result === "applied";
    events.push({
      at: written,
      kind: "settings",
      level: applied ? "notable" : "look",
      text: applied
        ? `The router took new settings.${
          changes(settingsRead[index - 1], read)
        }`
        : result === "refused"
        ? "The router refused its settings file, which has a fault."
        : `The settings file is ${result}.`,
      where,
    });
  });
  return events;
}

const tokens = (count: number) => `${groupDigits(count)} tokens`;

function ceilingEvent(one: AiCeiling): UsageEvent {
  const who = capital(serviceName(one.service));
  const reached = one.kind === "reached";
  const share = Math.floor(100 * one.tokens / one.ceiling);
  const effect = !reached
    ? ""
    : one.refusing
    ? " Further calls are refused until 00:00 UTC."
    : " The limit only reports, so calls go on.";
  return {
    at: one.at,
    kind: "ai",
    level: reached ? "look" : "notable",
    text: reached
      ? `${who} reached the daily limit of ${tokens(one.ceiling)}.${effect}`
      : `${who} used ${share}% of the daily limit of ${tokens(one.ceiling)}.`,
    where: "AI counter",
    link: WHICH_SERVICE,
  };
}

export function aiEvents(usage: AiUsage): UsageEvent[] {
  const events = usage.ceilings.map(ceilingEvent);
  const where = "AI counter";
  for (const { run, at } of usage.starts) {
    events.push({
      at,
      kind: "ai",
      level: "notable",
      text: "The counter started. Its totals of the day begin at zero.",
      where,
    });
    const last = usage.days.findLast((day) => day.run === run - 1);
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
        ? new Date(day.ends - 1).toISOString().slice(0, 10)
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
  const damaged = [
    ...(routers?.damaged ?? []).map((at) => ({ at, where: "router reports" })),
    ...(ai?.damaged ?? []).map((at) => ({ at, where: "AI counter" })),
  ].map(({ at, where }): UsageEvent => ({
    at,
    kind: where === "AI counter" ? "ai" : "router",
    level: "look",
    text: "A line of a report arrived damaged and was left out.",
    where,
  }));
  return [
    ...(routers?.deployments ?? []).flatMap((one) =>
      one.routers.flatMap(routerEventsOf)
    ),
    ...(ai ? aiEvents(ai) : []),
    ...damaged,
  ].sort((a, b) => b.at - a.at);
}
