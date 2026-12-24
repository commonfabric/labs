/**
 * Compiled Row Runtime v2 durable verbs for the Artifacts M1 Project Tracker.
 *
 * Every row table (`steps`, `runScorecards`, `watchedPrs`, `prAnnotations`,
 * `trackedTopics`, `topicQuestions`, `decisions`, `githubSnapshotPrs`) is
 * mutated directly in SQLite — zero override overlays or duplicate seeding
 * paths. Call `seedM1Defaults` once after `cf instantiate` to populate the
 * canonical M1 catalog idempotently.
 */

import { handler, type InstanceRef } from "@commonfabric/pattern-language";
import {
  isSafeHttpUrl,
  parseDecisionStatus,
  parseMilestoneTrack,
  parsePriorityLevel,
  parsePrUrlOrKey,
  parseStepStatus,
  parseTrackId,
} from "./helpers.ts";
import {
  seedDecisionsTsv,
  seedQuestionsTsv,
  seedScorecardsTsv,
  seedStepsTsv,
  seedTopicsTsv,
} from "./seed.ts";
import type {
  AstraVerdict,
  CheckRollup,
  DecisionStatus,
  EvalRunStoreView,
  GithubStoreView,
  M1TrackerState,
  MilestoneTrack,
  PrState,
  StepStatus,
  TopicsBoardView,
  TrackId,
} from "./types.ts";

// ---------------------------------------------------------------------------
// Verb Event Types
// ---------------------------------------------------------------------------

export type SetStepStatusEvent = {
  stepId: string;
  status: string;
  title?: string;
  track?: MilestoneTrack;
  stepNumber?: number;
  description?: string;
  linkedPrs?: string[];
  note?: string;
};

export type SnapshotPrInput = {
  astraCommitId?: string;
  astraSummary: string;
  astraUpdatedAt?: string;
  astraUrl?: string;
  astraVerdict: AstraVerdict;
  author: string;
  baseRefName: string;
  checkRollup: CheckRollup;
  checkTotal: number;
  createdAt: string;
  cubicLastReviewAt?: string;
  cubicSignedOff: boolean;
  cubicThreadsUnknown?: boolean;
  cubicUnresolvedThreads: number;
  failedChecks: string[];
  headCommittedAt?: string;
  headRefName: string;
  headSha?: string;
  isDraft: boolean;
  key: string;
  mergeable?: string;
  mergedAt?: string;
  number: number;
  pendingCheckCount: number;
  repo: string;
  reviewDecision?: string;
  state: PrState;
  title: string;
  track: TrackId;
  updatedAt: string;
  url: string;
};

export type PublishGitHubSnapshotEvent = {
  generatedAt: string;
  source: string;
  pullRequests: SnapshotPrInput[];
};

export type PublishRunScorecardEvent = {
  track: MilestoneTrack;
  runLabel: string;
  date: string;
  commit: string;
  passed: number;
  failed: number;
  notReached?: number;
  notJudged?: number;
  durationMin?: number;
  costUsd?: number;
  summary: string;
};

export type AddWatchedPrEvent = {
  pr: string;
  track: string;
  reason: string;
};

export type RemoveWatchedPrEvent = {
  key: string;
};

export type AnnotatePrEvent = {
  key: string;
  priority: string;
  note: string;
};

export type TopicSnapshotInput = {
  number: number;
  title: string;
  author: string;
  commentCount: number;
  lastActivityMs: number;
  bodySnippet: string;
};

export type PublishTopicsSnapshotEvent = {
  revision: number;
  topics: TopicSnapshotInput[];
};

export type AddTopicEvent = {
  number: number;
  label: string;
  role: string;
};

export type RemoveTopicEvent = {
  number: number;
};

export type AddTopicQuestionEvent = {
  topicNumber: number;
  question: string;
  note: string;
};

export type ToggleTopicQuestionEvent = {
  id: string;
};

export type AddDecisionEvent = {
  title: string;
  track: string;
  context: string;
  recommendation: string;
  relatedRef: string;
};

