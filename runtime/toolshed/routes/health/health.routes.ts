import { MAX_DOCUMENT_INTEREST_SESSIONS } from "@commonfabric/memory/v2/server";
import { createRoute } from "@hono/zod-openapi";
import * as HttpStatusCodes from "stoker/http-status-codes";
import { jsonContent } from "stoker/openapi/helpers";
import { z } from "zod";
import { HealthResponseSchema } from "./health.handlers.ts";

const tags = ["Health"];

/** Commits over one window of the memory server's commit rates
 * (runtime/memory/v2/commit-rates.ts `CommitWindowCounts`). */
const commitWindowCounts = z.object({
  accepted: z.number().int().nonnegative(),
  rejected: z.number().int().nonnegative(),
  operations: z.number().int().nonnegative(),
});

/** The fields every recorded session report carries, whatever its event
 * (runtime/memory/v2/session-reports.ts `RecordedSessionReport`). */
const sessionReportBase = z.object({
  kind: z.literal("echo-breaker"),
  document: z.object({ id: z.string(), scopeKey: z.string() }),
  action: z.string(),
  at: z.number(),
  space: z.string(),
  session: z.string(),
  principal: z.string().optional(),
});

export const index = createRoute({
  path: "/_health",
  method: "get",
  tags,
  responses: {
    [HttpStatusCodes.OK]: jsonContent(
      HealthResponseSchema,
      "The health status",
    ),
  },
});

/** The body `/api/health/stats` answers with. */
export const StatsResponseSchema = z.object({
  timestamp: z.number(),
  serverStart: z.number(),
  logCounts: z.any(),
  timingStats: z.any(),
  slowQueries: z.array(z.any()),
  // This process's memory, in bytes, as `Deno.memoryUsage()` reports
  // it: `rss` covers the whole process, including a serving loop's
  // worker; the heap figures and `external` cover this thread only.
  processMemory: z.object({
    rss: z.number().int().nonnegative(),
    heapTotal: z.number().int().nonnegative(),
    heapUsed: z.number().int().nonnegative(),
    external: z.number().int().nonnegative(),
  }),
  // The memory server's decoded-document caches, keyed by open space
  // (runtime/memory/v2/engine.ts `DocumentCacheDiagnostics`) —
  // present whenever a memory server is co-hosted in this process.
  documentCaches: z.object({
    totalBudgetBytes: z.number().int().positive(),
    bytes: z.number().int().nonnegative(),
    totalBudgetEvictions: z.number().int().nonnegative(),
    spaces: z.record(
      z.string(),
      z.object({
        hits: z.number().int().nonnegative(),
        heldHits: z.number().int().nonnegative(),
        misses: z.number().int().nonnegative(),
        evictions: z.number().int().nonnegative(),
        superseded: z.number().int().nonnegative(),
        patchReplays: z.number().int().nonnegative(),
        resumes: z.number().int().nonnegative(),
        entries: z.number().int().nonnegative(),
        bytes: z.number().int().nonnegative(),
        budgetBytes: z.number().int().positive(),
        maxEntries: z.number().int().positive(),
        held: z.number().int().nonnegative(),
      }),
    ),
  }).optional(),
  // The memory server's commit rates over the last minute and ten
  // minutes (runtime/memory/v2/commit-rates.ts `CommitRatesReport`)
  // — present whenever a memory server is co-hosted in this process.
  commitRates: z.object({
    storm: z.object({
      commitsPerMinute: z.number().positive(),
      sustainedSeconds: z.number().positive(),
    }),
    activeSpaces: z.number().int().nonnegative(),
    storms: z.number().int().nonnegative(),
    spaces: z.array(
      z.object({
        space: z.string(),
        minute: commitWindowCounts,
        tenMinutes: commitWindowCounts,
        storm: z.object({ since: z.number() }).optional(),
        activeWriters: z.number().int().nonnegative(),
        writers: z.array(
          z.object({
            session: z.string(),
            principal: z.string().optional(),
            minute: commitWindowCounts,
            tenMinutes: commitWindowCounts,
          }),
        ),
      }),
    ),
  }).optional(),
  // What passed between the currency indexes of the spaces the memory
  // server holds (runtime/memory/v2/server.ts `CurrencyDeliveryReport`)
  // — present whenever a memory server is co-hosted in this process.
  currencyDelivery: z.object({
    triggers: z.number().int().nonnegative(),
    pulls: z.number().int().nonnegative(),
    advancesQueued: z.number().int().nonnegative(),
    holds: z.number().int().nonnegative(),
    armed: z.number().int().nonnegative(),
    spaces: z.array(
      z.object({
        space: z.string(),
        origin: z.number().int().positive(),
        hops: z.number().int().positive(),
        laps: z.number().int().nonnegative(),
        circle: z.array(z.string()),
        holds: z.number().int().nonnegative(),
        gapMs: z.number().int().nonnegative(),
        heldUntil: z.number().optional(),
      }),
    ),
  }).optional(),
  // The diagnostics clients reported about their sessions
  // (runtime/memory/v2/session-reports.ts `SessionReportsReport`):
  // the remote-echo breaker's trips and clears since the server
  // started, and the most recent reports in full — present whenever a
  // memory server is co-hosted in this process.
  sessionReports: z.object({
    echoBreaker: z.object({
      trips: z.number().int().nonnegative(),
      clears: z.object({
        convergence: z.number().int().nonnegative(),
        quiet: z.number().int().nonnegative(),
        retired: z.number().int().nonnegative(),
        evicted: z.number().int().nonnegative(),
      }),
    }),
    recent: z.array(
      z.discriminatedUnion("event", [
        sessionReportBase.extend({ event: z.literal("trip") }),
        sessionReportBase.extend({
          event: z.literal("clear"),
          reason: z.enum(["convergence", "quiet", "retired", "evicted"]),
          renewals: z.number().int().nonnegative(),
          trippedMs: z.number().int().nonnegative(),
        }),
      ]),
    ),
  }).optional(),
  // The serving loop's counters (server-execution v2,
  // serving-loop.md §7) — present only in a process that runs the
  // loop (the ON arm), on this thread or in its workers. In workers
  // they are the counters each worker last posted, taken together
  // with the last of each worker that has closed or failed. A worker
  // that fails leaves the others serving; its own spaces are served
  // again once they are placed on another.
  servingLoop: z.any().optional(),
});

