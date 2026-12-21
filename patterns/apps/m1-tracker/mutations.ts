/**
 * Compiled Row Runtime v2 durable verbs for the Artifacts M1 Project Tracker.
 *
 * Every row table (`steps`, `runScorecards`, `watchedPrs`, `prAnnotations`,
 * `trackedTopics`, `topicQuestions`, `decisions`, `githubSnapshotPrs`) is
 * mutated directly in SQLite — zero override overlays or duplicate seeding
 * paths. Call `seedM1Defaults` once after `cf instantiate` to populate the
 * canonical M1 catalog idempotently.
 */

import { handler } from "@commonfabric/pattern-language";
import {
  isSafeHttpUrl,
  parseDecisionStatus,
  parseMilestoneTrack,
  parsePrUrlOrKey,
  parseStepStatus,
  parseTrackId,
} from "./helpers.ts";
import {
  seedDecisions,
  seedRunScorecards,
  seedSteps,
  seedTopicQuestions,
  seedTrackedTopics,
  seedWatchedPrs,
} from "./seed.ts";
import type {
  AstraVerdict,
  CheckRollup,
  DecisionStatus,
  M1TrackerState,
  MilestoneTrack,
  PriorityLevel,
  PrState,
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
  key: string;
  repo: string;
  number: number;
  title: string;
  url: string;
  author: string;
  headRefName: string;
  baseRefName: string;
  state: PrState;
  isDraft: boolean;
  createdAt: string;
  updatedAt: string;
  mergedAt?: string;
  track: TrackId;
  mergeable?: string;
  reviewDecision?: string;
  checkRollup: CheckRollup;
  checkTotal: number;
  failedChecks: string[];
  pendingCheckCount: number;
  cubicSignedOff: boolean;
  cubicUnresolvedThreads: number;
  cubicLastReviewAt?: string;
  astraVerdict: AstraVerdict;
  astraSummary: string;
  astraUpdatedAt?: string;
  astraUrl?: string;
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
  track?: TrackId;
  reason?: string;
};

export type RemoveWatchedPrEvent = {
  key: string;
};

export type AnnotatePrEvent = {
  key: string;
  priority?: PriorityLevel;
  note?: string;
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
  label?: string;
  role?: string;
};

export type RemoveTopicEvent = {
  number: number;
};

export type AddTopicQuestionEvent = {
  topicNumber: number;
  question: string;
  note?: string;
};

export type ToggleTopicQuestionEvent = {
  id: string;
};

export type AddDecisionEvent = {
  title: string;
  track?: TrackId;
  context?: string;
  recommendation?: string;
  relatedRef?: string;
};

export type UpdateDecisionEvent = {
  decisionId: string;
  status: DecisionStatus;
  decisionNote?: string;
};