export type UpdateDecisionEvent = {
  decisionId: string;
  status: string;
  decisionNote: string;
};

export function mintId(prefix: string, time: number, rand: number): string {
  const suffix = Math.floor(rand * 1_000_000);
  return `${prefix}-${time}-${suffix}`;
}

export function stepActivityBody(stepId: string, status: StepStatus): string {
  return `Updated milestone step ${stepId} to ${status}`;
}

export function decisionActivityBody(
  id: string,
  status: DecisionStatus,
): string {
  return `Updated decision ${id} to ${status}`;
}

function isOlderTimestamp(candidate: string, current: string): boolean {
  if (current === "") return false;
  return candidate < current;
}

// ---------------------------------------------------------------------------
// Idempotent M1 Catalog Initializer
// ---------------------------------------------------------------------------

export const seedM1DefaultsHandler = handler<
  void,
  Pick<
    M1TrackerState,
    | "seeded"
    | "steps"
    | "runScorecards"
    | "watchedPrs"
    | "trackedTopics"
    | "topicQuestions"
    | "decisions"
    | "activity"
  >
>((_, state, { issuer, time }) => {
  if (state.seeded) return;
  for (const stepLine of seedStepsTsv().split("\n")) {
    const sp = stepLine.split("\t");
    state.steps.push({
      id: sp.at(0) ?? "",
      track: parseMilestoneTrack(sp.at(1) ?? "s1") ?? "s1",
      stepNumber: Number(sp.at(2) ?? "1"),
      title: sp.at(5) ?? "",
      description: sp.at(6) ?? "",
      status: parseStepStatus(sp.at(3) ?? "not-started") ?? "not-started",
      linkedPrs: (sp.at(4) ?? "").split(",").filter((x) => x !== ""),
      note: sp.at(7) ?? "",
      updatedAt: 0,
    });
  }
  for (const scLine of seedScorecardsTsv().split("\n")) {
    const cp = scLine.split("\t");
    state.runScorecards.push({
      id: cp.at(0) ?? "",
      track: parseMilestoneTrack(cp.at(1) ?? "s1") ?? "s1",
      runLabel: cp.at(2) ?? "",
      date: cp.at(3) ?? "",
      commit: cp.at(4) ?? "",
      passed: Number(cp.at(5) ?? "0"),
      failed: Number(cp.at(6) ?? "0"),
      notReached: Number(cp.at(7) ?? "0"),
      notJudged: Number(cp.at(8) ?? "0"),
      durationMin: Number(cp.at(9) ?? "0"),
      costUsd: Number(cp.at(10) ?? "0"),
      updatedAt: Number(cp.at(11) ?? "0"),
      summary: cp.at(12) ?? "",
    });
  }
  state.watchedPrs.push({
    key: "commonfabric/cfs#12852",
    repo: "commonfabric/cfs",
    number: 12852,
    track: "overlap",
    reason:
      "Berni's release-by-stance R3 + G1 (+844 chars to STANDING_RESERVE); directly interacts with wp-4 SHARED_ARTIFACT.",
    addedAt: 1797379200000,
  });
  for (const topLine of seedTopicsTsv().split("\n")) {
    const tp = topLine.split("\t");
    state.trackedTopics.push({
      number: Number(tp.at(0) ?? "0"),
      addedAt: Number(tp.at(1) ?? "0"),
      label: tp.at(2) ?? "",
      role: tp.at(3) ?? "",
    });
  }
  for (const qLine of seedQuestionsTsv().split("\n")) {
    const qp = qLine.split("\t");
    const qts = Number(qp.at(2) ?? "0");
    state.topicQuestions.push({
      id: qp.at(0) ?? "",
      topicNumber: Number(qp.at(1) ?? "0"),
      question: qp.at(3) ?? "",
      status: "open",
      note: qp.at(4) ?? "",
      createdAt: qts,
      updatedAt: qts,
    });
  }
  for (const decLine of seedDecisionsTsv().split("\n")) {
    const dp = decLine.split("\t");
    state.decisions.push({
      id: dp.at(0) ?? "",
      track: parseTrackId(dp.at(1) ?? "overlap") ?? "overlap",
      title: dp.at(2) ?? "",
      context: dp.at(3) ?? "",
      recommendation: dp.at(4) ?? "",
      status: "open",
      decisionNote: "",
      relatedRef: dp.at(5) ?? "",
      createdAt: 1797379200000,
      updatedAt: 1797379200000,
    });
  }
  state.seeded = true;
  state.activity.push({
    body: "Loaded canonical M1 milestone catalog",
    actor: issuer,
    at: time,
  });
});

