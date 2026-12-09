/**
 * Empirical performance, scale-invariance, memory, and disk benchmark suite
 * (`runFaithfulPatternsBenchmark`) across all 6 faithful Common Fabric pattern
 * modules (`ProfileHome`, `Topics`, `TopicDetail`, `LunchPoll`,
 * `FabriChatManager`, `FabriChatRoom`) and imported `TopicsBoardSnapshot`
 * datasets (supporting untracked local snapshots via `CF_TOPICS_SNAPSHOT_PATH`
 * or `~/cf-snapshots/topics-board-snapshot.json`, with a deterministic
 * synthetic multi-topic snapshot fallback for CI and clean checkouts).
 */

import { join } from "@std/path";

import { compilePatternSource } from "../compiler/mod.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  CompiledFabriChatWorkspace,
  CompiledLunchPollWorkspace,
  CompiledProfileWorkspace,
  CompiledTopicsWorkspace,
  FABRICHAT_MANAGER_PATTERN_SOURCE,
  FABRICHAT_ROOM_PATTERN_SOURCE,
  LUNCH_POLL_PATTERN_SOURCE,
  parseTopicsBoardSnapshot,
  PROFILE_HOME_PATTERN_SOURCE,
  TOPIC_DETAIL_PATTERN_SOURCE,
  TOPICS_PATTERN_SOURCE,
  type TopicsBoardSnapshot,
  VISITOR_DID,
} from "../patterns/mod.ts";
import { createWorkCounters } from "../types.ts";
import { WasmCoreEngine } from "../vm/mod.ts";
import type { ProcessMemorySnapshot } from "./heap-profile-slice.ts";

const TEXT_ENCODER = new TextEncoder();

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
    { kind: "person", name: "Alice Chen", principalDid: ALICE_DID },
    { kind: "person", name: "Bob Rivera", principalDid: BOB_DID },
    { kind: "person", name: "Charlie Kim", principalDid: CHARLIE_DID },
    { kind: "agent", name: "synthesis-agent", principalDid: ALICE_DID },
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

/** Millisecond latency summary (`median`, `p95`, `min`, `max`). */
export interface FaithfulLatencyMs {
  /** Number of warm samples collected. */
  readonly sampleCount: number;

  /** Sample median in milliseconds. */
  readonly medianMs: number;

  /** Nearest-rank 95th-percentile latency in milliseconds. */
  readonly p95Ms: number;

  /** Minimum observed sample in milliseconds. */
  readonly minMs: number;

  /** Maximum observed sample in milliseconds. */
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

  /** Minimum observed sample in microseconds. */
  readonly minUs: number;

  /** Maximum observed sample in microseconds. */
  readonly maxUs: number;
}

/** Per-module TSX compilation and `.wasm` SSA verification metrics. */
export interface FaithfulModuleCompileMetrics {
  /** Pattern identifier (`ProfileHome`, `Topics`, `TopicDetail`, etc.). */
  readonly patternName: string;

  /** Virtual pattern source path passed to the compiler. */
  readonly file: string;

  /** UTF-8 byte length of the TSX pattern module. */
  readonly sourceBytes: number;

  /** Cold first-compile latency in milliseconds. */
  readonly coldCompileMs: number;

  /** Warm compile latency distribution in milliseconds. */
  readonly compileLatencyMs: FaithfulLatencyMs;

  /** Warm `.wasm` SSA verification latency across all lowered functions (`µs`). */
  readonly wasmVerifyLatencyUs: FaithfulLatencyUs;

  /** True when zero compile errors occurred and every SSA kernel verified. */
  readonly allFunctionsVerified: boolean;

  /** Lowered relation schema count in `PlanBundle`. */
  readonly loweredRelations: number;

  /** Lowered reactive operator count in `PlanBundle`. */
  readonly loweredOperators: number;

  /** Lowered `<TrustedSurface>` manifest count in `PlanBundle`. */
  readonly loweredSurfaces: number;

  /** Lowered `TypedSsaFunction` count in `PlanBundle`. */
  readonly loweredFunctions: number;
}

/** Aggregate compiler & `.wasm` verifier report across all 6 pattern modules. */
export interface FaithfulCompilerBenchmarkSection {
  /** Individual metrics for each of the 6 faithful TSX pattern modules. */
  readonly modules: readonly FaithfulModuleCompileMetrics[];

  /** Sum of warm median compile times across all 6 TSX modules (`ms`). */
  readonly totalCompileMedianMs: number;

  /** Sum of warm median `.wasm` SSA verify times across all 6 modules (`µs`). */
  readonly totalVerifyMedianUs: number;

  /** Total lowered relation schemas across all 6 modules. */
  readonly totalRelations: number;

  /** Total lowered reactive graph operators across all 6 modules. */
  readonly totalOperators: number;

  /** Total lowered `<TrustedSurface>` manifests across all 6 modules. */
  readonly totalSurfaces: number;

  /** Total lowered `TypedSsaFunction` kernels across all 6 modules. */
  readonly totalFunctions: number;
}

/** Empirical benchmark metrics for the real imported `Topics` board. */
export interface FaithfulTopicsBenchmarkSection {
  /** Dataset statistics and durable SQLite WAL import metrics. */
  readonly dataset: {
    readonly spaceDid: string;
    readonly boardPieceId: string;
    readonly snapshotJsonBytes: number;
    readonly topicCount: number;
    readonly maxNumericId: number;
    readonly distinctAuthorCount: number;
    readonly totalComments: number;
    readonly activeComments: number;
    readonly retractedComments: number;
    readonly totalLinks: number;
    readonly activeLinks: number;
    readonly retractedLinks: number;
    readonly explicitMentions: number;
    readonly proseMentions: number;
    readonly totalCrossrefStatements: number;
    readonly totalBodyMarkdownBytes: number;
    readonly totalCommentMarkdownBytes: number;
    readonly totalMarkdownBytes: number;
    readonly sqliteWalDiskBytesAfterImport: number;
    readonly importTotalMs: number;
    readonly importUsPerTopic: number;
    readonly importWalRecordsWritten: number;
  };

  /** Full-board CLI `surveyIndex` (`all` topics) latency and JSON wire size. */
  readonly fullBoardSurvey: {
    readonly returnedTopicCount: number;
    readonly serializedJsonWireBytes: number;
    readonly latencyMs: FaithfulLatencyMs;
  };

  /** `K = 50` active board open (`listActiveTopics` + `pullBoardWindow`). */
  readonly activeBoardOpenK50: {
    readonly windowSize: number;
    readonly coldFirstOpenMs: number;
    readonly coldDiskReopenMs: number;
    readonly warmLatencyMs: FaithfulLatencyMs;
    readonly pullRowsVisited: number;
  };

  /** Heaviest real `Topic` detail open (`getTopic` with comments + links + crossrefs). */
  readonly heaviestTopicOpen: {
    readonly topicId: string;
    readonly title: string;
    readonly commentCount: number;
    readonly linkCount: number;
    readonly bodyBytes: number;
    readonly outboundCrossrefs: number;
    readonly latencyUs: FaithfulLatencyUs;
  };

  /** Most-referenced real `top/N` hub backlink query (`getReferencedBy` §8.17). */
  readonly hubBacklinks: {
    readonly hubTopicId: string;
    readonly hubTitle: string;
    readonly publicInboundBacklinkCount: number;
    readonly failLatencyUs: FaithfulLatencyUs;
    readonly clearedLatencyUs: FaithfulLatencyUs;
    readonly aliceTeamEngFailCount: number;
    readonly charlieTeamEngFailStatus: "ok" | "refused";
    readonly charlieTeamEngClearedCount: number;
    readonly charlieSkipAuditEmitted: boolean;
  };

  /** Live durable mutations executed against the imported real board. */
  readonly liveMutations: {
    readonly submitTopic: {
      readonly firstAllocatedId: string;
      readonly firstAllocatedEntityId: string;
      readonly walRecordsPerOp: number;
      readonly latencyMs: FaithfulLatencyMs;
    };
    readonly addCommentWithMention: {
      readonly walRecordsPerOp: number;
      readonly latencyMs: FaithfulLatencyMs;
    };
    readonly setBodyWithCrossrefs: {
      readonly walRecordsPerOp: number;
      readonly latencyMs: FaithfulLatencyMs;
    };
    readonly mentionUnmentionRoundtrip: {
      readonly walRecordsPerRoundtrip: number;
      readonly latencyMs: FaithfulLatencyMs;
    };
    readonly unnumberedTopicAndCapMention: {
      readonly entityId: string;
      readonly capMentionVerified: boolean;
      readonly latencyMs: FaithfulLatencyMs;
    };
    readonly namesMapCapResolveUs: FaithfulLatencyUs;
  };

