/**
 * Empirical performance, scale-invariance, memory, and disk benchmark suite
 * (`runFaithfulPatternsBenchmark`) across all 6 pure `.tsx` Common Fabric
 * pattern modules (`patterns/{profile-home,topics,topic-detail,lunch-poll,
 * fabrichat-manager,fabrichat-room}.tsx`) mounted directly in `SpaceHost` over
 * on-disk SQLite WAL stores with zero host-side app wrapper code.
 */

import { dirname, fromFileUrl, join } from "@std/path";

import {
  ALICE_DEMO_DID,
  BOB_DEMO_DID,
  CHARLIE_DEMO_DID,
  importTopicsSnapshotIntoSpace,
  parseTopicsBoardSnapshot,
  resolveLocalTopicsSnapshotPath,
  type TopicsBoardSnapshot,
  VISITOR_DEMO_DID,
} from "../demo/seed.ts";
import { PUBLIC_CONF_ID } from "../src/cfc/mod.ts";
import { compilePatternSource } from "../src/compiler/mod.ts";
import {
  makeEntityCapRef,
  mintEntityId,
  type SeedTupleEntry,
  SpaceHost,
} from "../src/runtime/mod.ts";
import { createWorkCounters, type PlanBundle } from "../src/types.ts";
import { getCompiledRuntimeWasmPath } from "../src/vm/mod.ts";
import type { ProcessMemorySnapshot } from "./heap-profile-slice.ts";

const PACKAGE_ROOT = join(dirname(fromFileUrl(import.meta.url)), "..");
const TEXT_ENCODER = new TextEncoder();

const PATTERN_FILES = [
  "patterns/profile-home.tsx",
  "patterns/topics.tsx",
  "patterns/topic-detail.tsx",
  "patterns/lunch-poll.tsx",
  "patterns/fabrichat-manager.tsx",
  "patterns/fabrichat-room.tsx",
] as const;

let cachedLocalSnapshot:
  | {
    readonly path: string;
    readonly snapshot: TopicsBoardSnapshot;
    readonly rawBytes: number;
  }
  | undefined;

/**
 * Builds a deterministic, privacy-safe synthetic {@link TopicsBoardSnapshot}
 * containing `topicCount` topics (`>= 50`), retracted/edited comments and
 * links, a heavy living document (`top/45`), and a high-fan-in hub (`top/42`).
 */
export function buildSyntheticTopicsBoardSnapshot(
  topicCount = 250,
): TopicsBoardSnapshot {
  const count = Math.max(50, Math.floor(topicCount));
  const authors = [
    { kind: "person", name: "Alice Chen", principalDid: ALICE_DEMO_DID },
    { kind: "person", name: "Bob Rivera", principalDid: BOB_DEMO_DID },
    { kind: "person", name: "Charlie Kim", principalDid: CHARLIE_DEMO_DID },
    { kind: "agent", name: "synthesis-agent", principalDid: ALICE_DEMO_DID },
  ] as const;

  const topics = [];
  for (let n = 1; n <= count; n++) {
    const id = `top/${n}`;
    const padded = String(n).padStart(8, "0");
    const address = `/of:fid1:syntheticTopicPieceEntityAddress_${padded}`;
    const author = authors[n % authors.length]!;
    const isHub = n === 42;
    const isHeavy = n === 45;
    const refsHub = !isHub && n % 6 === 0;
    const baseHour = 1_765_000_000 + n * 120;
    const createdAt = new Date(baseHour * 1000).toISOString();

    const bodyParagraph = isHeavy
      ? Array.from(
        { length: 40 },
        (_, idx) =>
          `Section ${idx + 1}: Synthetic living architecture specification ` +
          `paragraph for ${id} referencing @top/42 and @top/${(idx % 20) + 1}.`,
      ).join("\n\n")
      : refsHub
      ? `Follow-up note for ${id} building on @top/42 with bounded O(K) pulls.`
      : `Synthetic topic living document body for ${id}.`;

    const commentTargetCount = isHeavy ? 60 : (n % 5 === 0 ? 4 : 1);
    const comments = [];
    for (let c = 0; c < commentTargetCount; c++) {
      const cAuthor = authors[(n + c) % authors.length]!;
      const cTime = new Date((baseHour + 30 + c * 10) * 1000).toISOString();
      const mentionSuffix = (!isHub && c === 0 && n % 8 === 0)
        ? " Cross-checking @top/42."
        : "";
      comments.push({
        id: `syn-cmt-${n}-${c + 1}`,
        body: `Progress comment #${c + 1} on ${id}.${mentionSuffix}`,
        author: cAuthor,
        createdAt: cTime,
        ...(c === 1 && isHeavy ? { editedAt: cTime } : {}),
        ...(c === 2 && isHeavy ? { removedAt: cTime } : {}),
      });
    }

    const linkTargetCount = isHeavy ? 12 : (n % 3 === 0 ? 2 : 1);
    const links = [];
    for (let l = 0; l < linkTargetCount; l++) {
      const lTime = new Date((baseHour + 15 + l * 5) * 1000).toISOString();
      links.push({
        id: `syn-link-${n}-${l + 1}`,
        kind: l % 2 === 0 ? "pr" : "web",
        url: `https://example.org/commonfabric/topics/${n}/link/${l + 1}`,
        label: `Reference #${l + 1} for ${id}`,
        addedBy: author,
        addedAt: lTime,
        ...(l === 1 && n % 9 === 0 ? { removedAt: lTime } : {}),
      });
    }

    const lastActivityAt = new Date(
      (baseHour + 60 + commentTargetCount * 10) * 1000,
    ).toISOString();
    topics.push({
      id,
      numericId: n,
      address,
      title: isHub
        ? "Synthetic Hub Architecture Topic"
        : isHeavy
        ? "Synthetic High-Activity Living Specification"
        : `Synthetic Topic ${id}`,
      body: bodyParagraph,
      author,
      createdAt,
      lastActivityAt,
      links,
      comments,
      mentions: (!isHub && n % 7 === 0) ? ["top/42"] : [],
      confidentiality: "public",
    });
  }

  return parseTopicsBoardSnapshot({
    spaceDid: "did:key:space:synthetic-topics-benchmark",
    boardPieceId: "of:fid1:syntheticTopicsBoardRootPiece_00000001",
    capturedAt: "2026-12-09T00:00:00.000Z",
    topicCount: count,
    maxNumericId: count,
    topics,
  });
}