// ---------------------------------------------------------------------------
// Exported Durable Verbs
// ---------------------------------------------------------------------------

export const setStepStatusHandler = handler<
  SetStepStatusEvent,
  Pick<M1TrackerState, "steps" | "activity">
>(
  (
    {
      stepId: rawStepId,
      status,
      title,
      track,
      stepNumber,
      description,
      linkedPrs,
      note,
    },
    state,
    { issuer, time },
  ) => {
    const stepId = rawStepId.trim();
    const parsedStatus = parseStepStatus(status);
    if (stepId === "" || parsedStatus === undefined) {
      throw new Error("Invalid stepId or status.");
    }
    const existing = state.steps.find((s) => s.id === stepId);
    const hasLinkedPrs = linkedPrs !== undefined;
    const emptyPrs: string[] = [];
    const nextLinked = (linkedPrs ?? emptyPrs)
      .map((p) => p.trim())
      .filter((p) => p !== "");
    const hasNote = note !== undefined;
    const noteText = (note ?? "").trim();
    if (existing !== undefined) {
      existing.status = parsedStatus;
      if (hasLinkedPrs) existing.linkedPrs = nextLinked;
      if (hasNote) existing.note = noteText;
      existing.updatedAt = time;
    } else {
      const parsedTrack = parseMilestoneTrack(track ?? "") ?? "s1";
      state.steps.push({
        id: stepId,
        track: parsedTrack,
        stepNumber: stepNumber ?? state.steps.length + 1,
        title: (title ?? "").trim() || stepId,
        description: (description ?? "").trim(),
        status: parsedStatus,
        linkedPrs: nextLinked,
        note: noteText,
        updatedAt: time,
      });
    }
    state.activity.push({
      body: stepActivityBody(stepId, parsedStatus),
      actor: issuer,
      at: time,
    });
  },
);

export const publishGitHubSnapshotHandler = handler<
  PublishGitHubSnapshotEvent,
  Pick<
    M1TrackerState,
    "githubGeneratedAt" | "githubSource" | "githubSnapshotPrs" | "activity"
  >
>(({ generatedAt, source, pullRequests }, state, { issuer, time }) => {
  const nextGeneratedAt = generatedAt.trim() || new Date(time).toISOString();
  if (isOlderTimestamp(nextGeneratedAt, state.githubGeneratedAt)) {
    return;
  }
  for (const existing of state.githubSnapshotPrs) {
    state.githubSnapshotPrs.remove(existing);
  }
  const seen = new Set<string>();
  let syncedCount = 0;
  for (const pr of pullRequests) {
    const key = pr.key.trim();
    if (key !== "" && !seen.has(key)) {
      seen.add(key);
      syncedCount += 1;
      const rawAstraUrl = pr.astraUrl ?? "";
      state.githubSnapshotPrs.push({
        key,
        repo: pr.repo.trim(),
        number: pr.number,
        title: pr.title,
        url: isSafeHttpUrl(pr.url) ? pr.url.trim() : "",
        author: pr.author,
        headRefName: pr.headRefName,
        baseRefName: pr.baseRefName,
        headSha: pr.headSha ?? "",
        headCommittedAt: pr.headCommittedAt ?? "",
        state: pr.state,
        isDraft: pr.isDraft,
        createdAt: pr.createdAt,
        updatedAt: pr.updatedAt,
        mergedAt: pr.mergedAt ?? "",
        track: parseTrackId(pr.track) ?? "overlap",
        mergeable: pr.mergeable ?? "UNKNOWN",
        reviewDecision: pr.reviewDecision ?? "",
        checkRollup: pr.checkRollup,
        checkTotal: pr.checkTotal,
        failedChecks: pr.failedChecks,
        pendingCheckCount: pr.pendingCheckCount,
        cubicSignedOff: pr.cubicSignedOff,
        cubicUnresolvedThreads: pr.cubicUnresolvedThreads,
        cubicThreadsUnknown: pr.cubicThreadsUnknown ?? false,
        cubicLastReviewAt: pr.cubicLastReviewAt ?? "",
        astraVerdict: pr.astraVerdict,
        astraSummary: pr.astraSummary,
        astraUpdatedAt: pr.astraUpdatedAt ?? "",
        astraUrl: isSafeHttpUrl(rawAstraUrl) ? rawAstraUrl.trim() : "",
        astraCommitId: pr.astraCommitId ?? "",
      });
    }
  }
  state.githubGeneratedAt = nextGeneratedAt;
  state.githubSource = source.trim() || "sync-m1";
  state.activity.push({
    body: `Synced GitHub PR snapshot (${syncedCount} PRs)`,
    actor: issuer,
    at: time,
  });
});