  /** History-invariance check before vs after `+5,000` archived topics. */
  readonly historyInvariance: {
    readonly baseTopicCount: number;
    readonly expandedTopicCount: number;
    readonly archivedTopicsAdded: number;
    readonly topActiveIdUnchanged: boolean;
    readonly boardOpenBeforeMs: FaithfulLatencyMs;
    readonly boardOpenAfterMs: FaithfulLatencyMs;
    readonly boardOpenRatio: number;
    readonly getTopicBeforeUs: FaithfulLatencyUs;
    readonly getTopicAfterUs: FaithfulLatencyUs;
    readonly getTopicRatio: number;
  };
}

/** Empirical benchmark metrics for `CompiledLunchPollWorkspace`. */
export interface FaithfulLunchPollBenchmarkSection {
  /** Keyed single-tuple 3-color vote (`cast`, `recast`, toggle `cleared`). */
  readonly keyedSingleVote: {
    readonly castRowsVisited: number;
    readonly recastRowsVisited: number;
    readonly clearRowsVisited: number;
    readonly walRecordsPerVote: number;
    readonly latencyUs: FaithfulLatencyUs;
  };

  /** `10×10` (`100`-vote) concurrent keyed wave burst. */
  readonly burst10x10: {
    readonly waveCount: number;
    readonly totalMs: number;
    readonly usPerVote: number;
    readonly walRecordsWritten: number;
  };

  /** Full `getPollView` board + winner ranking + `summarizePlaces` (`µs`). */
  readonly pollViewAndStats: {
    readonly winnerTitle: string;
    readonly optionCount: number;
    readonly lunchStatsCount: number;
    readonly latencyUs: FaithfulLatencyUs;
  };

  /** `#now/300` timezone day rollover (`0` WAL writes) at `N = 100` vs `10,000`. */
  readonly timezoneRolloverInvariance: {
    readonly votesAtSmallScale: number;
    readonly votesAtLargeScale: number;
    readonly walWritesAt100: number;
    readonly walWritesAt10k: number;
    readonly rolloverAt100Us: FaithfulLatencyUs;
    readonly rolloverAt10kUs: FaithfulLatencyUs;
    readonly rolloverRatio10kOver100: number;
  };

  /** CFC `IsAdmin` integrity floor and `authored-by` vote anti-forgery checks. */
  readonly cfcIntegrity: {
    readonly nonHostAdminRejected: boolean;
    readonly voteForgeryRejected: boolean;
    readonly adminFloorRejectUs: FaithfulLatencyUs;
    readonly authoredByLookupUs: FaithfulLatencyUs;
  };
}

/** Empirical benchmark metrics for `CompiledProfileWorkspace` & `FabriChat`. */
export interface FaithfulFabriChatAndProfileSection {
  /** `ProfileHome` `<TrustedSurface>`, `profileFace`, and private `ShareInbox`. */
  readonly profileHome: {
    readonly ownerTrustedEditVerifyUs: FaithfulLatencyUs;
    readonly foreignSpoofRejected: boolean;
    readonly foreignSpoofRejectUs: FaithfulLatencyUs;
    readonly tamperedPictureFallbackVerified: boolean;
    readonly selfAssertedIdentityRejected: boolean;
    readonly ownerPrivateBoundaryRefused: boolean;
    readonly ownerPrivateBoundaryCheckUs: FaithfulLatencyUs;
    readonly wishProfileLookupUs: FaithfulLatencyUs;
    readonly profileFaceLookupUs: FaithfulLatencyUs;
    readonly shareInboxOfferAcceptMs: FaithfulLatencyMs;
    readonly shareInboxCrossUserIsolated: boolean;
  };

  /** `FabriChat` message send, reactions, CFC ownership, and `100` vs `10,000` room open. */
  readonly fabriChat: {
    readonly firstMessageEntityId: string;
    readonly sendMessageMs: FaithfulLatencyMs;
    readonly sendWalRecordsPerOp: number;
    readonly extractedTopicMentionVerified: boolean;
    readonly toggleReactionMs: FaithfulLatencyMs;
    readonly unreviewedGestureRejected: boolean;
    readonly unreviewedGestureRejectUs: FaithfulLatencyUs;
    readonly authoredByMultiProfileEditVerified: boolean;
    readonly sharedProfileHijackRejected: boolean;
    readonly directCrossObliterateRejected: boolean;
    readonly userCatalogBoundaryRefused: boolean;
    readonly authoredByKernelCheckUs: FaithfulLatencyUs;
    readonly windowLimit: number;
    readonly roomOpenAt100Ms: FaithfulLatencyMs;
    readonly roomOpenAt10kMs: FaithfulLatencyMs;
    readonly visibleCountAt100: number;
    readonly visibleCountAt10k: number;
    readonly totalCountAt100: number;
    readonly totalCountAt10k: number;
    readonly roomOpenRatio10kOver100: number;
  };
}

/** V8 heap, WebAssembly linear memory, and SQLite WAL disk footprint metrics. */
export interface FaithfulMemoryAndDiskSection {
  /** Whether V8 `--expose-gc` was enabled for double-GC retained heap deltas. */
  readonly gcExposed: boolean;

  /** Shared `compiled_runtime_core.wasm` binary size in bytes. */
  readonly wasmBinaryBytes: number;

  /** WebAssembly linear memory arena size in bytes. */
  readonly wasmLinearMemoryBytes: number;

  /** Baseline process memory before benchmark work (post-GC). */
  readonly baselineMemory: ProcessMemorySnapshot;

  /** Process memory immediately after importing the Topics board (post-GC). */
  readonly afterTopicsImportMemory: ProcessMemorySnapshot;

  /** Peak process memory observed across the benchmark suite. */
  readonly peakMemory: ProcessMemorySnapshot;

  /** Process memory after closing and releasing all benchmark workspaces (post-GC). */
  readonly finalReleasedMemory: ProcessMemorySnapshot;

  /** Retained V8 `heapUsed` delta of the imported Topics workspace (`B`). */
  readonly topicsWorkspaceRetainedHeapBytes: number;

  /** SQLite WAL on-disk size for the imported Topics board (`B`). */
  readonly topicsSqliteDiskBytes: number;

  /** SQLite WAL on-disk size for `LunchPoll` with `10,000` historical votes (`B`). */
  readonly lunchPoll10kSqliteDiskBytes: number;

  /** SQLite WAL on-disk size for `FabriChat` with `10,000` room messages (`B`). */
  readonly fabrichat10kSqliteDiskBytes: number;
}

/** Options accepted by {@link runFaithfulPatternsBenchmark}. */
export interface FaithfulPatternsBenchmarkOptions {
  /** Pre-parsed Topics board snapshot; loaded from `snapshotPath` if omitted. */
  readonly snapshot?: TopicsBoardSnapshot;

  /** Path to an untracked local Topics snapshot JSON file when `snapshot` is omitted. */
  readonly snapshotPath?: string;

  /** Synthetic topic count used when no local snapshot file is readable (`250` default). */
  readonly syntheticTopicCount?: number;

  /** Optional scratch directory for SQLite WAL benchmark databases. */
  readonly tempRoot?: string;

  /** Warm sample iterations per latency distribution (`15` default). */
  readonly sampleIterations?: number;

  /** Archived topics added for the Topics history-invariance check (`5000` default). */
  readonly archivedSeedCount?: number;
}

/** Complete empirical benchmark report returned by {@link runFaithfulPatternsBenchmark}. */
export interface FaithfulPatternsBenchmarkReport {
  /** Section A: TSX compiler and `.wasm` SSA verification across all 6 modules. */
  readonly compiler: FaithfulCompilerBenchmarkSection;

  /** Section B: Imported `Topics` board performance and history invariance. */
  readonly topics: FaithfulTopicsBenchmarkSection;

  /** Section C: Faithful `Cozy Lunch Poll` keyed voting, burst, and rollover. */
  readonly lunchPoll: FaithfulLunchPollBenchmarkSection;

  /** Section D: Faithful `ProfileHome` + `FabriChat` security and `O(K)` scaling. */
  readonly fabriChatAndProfile: FaithfulFabriChatAndProfileSection;

