/**
 * Compiled Row Runtime v2 types for the Artifacts M1 Project Tracker.
 *
 * All durable tracker collections (`steps`, `runScorecards`, `watchedPrs`,
 * `prAnnotations`, `trackedTopics`, `topicQuestions`, `decisions`,
 * `githubSnapshotPrs`, `activity`) are first-class SQLite `PerSpace` row
 * tables (`interface`), populated idempotently via `seedM1Defaults` or
 * live verbs — keeping views lean and keyed on the Rust row engine.
 */

import type {
  BlobRef,
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  Principal,
  Wish,
} from "@commonfabric/pattern-language";

export const M1_GITHUB_SNAPSHOT_SCHEMA =
  "commonfabric.m1-tracker.github-snapshot.v2";

export const WATERSHED_HOST = "watershed.saga-castor.ts.net";
export const WATERSHED_TOPICS_SPACE_DID =
  "did:peer:3zQmNwKmwFBKtBSM3iCah3MUXD5rC9eqeyHYdvhGq3gZBG2t";
export const WATERSHED_TOPICS_BOARD_ADDRESS =
  "cf://watershed.saga-castor.ts.net/did:peer:3zQmNwKmwFBKtBSM3iCah3MUXD5rC9eqeyHYdvhGq3gZBG2t/cfrow1:0089e3b2e5206a968aa38d045f4343d6743e9c709877bad7332b9c93094f3adc";

// ---------------------------------------------------------------------------
// External Cross-Space Views (Bound via InstanceRef / Wish)
// ---------------------------------------------------------------------------

/** Public Profile space view (`patterns/system/profile`). */
export interface ProfileView {
  profile?: {
    principal: Principal;
    displayName: string;
    picture?: BlobRef;
  };
}

/** Row shape exported by Watershed's Topics board (`patterns/apps/topics/ui.tsx`). */
export type TopicsBoardActivityRow = {
  activity: number;
  author: string;
  count: number;
  filed: number;
  number: number;
  title: string;
};

export type TopicsBoardTopicRow = {
  author: string;
  body: string;
  continuation: string[];
  number: number;
  title: string;
};

/**
 * Structural interface for Watershed's single Topics board (`patterns/apps/topics/ui.tsx`).
 *
 * `revision` is a single-row scalar export that late-bound `InstanceRef` slots
 * project live; `activity` and `topics` on Watershed's Topics board are keyed
 * multi-row views (which runtime `accepts_slot` does not project as singleton
 * arrays), so they are optional here and complemented by `publishTopicsSnapshot`.
 */
export interface TopicsBoardView {
  revision: number;
  activity?: TopicsBoardActivityRow[];
  topics?: TopicsBoardTopicRow[];
}

/** Review entry exported by CFS's `cf-github-store` pattern. */
export type GithubStoreReview = {
  bodyExcerpt: string;
  commitId: string;
  isBot: boolean;
  login: string;
  state: string;
  submittedAt: string;
};

/** Pull request row exported by CFS's `cf-github-store` pattern. */
export type GithubStorePr = {
  author: string;
  baseRef: string;
  checkRollup: string;
  checkTotal: number;
  cubicLastReviewAt: string;
  cubicSignedOff: boolean;
  cubicThreadsUnknown: boolean;
  cubicUnresolvedThreads: number;
  draft: boolean;
  failedChecks: string[];
  headCommittedAt: string;
  headRef: string;
  headSha: string;
  htmlUrl: string;
  key: string;
  merged: boolean;
  mergedAt: string;
  number: number;
  pendingCheckCount: number;
  repo: string;
  requestedReviewers: string[];
  reviews: GithubStoreReview[];
  state: string;
  title: string;
  unresolvedThreads: number;
  updatedAt: string;
};

/** Structural interface for a bound `cf-github-store` instance. */
export interface GithubStoreView {
  available: boolean;
  pullRequestItems: GithubStorePr[];
}

/** Structural interface for a bound `EvalRunStore` instance. */
export interface EvalRunStoreView {
  runCount: number;
  latestSummaryMarkdown: string;
}

// ---------------------------------------------------------------------------
// Domain Enums & Value Types
// ---------------------------------------------------------------------------