export const publishRunScorecardHandler = handler<
  PublishRunScorecardEvent,
  Pick<M1TrackerState, "runScorecards" | "activity">
>(
  (
    {
      track: rawTrack,
      runLabel: rawRunLabel,
      date,
      commit,
      passed,
      failed,
      notReached,
      notJudged,
      durationMin,
      costUsd,
      summary,
    },
    state,
    { issuer, time, random },
  ) => {
    const track = parseMilestoneTrack(rawTrack);
    if (track === undefined) throw new Error("Invalid milestone track.");
    const runLabel = rawRunLabel.trim();
    if (runLabel === "") throw new Error("Run label is required.");
    state.runScorecards.push({
      id: mintId(`run-${track}`, time, random()),
      track,
      runLabel,
      date: date.trim() || new Date(time).toISOString().slice(0, 10),
      commit: commit.trim() || "unknown",
      passed,
      failed,
      notReached: notReached ?? 0,
      notJudged: notJudged ?? 0,
      durationMin: durationMin ?? 0,
      costUsd: costUsd ?? 0,
      summary: summary.trim(),
      updatedAt: time,
    });
    state.activity.push({
      body:
        `Recorded ${track.toUpperCase()} scorecard: ${runLabel} (${passed} pass / ${failed} fail)`,
      actor: issuer,
      at: time,
    });
  },
);

export const addWatchedPrHandler = handler<
  AddWatchedPrEvent,
  Pick<M1TrackerState, "watchedPrs" | "activity">
>(({ pr, track: rawTrack, reason: rawReason }, state, { issuer, time }) => {
  const parsed = parsePrUrlOrKey(pr);
  if (parsed === undefined) {
    throw new Error("Enter a GitHub PR URL or shorthand like cfs#12852.");
  }
  const rawTrackTrimmed = rawTrack.trim();
  const parsedTrack = rawTrackTrimmed !== ""
    ? parseTrackId(rawTrackTrimmed)
    : undefined;
  if (rawTrackTrimmed !== "" && parsedTrack === undefined) {
    throw new Error("Invalid track.");
  }
  const reason = rawReason.trim();
  const existing = state.watchedPrs.find((w) => w.key === parsed.key);
  if (existing !== undefined) {
    if (parsedTrack !== undefined) existing.track = parsedTrack;
    if (reason !== "") existing.reason = reason;
  } else {
    state.watchedPrs.push({
      key: parsed.key,
      repo: parsed.repo,
      number: parsed.number,
      track: parsedTrack ?? "overlap",
      reason,
      addedAt: time,
    });
  }
  state.activity.push({
    body: `Added watched PR ${parsed.key}`,
    actor: issuer,
    at: time,
  });
});