  /** Process V8 heap, `.wasm` linear memory, and SQLite WAL disk footprints. */
  readonly memoryAndDisk: FaithfulMemoryAndDiskSection;
}

function forceDoubleGc(): boolean {
  const candidate: unknown = Reflect.get(globalThis, "gc");
  if (typeof candidate !== "function") {
    return false;
  }
  candidate();
  candidate();
  return true;
}

function captureMemory(): ProcessMemorySnapshot {
  const u = Deno.memoryUsage();
  return {
    rssBytes: u.rss,
    heapTotalBytes: u.heapTotal,
    heapUsedBytes: u.heapUsed,
    externalBytes: u.external,
  };
}

function maxMemorySnapshot(
  a: ProcessMemorySnapshot,
  b: ProcessMemorySnapshot,
): ProcessMemorySnapshot {
  return b.heapUsedBytes > a.heapUsedBytes ? b : a;
}

function round3(value: number): number {
  return Math.round(value * 1000) / 1000;
}

function summarizeMs(samplesMs: readonly number[]): FaithfulLatencyMs {
  if (samplesMs.length === 0) {
    return { sampleCount: 0, medianMs: 0, p95Ms: 0, minMs: 0, maxMs: 0 };
  }
  const sorted = [...samplesMs].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  const median = sorted.length % 2 === 1
    ? sorted[mid]
    : (sorted[mid - 1] + sorted[mid]) / 2;
  const p95Idx = Math.min(
    sorted.length - 1,
    Math.max(0, Math.ceil(sorted.length * 0.95) - 1),
  );
  return {
    sampleCount: sorted.length,
    medianMs: round3(median),
    p95Ms: round3(sorted[p95Idx]),
    minMs: round3(sorted[0]),
    maxMs: round3(sorted[sorted.length - 1]),
  };
}

function summarizeUs(samplesUs: readonly number[]): FaithfulLatencyUs {
  if (samplesUs.length === 0) {
    return { sampleCount: 0, medianUs: 0, p95Us: 0, minUs: 0, maxUs: 0 };
  }
  const sorted = [...samplesUs].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  const median = sorted.length % 2 === 1
    ? sorted[mid]
    : (sorted[mid - 1] + sorted[mid]) / 2;
  const p95Idx = Math.min(
    sorted.length - 1,
    Math.max(0, Math.ceil(sorted.length * 0.95) - 1),
  );
  return {
    sampleCount: sorted.length,
    medianUs: round3(median),
    p95Us: round3(sorted[p95Idx]),
    minUs: round3(sorted[0]),
    maxUs: round3(sorted[sorted.length - 1]),
  };
}

function measureSqliteDiskBytes(dbPath: string): number {
  let total = 0;
  for (const suffix of ["", "-wal", "-shm"]) {
    try {
      total += Deno.statSync(`${dbPath}${suffix}`).size;
    } catch (err) {
      if (!(err instanceof Deno.errors.NotFound)) {
        throw err;
      }
    }
  }
  return total;
}

function tryResolveDefaultLocalSnapshotPath(): string | undefined {
  try {
    const envOverride = Deno.env.get("CF_TOPICS_SNAPSHOT_PATH");
    if (envOverride && envOverride.trim().length > 0) {
      return envOverride.trim();
    }
    const home = Deno.env.get("HOME");
    if (home && home.trim().length > 0) {
      return join(home.trim(), "cf-snapshots", "topics-board-snapshot.json");
    }
  } catch {
    // Ignore missing env permissions.
  }
  return undefined;
}

/**
 * Loads a {@link TopicsBoardSnapshot} from `options.snapshot`, an explicit
 * `options.snapshotPath`, an untracked local `~/cf-snapshots` dump if readable,
 * or a deterministic synthetic fallback snapshot.
 */
export async function loadTopicsBoardSnapshot(options?: {
  readonly snapshot?: TopicsBoardSnapshot;
  readonly snapshotPath?: string;
  readonly syntheticTopicCount?: number;
}): Promise<{
  readonly snapshot: TopicsBoardSnapshot;
  readonly rawBytes: number;
  readonly source: "provided" | "file" | "synthetic";
}> {
  if (options?.snapshot) {
    return {
      snapshot: options.snapshot,
      rawBytes:
        TEXT_ENCODER.encode(JSON.stringify(options.snapshot)).byteLength,
      source: "provided",
    };
  }
  if (options?.snapshotPath) {
    const rawText = await Deno.readTextFile(options.snapshotPath);
    const rawBytes = TEXT_ENCODER.encode(rawText).byteLength;
    return {
      snapshot: parseTopicsBoardSnapshot(JSON.parse(rawText)),
      rawBytes,
      source: "file",
    };
  }
  const candidatePath = tryResolveDefaultLocalSnapshotPath();
  if (candidatePath !== undefined) {
    if (cachedLocalSnapshot && cachedLocalSnapshot.path === candidatePath) {
      return {
        snapshot: cachedLocalSnapshot.snapshot,
        rawBytes: cachedLocalSnapshot.rawBytes,
        source: "file",
      };
    }
    try {
      const rawText = await Deno.readTextFile(candidatePath);
      const rawBytes = TEXT_ENCODER.encode(rawText).byteLength;
      const snapshot = parseTopicsBoardSnapshot(JSON.parse(rawText));
      cachedLocalSnapshot = { path: candidatePath, snapshot, rawBytes };
      return { snapshot, rawBytes, source: "file" };
    } catch {
      // Fall back to deterministic synthetic board when local dump is absent or outside sandbox.
    }
  }
  const synthetic = buildSyntheticTopicsBoardSnapshot(
    options?.syntheticTopicCount ?? 250,
  );
  return {
    snapshot: synthetic,
    rawBytes: TEXT_ENCODER.encode(JSON.stringify(synthetic)).byteLength,
    source: "synthetic",
  };
}

function computeDatasetStats(snapshot: TopicsBoardSnapshot): {
  readonly distinctAuthorCount: number;
  readonly activeComments: number;
  readonly retractedComments: number;
  readonly activeLinks: number;
  readonly retractedLinks: number;
  readonly totalBodyMarkdownBytes: number;
  readonly totalCommentMarkdownBytes: number;
  readonly heaviestTopicId: string;
  readonly mostReferencedHubId: string;
} {
  const authorKeys = new Set<string>();
  let activeComments = 0;
  let retractedComments = 0;
  let activeLinks = 0;
  let retractedLinks = 0;
  let totalBodyMarkdownBytes = 0;
  let totalCommentMarkdownBytes = 0;

  let heaviestTopicId = snapshot.topics[0]?.id ?? "top/1";
  let heaviestScore = -1;

  const validIds = new Set<string>(snapshot.topics.map((t) => t.id));
  const inboundReferencers = new Map<string, Set<string>>();
  const proseRe = /@?top\/[0-9]+/g;

  const recordInbound = (fromId: string, toId: string): void => {
    if (fromId === toId || !validIds.has(toId)) return;
    let set = inboundReferencers.get(toId);
    if (!set) {
      set = new Set<string>();
      inboundReferencers.set(toId, set);
    }
    set.add(fromId);
  };

  for (const item of snapshot.topics) {
    authorKeys.add(
      `${item.author.kind}:${item.author.principalDid}:${item.author.name}`,
    );
    const bodyBytes = TEXT_ENCODER.encode(item.body).byteLength;
    totalBodyMarkdownBytes += bodyBytes;

    for (const m of item.mentions) {
      recordInbound(item.id, m);
    }
    for (const match of item.body.matchAll(proseRe)) {
      const ref = match[0].startsWith("@") ? match[0].slice(1) : match[0];
      recordInbound(item.id, ref);
    }

    let itemActiveLinks = 0;
    for (const link of item.links) {
      if (link.removedAt !== undefined) retractedLinks += 1;
      else {
        activeLinks += 1;
        itemActiveLinks += 1;
      }
    }

    let itemActiveComments = 0;
    for (const comment of item.comments) {
      totalCommentMarkdownBytes += TEXT_ENCODER.encode(comment.body).byteLength;
      if (comment.removedAt !== undefined) {
        retractedComments += 1;
      } else {
        activeComments += 1;
        itemActiveComments += 1;
        for (const match of comment.body.matchAll(proseRe)) {
          const ref = match[0].startsWith("@") ? match[0].slice(1) : match[0];
          recordInbound(item.id, ref);
        }
      }
      authorKeys.add(
        `${comment.author.kind}:${comment.author.principalDid}:${comment.author.name}`,
      );
    }

    const weightScore = itemActiveComments * 500 +
      itemActiveLinks * 200 +
      bodyBytes;
    if (weightScore > heaviestScore) {
      heaviestScore = weightScore;
      heaviestTopicId = item.id;
    }
  }

  let mostReferencedHubId = snapshot.topics[0]?.id ?? "top/1";
  let bestInbound = -1;
  for (const [targetId, refs] of inboundReferencers) {
    if (refs.size > bestInbound) {
      bestInbound = refs.size;
      mostReferencedHubId = targetId;
    }
  }

  return {
    distinctAuthorCount: authorKeys.size,
    activeComments,
    retractedComments,
    activeLinks,
    retractedLinks,
    totalBodyMarkdownBytes,
    totalCommentMarkdownBytes,
    heaviestTopicId,
    mostReferencedHubId,
  };
}