/**
 * Loads the untracked local `~/cf-snapshots/topics-board-snapshot.json` file if
 * present and readable, otherwise returns a deterministic synthetic snapshot.
 */
export async function loadTopicsBoardSnapshot(
  fallbackCount = 250,
): Promise<{
  readonly source: "local-snapshot" | "synthetic";
  readonly snapshot: TopicsBoardSnapshot;
  readonly rawBytes: number;
}> {
  if (cachedLocalSnapshot !== undefined) {
    return {
      source: "local-snapshot",
      snapshot: cachedLocalSnapshot.snapshot,
      rawBytes: cachedLocalSnapshot.rawBytes,
    };
  }
  const path = resolveLocalTopicsSnapshotPath();
  if (path !== undefined) {
    try {
      const rawText = await Deno.readTextFile(path);
      const snapshot = parseTopicsBoardSnapshot(JSON.parse(rawText));
      const rawBytes = TEXT_ENCODER.encode(rawText).byteLength;
      cachedLocalSnapshot = { path, snapshot, rawBytes };
      return { source: "local-snapshot", snapshot, rawBytes };
    } catch {
      // Fall back to deterministic synthetic board when absent or sandboxed.
    }
  }
  const snapshot = buildSyntheticTopicsBoardSnapshot(fallbackCount);
  const rawBytes = TEXT_ENCODER.encode(JSON.stringify(snapshot)).byteLength;
  return { source: "synthetic", snapshot, rawBytes };
}

/** Millisecond latency summary (`median`, `p95`, `min`, `max`). */
export interface FaithfulLatencyMs {
  /** Number of warm samples collected. */
  readonly sampleCount: number;

  /** Sample median in milliseconds. */
  readonly medianMs: number;

  /** Nearest-rank 95th-percentile latency in milliseconds. */
  readonly p95Ms: number;

  /** Minimum sample latency in milliseconds. */
  readonly minMs: number;

  /** Maximum sample latency in milliseconds. */
  readonly maxMs: number;
}

/** Microsecond latency summary (`median`, `p95`, `min`, `max`). */
export interface FaithfulLatencyUs {
  /** Number of warm samples collected. */
  readonly sampleCount: number;

  /** Sample median in microseconds. */
  readonly medianUs: number;

  /** Nearest-rank 95th-percentile latency in microseconds. */
  readonly p95Us: number;

  /** Minimum sample latency in microseconds. */
  readonly minUs: number;

  /** Maximum sample latency in microseconds. */
  readonly maxUs: number;
}

/** Compilation and `.wasm` verification metrics for one `.tsx` pattern module. */
export interface FaithfulModuleCompileMetrics {
  /** Relative `.tsx` pattern file path. */
  readonly file: string;

  /** Pattern name emitted on `PlanBundle.patternName`. */
  readonly patternName: string;

  /** UTF-8 source byte length. */
  readonly sourceBytes: number;

  /** Ahead-of-time compile duration in milliseconds. */
  readonly compileMs: number;

  /** Safe-Rust `.wasm` `PlanVerifier` duration across all functions (`µs`). */
  readonly wasmVerifyUs: number;

  /** Count of lowered `TypedSsaFunction`s. */
  readonly loweredFunctions: number;

  /** Count of unlowered `LegacyCompartmentNode`s (`0` for pure `.wasm`). */
  readonly legacyNodeCount: number;

  /** Whether 100% of `TypedSsaFunction`s passed `.wasm` verification. */
  readonly allFunctionsVerified: boolean;
}

/** Aggregated compiler and `.wasm` verification benchmark section. */
export interface FaithfulCompilerBenchmarkSection {
  /** Per-module compilation metrics across all 6 `.tsx` patterns. */
  readonly modules: readonly FaithfulModuleCompileMetrics[];

  /** Total compile time across all 6 `.tsx` patterns (`ms`). */
  readonly totalCompileMs: number;

  /** Total `.wasm` verification time across all lowered functions (`µs`). */
  readonly totalWasmVerifyUs: number;

  /** Total lowered `TypedSsaFunction` count across all 6 `.tsx` patterns. */
  readonly totalLoweredFunctions: number;
}

/** Topics board snapshot, query, CFC §8.17, and `O(K)` invariance metrics. */
export interface FaithfulTopicsBenchmarkSection {
  /** Imported board dataset summary. */
  readonly dataset: {
    readonly source: "local-snapshot" | "synthetic";
    readonly topicCount: number;
    readonly maxNumericId: number;
    readonly importedLinks: number;
    readonly importedComments: number;
    readonly totalCrossrefs: number;
    readonly importMs: number;
    readonly sqliteWalDiskBytesAfterImport: number;
  };

  /** Top `K = 50` active board window pull (`activeTopicsWindow`). */
  readonly activeBoardOpenK50: {
    readonly windowSize: number;
    readonly latencyMs: FaithfulLatencyMs;
  };

  /** Heaviest topic (`top/45`) detail + comments + links open latency. */
  readonly heaviestTopicOpen: {
    readonly topicId: string;
    readonly commentCount: number;
    readonly linkCount: number;
    readonly latencyUs: FaithfulLatencyUs;
  };

  /** Hub topic (`top/42`) inbound backlinks + CFC §8.17 `fail` vs `cleared`. */
  readonly hubBacklinks: {
    readonly hubTopicId: string;
    readonly publicInboundBacklinkCount: number;
    readonly charlieTeamEngFailStatus: "ok" | "refused";
    readonly charlieSkipAuditEmitted: boolean;
    readonly latencyUs: FaithfulLatencyUs;
  };

  /** Live `.wasm` `submitTopic` sequence continuation (`top/<max+1>`). */
  readonly liveMutations: {
    readonly firstAllocatedEntityId: string;
    readonly firstAllocatedDisplayId: string;
    readonly submitLatencyMs: FaithfulLatencyMs;
  };

