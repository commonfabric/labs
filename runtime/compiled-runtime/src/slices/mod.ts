/**
 * End-to-end validation and benchmark slices A–D (`LunchPoll`, `Topics`,
 * Cold-Open `Home`/`FabriChatRoom`, and Co-Hosted `100`-Space / `50 ms` WAN
 * Federated Execution).
 */

export {
  type FourArmAttributionReport,
  type LatencyStats,
  type LunchPollCrashDrillReport,
  type LunchPollScaleMetrics,
  type LunchPollSliceOptions,
  type LunchPollSliceReport,
  type LunchPollTimezoneRolloverReport,
  runLunchPollSlice,
} from "./lunch-poll-slice.ts";

export {
  type BacklinkTruthTableReport,
  type FivePullRegimesReport,
  type IndexedSqlControlReport,
  runTopicsSlice,
  type TopicsLatencyStats,
  type TopicsScaleMetrics,
  type TopicsSliceOptions,
  type TopicsSliceReport,
  type TopicsStressReport,
  type TwoHopJoinWalkReport,
} from "./topics-slice.ts";

export {
  type ColdOpenModeSummary,
  type ColdOpenSliceOptions,
  type ColdOpenSliceReport,
  type ColdOpenSurfaceName,
  type FirstTimeHomeCreationReport,
  runColdOpenSlice,
  type ScaleInvarianceCheck,
  type TrustedDisclosureApprovalReport,
} from "./cold-open-slice.ts";

export {
  type FederationSliceOptions,
  type FederationSliceReport,
  type LatencyMetricSummary,
  type MidLeaseRevocationReport,
  runFederationSlice,
  type SubPlanPullSummary,
  type WeaverFanOutComparison,
} from "./federation-slice.ts";

export {
  type CfcInterningHeapMetrics,
  type HeapProfileSliceOptions,
  type HeapProfileSliceReport,
  type LunchPollBurstHeapMetrics,
  type MultiSpacePoolHeapMetrics,
  type PerSpaceScaleHeapMetrics,
  type ProcessMemorySnapshot,
  type PullRegimesHeapMetrics,
  runHeapProfileSlice,
  type WasmEngineHeapMetrics,
} from "./heap-profile-slice.ts";

export {
  buildSyntheticTopicsBoardSnapshot,
  type FaithfulCompilerBenchmarkSection,
  type FaithfulFabriChatAndProfileSection,
  type FaithfulLatencyMs,
  type FaithfulLatencyUs,
  type FaithfulLunchPollBenchmarkSection,
  type FaithfulMemoryAndDiskSection,
  type FaithfulModuleCompileMetrics,
  type FaithfulPatternsBenchmarkOptions,
  type FaithfulPatternsBenchmarkReport,
  type FaithfulTopicsBenchmarkSection,
  loadTopicsBoardSnapshot,
  runFaithfulPatternsBenchmark,
} from "./faithful-patterns-bench.ts";