function runCompilerSection(
  wasmEngine: WasmCoreEngine,
  iterations: number,
): FaithfulCompilerBenchmarkSection {
  const specs: readonly {
    readonly patternName: string;
    readonly file: string;
    readonly sourceText: string;
  }[] = [
    {
      patternName: "ProfileHome",
      file: "patterns/system/profile-home/profile-home.tsx",
      sourceText: PROFILE_HOME_PATTERN_SOURCE,
    },
    {
      patternName: "Topics",
      file: "patterns/apps/topics/main.tsx",
      sourceText: TOPICS_PATTERN_SOURCE,
    },
    {
      patternName: "TopicDetail",
      file: "patterns/apps/topics/topic.tsx",
      sourceText: TOPIC_DETAIL_PATTERN_SOURCE,
    },
    {
      patternName: "LunchPoll",
      file: "patterns/apps/lunch-poll/main.tsx",
      sourceText: LUNCH_POLL_PATTERN_SOURCE,
    },
    {
      patternName: "FabriChatManager",
      file: "patterns/system/fabrichat/manager.tsx",
      sourceText: FABRICHAT_MANAGER_PATTERN_SOURCE,
    },
    {
      patternName: "FabriChatRoom",
      file: "patterns/system/fabrichat/room.tsx",
      sourceText: FABRICHAT_ROOM_PATTERN_SOURCE,
    },
  ];

  const modules: FaithfulModuleCompileMetrics[] = [];
  for (const spec of specs) {
    const tCold0 = performance.now();
    const firstBundle = compilePatternSource(spec);
    const coldCompileMs = round3(performance.now() - tCold0);

    const compileSamplesMs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      compilePatternSource(spec);
      compileSamplesMs.push(performance.now() - t0);
    }

    let allOk = firstBundle.diagnostics.every((d) => d.severity !== "error");
    const verifySamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      for (const fn of firstBundle.functions) {
        const verdict = wasmEngine.verifyFunction(fn);
        if (!verdict.ok) allOk = false;
      }
      verifySamplesUs.push((performance.now() - t0) * 1000);
    }

    modules.push({
      patternName: spec.patternName,
      file: spec.file,
      sourceBytes: TEXT_ENCODER.encode(spec.sourceText).byteLength,
      coldCompileMs,
      compileLatencyMs: summarizeMs(compileSamplesMs),
      wasmVerifyLatencyUs: summarizeUs(verifySamplesUs),
      allFunctionsVerified: allOk,
      loweredRelations: firstBundle.relations.length,
      loweredOperators: firstBundle.operators.length,
      loweredSurfaces: firstBundle.surfaces.length,
      loweredFunctions: firstBundle.functions.length,
    });
  }

  return {
    modules,
    totalCompileMedianMs: round3(
      modules.reduce((acc, m) => acc + m.compileLatencyMs.medianMs, 0),
    ),
    totalVerifyMedianUs: round3(
      modules.reduce((acc, m) => acc + m.wasmVerifyLatencyUs.medianUs, 0),
    ),
    totalRelations: modules.reduce((acc, m) => acc + m.loweredRelations, 0),
    totalOperators: modules.reduce((acc, m) => acc + m.loweredOperators, 0),
    totalSurfaces: modules.reduce((acc, m) => acc + m.loweredSurfaces, 0),
    totalFunctions: modules.reduce((acc, m) => acc + m.loweredFunctions, 0),
  };
}

/**
 * Executes the full Faithful Patterns & Topics Board empirical benchmark suite
 * across TSX compilation, `.wasm` verification, snapshot import and queries,
 * `LunchPoll` keyed votes/rollover, and `FabriChat`/`ProfileHome`.
 */