  /** `O(K)` history invariance after seeding `+archivedSeedCount` older topics. */
  readonly historyInvariance: {
    readonly expandedTopicCount: number;
    readonly topActiveIdUnchanged: boolean;
    readonly boardOpenAfterMs: FaithfulLatencyMs;
    readonly detailOpenAfterUs: FaithfulLatencyUs;
  };
}

/** Cozy Lunch Poll `DemandIvmEngine` & `#now` rollover benchmark section. */
export interface FaithfulLunchPollBenchmarkSection {
  /** Single keyed `.wasm` vote cast, recast, and same-day toggle metrics. */
  readonly keyedSingleVote: {
    readonly castMs: FaithfulLatencyMs;
    readonly recastRowsVisited: number;
    readonly clearRowsVisited: number;
  };

  /** `10` voters x `10` options (`100` durable `.wasm` vote waves). */
  readonly burst10x10: {
    readonly waveCount: number;
    readonly totalMs: number;
    readonly perWaveMedianMs: number;
  };

  /** Zero-WAL civil-day rollover invariance across `100` vs `10,000` votes. */
  readonly timezoneRolloverInvariance: {
    readonly votesAtLargeScale: number;
    readonly walWritesAt100: number;
    readonly walWritesAt10k: number;
    readonly rankedEvalAt10kMs: FaithfulLatencyMs;
  };

  /** Negative CFC & integrity checks verified inside `.wasm`. */
  readonly cfcIntegrity: {
    readonly unprofiledJoinRejected: boolean;
    readonly nonHostAdminRejected: boolean;
    readonly voteForgeryRejected: boolean;
  };
}

/** `ProfileHome` and `FabriChat` CFC security and `O(K)` scaling section. */
export interface FaithfulFabriChatAndProfileSection {
  /** `ProfileHome` CFC integrity, Loom floor, and `.uhot` isolation checks. */
  readonly profileHome: {
    readonly foreignSpoofRejected: boolean;
    readonly selfAssertedIdentityRejected: boolean;
    readonly ownerPrivateBoundaryRefused: boolean;
    readonly shareInboxCrossUserIsolated: boolean;
  };

  /** `FabriChat` `.wasm` handlers, CFC checks, and `100` vs `10,000` room open. */
  readonly fabriChat: {
    readonly firstMessageEntityId: string;
    readonly unreviewedGestureRejected: boolean;
    readonly nonOwnerAddMemberRejected: boolean;
    readonly invalidEmojiRejected: boolean;
    readonly directCrossObliterateRejected: boolean;
    readonly extractedTopicMentionVerified: boolean;
    readonly visibleCountAt100: number;
    readonly visibleCountAt10k: number;
    readonly roomOpenAt100Ms: FaithfulLatencyMs;
    readonly roomOpenAt10kMs: FaithfulLatencyMs;
  };
}

/** Process memory, `.wasm` linear memory, and SQLite WAL disk summary. */
export interface FaithfulMemoryAndDiskSection {
  /** Process memory snapshot at benchmark completion. */
  readonly processMemory: ProcessMemorySnapshot;

  /** Shared `.wasm` binary size in bytes. */
  readonly wasmBinaryBytes: number;

  /** Current `.wasm` linear memory size in bytes. */
  readonly wasmLinearMemoryBytes: number;

  /** Growth in `.wasm` linear memory across the benchmark run (`0` expected). */
  readonly wasmLinearMemoryGrowthBytes: number;

  /** Total on-disk SQLite database + WAL bytes across mounted spaces. */
  readonly totalSqliteDiskBytes: number;
}

/** Options accepted by {@link runFaithfulPatternsBenchmark}. */
export interface FaithfulPatternsBenchmarkOptions {
  /** Optional pre-parsed snapshot override (loads local or synthetic if omitted). */
  readonly snapshot?: TopicsBoardSnapshot;

  /** Number of timing samples per operation (`>= 3`, `7` default). */
  readonly sampleIterations?: number;

  /** Count of older archived topics added for `O(K)` invariance (`1_000` default). */
  readonly archivedSeedCount?: number;

  /** Optional progress callback invoked after each benchmark phase completes. */
  readonly onPhase?: (phase: string, elapsedMs: number) => void;
}

/** Complete report returned by {@link runFaithfulPatternsBenchmark}. */
export interface FaithfulPatternsBenchmarkReport {
  /** Compiler and `.wasm` `PlanVerifier` metrics for all 6 `.tsx` patterns. */
  readonly compiler: FaithfulCompilerBenchmarkSection;

  /** `Topics` snapshot, backlinks, and `O(K)` history invariance metrics. */
  readonly topics: FaithfulTopicsBenchmarkSection;

  /** `LunchPoll` vote burst, civil-day rollover, and CFC checks. */
  readonly lunchPoll: FaithfulLunchPollBenchmarkSection;

  /** `ProfileHome` and `FabriChat` CFC security and `10,000`-message scaling. */
  readonly fabriChatAndProfile: FaithfulFabriChatAndProfileSection;

  /** V8 heap, `.wasm` linear memory, and SQLite WAL disk metrics. */
  readonly memoryAndDisk: FaithfulMemoryAndDiskSection;
}

function summarizeMs(samples: readonly number[]): FaithfulLatencyMs {
  const sorted = [...samples].sort((a, b) => a - b);
  const n = sorted.length;
  const mid = Math.floor(n / 2);
  const medianMs = n % 2 === 1
    ? sorted[mid]!
    : (sorted[mid - 1]! + sorted[mid]!) / 2;
  const p95Idx = Math.min(n - 1, Math.max(0, Math.ceil(n * 0.95) - 1));
  return {
    sampleCount: n,
    medianMs,
    p95Ms: sorted[p95Idx]!,
    minMs: sorted[0] ?? 0,
    maxMs: sorted[n - 1] ?? 0,
  };
}