export const removeWatchedPrHandler = handler<
  RemoveWatchedPrEvent,
  Pick<M1TrackerState, "watchedPrs" | "activity">
>(({ key: rawKey }, state, { issuer, time }) => {
  const key = rawKey.trim();
  if (key === "") return;
  const row = state.watchedPrs.find((w) => w.key === key);
  if (row !== undefined) {
    state.watchedPrs.remove(row);
    state.activity.push({
      body: `Removed watched PR ${key}`,
      actor: issuer,
      at: time,
    });
  }
});

export const annotatePrHandler = handler<
  AnnotatePrEvent,
  Pick<M1TrackerState, "prAnnotations" | "activity">
>(({ key: rawKey, priority, note }, state, { issuer, time }) => {
  const key = rawKey.trim();
  const parsedPriority = parsePriorityLevel(priority);
  if (key === "" || parsedPriority === undefined) return;
  const existing = state.prAnnotations.find((a) => a.key === key);
  if (existing !== undefined) {
    existing.priority = parsedPriority;
    existing.note = note.trim();
    existing.updatedAt = time;
  } else {
    state.prAnnotations.push({
      key,
      priority: parsedPriority,
      note: note.trim(),
      updatedAt: time,
    });
  }
  state.activity.push({
    body: `Annotated PR ${key}`,
    actor: issuer,
    at: time,
  });
});

export const publishTopicsSnapshotHandler = handler<
  PublishTopicsSnapshotEvent,
  Pick<
    M1TrackerState,
    "topicsSnapshot" | "topicsSnapshotRevision" | "activity"
  >
>(({ revision, topics }, state, { issuer, time }) => {
  if (revision < state.topicsSnapshotRevision) return;
  for (const existing of state.topicsSnapshot) {
    state.topicsSnapshot.remove(existing);
  }
  for (const row of topics) {
    if (Number.isSafeInteger(row.number) && row.number > 0) {
      state.topicsSnapshot.push({
        number: row.number,
        title: row.title,
        author: row.author,
        commentCount: row.commentCount,
        lastActivityMs: row.lastActivityMs,
        bodySnippet: row.bodySnippet,
      });
    }
  }
  state.topicsSnapshotRevision = revision;
  state.activity.push({
    body: `Synced ${topics.length} Watershed Topics at rev ${revision}`,
    actor: issuer,
    at: time,
  });
});

export const addTopicHandler = handler<
  AddTopicEvent,
  Pick<M1TrackerState, "trackedTopics" | "activity">
>((
  { number, label: rawLabelArg, role: rawRoleArg },
  state,
  { issuer, time },
) => {
  if (!Number.isSafeInteger(number) || number < 1) return;
  const rawLabel = rawLabelArg.trim();
  const label = rawLabel || `top/${number}`;
  const role = rawRoleArg.trim();
  const existing = state.trackedTopics.find((t) => t.number === number);
  if (existing !== undefined) {
    if (rawLabel !== "") existing.label = rawLabel;
    if (role !== "") existing.role = role;
  } else {
    state.trackedTopics.push({ number, label, role, addedAt: time });
  }
  state.activity.push({
    body: `Tracked Watershed Topic top/${number}`,
    actor: issuer,
    at: time,
  });
});

export const removeTopicHandler = handler<
  RemoveTopicEvent,
  Pick<M1TrackerState, "trackedTopics" | "activity">
>(({ number }, state, { issuer, time }) => {
  const row = state.trackedTopics.find((t) => t.number === number);
  if (row !== undefined) {
    state.trackedTopics.remove(row);
    state.activity.push({
      body: `Stopped tracking top/${number}`,
      actor: issuer,
      at: time,
    });
  }
});

export const addTopicQuestionHandler = handler<
  AddTopicQuestionEvent,
  Pick<M1TrackerState, "topicQuestions" | "activity">