export async function runFaithfulPatternsBenchmark(
  options?: FaithfulPatternsBenchmarkOptions,
): Promise<FaithfulPatternsBenchmarkReport> {
  const iterations = Math.max(3, options?.sampleIterations ?? 15);
  const archivedSeedCount = options?.archivedSeedCount ?? 5_000;
  const ownsTempRoot = options?.tempRoot === undefined;
  const workRoot = options?.tempRoot ??
    await Deno.makeTempDir({ prefix: "cf-faithful-patterns-bench-" });

  const { snapshot, rawBytes } = await loadTopicsBoardSnapshot(options);
  const preStats = computeDatasetStats(snapshot);
  const wasmEngine = await WasmCoreEngine.create();
  const wasmInfo = wasmEngine.memoryMetrics();

  const gcExposed = forceDoubleGc();
  const baselineMemory = captureMemory();
  let peakMemory = baselineMemory;

  try {
    // Section A: Compiler & Safe-Rust .wasm verifier across all 6 TSX modules.
    const compiler = runCompilerSection(wasmEngine, iterations);
    peakMemory = maxMemorySnapshot(peakMemory, captureMemory());

    // Section B: Real imported Topics board on durable SQLite WAL.
    const topicsDbPath = join(workRoot, "topics-real.sqlite");
    const profilesForTopicsDbPath = join(workRoot, "profiles-topics.sqlite");
    const topicsProfiles = await CompiledProfileWorkspace.create({
      dbPath: profilesForTopicsDbPath,
    });
    const topics = await CompiledTopicsWorkspace.create({
      profiles: topicsProfiles,
      dbPath: topicsDbPath,
      seedDefault: false,
    });

    const importCounters = createWorkCounters();
    const importStats = topics.importSnapshot(snapshot, {
      replaceExisting: true,
      counters: importCounters,
    });
    const topicsSqliteDiskBytes = measureSqliteDiskBytes(topicsDbPath);
    peakMemory = maxMemorySnapshot(peakMemory, captureMemory());
    forceDoubleGc();
    const afterTopicsImportMemory = captureMemory();
    peakMemory = maxMemorySnapshot(peakMemory, afterTopicsImportMemory);
    const topicsWorkspaceRetainedHeapBytes = Math.max(
      0,
      afterTopicsImportMemory.heapUsedBytes - baselineMemory.heapUsedBytes,
    );

    // Cold first K = 50 active board open on imported workspace.
    const firstPullCounters = createWorkCounters();
    const tColdOpen0 = performance.now();
    const firstOpenRows = topics.listActiveTopics(ALICE_DID, 50);
    topics.pullBoardWindow(ALICE_DID, firstPullCounters);
    const coldFirstOpenMs = round3(performance.now() - tColdOpen0);

    // Cold disk reopen (hydrating secondary indexes from durable SQLite WAL).
    const tDiskReopen0 = performance.now();
    const reopenedTopics = await CompiledTopicsWorkspace.create({
      profiles: topicsProfiles,
      dbPath: topicsDbPath,
      seedDefault: false,
    });
    reopenedTopics.listActiveTopics(ALICE_DID, 50);
    reopenedTopics.pullBoardWindow(ALICE_DID);
    const coldDiskReopenMs = round3(performance.now() - tDiskReopen0);
    reopenedTopics.close();

    // Warm K = 50 active board open.
    const boardOpenSamplesMs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      topics.listActiveTopics(ALICE_DID, 50);
      topics.pullBoardWindow(ALICE_DID);
      boardOpenSamplesMs.push(performance.now() - t0);
    }

    // Full-board CLI surveyIndex across all imported topics.
    let surveyRows = topics.surveyIndex(ALICE_DID, snapshot.topicCount);
    const serializedJsonWireBytes = TEXT_ENCODER.encode(
      JSON.stringify(surveyRows),
    ).byteLength;
    const surveySamplesMs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      surveyRows = topics.surveyIndex(ALICE_DID, snapshot.topicCount);
      surveySamplesMs.push(performance.now() - t0);
    }

    // Heaviest Topic detail open.
    const heaviestDetail = topics.getTopic(
      preStats.heaviestTopicId,
      ALICE_DID,
    );
    if (!heaviestDetail) {
      throw new Error(
        `Heaviest topic ${preStats.heaviestTopicId} missing after import`,
      );
    }
    const heaviestSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      topics.getTopic(preStats.heaviestTopicId, ALICE_DID);
      heaviestSamplesUs.push((performance.now() - t0) * 1000);
    }

    // Most-referenced top/N hub backlink query.
    const hubDetail = topics.getTopic(preStats.mostReferencedHubId, ALICE_DID);
    const publicHubFail = topics.getReferencedBy(
      preStats.mostReferencedHubId,
      ALICE_DID,
      "fail",
    );
    const publicInboundBacklinkCount = publicHubFail.status === "ok"
      ? publicHubFail.items.length
      : 0;
    const hubFailSamplesUs: number[] = [];
    const hubClearedSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const tf0 = performance.now();
      topics.getReferencedBy(preStats.mostReferencedHubId, ALICE_DID, "fail");
      hubFailSamplesUs.push((performance.now() - tf0) * 1000);

      const tc0 = performance.now();
      topics.getReferencedBy(
        preStats.mostReferencedHubId,
        ALICE_DID,
        "cleared",
      );
      hubClearedSamplesUs.push((performance.now() - tc0) * 1000);
    }

    // Live mutations on the imported board (verifying sequence continuation).
    const mutationSamplesCount = Math.min(iterations, 9);
    const submitSamplesMs: number[] = [];
    let firstAllocatedId = "";
    let firstAllocatedEntityId = "";
    let submitWalTotal = 0;
    for (let i = 0; i < mutationSamplesCount; i++) {
      const c = createWorkCounters();
      const t0 = performance.now();
      const created = topics.submitTopic(
        {
          actorDid: ALICE_DID,
          title: `Benchmark live topic #${i + 1}`,
          body: `Verifying live top/N sequence continuation on real board.`,
        },
        c,
      );
      submitSamplesMs.push(performance.now() - t0);
      if (i === 0) {
        firstAllocatedId = created.id;
        firstAllocatedEntityId = created.entityId;
      }
      submitWalTotal += c.walRecordsWritten;
    }

    const namesMapCapSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      topics.getNamedTopicCapability("42");
      topics.resolveTopicEntityId("top/42");
      namesMapCapSamplesUs.push((performance.now() - t0) * 1000);
    }

    const target42Cap = topics.getNamedTopicCapability("42");
    if (!target42Cap) {
      throw new Error("Expected NamesMap CapabilityRef for shortName 42");
    }
    const unnumberedSamplesMs: number[] = [];
    let unnumberedEntityId = "";
    let capMentionVerified = false;
    for (let i = 0; i < mutationSamplesCount; i++) {
      const t0 = performance.now();
      const unnumbered = topics.createUnnumberedTopic({
        actorDid: ALICE_DID,
        title: `Unnumbered legacy piece #${i + 1}`,
        body: "Identified solely by opaque of:fid1:... entityId.",
      });
      topics.mention({
        actorDid: ALICE_DID,
        sourceCap: unnumbered.cellCap,
        targetCap: target42Cap,
      });
      if (i === 0) {
        unnumberedEntityId = unnumbered.entityId;
        const backlinks = topics.getReferencedBy("top/42", ALICE_DID, "fail");
        capMentionVerified = unnumbered.shortName === undefined &&
          unnumbered.id === unnumbered.entityId &&
          backlinks.status === "ok" &&
          backlinks.items.some((b) => b.sourceEntityId === unnumbered.entityId);
      }
      topics.unmention({
        actorDid: ALICE_DID,
        sourceCap: unnumbered.cellCap,
        targetCap: target42Cap,
      });
      unnumberedSamplesMs.push(performance.now() - t0);
    }

    const commentSamplesMs: number[] = [];
    let commentWalTotal = 0;
    for (let i = 0; i < mutationSamplesCount; i++) {
      const c = createWorkCounters();
      const t0 = performance.now();
      topics.addComment(
        {
          actorDid: BOB_DID,
          topicId: firstAllocatedId,
          body: `Benchmark comment #${i + 1} cross-referencing @top/1.`,
        },
        c,
      );
      commentSamplesMs.push(performance.now() - t0);
      commentWalTotal += c.walRecordsWritten;
    }

    const setBodySamplesMs: number[] = [];
    let setBodyWalTotal = 0;
    for (let i = 0; i < mutationSamplesCount; i++) {
      const c = createWorkCounters();
      const t0 = performance.now();
      topics.setBody(
        {
          actorDid: ALICE_DID,
          topicId: firstAllocatedId,
          body: `Updated Markdown body rev ${i + 1} referencing @top/${
            (i % 10) + 1
          } and ${preStats.mostReferencedHubId}.`,
        },
        c,
      );
      setBodySamplesMs.push(performance.now() - t0);
      setBodyWalTotal += c.walRecordsWritten;
    }

    const mentionSamplesMs: number[] = [];
    const seqBeforeMentions = topics.tupleStore.headSeq();
    for (let i = 0; i < mutationSamplesCount; i++) {
      const t0 = performance.now();
      topics.mention({
        actorDid: ALICE_DID,
        sourceTopicId: firstAllocatedId,
        targetTopicId: "top/42",
      });
      topics.unmention({
        actorDid: ALICE_DID,
        sourceTopicId: firstAllocatedId,
        targetTopicId: "top/42",
      });
      mentionSamplesMs.push(performance.now() - t0);
    }
    const mentionWavesTotal = topics.tupleStore.headSeq() - seqBeforeMentions;

    // CFC §8.17 differential check on the real hub with 1 TeamEng mention.
    const teamEngProbe = topics.submitTopic({
      actorDid: ALICE_DID,
      title: "TeamEng hub security review",
      body: "Confidential architecture follow-up.",
      confidentiality: "team-eng",
    });
    topics.mention({
      actorDid: ALICE_DID,
      sourceTopicId: teamEngProbe.id,
      targetTopicId: preStats.mostReferencedHubId,
    });
    const aliceTeamEngFail = topics.getReferencedBy(
      preStats.mostReferencedHubId,
      ALICE_DID,
      "fail",
    );
    const charlieTeamEngFail = topics.getReferencedBy(
      preStats.mostReferencedHubId,
      CHARLIE_DID,
      "fail",
    );
    const charlieTeamEngCleared = topics.getReferencedBy(
      preStats.mostReferencedHubId,
      CHARLIE_DID,
      "cleared",
    );
    topics.unmention({
      actorDid: ALICE_DID,
      sourceTopicId: teamEngProbe.id,
      targetTopicId: preStats.mostReferencedHubId,
    });

    // History-invariance test: real board vs real board + 5,000 archived topics.
    const baseTopicCount = topics.totalTopicCount;
    const topActiveBefore = topics.listActiveTopics(ALICE_DID, 50)[0]?.id ?? "";
    const boardOpenBeforeSamplesMs: number[] = [];
    const getTopicBeforeSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const tb0 = performance.now();
      topics.listActiveTopics(ALICE_DID, 50);
      topics.pullBoardWindow(ALICE_DID);
      boardOpenBeforeSamplesMs.push(performance.now() - tb0);

      const tg0 = performance.now();
      topics.getTopic(preStats.heaviestTopicId, ALICE_DID);
      getTopicBeforeSamplesUs.push((performance.now() - tg0) * 1000);
    }

    topics.seedBulkTopics(archivedSeedCount, undefined, { archived: true });
    const expandedTopicCount = topics.totalTopicCount;
    const topActiveAfter = topics.listActiveTopics(ALICE_DID, 50)[0]?.id ?? "";
    const boardOpenAfterSamplesMs: number[] = [];
    const getTopicAfterSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const tb0 = performance.now();
      topics.listActiveTopics(ALICE_DID, 50);
      topics.pullBoardWindow(ALICE_DID);
      boardOpenAfterSamplesMs.push(performance.now() - tb0);

      const tg0 = performance.now();
      topics.getTopic(preStats.heaviestTopicId, ALICE_DID);
      getTopicAfterSamplesUs.push((performance.now() - tg0) * 1000);
    }
    peakMemory = maxMemorySnapshot(peakMemory, captureMemory());

    const boardOpenBeforeStats = summarizeMs(boardOpenBeforeSamplesMs);
    const boardOpenAfterStats = summarizeMs(boardOpenAfterSamplesMs);
    const getTopicBeforeStats = summarizeUs(getTopicBeforeSamplesUs);
    const getTopicAfterStats = summarizeUs(getTopicAfterSamplesUs);

    topics.close();
    topicsProfiles.close();

    // Section C: Faithful Cozy Lunch Poll.
    const pollProfilesDbPath = join(workRoot, "profiles-main.sqlite");
    const pollDbPath = join(workRoot, "lunch-poll.sqlite");
    const profiles = await CompiledProfileWorkspace.create({
      dbPath: pollProfilesDbPath,
    });
    const lunchPoll = await CompiledLunchPollWorkspace.create({
      profiles,
      dbPath: pollDbPath,
    });

    const castRes = lunchPoll.castVote({
      viewerPrincipal: ALICE_DID,
      optionId: "opt-4",
      voteType: "green",
    });
    const recastRes = lunchPoll.castVote({
      viewerPrincipal: ALICE_DID,
      optionId: "opt-4",
      voteType: "yellow",
    });
    const clearRes = lunchPoll.castVote({
      viewerPrincipal: ALICE_DID,
      optionId: "opt-4",
      voteType: "yellow",
    });

    const singleVoteSamplesUs: number[] = [];
    const voteColors = ["green", "yellow", "red"] as const;
    let lastBobVoteKey = "";
    for (let i = 0; i < iterations; i++) {
      const color = voteColors[i % voteColors.length];
      const t0 = performance.now();
      const vRes = lunchPoll.castVote({
        viewerPrincipal: BOB_DID,
        optionId: "opt-4",
        voteType: color,
      });
      singleVoteSamplesUs.push((performance.now() - t0) * 1000);
      lastBobVoteKey = vRes.voteKey;
    }

    // LunchPoll CFC IsAdmin floor & vote anti-forgery verification.
    lunchPoll.joinAs(CHARLIE_DID);
    let nonHostAdminRejected = true;
    const adminRejectSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      let rejected = false;
      try {
        lunchPoll.addOption({
          viewerPrincipal: CHARLIE_DID,
          title: "Unauthorized Option",
        });
      } catch {
        rejected = true;
      }
      adminRejectSamplesUs.push((performance.now() - t0) * 1000);
      if (!rejected) nonHostAdminRejected = false;
    }

    let voteForgeryRejected = false;
    try {
      lunchPoll.castVote({
        viewerPrincipal: CHARLIE_DID,
        voterProfileDid: ALICE_DID,
        optionId: "opt-1",
        voteType: "red",
      });
    } catch {
      voteForgeryRejected = true;
    }

    const pollAuthoredLookupSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      lunchPoll.authoredPrincipalOfVote(lastBobVoteKey);
      pollAuthoredLookupSamplesUs.push((performance.now() - t0) * 1000);
    }

    const tBurst0 = performance.now();
    const burstOut = lunchPoll.runKeyedVoteBurst(10, 10);
    const burstTotalMs = round3(performance.now() - tBurst0);

    const samplePollView = lunchPoll.getPollView({
      viewerDid: ALICE_DID,
      timeZone: "America/Los_Angeles",
    });
    const pollViewSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      lunchPoll.getPollView({
        viewerDid: ALICE_DID,
        timeZone: "America/Los_Angeles",
      });
      pollViewSamplesUs.push((performance.now() - t0) * 1000);
    }

    // Seed to N >= 100 total votes, measure #now/300 timezone rollover.
    const neededFor100 = Math.max(0, 100 - lunchPoll.totalVoteCount);
    if (neededFor100 > 0) {
      lunchPoll.seedHistoricalVotes(neededFor100);
    }
    const votesAtSmallScale = lunchPoll.totalVoteCount;
    const seqAt100Before = lunchPoll.tupleStore.headSeq();
    const rollover100SamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const tz = i % 2 === 0 ? "America/Los_Angeles" : "Asia/Tokyo";
      const t0 = performance.now();
      lunchPoll.getPollView({ viewerDid: ALICE_DID, timeZone: tz });
      rollover100SamplesUs.push((performance.now() - t0) * 1000);
    }
    const walWritesAt100 = lunchPoll.tupleStore.headSeq() - seqAt100Before;

    // Expand to N = 10,000 total votes, measure #now/300 timezone rollover.
    const neededFor10k = Math.max(0, 10_000 - lunchPoll.totalVoteCount);
    if (neededFor10k > 0) {
      lunchPoll.seedHistoricalVotes(neededFor10k);
    }
    const votesAtLargeScale = lunchPoll.totalVoteCount;
    const lunchPoll10kSqliteDiskBytes = measureSqliteDiskBytes(pollDbPath);
    const seqAt10kBefore = lunchPoll.tupleStore.headSeq();
    const rollover10kSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const tz = i % 2 === 0 ? "America/Los_Angeles" : "Asia/Tokyo";
      const t0 = performance.now();
      lunchPoll.getPollView({ viewerDid: ALICE_DID, timeZone: tz });
      rollover10kSamplesUs.push((performance.now() - t0) * 1000);
    }
    const walWritesAt10k = lunchPoll.tupleStore.headSeq() - seqAt10kBefore;
    peakMemory = maxMemorySnapshot(peakMemory, captureMemory());

    const rollover100Stats = summarizeUs(rollover100SamplesUs);
    const rollover10kStats = summarizeUs(rollover10kSamplesUs);
    lunchPoll.close();

    // Section D: Faithful ProfileHome & FabriChat.
    const chatDbPath = join(workRoot, "fabrichat.sqlite");
    const chat = await CompiledFabriChatWorkspace.create({
      profiles,
      dbPath: chatDbPath,
    });

    // ProfileHome TrustedSurface owner verify, spoof reject, wishProfile, face.
    const ownerVerifySamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const res = profiles.verifyOwnerEditGesture(ALICE_DID, ALICE_DID);
      ownerVerifySamplesUs.push(res.elapsedUs);
    }

    let foreignSpoofRejected = true;
    const spoofSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      const attempt = profiles.attemptForeignFaceWrite({
        actorDid: BOB_DID,
        ownerDid: ALICE_DID,
        avatar: "🦹",
      });
      spoofSamplesUs.push((performance.now() - t0) * 1000);
      if (attempt.permitted) foreignSpoofRejected = false;
    }

    // Tampered foreign picture fallback to owner-written avatar & Loom floor.
    const originalAliceAvatar = profiles.wishProfile(ALICE_DID)?.avatar ?? "👩‍🔬";
    profiles.attemptForeignPictureWrite({
      actorDid: BOB_DID,
      ownerDid: ALICE_DID,
      picture: new Uint8Array([0x89, 0x50, 0x4e, 0x47]),
      allowTamperedRecordForFaceTest: true,
    });
    const faceAfterTamperedPic = profiles.profileFace(ALICE_DID);
    const tamperedPictureFallbackVerified =
      faceAfterTamperedPic !== undefined &&
      faceAfterTamperedPic.picture === undefined &&
      faceAfterTamperedPic.avatar === originalAliceAvatar;
    profiles.setAvatar(ALICE_DID, ALICE_DID, originalAliceAvatar);

    let selfAssertedIdentityRejected = false;
    try {
      profiles.addVerifiedIdentity({
        actorDid: ALICE_DID,
        ownerDid: ALICE_DID,
        type: "github.login",
        value: "self-claimed-alice",
        carryLoomIntegrity: false,
      });
    } catch {
      selfAssertedIdentityRejected = true;
    }

    let ownerPrivateBoundaryRefused = true;
    const ownerPrivateSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      let refused = false;
      try {
        profiles.listInboxOffers(BOB_DID, { targetInboxOwnerDid: ALICE_DID });
      } catch {
        refused = true;
      }
      ownerPrivateSamplesUs.push((performance.now() - t0) * 1000);
      if (!refused) ownerPrivateBoundaryRefused = false;
    }

    const wishSamplesUs: number[] = [];
    const faceSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const tw0 = performance.now();
      profiles.wishProfile(ALICE_DID);
      wishSamplesUs.push((performance.now() - tw0) * 1000);

      const tf0 = performance.now();
      profiles.profileFace(ALICE_DID);
      faceSamplesUs.push((performance.now() - tf0) * 1000);
    }

    // Private userSeq ShareInbox offer delivery + accept.
    profiles.createProfile({
      principalDid: VISITOR_DID,
      name: "Dana Park",
      avatar: "🧭",
      bio: "Testing isolated userSeq ShareInbox",
    });
    const inboxSamplesMs: number[] = [];
    const offerIterations = Math.min(iterations, 7);
    let shareInboxCrossUserIsolated = true;
    for (let i = 0; i < offerIterations; i++) {
      const t0 = performance.now();
      const room = chat.startGroupRoom({
        creatorPrincipal: ALICE_DID,
        title: `Inbox Benchmark Room ${i + 1}`,
        memberPrincipals: [VISITOR_DID],
      });
      const visitorOffers = profiles.listInboxOffers(VISITOR_DID);
      const pending = visitorOffers.find((o) =>
        o.roomId === room.id && o.status === "pending"
      );
      if (!pending) {
        throw new Error("Expected ShareInbox offer for VISITOR_DID");
      }
      if (
        profiles.listInboxOffers(CHARLIE_DID).some((o) => o.id === pending.id)
      ) {
        shareInboxCrossUserIsolated = false;
      }
      chat.acceptRoomOffer({
        viewerPrincipal: VISITOR_DID,
        offerId: pending.id,
      });
      inboxSamplesMs.push(performance.now() - t0);
    }

    // FabriChat sendMessage, toggleReaction, and K = 50 room open at 100 vs 10k.
    const scaleRoom = chat.startGroupRoom({
      creatorPrincipal: ALICE_DID,
      title: "Scale Benchmark Room",
      memberPrincipals: [BOB_DID, CHARLIE_DID],
      joinable: true,
    });

    const sendSamplesMs: number[] = [];
    let sendWalTotal = 0;
    let extractedTopicMentionVerified = false;
    const sendCount = Math.min(iterations, 10);
    let firstBenchMsgId = "";
    for (let i = 0; i < sendCount; i++) {
      const c = createWorkCounters();
      const t0 = performance.now();
      const msg = chat.sendMessage(
        {
          senderPrincipal: ALICE_DID,
          roomId: scaleRoom.id,
          body: `Live chat benchmark message #${i + 1} referencing @top/42.`,
        },
        c,
      );
      sendSamplesMs.push(performance.now() - t0);
      sendWalTotal += c.walRecordsWritten;
      if (i === 0) firstBenchMsgId = msg.id;
      if (msg.topicMentions.includes("top/42")) {
        extractedTopicMentionVerified = true;
      }
    }

    const reactSamplesMs: number[] = [];
    for (let i = 0; i < sendCount; i++) {
      const t0 = performance.now();
      chat.toggleReaction({
        actorPrincipal: BOB_DID,
        roomId: scaleRoom.id,
        messageId: firstBenchMsgId,
        emoji: "🎉",
      });
      reactSamplesMs.push(performance.now() - t0);
    }

    // FabriChat <TrustedSurface>, kernel authored-by multi-profile & DM checks.
    let unreviewedGestureRejected = true;
    const unreviewedSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      let rejected = false;
      try {
        chat.sendMessage({
          senderPrincipal: ALICE_DID,
          roomId: scaleRoom.id,
          body: "Unreviewed bypass probe",
          gesture: { bypassTrustedSurface: true },
        });
      } catch {
        rejected = true;
      }
      unreviewedSamplesUs.push((performance.now() - t0) * 1000);
      if (!rejected) unreviewedGestureRejected = false;
    }

    const aliceAlt = profiles.createProfile({
      profileId: "profile:alice-bench-alt",
      principalDid: ALICE_DID,
      name: "Alice Alt",
      avatar: "🧪",
      bio: "Secondary profile for kernel authored-by benchmark",
    });
    const editedUnderAlt = chat.editMessage({
      actorPrincipal: ALICE_DID,
      selectedProfileId: aliceAlt.profileId,
      roomId: scaleRoom.id,
      messageId: firstBenchMsgId,
      newBody:
        "Live chat benchmark message #1 edited via secondary profile @top/42.",
    });
    const authoredByMultiProfileEditVerified =
      editedUnderAlt.body?.includes("secondary profile") === true &&
      chat.authoredPrincipalOfMessage(firstBenchMsgId) === ALICE_DID;

    let sharedProfileHijackRejected = false;
    try {
      chat.editMessage({
        actorPrincipal: BOB_DID,
        selectedProfileId: ALICE_DID,
        roomId: scaleRoom.id,
        messageId: firstBenchMsgId,
        newBody: "Hijack attempt",
      });
    } catch {
      sharedProfileHijackRejected = true;
    }

    const dmRoom = chat.openDirect({
      viewerPrincipal: ALICE_DID,
      counterpartPrincipal: BOB_DID,
    });
    const bobDmMsg = chat.sendMessage({
      senderPrincipal: BOB_DID,
      roomId: dmRoom.id,
      body: "Bob 1:1 DM message",
    });
    let directCrossObliterateRejected = false;
    try {
      chat.obliterateMessage({
        actorPrincipal: ALICE_DID,
        roomId: dmRoom.id,
        messageId: bobDmMsg.id,
      });
    } catch {
      directCrossObliterateRejected = true;
    }

    let userCatalogBoundaryRefused = false;
    try {
      chat.readUserCatalog(BOB_DID, { targetCatalogOwnerDid: ALICE_DID });
    } catch {
      userCatalogBoundaryRefused = true;
    }

    const authoredCheckSamplesUs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      chat.authoredPrincipalOfMessage(firstBenchMsgId);
      authoredCheckSamplesUs.push((performance.now() - t0) * 1000);
    }

    const currentInScaleRoom = chat.listRooms(ALICE_DID).find((r) =>
      r.id === scaleRoom.id
    )?.messageCount ?? 0;
    if (currentInScaleRoom < 100) {
      chat.seedBulkMessages(scaleRoom.id, 100 - currentInScaleRoom);
    }
    let viewAt100 = chat.getRoomView(scaleRoom.id, ALICE_DID, {
      windowLimit: 50,
    });
    const openAt100SamplesMs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      viewAt100 = chat.getRoomView(scaleRoom.id, ALICE_DID, {
        windowLimit: 50,
      });
      openAt100SamplesMs.push(performance.now() - t0);
    }

    const countBefore10k = viewAt100.status === "ok"
      ? viewAt100.room.messageCount
      : 100;
    if (countBefore10k < 10_000) {
      chat.seedBulkMessages(scaleRoom.id, 10_000 - countBefore10k);
    }
    const fabrichat10kSqliteDiskBytes = measureSqliteDiskBytes(chatDbPath);
    let viewAt10k = chat.getRoomView(scaleRoom.id, ALICE_DID, {
      windowLimit: 50,
    });
    const openAt10kSamplesMs: number[] = [];
    for (let i = 0; i < iterations; i++) {
      const t0 = performance.now();
      viewAt10k = chat.getRoomView(scaleRoom.id, ALICE_DID, {
        windowLimit: 50,
      });
      openAt10kSamplesMs.push(performance.now() - t0);
    }
    peakMemory = maxMemorySnapshot(peakMemory, captureMemory());

    const openAt100Stats = summarizeMs(openAt100SamplesMs);
    const openAt10kStats = summarizeMs(openAt10kSamplesMs);

    chat.close();
    profiles.close();

    forceDoubleGc();
    const finalReleasedMemory = captureMemory();

    return {
      compiler,
      topics: {
        dataset: {
          spaceDid: snapshot.spaceDid,
          boardPieceId: snapshot.boardPieceId,
          snapshotJsonBytes: rawBytes,
          topicCount: importStats.importedTopics,
          maxNumericId: importStats.maxNumericId,
          distinctAuthorCount: preStats.distinctAuthorCount,
          totalComments: importStats.importedComments,
          activeComments: preStats.activeComments,
          retractedComments: preStats.retractedComments,
          totalLinks: importStats.importedLinks,
          activeLinks: preStats.activeLinks,
          retractedLinks: preStats.retractedLinks,
          explicitMentions: importStats.explicitCrossrefs,
          proseMentions: importStats.proseCrossrefs,
          totalCrossrefStatements: importStats.totalCrossrefs,
          totalBodyMarkdownBytes: preStats.totalBodyMarkdownBytes,
          totalCommentMarkdownBytes: preStats.totalCommentMarkdownBytes,
          totalMarkdownBytes: preStats.totalBodyMarkdownBytes +
            preStats.totalCommentMarkdownBytes,
          sqliteWalDiskBytesAfterImport: topicsSqliteDiskBytes,
          importTotalMs: round3(importStats.elapsedMs),
          importUsPerTopic: round3(
            (importStats.elapsedMs * 1000) /
              Math.max(1, importStats.importedTopics),
          ),
          importWalRecordsWritten: importCounters.walRecordsWritten,
        },
        fullBoardSurvey: {
          returnedTopicCount: surveyRows.length,
          serializedJsonWireBytes,
          latencyMs: summarizeMs(surveySamplesMs),
        },
        activeBoardOpenK50: {
          windowSize: firstOpenRows.length,
          coldFirstOpenMs,
          coldDiskReopenMs,
          warmLatencyMs: summarizeMs(boardOpenSamplesMs),
          pullRowsVisited: firstPullCounters.rowsVisited,
        },
        heaviestTopicOpen: {
          topicId: heaviestDetail.id,
          title: heaviestDetail.title,
          commentCount: heaviestDetail.comments.filter((c) => !c.removedAt)
            .length,
          linkCount: heaviestDetail.links.filter((l) => !l.removedAt).length,
          bodyBytes: TEXT_ENCODER.encode(heaviestDetail.body).byteLength,
          outboundCrossrefs: heaviestDetail.activeMentions.length,
          latencyUs: summarizeUs(heaviestSamplesUs),
        },
        hubBacklinks: {
          hubTopicId: preStats.mostReferencedHubId,
          hubTitle: hubDetail?.title ?? preStats.mostReferencedHubId,
          publicInboundBacklinkCount,
          failLatencyUs: summarizeUs(hubFailSamplesUs),
          clearedLatencyUs: summarizeUs(hubClearedSamplesUs),
          aliceTeamEngFailCount: aliceTeamEngFail.status === "ok"
            ? aliceTeamEngFail.items.length
            : 0,
          charlieTeamEngFailStatus: charlieTeamEngFail.status,
          charlieTeamEngClearedCount: charlieTeamEngCleared.status === "ok"
            ? charlieTeamEngCleared.items.length
            : 0,
          charlieSkipAuditEmitted: charlieTeamEngCleared.status === "ok" &&
            charlieTeamEngCleared.skipAuditRecord !== undefined,
        },
        liveMutations: {
          submitTopic: {
            firstAllocatedId,
            firstAllocatedEntityId,
            walRecordsPerOp: Math.round(submitWalTotal / mutationSamplesCount),
            latencyMs: summarizeMs(submitSamplesMs),
          },
          addCommentWithMention: {
            walRecordsPerOp: Math.round(commentWalTotal / mutationSamplesCount),
            latencyMs: summarizeMs(commentSamplesMs),
          },
          setBodyWithCrossrefs: {
            walRecordsPerOp: Math.round(setBodyWalTotal / mutationSamplesCount),
            latencyMs: summarizeMs(setBodySamplesMs),
          },
          mentionUnmentionRoundtrip: {
            walRecordsPerRoundtrip: Math.round(
              mentionWavesTotal / mutationSamplesCount,
            ),
            latencyMs: summarizeMs(mentionSamplesMs),
          },
          unnumberedTopicAndCapMention: {
            entityId: unnumberedEntityId,
            capMentionVerified,
            latencyMs: summarizeMs(unnumberedSamplesMs),
          },
          namesMapCapResolveUs: summarizeUs(namesMapCapSamplesUs),
        },
        historyInvariance: {
          baseTopicCount,
          expandedTopicCount,
          archivedTopicsAdded: archivedSeedCount,
          topActiveIdUnchanged: topActiveBefore === topActiveAfter,
          boardOpenBeforeMs: boardOpenBeforeStats,
          boardOpenAfterMs: boardOpenAfterStats,
          boardOpenRatio: round3(
            boardOpenAfterStats.medianMs /
              Math.max(0.001, boardOpenBeforeStats.medianMs),
          ),
          getTopicBeforeUs: getTopicBeforeStats,
          getTopicAfterUs: getTopicAfterStats,
          getTopicRatio: round3(
            getTopicAfterStats.medianUs /
              Math.max(0.1, getTopicBeforeStats.medianUs),
          ),
        },
      },
      lunchPoll: {
        keyedSingleVote: {
          castRowsVisited: castRes.counters.rowsVisited,
          recastRowsVisited: recastRes.counters.rowsVisited,
          clearRowsVisited: clearRes.counters.rowsVisited,
          walRecordsPerVote: recastRes.counters.walRecordsWritten,
          latencyUs: summarizeUs(singleVoteSamplesUs),
        },
        burst10x10: {
          waveCount: burstOut.waveCount,
          totalMs: burstTotalMs,
          usPerVote: round3((burstTotalMs * 1000) / burstOut.waveCount),
          walRecordsWritten: burstOut.counters.walRecordsWritten,
        },
        pollViewAndStats: {
          winnerTitle: samplePollView.winner?.option.title ?? "",
          optionCount: samplePollView.options.length,
          lunchStatsCount: samplePollView.lunchStats.length,
          latencyUs: summarizeUs(pollViewSamplesUs),
        },
        timezoneRolloverInvariance: {
          votesAtSmallScale,
          votesAtLargeScale,
          walWritesAt100,
          walWritesAt10k,
          rolloverAt100Us: rollover100Stats,
          rolloverAt10kUs: rollover10kStats,
          rolloverRatio10kOver100: round3(
            rollover10kStats.medianUs /
              Math.max(0.1, rollover100Stats.medianUs),
          ),
        },
        cfcIntegrity: {
          nonHostAdminRejected,
          voteForgeryRejected,
          adminFloorRejectUs: summarizeUs(adminRejectSamplesUs),
          authoredByLookupUs: summarizeUs(pollAuthoredLookupSamplesUs),
        },
      },
      fabriChatAndProfile: {
        profileHome: {
          ownerTrustedEditVerifyUs: summarizeUs(ownerVerifySamplesUs),
          foreignSpoofRejected,
          foreignSpoofRejectUs: summarizeUs(spoofSamplesUs),
          tamperedPictureFallbackVerified,
          selfAssertedIdentityRejected,
          ownerPrivateBoundaryRefused,
          ownerPrivateBoundaryCheckUs: summarizeUs(ownerPrivateSamplesUs),
          wishProfileLookupUs: summarizeUs(wishSamplesUs),
          profileFaceLookupUs: summarizeUs(faceSamplesUs),
          shareInboxOfferAcceptMs: summarizeMs(inboxSamplesMs),
          shareInboxCrossUserIsolated,
        },
        fabriChat: {
          firstMessageEntityId: firstBenchMsgId,
          sendMessageMs: summarizeMs(sendSamplesMs),
          sendWalRecordsPerOp: Math.round(sendWalTotal / sendCount),
          extractedTopicMentionVerified,
          toggleReactionMs: summarizeMs(reactSamplesMs),
          unreviewedGestureRejected,
          unreviewedGestureRejectUs: summarizeUs(unreviewedSamplesUs),
          authoredByMultiProfileEditVerified,
          sharedProfileHijackRejected,
          directCrossObliterateRejected,
          userCatalogBoundaryRefused,
          authoredByKernelCheckUs: summarizeUs(authoredCheckSamplesUs),
          windowLimit: 50,
          roomOpenAt100Ms: openAt100Stats,
          roomOpenAt10kMs: openAt10kStats,
          visibleCountAt100: viewAt100.status === "ok"
            ? viewAt100.allMessages.length
            : 0,
          visibleCountAt10k: viewAt10k.status === "ok"
            ? viewAt10k.allMessages.length
            : 0,
          totalCountAt100: viewAt100.status === "ok"
            ? viewAt100.room.messageCount
            : 0,
          totalCountAt10k: viewAt10k.status === "ok"
            ? viewAt10k.room.messageCount
            : 0,
          roomOpenRatio10kOver100: round3(
            openAt10kStats.medianMs / Math.max(0.001, openAt100Stats.medianMs),
          ),
        },
      },
      memoryAndDisk: {
        gcExposed,
        wasmBinaryBytes: wasmInfo.moduleByteLength ?? 0,
        wasmLinearMemoryBytes: wasmInfo.linearMemoryByteLength,
        baselineMemory,
        afterTopicsImportMemory,
        peakMemory,
        finalReleasedMemory,
        topicsWorkspaceRetainedHeapBytes,
        topicsSqliteDiskBytes,
        lunchPoll10kSqliteDiskBytes,
        fabrichat10kSqliteDiskBytes,
      },
    };
  } finally {
    if (ownsTempRoot) {
      await Deno.remove(workRoot, { recursive: true });
    }
  }
}