function summarizeUs(samplesUs: readonly number[]): FaithfulLatencyUs {
  const sorted = [...samplesUs].sort((a, b) => a - b);
  const n = sorted.length;
  const mid = Math.floor(n / 2);
  const medianUs = n % 2 === 1
    ? sorted[mid]!
    : (sorted[mid - 1]! + sorted[mid]!) / 2;
  const p95Idx = Math.min(n - 1, Math.max(0, Math.ceil(n * 0.95) - 1));
  return {
    sampleCount: n,
    medianUs,
    p95Us: sorted[p95Idx]!,
    minUs: sorted[0] ?? 0,
    maxUs: sorted[n - 1] ?? 0,
  };
}

function statSqliteDiskBytes(dbPath: string): number {
  let total = 0;
  for (const suffix of ["", "-wal", "-shm"]) {
    try {
      total += Deno.statSync(`${dbPath}${suffix}`).size;
    } catch {
      // Optional WAL/SHM sidecar may not exist after checkpoint.
    }
  }
  return total;
}

function captureProcessMemory(): ProcessMemorySnapshot {
  const g = globalThis as unknown as { readonly gc?: () => void };
  if (typeof g.gc === "function") {
    g.gc();
    g.gc();
  }
  const m = Deno.memoryUsage();
  return {
    rssBytes: m.rss,
    heapTotalBytes: m.heapTotal,
    heapUsedBytes: m.heapUsed,
    externalBytes: m.external,
  };
}

/**
 * Executes the full pure-TSX pattern benchmark across `ProfileHome`, `Topics`,
 * `TopicDetail`, `LunchPoll`, `FabriChatManager`, and `FabriChatRoom`.
 */