>((
  { topicNumber, question: rawQuestion, note },
  state,
  { issuer, time, random },
) => {
  const question = rawQuestion.trim();
  if (
    !Number.isSafeInteger(topicNumber) || topicNumber < 1 || question === ""
  ) {
    return;
  }
  state.topicQuestions.push({
    id: mintId("tq", time, random()),
    topicNumber,
    question,
    status: "open",
    note: note.trim(),
    createdAt: time,
    updatedAt: time,
  });
  state.activity.push({
    body: `Added open question on top/${topicNumber}`,
    actor: issuer,
    at: time,
  });
});

export const toggleTopicQuestionHandler = handler<
  ToggleTopicQuestionEvent,
  Pick<M1TrackerState, "topicQuestions" | "activity">
>(({ id }, state, { issuer, time }) => {
  const cleanId = id.trim();
  if (cleanId === "") return;
  const row = state.topicQuestions.find((q) => q.id === cleanId);
  if (row !== undefined) {
    row.status = row.status === "open" ? "resolved" : "open";
    row.updatedAt = time;
    state.activity.push({
      body: `Marked Topic question ${cleanId} ${row.status}`,
      actor: issuer,
      at: time,
    });
  }
});

export const addDecisionHandler = handler<
  AddDecisionEvent,
  Pick<M1TrackerState, "decisions" | "activity">
>(
  (
    { title: rawTitle, track: rawTrack, context, recommendation, relatedRef },
    state,
    { issuer, time, random },
  ) => {
    const title = rawTitle.trim();
    if (title === "") return;
    const track = rawTrack.trim() !== ""
      ? (parseTrackId(rawTrack.trim()) ?? "overlap")
      : "overlap";
    state.decisions.push({
      id: mintId("dec", time, random()),
      title,
      track,
      context: context.trim(),
      recommendation: recommendation.trim(),
      status: "open",
      decisionNote: "",
      relatedRef: relatedRef.trim(),
      createdAt: time,
      updatedAt: time,
    });
    state.activity.push({
      body: `Added For-Gideon decision: ${title}`,
      actor: issuer,
      at: time,
    });
  },
);

export const updateDecisionHandler = handler<
  UpdateDecisionEvent,
  Pick<M1TrackerState, "decisions" | "activity">
>(({ decisionId, status, decisionNote }, state, { issuer, time }) => {
  const id = decisionId.trim();
  const parsedStatus = parseDecisionStatus(status);
  if (id === "" || parsedStatus === undefined) return;
  const existing = state.decisions.find((d) => d.id === id);
  if (existing !== undefined) {
    existing.status = parsedStatus;
    existing.decisionNote = decisionNote.trim();
    existing.updatedAt = time;
    state.activity.push({
      body: decisionActivityBody(id, parsedStatus),
      actor: issuer,
      at: time,
    });
  }
});

// ---------------------------------------------------------------------------
// Cross-Space Live Source Link Verb
// ---------------------------------------------------------------------------

export const linkSourcesHandler = handler<
  {
    topicsBoard?: InstanceRef<TopicsBoardView>;
    githubStore?: InstanceRef<GithubStoreView>;
    evalRunStore?: InstanceRef<EvalRunStoreView>;
    clearTopicsBoard?: boolean;
    clearGithubStore?: boolean;
    clearEvalRunStore?: boolean;
  },
  Pick<
    M1TrackerState,
    "topicsBoard" | "githubStore" | "evalRunStore" | "activity"
  >
>(
  (
    {
      topicsBoard,
      githubStore,
      evalRunStore,
      clearTopicsBoard,
      clearGithubStore,
      clearEvalRunStore,
    },
    state,
    { issuer, time },
  ) => {
    if (clearTopicsBoard) state.topicsBoard = undefined;
    else if (topicsBoard !== undefined) state.topicsBoard = topicsBoard;
    if (clearGithubStore) state.githubStore = undefined;
    else if (githubStore !== undefined) state.githubStore = githubStore;
    if (clearEvalRunStore) state.evalRunStore = undefined;
    else if (evalRunStore !== undefined) state.evalRunStore = evalRunStore;
    state.activity.push({
      body: "Updated live source bindings",
      actor: issuer,
      at: time,
    });
  },
);