function mintId(prefix: string, time: number, rand: number): string {
  const suffix = Math.floor(rand * 1_000_000);
  return `${prefix}-${time}-${suffix}`;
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
  for (const s of seedSteps()) {
    state.steps.push({
      id: s.id,
      track: s.track,
      stepNumber: s.stepNumber,
      title: s.title,
      description: s.description,
      status: s.status,
      linkedPrs: s.linkedPrs,
      note: s.note,
      updatedAt: s.updatedAt,
    });
  }
  for (const sc of seedRunScorecards()) {
    state.runScorecards.push({
      id: sc.id,
      track: sc.track,
      runLabel: sc.runLabel,
      date: sc.date,
      commit: sc.commit,
      passed: sc.passed,
      failed: sc.failed,
      notReached: sc.notReached,
      notJudged: sc.notJudged,
      durationMin: sc.durationMin,
      costUsd: sc.costUsd,
      summary: sc.summary,
      updatedAt: sc.updatedAt,
    });
  }
  for (const w of seedWatchedPrs()) {
    state.watchedPrs.push({
      key: w.key,
      repo: w.repo,
      number: w.number,
      track: w.track,
      reason: w.reason,
      addedAt: w.addedAt,
    });
  }
  for (const t of seedTrackedTopics()) {
    state.trackedTopics.push({
      number: t.number,
      label: t.label,
      role: t.role,
      addedAt: t.addedAt,
    });
  }
  for (const q of seedTopicQuestions()) {
    state.topicQuestions.push({
      id: q.id,
      topicNumber: q.topicNumber,
      question: q.question,
      status: q.status,
      note: q.note,
      createdAt: q.createdAt,
      updatedAt: q.updatedAt,
    });
  }
  for (const d of seedDecisions()) {
    state.decisions.push({
      id: d.id,
      title: d.title,
      track: d.track,
      context: d.context,
      recommendation: d.recommendation,
      status: d.status,
      decisionNote: d.decisionNote,
      relatedRef: d.relatedRef,
      createdAt: d.createdAt,
      updatedAt: d.updatedAt,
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
      body: `Updated milestone step ${stepId} to ${parsedStatus}`,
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
  const seen = new Set<string>();
  const rows: SnapshotPrInput[] = [];
  for (const pr of pullRequests) {
    const key = pr.key.trim();
    if (key !== "" && !seen.has(key)) {
      seen.add(key);
      rows.push(pr);
    }
  }
  for (const existing of state.githubSnapshotPrs) {
    state.githubSnapshotPrs.remove(existing);
  }
  for (const pr of rows) {
    const rawAstraUrl = pr.astraUrl ?? "";
    state.githubSnapshotPrs.push({
      key: pr.key.trim(),
      repo: pr.repo.trim(),
      number: pr.number,
      title: pr.title,
      url: isSafeHttpUrl(pr.url) ? pr.url.trim() : "",
      author: pr.author,
      headRefName: pr.headRefName,
      baseRefName: pr.baseRefName,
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
      cubicLastReviewAt: pr.cubicLastReviewAt ?? "",
      astraVerdict: pr.astraVerdict,
      astraSummary: pr.astraSummary,
      astraUpdatedAt: pr.astraUpdatedAt ?? "",
      astraUrl: isSafeHttpUrl(rawAstraUrl) ? rawAstraUrl.trim() : "",
    });
  }
  state.githubGeneratedAt = generatedAt.trim() ||
    new Date(time).toISOString();
  state.githubSource = source.trim() || "sync-m1";
  state.activity.push({
    body: `Synced GitHub PR snapshot (${rows.length} PRs)`,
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
  const parsedKey = parsed.key;
  const parsedRepo = parsed.repo;
  const parsedNumber = parsed.number;
  const track: TrackId = parseTrackId(rawTrack ?? "") ?? "overlap";
  const reason = (rawReason ?? "").trim();
  const existing = state.watchedPrs.find((w) => w.key === parsedKey);
  if (existing !== undefined) {
    existing.track = track;
    if (reason !== "") existing.reason = reason;
  } else {
    state.watchedPrs.push({
      key: parsedKey,
      repo: parsedRepo,
      number: parsedNumber,
      track,
      reason,
      addedAt: time,
    });
  }
  state.activity.push({
    body: `Added watched PR ${parsedKey}`,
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
  if (key === "") throw new Error("Missing PR key.");
  const existing = state.prAnnotations.find((a) => a.key === key);
  if (existing !== undefined) {
    if (priority !== undefined) existing.priority = priority;
    if (note !== undefined) existing.note = note.trim();
    existing.updatedAt = time;
  } else {
    state.prAnnotations.push({
      key,
      priority: priority ?? "normal",
      note: (note ?? "").trim(),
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
  if (!Number.isSafeInteger(number) || number < 1) {
    throw new Error("Topic number must be a positive integer.");
  }
  const rawLabel = (rawLabelArg ?? "").trim();
  const label = rawLabel || `top/${number}`;
  const role = (rawRoleArg ?? "").trim();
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
  if (!Number.isSafeInteger(topicNumber) || topicNumber < 1) {
    throw new Error("Invalid topic number.");
  }
  if (question === "") throw new Error("Question text is required.");
  state.topicQuestions.push({
    id: mintId("tq", time, random()),
    topicNumber,
    question,
    status: "open",
    note: (note ?? "").trim(),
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
    if (title === "") throw new Error("Decision title is required.");
    const track: TrackId = parseTrackId(rawTrack ?? "") ?? "overlap";
    state.decisions.push({
      id: mintId("dec", time, random()),
      title,
      track,
      context: (context ?? "").trim(),
      recommendation: (recommendation ?? "").trim(),
      status: "open",
      decisionNote: "",
      relatedRef: (relatedRef ?? "").trim(),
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
  if (id === "" || parsedStatus === undefined) {
    throw new Error("Invalid decisionId or status.");
  }
  const existing = state.decisions.find((d) => d.id === id);
  if (existing !== undefined) {
    existing.status = parsedStatus;
    if (decisionNote !== undefined) existing.decisionNote = decisionNote.trim();
    existing.updatedAt = time;
    state.activity.push({
      body: `Updated decision ${id} to ${parsedStatus}`,
      actor: issuer,
      at: time,
    });
  }
});

export type { CfInputEvent, SelectChangeEvent } from "./ui-handlers.ts";
export {
  selectViewHandler,
  setSearchQueryHandler,
  setTrackFilterHandler,
} from "./ui-handlers.ts";
