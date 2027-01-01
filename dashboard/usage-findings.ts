/**
 * What the usage tile and its pages were made from, and what of it is near a
 * limit, past one, or wrong with the reports.
 */

import {
  aiDays,
  aiToday,
  type AiUsage,
  ALERT_TEST,
  serviceName,
} from "./ai-usage.ts";
import { USAGE_NEAR } from "./config.ts";
import {
  type AllUsage,
  type Finding,
  FINDING_KINDS,
  findings,
  findingStatus,
  type Router,
  type RouterUsage,
} from "./router-usage.ts";
import type { ReadFailure } from "./router-usage-page.ts";
import { groupDigits } from "./tile-render-values.ts";
import { clock } from "./usage-events.ts";
import { connectionsRefuse } from "./usage-refusals.ts";

/** What the tile last read, and why it could not read the rest. */
export interface UsageRead {
  routers?: AllUsage;
  ai?: AiUsage;
  routersFailure?: ReadFailure;
  aiFailure?: ReadFailure;
}

/**
 * The routers of `read`. A router writes a line on its settings only when they
 * change, so these come from the whole history.
 */
export function routersOf({ routers }: UsageRead): Router[] {
  if (!routers) return [];
  const all = ({ deployments }: RouterUsage) =>
    deployments.flatMap((one) => one.routers);
  const read = new Map(
    all(routers.history).map((one) => [one.name, one.settingsRead]),
  );
  return all(routers).map((one) => (
    { ...one, settingsRead: read.get(one.name) ?? [] }
  ));
}

/**
 * What the AI counter's totals say is near a ceiling now, or past one. The
 * counter compares a ceiling with its present run. A ceiling that an earlier run
 * reached today still counts, unless the day's tokens are below the present one.
 */
function aiFindings(usage: AiUsage, now: number): Finding[] {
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
  // A refusal by a limit is told with the other refusals.
  const all = routersOf({ routers });
  const reports = ({ topic, router, hour }: Finding) => {
    if (topic !== "connections") return true;
    const of = all.find(({ name }) => name === router);
    const report = of?.hours.find((one) => one.hour === hour);
    return !of || !report || !connectionsRefuse(of, report.written);
  };
  return [
    ...(routers ? findings(routers, now).filter(reports) : []),
    ...(ai ? aiFindings(ai, now) : []),
  ].sort((a, b) =>
    Number(findingStatus(b) === "bad") - Number(findingStatus(a) === "bad") ||
    FINDING_KINDS.indexOf(a.kind) - FINDING_KINDS.indexOf(b.kind)
  );
}