export const stats = createRoute({
  path: "/api/health/stats",
  method: "get",
  tags,
  responses: {
    [HttpStatusCodes.OK]: jsonContent(
      StatsResponseSchema,
      "Logger counts and timing statistics",
    ),
  },
});

/**
 * The serving loop's realm's own logger counts and timing statistics, with
 * those of the compile worker its serving runtimes compile in under
 * `compile-worker:` logger names. With the loop in workers,
 * `/api/health/stats` reads this thread's loggers, which hold none of the
 * loop's; this route asks each worker and adds up what they logged, each
 * with its own compile worker's, so an answer waits for each worker's turn,
 * which is why it is not part of `stats`.
 */
export const servingLoopRealm = createRoute({
  path: "/api/health/serving-loop-realm",
  method: "get",
  tags,
  responses: {
    [HttpStatusCodes.OK]: jsonContent(
      z.object({
        timestamp: z.number(),
        loggerCounts: z.any(),
        timingStats: z.any(),
      }),
      "The serving loop's realm's logger counts and timing statistics",
    ),
    [HttpStatusCodes.NOT_FOUND]: jsonContent(
      z.object({ error: z.string() }),
      "No serving loop runs in this process",
    ),
    [HttpStatusCodes.SERVICE_UNAVAILABLE]: jsonContent(
      z.object({ error: z.string() }),
      "The serving loop's workers are not serving",
    ),
  },
});

export const dash = createRoute({
  path: "/api/health/dash",
  method: "get",
  tags,
  responses: {
    [HttpStatusCodes.OK]: {
      content: {
        "text/html": {
          schema: z.any().describe("Health dashboard HTML page"),
        },
      },
      description: "Health dashboard",
    },
  },
});

/** The memory one isolate holds after a full collection, in bytes. */
const collectedMemorySchema = z.object({
  heapUsed: z.number().int().nonnegative(),
  external: z.number().int().nonnegative(),
});