export type ActiveViewId = "matrix" | "prs" | "topics" | "decisions";
export type MilestoneTrack = "m0" | "s1" | "s2" | "s3";
export type TrackId = MilestoneTrack | "overlap";

export type StepStatus =
  | "passing-live"
  | "merged"
  | "open-pr"
  | "local-branch"
  | "blocked"
  | "not-started";

export type PrState = "open" | "draft" | "merged" | "closed";
export type CheckRollup = "success" | "failure" | "pending" | "none";
export type AstraVerdict = "supports" | "holds" | "reviewed" | "none";
export type PrBucket = "ready" | "in-review" | "merged";
export type PriorityLevel = "high" | "normal" | "low";
export type DecisionStatus = "open" | "decided" | "deferred";
export type QuestionStatus = "open" | "resolved";

export type MilestoneStep = {
  id: string;
  track: MilestoneTrack;
  stepNumber: number;
  title: string;
  description: string;
  status: StepStatus;
  linkedPrs: string[];
  note: string;
  updatedAt: number;
};

export type PrChecksSummary = {
  rollup: CheckRollup;
  total: number;
  failed: string[];
  pendingCount: number;
};

export type PrCubicSummary = {
  signedOff: boolean;
  unresolvedThreads: number;
  threadsUnknown: boolean;
  lastReviewAt: string;
};

export type PrAstraSummary = {
  verdict: AstraVerdict;
  summary: string;
  updatedAt: string;
  url: string;
  commitId: string;
  stale: boolean;
};

export type PullRequestReadiness = {
  key: string;
  repo: string;
  number: number;
  title: string;
  url: string;
  author: string;
  headRefName: string;
  baseRefName: string;
  headSha: string;
  headCommittedAt: string;
  state: PrState;
  isDraft: boolean;
  createdAt: string;
  updatedAt: string;
  mergedAt: string;
  track: TrackId;
  mergeable: string;
  reviewDecision: string;
  checks: PrChecksSummary;
  cubic: PrCubicSummary;
  astra: PrAstraSummary;
  source: "store" | "snapshot" | "seed";
};

export type RunScorecardValue = {
  id: string;
  track: MilestoneTrack;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  notReached: number;
  notJudged: number;
  durationMin: number;
  costUsd: number;
  summary: string;
  updatedAt: number;
};

export type WatchedPrValue = {
  key: string;
  repo: string;
  number: number;
  track: TrackId;
  reason: string;
  addedAt: number;
};

export type TrackedTopicValue = {
  number: number;
  label: string;
  role: string;
  addedAt: number;
};

export type TopicRollupRow = {
  number: number;
  label: string;
  role: string;
  liveConnected: boolean;
  snapshotAvailable: boolean;
  liveTitle: string;
  liveAuthor: string;
  commentCount: number;
  lastActivityMs: number;
  bodySnippet: string;
};

export type TopicQuestionValue = {
  id: string;
  topicNumber: number;
  question: string;
  status: QuestionStatus;
  note: string;
  createdAt: number;
  updatedAt: number;
};

export type DecisionValue = {
  id: string;
  title: string;
  track: TrackId;
  context: string;
  recommendation: string;
  status: DecisionStatus;
  decisionNote: string;
  relatedRef: string;
  createdAt: number;
  updatedAt: number;
};

// ---------------------------------------------------------------------------
// Stored Row Entities (`interface` => Compiled Row table with identity)
// ---------------------------------------------------------------------------

export interface MilestoneStepRow {
  id: string;
  track: MilestoneTrack;
  stepNumber: number;
  title: string;
  description: string;
  status: StepStatus;
  linkedPrs: string[];
  note: string;
  updatedAt: number;
}

export interface RunScorecardRow {
  id: string;
  track: MilestoneTrack;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  notReached: number;
  notJudged: number;
  durationMin: number;
  costUsd: number;
  summary: string;
  updatedAt: number;
}

export interface SnapshotPrRow {
  key: string;
  repo: string;
  number: number;
  title: string;
  url: string;
  author: string;
  headRefName: string;
  baseRefName: string;
  headSha: string;
  headCommittedAt: string;
  state: PrState;
  isDraft: boolean;
  createdAt: string;
  updatedAt: string;
  mergedAt: string;
  track: TrackId;
  mergeable: string;
  reviewDecision: string;
  checkRollup: CheckRollup;
  checkTotal: number;
  failedChecks: string[];
  pendingCheckCount: number;
  cubicSignedOff: boolean;
  cubicUnresolvedThreads: number;
  cubicThreadsUnknown: boolean;
  cubicLastReviewAt: string;
  astraVerdict: AstraVerdict;
  astraSummary: string;
  astraUpdatedAt: string;
  astraUrl: string;
  astraCommitId: string;
}