export async function runFaithfulPatternsBenchmark(
  options: FaithfulPatternsBenchmarkOptions = {},
): Promise<FaithfulPatternsBenchmarkReport> {
  const sampleCount = Math.max(3, options.sampleIterations ?? 7);
  const archivedSeedCount = Math.max(100, options.archivedSeedCount ?? 1_000);
  const tempDir = await Deno.makeTempDir({ prefix: "cf-pure-tsx-bench-" });
  let phaseT0 = performance.now();
  const markPhase = (name: string): void => {
    const now = performance.now();
    options.onPhase?.(name, now - phaseT0);
    phaseT0 = now;
  };

  const host = await SpaceHost.create();
  const wasmEngine = host.wasmEngine;

  try {
    // 1. Compile and .wasm-verify all 6 pure .tsx pattern modules.
    const compiledBundles = new Map<string, PlanBundle>();
    const moduleMetrics: FaithfulModuleCompileMetrics[] = [];
    let totalCompileMs = 0;
    let totalWasmVerifyUs = 0;
    let totalLoweredFunctions = 0;

    for (const relFile of PATTERN_FILES) {
      const sourceText = await Deno.readTextFile(join(PACKAGE_ROOT, relFile));
      const sourceBytes = TEXT_ENCODER.encode(sourceText).byteLength;

      const t0 = performance.now();
      const bundle = compilePatternSource({ file: relFile, sourceText });
      const compileMs = performance.now() - t0;

      const tv0 = performance.now();
      let allVerified = bundle.diagnostics.every((d) => d.severity !== "error");
      for (const fn of bundle.functions) {
        const res = wasmEngine.verifyFunction(fn);
        if (!res.ok) {
          allVerified = false;
        }
      }
      const wasmVerifyUs = (performance.now() - tv0) * 1000;

      compiledBundles.set(relFile, bundle);
      totalCompileMs += compileMs;
      totalWasmVerifyUs += wasmVerifyUs;
      totalLoweredFunctions += bundle.functions.length;
      moduleMetrics.push({
        file: relFile,
        patternName: bundle.patternName,
        sourceBytes,
        compileMs,
        wasmVerifyUs,
        loweredFunctions: bundle.functions.length,
        legacyNodeCount: bundle.legacyNodes.length,
        allFunctionsVerified: allVerified && bundle.legacyNodes.length === 0,
      });
    }
    markPhase("1.compile-and-verify-6-modules");

    const dbPaths = {
      profiles: join(tempDir, "profiles.sqlite"),
      topics: join(tempDir, "topics.sqlite"),
      lunch: join(tempDir, "lunch.sqlite"),
      chat: join(tempDir, "chat.sqlite"),
    };

    try {
      host.setPrincipalClearance(ALICE_DEMO_DID, ["team-eng", "owner-private"]);
      host.setPrincipalClearance(BOB_DEMO_DID, ["team-eng", "owner-private"]);
      host.setPrincipalClearance(CHARLIE_DEMO_DID, ["owner-private"]);
      host.setPrincipalClearance(VISITOR_DEMO_DID, []);

      await host.mountSpace({
        spaceId: "profiles",
        spaceDid: "did:key:space:bench-profiles",
        bundle: compiledBundles.get("patterns/profile-home.tsx")!,
        dbPath: dbPaths.profiles,
      });
      await host.mountSpace({
        spaceId: "topics",
        spaceDid: "did:key:space:bench-topics",
        bundle: compiledBundles.get("patterns/topics.tsx")!,
        dbPath: dbPaths.topics,
        wishMap: { "#profile": "profiles" },
      });
      await host.mountSpace({
        spaceId: "lunch-poll",
        spaceDid: "did:key:space:bench-lunch",
        bundle: compiledBundles.get("patterns/lunch-poll.tsx")!,
        dbPath: dbPaths.lunch,
        wishMap: { "#profile": "profiles" },
      });
      await host.mountSpace({
        spaceId: "fabrichat",
        spaceDid: "did:key:space:bench-chat",
        bundle: compiledBundles.get("patterns/fabrichat-room.tsx")!,
        dbPath: dbPaths.chat,
        wishMap: { "#profile": "profiles" },
      });

      // Seed core profiles via .wasm handlers.
      for (
        const [did, name, avatar] of [
          [ALICE_DEMO_DID, "Alice Chen", "🧭"],
          [BOB_DEMO_DID, "Bob Rivera", "🛠️"],
          [CHARLIE_DEMO_DID, "Charlie Kim", "🌿"],
        ] as const
      ) {
        host.dispatchHandler("profiles", "createProfile", {
          callerDid: did,
          args: { name, avatar, bio: "Benchmark participant" },
        });
      }

      // 2. Topics Snapshot Import, Queries, CFC §8.17, and O(K) Invariance.
      const loadedSnap = options.snapshot !== undefined
        ? {
          source: "synthetic" as const,
          snapshot: options.snapshot,
        }
        : await loadTopicsBoardSnapshot(250);

      const topicsRuntime = host.getSpace("topics");
      const tImp0 = performance.now();
      const impSummary = importTopicsSnapshotIntoSpace(
        host,
        topicsRuntime,
        loadedSnap.snapshot,
      );
      const importMs = performance.now() - tImp0;
      const sqliteWalDiskBytesAfterImport = statSqliteDiskBytes(dbPaths.topics);
      markPhase("2a.mount-and-import-topics");

      const boardSamplesMs: number[] = [];
      let windowSize = 0;
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        const res = host.queryView("topics", "activeTopicsWindow", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
        });
        boardSamplesMs.push(performance.now() - t0);
        windowSize = res.records.length;
      }

      const heavyId = "top/45";
      const heavySamplesUs: number[] = [];
      let heavyCommentCount = 0;
      let heavyLinkCount = 0;
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        const detail = host.queryView("topics", "selectedTopicView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
          params: { topicId: heavyId },
        });
        const cmts = host.queryView("topics", "topicCommentsView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
          params: { topicId: heavyId },
        });
        const lnks = host.queryView("topics", "topicLinksView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
          params: { topicId: heavyId },
        });
        heavySamplesUs.push((performance.now() - t0) * 1000);
        if (detail.records.length > 0) {
          heavyCommentCount = cmts.records.length;
          heavyLinkCount = lnks.records.length;
        }
      }

      // Hub backlinks on top/42 + confidential team-eng backlink test.
      const hubTopicId = "top/42";
      const publicInboundBefore = host.queryView(
        "topics",
        "topicInboundRefsView",
        {
          viewerDid: CHARLIE_DEMO_DID,
          rowMode: "cleared",
          params: { topicId: hubTopicId },
        },
      ).records.length;

      const submitSamplesMs: number[] = [];
      let firstAllocatedEntityId = "";
      const expectedFirstNum = impSummary.maxNumericId + 1;
      for (let i = 0; i < sampleCount; i++) {
        const isTeam = i === 0;
        const t0 = performance.now();
        const res = host.dispatchHandler("topics", "submitTopic", {
          callerDid: isTeam ? BOB_DEMO_DID : ALICE_DEMO_DID,
          nowMs: 1_766_000_000_000 + i * 1000,
          args: {
            title: isTeam
              ? "Confidential Team Note Referencing Hub"
              : `Live Benchmark Topic #${i + 1}`,
            body: `Follow-up note referencing @${hubTopicId}.`,
            isTeamOnly: isTeam,
          },
        });
        submitSamplesMs.push(performance.now() - t0);
        if (i === 0) {
          firstAllocatedEntityId = String(res.returnValue);
        }
      }

      const firstAllocatedDisplayId = `top/${expectedFirstNum}`;
      const hubSamplesUs: number[] = [];
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        host.queryView("topics", "topicInboundRefsView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
          params: { topicId: hubTopicId },
        });
        hubSamplesUs.push((performance.now() - t0) * 1000);
      }

      const charlieFail = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: CHARLIE_DEMO_DID,
        rowMode: "fail",
        params: { topicId: hubTopicId },
      });
      const charlieCleared = host.queryView("topics", "topicInboundRefsView", {
        viewerDid: CHARLIE_DEMO_DID,
        rowMode: "cleared",
        params: { topicId: hubTopicId },
      });

      const topBeforeArchive = String(
        host.queryView("topics", "activeTopicsWindow", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
        }).records[0]?.entityId ?? "",
      );

      // Seed +archivedSeedCount older historical topics and re-measure O(K).
      const topicsSchema = topicsRuntime.bundle.relations.find(
        (r) => r.name === "topics",
      )!;
      const archivedEntries: SeedTupleEntry[] = [];
      const baseNum = impSummary.maxNumericId + sampleCount + 100;
      for (let a = 0; a < archivedSeedCount; a++) {
        const num = baseNum + a;
        const eid = mintEntityId(
          wasmEngine,
          topicsRuntime.spaceDid,
          `arch:${num}`,
          num,
        );
        archivedEntries.push({
          relation: topicsSchema.relationId,
          primaryKey: eid,
          actorDid: ALICE_DEMO_DID,
          confId: PUBLIC_CONF_ID,
          values: {
            entityId: eid,
            numericId: BigInt(num),
            shortName: String(num),
            topicCap: makeEntityCapRef({
              spaceDid: topicsRuntime.spaceDid,
              entityId: eid,
              right: "read",
            }),
            title: `Historical Archived Topic ${num}`,
            body: "Older history entry below the active K=50 frontier.",
            authorDid: ALICE_DEMO_DID,
            authorName: "Alice Chen",
            authorKind: "person",
            createdAt: "2024-01-01T00:00:00Z",
            lastActivityAt: "2024-01-01T00:00:00Z",
            lastActivitySeq: BigInt(1_704_067_200_000 + a),
            titleUpdatedBy: "",
            titleUpdatedAt: "",
            bodyUpdatedBy: "",
            bodyUpdatedAt: "",
            commentCount: 0n,
            linkCount: 0n,
            isTeamOnly: false,
            archived: true,
          },
        });
      }
      topicsRuntime.seedTuples(archivedEntries);
      markPhase("2b.topics-queries-and-archive-seed");

      const boardAfterSamplesMs: number[] = [];
      let topAfterArchive = "";
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        const res = host.queryView("topics", "activeTopicsWindow", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
        });
        boardAfterSamplesMs.push(performance.now() - t0);
        topAfterArchive = String(res.records[0]?.entityId ?? "");
      }

      const detailAfterUs: number[] = [];
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        host.queryView("topics", "selectedTopicView", {
          viewerDid: ALICE_DEMO_DID,
          rowMode: "cleared",
          params: { topicId: heavyId },
        });
        detailAfterUs.push((performance.now() - t0) * 1000);
      }

      // 3. Cozy Lunch Poll Benchmark & 10,000-Vote Zero-WAL Civil-Day Rollover.
      let unprofiledJoinRejected = false;
      try {
        host.dispatchHandler("lunch-poll", "joinPoll", {
          callerDid: VISITOR_DEMO_DID,
        });
      } catch {
        unprofiledJoinRejected = true;
      }

      const day1Ms = Date.UTC(2026, 11, 9, 12, 0, 0);
      const day2Ms = Date.UTC(2026, 11, 10, 12, 0, 0);
      host.dispatchHandler("lunch-poll", "joinPoll", {
        callerDid: ALICE_DEMO_DID,
        nowMs: day1Ms,
      });
      host.dispatchHandler("lunch-poll", "claimHost", {
        callerDid: ALICE_DEMO_DID,
        nowMs: day1Ms,
      });
      host.dispatchHandler("lunch-poll", "joinPoll", {
        callerDid: BOB_DEMO_DID,
        nowMs: day1Ms,
      });

      let nonHostAdminRejected = false;
      try {
        host.dispatchHandler("lunch-poll", "addOption", {
          callerDid: BOB_DEMO_DID,
          nowMs: day1Ms,
          args: { title: "Unauthorized Option" },
        });
      } catch {
        nonHostAdminRejected = true;
      }

      for (let o = 1; o <= 10; o++) {
        host.dispatchHandler("lunch-poll", "addOption", {
          callerDid: ALICE_DEMO_DID,
          nowMs: day1Ms,
          args: { optionId: `opt-${o}`, title: `Option ${o}` },
        });
      }

      let voteForgeryRejected = false;
      try {
        host.dispatchHandler("lunch-poll", "castVote", {
          callerDid: BOB_DEMO_DID,
          nowMs: day1Ms,
          args: {
            optionId: "opt-1",
            voteType: "red",
            claimedVoterDid: ALICE_DEMO_DID,
          },
        });
      } catch {
        voteForgeryRejected = true;
      }

      const castSamplesMs: number[] = [];
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        host.dispatchHandler("lunch-poll", "castVote", {
          callerDid: ALICE_DEMO_DID,
          nowMs: day1Ms + i,
          args: {
            optionId: `opt-${(i % 10) + 1}`,
            voteType: i % 2 === 0 ? "green" : "yellow",
          },
        });
        castSamplesMs.push(performance.now() - t0);
      }

      const recastWork = createWorkCounters();
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: BOB_DEMO_DID,
        nowMs: day1Ms + 100,
        args: { optionId: "opt-1", voteType: "green" },
      });
      const recastOnlyWork = createWorkCounters();
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: BOB_DEMO_DID,
        nowMs: day1Ms + 101,
        counters: recastOnlyWork,
        args: { optionId: "opt-1", voteType: "yellow" },
      });
      const clearOnlyWork = createWorkCounters();
      host.dispatchHandler("lunch-poll", "castVote", {
        callerDid: BOB_DEMO_DID,
        nowMs: day1Ms + 102,
        counters: clearOnlyWork,
        args: { optionId: "opt-1", voteType: "yellow" },
      });
      void recastWork;

      // Register 10 profiled voters and execute 10x10 = 100 durable vote waves.
      const voterDids: string[] = [];
      for (let v = 1; v <= 10; v++) {
        const vDid = `did:key:z6MkBenchVoter_${v}`;
        voterDids.push(vDid);
        host.dispatchHandler("profiles", "createProfile", {
          callerDid: vDid,
          args: { name: `Voter ${v}`, avatar: "🍱", bio: "" },
        });
        host.dispatchHandler("lunch-poll", "joinPoll", {
          callerDid: vDid,
          nowMs: day1Ms,
        });
      }

      const burstWaveSamples: number[] = [];
      const burstT0 = performance.now();
      for (const vDid of voterDids) {
        for (let o = 1; o <= 10; o++) {
          const w0 = performance.now();
          host.dispatchHandler("lunch-poll", "castVote", {
            callerDid: vDid,
            nowMs: day1Ms + 500,
            args: {
              optionId: `opt-${o}`,
              voteType: o % 3 === 0 ? "red" : o % 2 === 0 ? "yellow" : "green",
            },
          });
          burstWaveSamples.push(performance.now() - w0);
        }
      }
      const burstTotalMs = performance.now() - burstT0;
      markPhase("3a.topics-invariance-and-lunch-10x10-burst");

      const lunchRuntime = host.getSpace("lunch-poll");
      const seqBeforeRoll100 = lunchRuntime.tupleStore.headSeq();
      host.queryView("lunch-poll", "rankedOptionsView", {
        viewerDid: ALICE_DEMO_DID,
        nowMs: day2Ms,
        timeZone: "UTC",
      });
      const walWritesAt100 = lunchRuntime.tupleStore.headSeq() -
        seqBeforeRoll100;

      // Seed historical votes up to 10,000 rows and measure civil-day rollover.
      const votesSchema = lunchRuntime.bundle.relations.find(
        (r) => r.name === "votes",
      )!;
      const existingVoteCount = 100 + sampleCount;
      const extraVotesNeeded = Math.max(0, 10_000 - existingVoteCount);
      const histVoteEntries: SeedTupleEntry[] = [];
      const pastDayMs = Date.UTC(2026, 5, 1, 12, 0, 0);
      for (let h = 0; h < extraVotesNeeded; h++) {
        const vKey = `opt-${(h % 10) + 1}:did:key:histVoter_${h}`;
        histVoteEntries.push({
          relation: votesSchema.relationId,
          primaryKey: vKey,
          actorDid: ALICE_DEMO_DID,
          confId: PUBLIC_CONF_ID,
          values: {
            voteKey: vKey,
            profileDid: `did:key:histVoter_${h}`,
            optionId: `opt-${(h % 10) + 1}`,
            voteType: "green",
            castAt: BigInt(pastDayMs - (h % 86_400) * 1000),
          },
        });
      }
      if (histVoteEntries.length > 0) {
        lunchRuntime.seedTuples(histVoteEntries);
      }
      markPhase("3b.lunch-seed-10k-votes");

      const seqBeforeRoll10k = lunchRuntime.tupleStore.headSeq();
      const rollSamples10kMs: number[] = [];
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        host.queryView("lunch-poll", "rankedOptionsView", {
          viewerDid: ALICE_DEMO_DID,
          nowMs: day2Ms,
          timeZone: "UTC",
        });
        rollSamples10kMs.push(performance.now() - t0);
      }
      const walWritesAt10k = lunchRuntime.tupleStore.headSeq() -
        seqBeforeRoll10k;
      markPhase("3c.lunch-query-10k-rollover");

      // 4. ProfileHome & FabriChat CFC Parity + 100 vs 10,000 Room Open.
      let foreignSpoofRejected = false;
      try {
        host.dispatchHandler("profiles", "editProfile", {
          callerDid: BOB_DEMO_DID,
          args: { ownerDid: ALICE_DEMO_DID, name: "Spoof" },
        });
      } catch {
        foreignSpoofRejected = true;
      }

      let selfAssertedIdentityRejected = false;
      try {
        host.dispatchHandler("profiles", "addVerifiedIdentity", {
          callerDid: ALICE_DEMO_DID,
          args: {
            ownerDid: ALICE_DEMO_DID,
            claimType: "github",
            claimValue: "@alice",
          },
        });
      } catch {
        selfAssertedIdentityRejected = true;
      }

      host.dispatchHandler("profiles", "sendInboxOffer", {
        callerDid: ALICE_DEMO_DID,
        args: {
          offerId: "bench-offer-1",
          toPrincipalDid: BOB_DEMO_DID,
          kind: "room-invite",
          title: "Invite",
          resourceId: "room-1",
        },
      });
      const shareInboxCrossUserIsolated =
        host.queryView("profiles", "inboxView", { viewerDid: ALICE_DEMO_DID })
            .records.length === 0 &&
        host.queryView("profiles", "inboxView", { viewerDid: BOB_DEMO_DID })
            .records.length === 1;

      host.setPrincipalClearance(BOB_DEMO_DID, ["team-eng"]);
      const ownerPrivateBoundaryRefused = host.queryView(
        "profiles",
        "inboxView",
        {
          viewerDid: BOB_DEMO_DID,
          rowMode: "fail",
        },
      ).status === "refused";
      host.setPrincipalClearance(BOB_DEMO_DID, ["team-eng", "owner-private"]);

      host.dispatchHandler("fabrichat", "createRoom", {
        callerDid: ALICE_DEMO_DID,
        args: {
          roomId: "bench-room",
          title: "Benchmark Room",
          joinable: true,
          requiresTeamOnly: false,
          ownersMayObliterate: true,
        },
      });
      host.dispatchHandler("fabrichat", "joinJoinableRoom", {
        callerDid: BOB_DEMO_DID,
        args: { roomId: "bench-room" },
      });

      let nonOwnerAddMemberRejected = false;
      try {
        host.dispatchHandler("fabrichat", "addMember", {
          callerDid: BOB_DEMO_DID,
          args: {
            roomId: "bench-room",
            targetDid: CHARLIE_DEMO_DID,
            accessLevel: "WRITE",
          },
        });
      } catch {
        nonOwnerAddMemberRejected = true;
      }

      let unreviewedGestureRejected = false;
      try {
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: ALICE_DEMO_DID,
          gestureOverride: { bypassTrustedSurface: true },
          args: { roomId: "bench-room", body: "Unattested" },
        });
      } catch {
        unreviewedGestureRejected = true;
      }

      const firstMsgId = String(
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: ALICE_DEMO_DID,
          args: {
            roomId: "bench-room",
            body: "Initial benchmark message referencing @top/42.",
          },
        }).returnValue,
      );

      let invalidEmojiRejected = false;
      try {
        host.dispatchHandler("fabrichat", "toggleReaction", {
          callerDid: BOB_DEMO_DID,
          args: {
            roomId: "bench-room",
            messageId: firstMsgId,
            emoji: "not-an-emoji",
          },
        });
      } catch {
        invalidEmojiRejected = true;
      }

      const dmId = String(
        host.dispatchHandler("fabrichat", "openDirectRoom", {
          callerDid: ALICE_DEMO_DID,
          args: { counterpartDid: BOB_DEMO_DID },
        }).returnValue,
      );
      const bobDmMsg = String(
        host.dispatchHandler("fabrichat", "sendMessage", {
          callerDid: BOB_DEMO_DID,
          args: { roomId: dmId, body: "DM note" },
        }).returnValue,
      );
      let directCrossObliterateRejected = false;
      try {
        host.dispatchHandler("fabrichat", "obliterateMessage", {
          callerDid: ALICE_DEMO_DID,
          args: { roomId: dmId, messageId: bobDmMsg },
        });
      } catch {
        directCrossObliterateRejected = true;
      }

      const chatRuntime = host.getSpace("fabrichat");
      const msgSchema = chatRuntime.bundle.relations.find(
        (r) => r.name === "messages",
      )!;
      const roomCap = makeEntityCapRef({
        spaceDid: chatRuntime.spaceDid,
        entityId: "bench-room",
        right: "read",
      });

      const seedBatchMessages = (startIdx: number, endIdx: number): void => {
        const batch: SeedTupleEntry[] = [];
        for (let m = startIdx; m < endIdx; m++) {
          const mid = mintEntityId(
            wasmEngine,
            chatRuntime.spaceDid,
            `bench-msg:${m}`,
            m,
          );
          batch.push({
            relation: msgSchema.relationId,
            primaryKey: mid,
            actorDid: ALICE_DEMO_DID,
            confId: PUBLIC_CONF_ID,
            values: {
              msgId: mid,
              roomId: "bench-room",
              roomCap,
              msgCap: makeEntityCapRef({
                spaceDid: chatRuntime.spaceDid,
                entityId: mid,
                right: "read",
              }),
              authorDid: ALICE_DEMO_DID,
              authorName: "Alice Chen",
              body: `Historical chat message #${m}`,
              isDeleted: false,
              isObliterated: false,
              sentAtIso: "2026-12-01T00:00:00Z",
              sentAtNsec: BigInt(1_764_547_200_000_000_000 + m * 1000),
              editedAtNsec: 0n,
              quotesMsgId: "",
              threadRootId: "",
              shownIn: "main",
              topicMentions: "",
            },
          });
        }
        chatRuntime.seedTuples(batch);
      };

      seedBatchMessages(1, 100);
      const roomOpen100Samples: number[] = [];
      let visibleCountAt100 = 0;
      let extractedTopicMentionVerified = false;
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        const feed = host.queryView("fabrichat", "roomMainMessagesView", {
          viewerDid: ALICE_DEMO_DID,
          params: { roomId: "bench-room" },
        });
        roomOpen100Samples.push(performance.now() - t0);
        visibleCountAt100 = feed.records.length;
        extractedTopicMentionVerified = feed.records.some((r) =>
          String(r.topicMentions).includes("top/42")
        );
      }

      const wasmSteadyInitBytes = wasmEngine.memoryMetrics()
        .linearMemoryByteLength;
      seedBatchMessages(100, 10_000);
      markPhase("4a.profile-cfc-and-chat-seed-10k");
      const roomOpen10kSamples: number[] = [];
      let visibleCountAt10k = 0;
      for (let i = 0; i < sampleCount; i++) {
        const t0 = performance.now();
        const feed = host.queryView("fabrichat", "roomMainMessagesView", {
          viewerDid: ALICE_DEMO_DID,
          params: { roomId: "bench-room" },
        });
        roomOpen10kSamples.push(performance.now() - t0);
        visibleCountAt10k = feed.records.length;
      }

      const wasmEndMetrics = wasmEngine.memoryMetrics();
      markPhase("4b.chat-query-10k");
      const wasmBinaryBytes = wasmEndMetrics.moduleByteLength ??
        Deno.statSync(getCompiledRuntimeWasmPath()).size;
      const totalSqliteDiskBytes = statSqliteDiskBytes(dbPaths.profiles) +
        statSqliteDiskBytes(dbPaths.topics) +
        statSqliteDiskBytes(dbPaths.lunch) +
        statSqliteDiskBytes(dbPaths.chat);

      return {
        compiler: {
          modules: moduleMetrics,
          totalCompileMs,
          totalWasmVerifyUs,
          totalLoweredFunctions,
        },
        topics: {
          dataset: {
            source: loadedSnap.source,
            topicCount: impSummary.importedTopics,
            maxNumericId: impSummary.maxNumericId,
            importedLinks: impSummary.importedLinks,
            importedComments: impSummary.importedComments,
            totalCrossrefs: impSummary.totalCrossrefs,
            importMs,
            sqliteWalDiskBytesAfterImport,
          },
          activeBoardOpenK50: {
            windowSize,
            latencyMs: summarizeMs(boardSamplesMs),
          },
          heaviestTopicOpen: {
            topicId: heavyId,
            commentCount: heavyCommentCount,
            linkCount: heavyLinkCount,
            latencyUs: summarizeUs(heavySamplesUs),
          },
          hubBacklinks: {
            hubTopicId,
            publicInboundBacklinkCount: Math.max(
              publicInboundBefore,
              charlieCleared.records.length,
            ),
            charlieTeamEngFailStatus: charlieFail.status,
            charlieSkipAuditEmitted:
              (charlieCleared.skipAuditRecord?.skippedStrataCount ?? 0) >= 1,
            latencyUs: summarizeUs(hubSamplesUs),
          },
          liveMutations: {
            firstAllocatedEntityId,
            firstAllocatedDisplayId,
            submitLatencyMs: summarizeMs(submitSamplesMs),
          },
          historyInvariance: {
            expandedTopicCount: impSummary.importedTopics + sampleCount +
              archivedSeedCount,
            topActiveIdUnchanged: topBeforeArchive.length > 0 &&
              topBeforeArchive === topAfterArchive,
            boardOpenAfterMs: summarizeMs(boardAfterSamplesMs),
            detailOpenAfterUs: summarizeUs(detailAfterUs),
          },
        },
        lunchPoll: {
          keyedSingleVote: {
            castMs: summarizeMs(castSamplesMs),
            recastRowsVisited: recastOnlyWork.rowsVisited,
            clearRowsVisited: clearOnlyWork.rowsVisited,
          },
          burst10x10: {
            waveCount: burstWaveSamples.length,
            totalMs: burstTotalMs,
            perWaveMedianMs: summarizeMs(burstWaveSamples).medianMs,
          },
          timezoneRolloverInvariance: {
            votesAtLargeScale: 10_000,
            walWritesAt100,
            walWritesAt10k,
            rankedEvalAt10kMs: summarizeMs(rollSamples10kMs),
          },
          cfcIntegrity: {
            unprofiledJoinRejected,
            nonHostAdminRejected,
            voteForgeryRejected,
          },
        },
        fabriChatAndProfile: {
          profileHome: {
            foreignSpoofRejected,
            selfAssertedIdentityRejected,
            ownerPrivateBoundaryRefused,
            shareInboxCrossUserIsolated,
          },
          fabriChat: {
            firstMessageEntityId: firstMsgId,
            unreviewedGestureRejected,
            nonOwnerAddMemberRejected,
            invalidEmojiRejected,
            directCrossObliterateRejected,
            extractedTopicMentionVerified,
            visibleCountAt100,
            visibleCountAt10k,
            roomOpenAt100Ms: summarizeMs(roomOpen100Samples),
            roomOpenAt10kMs: summarizeMs(roomOpen10kSamples),
          },
        },
        memoryAndDisk: {
          processMemory: captureProcessMemory(),
          wasmBinaryBytes,
          wasmLinearMemoryBytes: wasmEndMetrics.linearMemoryByteLength,
          wasmLinearMemoryGrowthBytes: Math.max(
            0,
            wasmEndMetrics.linearMemoryByteLength - wasmSteadyInitBytes,
          ),
          totalSqliteDiskBytes,
        },
      };
    } finally {
      host.close();
    }
  } finally {
    try {
      await Deno.remove(tempDir, { recursive: true });
    } catch {
      // Ignore cleanup race on OS file descriptors.
    }
  }
}