/**
 * The memory this process's threads hold after a full garbage collection of
 * each: the thread that answers, and the serving loop's workers where the
 * loop runs in them, one by one under `servingLoopWorkers` with the spaces
 * placed on each, and added up under `servingLoopWorker`. Unlike `processMemory` on `/api/health/stats`, a reading does
 * not depend on when the collector last ran, so two readings differ by what
 * the server retained between them. Collecting pauses each thread it
 * measures, so the route answers only on a server started with
 * `EXPOSE_GC=true`.
 */
export const collectedMemory = createRoute({
  path: "/api/health/collected-memory",
  method: "get",
  tags,
  responses: {
    [HttpStatusCodes.OK]: jsonContent(
      z.object({
        timestamp: z.number(),
        mainThread: collectedMemorySchema,
        servingLoopWorker: collectedMemorySchema.optional(),
        servingLoopWorkers: z.array(
          collectedMemorySchema.extend({ spaces: z.array(z.string()) }),
        ).optional(),
      }),
      "The memory each thread holds after a full collection",
    ),
    [HttpStatusCodes.NOT_FOUND]: jsonContent(
      z.object({ error: z.string() }),
      "This server was started without EXPOSE_GC=true",
    ),
    [HttpStatusCodes.SERVICE_UNAVAILABLE]: jsonContent(
      z.object({ error: z.string() }),
      "The serving loop's workers are not serving",
    ),
  },
});

/** On-demand attribution of one content-addressed document to retained sessions. */
export const documentInterests = createRoute({
  path: "/api/health/document-interests",
  method: "get",
  tags,
  request: {
    query: z.object({
      space: z.string().min(1).max(1024),
      id: z.string().startsWith("cid:").min(5).max(4096),
      branch: z.string().max(1024).default(""),
      // Bound HTTP input before dispatch; the inspector also guards direct calls.
      limit: z.coerce.number().int().min(1)
        .max(MAX_DOCUMENT_INTEREST_SESSIONS)
        .default(MAX_DOCUMENT_INTEREST_SESSIONS),
    }),
  },
  responses: {
    [HttpStatusCodes.OK]: jsonContent(
      z.object({
        timestamp: z.number(),
        space: z.string(),
        id: z.string(),
        branch: z.string(),
        scope: z.literal("space"),
        totalMatches: z.number().int().nonnegative(),
        truncated: z.boolean(),
        sessions: z.array(z.object({
          sessionId: z.string(),
          client: z.object({
            application: z.string().regex(/^[\x20-\x7e]{1,64}$/),
            gitSha: z.string().regex(/^[a-f0-9]{40}$/).nullable(),
            instanceId: z.string().regex(/^[A-Za-z0-9_-]{1,128}$/),
            generation: z.number().int().positive().max(
              Number.MAX_SAFE_INTEGER,
            ).optional(),
            startedAt: z.number().int().nonnegative().max(
              Number.MAX_SAFE_INTEGER,
            ),
          }).nullable(),
          principal: z.string().nullable(),
          actingPrincipal: z.string().nullable(),
          connectionId: z.string().nullable(),
          expiresAt: z.number().nullable(),
          expired: z.boolean(),
          watchCount: z.number().int().nonnegative(),
          directWatchCount: z.number().int().nonnegative(),
          cached: z.boolean(),
          graphCount: z.number().int().nonnegative(),
          viewDemandCached: z.boolean(),
          viewDemandGraphCount: z.number().int().nonnegative(),
        })).max(MAX_DOCUMENT_INTEREST_SESSIONS),
      }),
      "Session metadata for one document; no document contents or tokens",
    ),
    [HttpStatusCodes.SERVICE_UNAVAILABLE]: jsonContent(
      z.object({ error: z.string() }),
      "No memory server is registered in this process",
    ),
  },
});

export type IndexRoute = typeof index;
export type StatsRoute = typeof stats;
export type ServingLoopRealmRoute = typeof servingLoopRealm;
export type CollectedMemoryRoute = typeof collectedMemory;
export type DashRoute = typeof dash;

/** Handler contract for the document-interest diagnostic. */
export type DocumentInterestsRoute = typeof documentInterests;