export interface WatchedPrRow {
  key: string;
  repo: string;
  number: number;
  track: TrackId;
  reason: string;
  addedAt: number;
}

export interface PrAnnotationRow {
  key: string;
  priority: PriorityLevel;
  note: string;
  updatedAt: number;
}

export interface TrackedTopicRow {
  number: number;
  label: string;
  role: string;
  addedAt: number;
}

export interface TopicQuestionRow {
  id: string;
  topicNumber: number;
  question: string;
  status: QuestionStatus;
  note: string;
  createdAt: number;
  updatedAt: number;
}

export interface TopicSnapshotRow {
  number: number;
  title: string;
  author: string;
  commentCount: number;
  lastActivityMs: number;
  bodySnippet: string;
}

export interface DecisionRow {
  id: string;
  title: string;
  track: TrackId;
  context: string;
  recommendation: string;
  status: DecisionStatus;
  decisionNote: string;
  relatedRef: string;
  createdAt: number;
  updatedAt: number;
}

export interface ActivityEntryRow {
  body: string;
  actor: Principal;
  at: number;
}

export type SessionDraft = {
  editingId: string;
  status: string;
  note: string;
  formA: string;
  formB: string;
  formC: string;
};

export function emptySessionDraft(): SessionDraft {
  return {
    editingId: "",
    status: "",
    note: "",
    formA: "",
    formB: "",
    formC: "",
  };
}

// ---------------------------------------------------------------------------
// Complete Pattern Input State
// ---------------------------------------------------------------------------

export interface M1TrackerState {
  title: PerSpace<Default<string, "Artifacts M1 Project Tracker">>;

  /** Viewer's Home profile (optional wish). */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** Live Watershed Topics board (`patterns/apps/topics/ui.tsx`), bound via input or `linkTopicsBoard`. */
  topicsBoard?: InstanceRef<TopicsBoardView>;

  /** Live `cf-github-store` instance, bound via input or `linkGithubStore`. */
  githubStore?: InstanceRef<GithubStoreView>;

  /** Live `EvalRunStore` instance (`patterns/apps/eval-run-store`), bound via input or `linkEvalRunStore`. */
  evalRunStore?: InstanceRef<EvalRunStoreView>;

  /** Synced GitHub PR snapshot metadata & rows. */
  githubGeneratedAt: PerSpace<Default<string, "">>;
  githubSource: PerSpace<Default<string, "">>;
  githubSnapshotPrs: PerSpace<Default<SnapshotPrRow[], []>>;

  /** First-class durable SQLite row tables. */
  seeded: PerSpace<Default<boolean, false>>;
  steps: PerSpace<Default<MilestoneStepRow[], []>>;
  runScorecards: PerSpace<Default<RunScorecardRow[], []>>;
  watchedPrs: PerSpace<Default<WatchedPrRow[], []>>;
  prAnnotations: PerSpace<Default<PrAnnotationRow[], []>>;
  trackedTopics: PerSpace<Default<TrackedTopicRow[], []>>;
  topicsSnapshot: PerSpace<Default<TopicSnapshotRow[], []>>;
  topicsSnapshotRevision: PerSpace<Default<number, 0>>;
  topicQuestions: PerSpace<Default<TopicQuestionRow[], []>>;
  decisions: PerSpace<Default<DecisionRow[], []>>;
  activity: PerSpace<Default<ActivityEntryRow[], []>>;

  /** Session-local navigation, filters & editor scalars (`PerSession` on root). */
  activeView: PerSession<Default<ActiveViewId, "matrix">>;
  trackFilter: PerSession<Default<string, "all">>;
  searchQuery: PerSession<Default<string, "">>;
  draftId: PerSession<Default<string, "">>;
  draftStatus: PerSession<Default<string, "">>;
  draftNote: PerSession<Default<string, "">>;
  expandedScorecardTrack: PerSession<Default<string, "">>;
}
