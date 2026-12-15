/**
 * Shows how the early testers' onboarding is going: how many testers are at
 * each step and in which state, how long the longest wait has been, and what
 * is wrong with the providers the steps use. The tester onboarding app, in the
 * infra repository's `onboarding/`, pushes a summary whenever it changes.
 *
 * Everyone who can open the dashboard sees this tile, so it reads only the
 * app's summary, which has counts, times and the names of steps, and nothing
 * that says who a tester is.
 */

import { minOf } from "@commonfabric/collections/math";
import { z } from "zod";
import {
  ONBOARDING_APP_STUCK_HOURS,
  ONBOARDING_STUCK_HOURS,
} from "../config.ts";
import { LatestEvent, type OpenStream } from "../latest-event.ts";
import { compactSpan, escapeHtml, friendlyError } from "../lib.ts";
import { stepChart, stepName } from "../onboarding-chart.ts";
import { optionsForProxy, type ProxyFetchInit } from "../tailnet-proxy.ts";
import type { Ctx, Tile, TileView } from "../types.ts";

/** The app's address on the tailnet, unless `ONBOARDING_URL` names another. */
const APP_URL = "https://onboarding.saga-castor.ts.net:8443";

/** Whom a tester waits for: someone at Common Fabric, themself, or the app. */
const TURNS = ["employee", "tester", "app"] as const;

type Turn = typeof TURNS[number];

const count = z.int().nonnegative();
const since = z.iso.datetime().nullable();

/** What the tile reads of the app's summary. */
const summarySchema = z.object({
  /** How many testers wait for whom, and how many are onboarded. */
  testers: z.object({
    employee: count,
    tester: count,
    app: count,
    done: count,
  }),

  /** Since when the tester waiting longest for each has waited. */
  waitingSince: z.object({ employee: since, tester: since, app: since }),
  steps: z.record(z.string(), z.record(z.string(), count)),
  failing: z.array(z.string()),
  notSetUp: z.array(z.string()),
  live: z.record(z.string(), z.enum(["up", "down"])),
}).refine(
  ({ testers, waitingSince }) =>
    TURNS.every((turn) => testers[turn] === 0 || waitingSince[turn] !== null),
  "testers wait, but not since when",
);

type Summary = z.infer<typeof summarySchema>;

/** Returns the value `text` holds as JSON, or `undefined` when it is not JSON. */
function parsed(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
}

/** Returns the tile's view of `summary` at `now`, a time in milliseconds. */
function summaryView(summary: Summary, now: number): TileView {
  const { employee, tester, app, done } = summary.testers;
  const waited = (...turns: Turn[]) => {
    const since = turns.map((turn) => summary.waitingSince[turn])
      .filter((time) => time !== null);
    return since.length > 0
      ? now - minOf(since.map((time) => Date.parse(time)))
      : 0;
  };
  const problems = [
    ...summary.failing.map((id) => `${stepName(id)} failing`),
    ...Object.keys(summary.live).filter((id) => summary.live[id] === "down")
      .map((id) => `${stepName(id)} silent`),
  ];
  const appStuck = app > 0 &&
    waited("app") >= ONBOARDING_APP_STUCK_HOURS * 3_600_000;
  const trouble = problems.length > 1
    ? [`${problems.length} problems`]
    : problems.length === 0 && appStuck
    ? [`app stuck ${compactSpan(waited("app"))}`]
    : problems;
  const underway = tester + app;
  const facts = [
    employee > 0
      ? [
        `${employee} need${employee === 1 ? "s" : ""} staff`,
        `for ${compactSpan(waited("employee"))}`,
      ]
      : [],
    trouble,
    underway > 0
      ? [
        `${underway} onboarding`,
        `longest wait ${compactSpan(waited("tester", "app"))}`,
      ]
      : [],
    done > 0 ? [`${done} onboarded`] : [],
  ].flat();
  const [value = "no testers yet", ...sub] = facts;
  return {
    status: employee > 0 &&
        waited("employee") >= ONBOARDING_STUCK_HOURS * 3_600_000
      ? "bad"
      : employee > 0 || trouble.length > 0
      ? "warn"
      : "good",
    value: escapeHtml(value),
    valueLabel: value,
    sub: sub.slice(0, 2).join(" · "),
    extra: stepChart(summary),
  };
}

/**
 * Creates the tile, which opens the app's stream of summaries through
 * `request`, with a client made by `createHttpClient`, and follows it from its
 * first collection on.
 */
export function createOnboarding(
  request: (url: URL, init: ProxyFetchInit) => Promise<Response> = fetch,
  createHttpClient: typeof Deno.createHttpClient = Deno.createHttpClient,
): Tile {
  const opener = (ctx: Ctx, app: string): OpenStream => {
    const proxy = ctx.env("PROD_PROXY");
    const client = createHttpClient({
      ...(proxy === undefined ? {} : optionsForProxy(proxy)),
      // Over HTTP/2, every request shares one connection, which outlives them.
      // One whose far end has gone would take the request that replaces it.
      http2: false,
    });
    return (signal) =>
      request(new URL("/summary/changes", app), { signal, client });
  };
  let latest: LatestEvent | undefined;
  let summary: Summary | undefined;
  return {
    label: "onboarding",
    intervalMs: 30_000,
    collect(ctx): Promise<TileView> {
      const app = ctx.env("ONBOARDING_URL") ?? APP_URL;
      const events = latest ??= new LatestEvent(opener(ctx, app), () => {
        const { data, problem } = events;
        summary = undefined;
        if (data === undefined) {
          console.error("onboarding: cannot follow the app:", problem);
        } else {
          const read = summarySchema.safeParse(parsed(data));
          summary = read.data;
          // What is wrong with the summary, without quoting it.
          if (read.error) {
            console.error(
              "onboarding: unexpected summary:",
              z.prettifyError(read.error),
            );
          }
        }
        ctx.collectAgain?.();
      });
      events.follow();
      const link = { href: new URL("/", app).href, hint: "testers ↗" };
      const noData = (sub: string): TileView => ({
        ...link,
        status: "unknown",
        value: "no data",
        sub,
      });
      if (events.data === undefined) {
        return Promise.resolve(noData(
          events.problem === undefined
            ? "connecting"
            : friendlyError(events.problem),
        ));
      }
      return Promise.resolve(
        summary
          ? { ...link, ...summaryView(summary, Date.now()) }
          : noData("unexpected answer"),
      );
    },
  };
}

/** The tile that shows how the early testers' onboarding is going. */
export const onboarding = createOnboarding();
