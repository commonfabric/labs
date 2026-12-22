// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Artifacts M1 Project Tracker — Level 2 Compiled Row Runtime v2 Pattern.
 *
 * First-class SQLite `PerSpace` row tables + live cross-space `InstanceRef`
 * bindings to Watershed's single Topics board and CFS's `cf-github-store`.
 * All `PerSession` navigation/editor/form state lives on the root plan;
 * the four tab list/card views are purely stateless sub-patterns.
 */

import {
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  buildTopicRollups,
  parseDecisionStatus,
  parsePriorityLevel,
  semanticPillStyle,
  sortDecisions,
} from "./helpers.ts";
import {
  addDecisionHandler,
  addTopicHandler,
  addTopicQuestionHandler,
  addWatchedPrHandler,
  annotatePrHandler,
  publishGitHubSnapshotHandler,
  publishRunScorecardHandler,
  publishTopicsSnapshotHandler,
  removeTopicHandler,
  removeWatchedPrHandler,
  seedM1DefaultsHandler,
  setStepStatusHandler,
  toggleTopicQuestionHandler,
  updateDecisionHandler,
} from "./mutations.ts";
import {
  countReadyPrs,
  countUniquePrs,
  mergePullRequests,
} from "./pr-readiness.ts";
import type {
  GithubStorePr,
  M1TrackerState,
  TopicsBoardActivityRow,
  TopicsBoardTopicRow,
} from "./types.ts";
import {
  selectViewHandler,
  setDraftNoteHandler,
  setDraftStatusHandler,
  setSearchQueryHandler,
  setTrackFilterHandler,
  toggleEditorHandler,
} from "./ui-handlers.ts";
import { DecisionsView } from "./view-decisions.tsx";
import {
  editorWrapStyle,
  formatLiveStoreMarkdown,
  formatLiveTopicsMarkdown,
  tabVariant,
  viewerDisplayName,
} from "./view-helpers.ts";
import { MatrixView } from "./view-matrix.tsx";
import { PrPipelineView } from "./view-prs.tsx";
import { TopicsView } from "./view-topics.tsx";

export const M1Tracker = pattern(
  (state: PatternState<M1TrackerState>, { viewer }) => {
    const role = myRole();
    const canEdit = role === "owner" || role === "writer";
    const viewerName = viewerDisplayName(state.profile, viewer);

    const seedM1Defaults = seedM1DefaultsHandler(state);
    const setStepStatus = setStepStatusHandler(state);
    const removeWatchedPr = removeWatchedPrHandler(state);
    const annotatePr = annotatePrHandler(state);
    const removeTopic = removeTopicHandler(state);
    const toggleTopicQuestion = toggleTopicQuestionHandler(state);
    const updateDecision = updateDecisionHandler(state);
    const selectView = selectViewHandler(state);
    const toggleEditor = toggleEditorHandler(state);

    const topicsBoard = state.topicsBoard;
    const topicsLive = topicsBoard !== undefined &&
      !isUnavailable(topicsBoard.revision);
    const topicsBoardRevision =
      topicsBoard !== undefined && !isUnavailable(topicsBoard.revision)
        ? topicsBoard.revision
        : 0;
    const emptyAct: TopicsBoardActivityRow[] = [];
    const emptyTop: TopicsBoardTopicRow[] = [];
    const liveTopicActivity = (
      topicsBoard !== undefined && topicsLive &&
        !isUnavailable(topicsBoard.activity)
        ? topicsBoard.activity
        : undefined
    ) ?? emptyAct;
    const liveTopicBodies = (
      topicsBoard !== undefined && topicsLive &&
        !isUnavailable(topicsBoard.topics)
        ? topicsBoard.topics
        : undefined
    ) ?? emptyTop;

    const githubStore = state.githubStore;
    const githubStoreLive = githubStore !== undefined &&
      !isUnavailable(githubStore.available) &&
      githubStore.available === true &&
      !isUnavailable(githubStore.pullRequestItems);
    const emptyStorePrs: GithubStorePr[] = [];
    const liveStorePrs = githubStore !== undefined && githubStoreLive &&
        !isUnavailable(githubStore.pullRequestItems)
      ? githubStore.pullRequestItems
      : emptyStorePrs;

    const needle = state.searchQuery.trim().toLowerCase();
    const openDecisionCount =
      state.decisions.filter((d) => d.status === "open").length;

    return {
      [TITLE]: state.title,
      name: state.title,
      seeded: state.seeded,
      activity: state.activity,
      steps: state.steps,
      runScorecards: state.runScorecards,
      pullRequests: mergePullRequests(liveStorePrs, state.githubSnapshotPrs),
      watchedPrs: state.watchedPrs,
      trackedTopics: state.trackedTopics,
      topicRollups: buildTopicRollups(
        state.trackedTopics,
        liveTopicActivity,
        liveTopicBodies,
        state.topicsSnapshot,
      ),
      topicQuestions: state.topicQuestions,
      decisions: sortDecisions(state.decisions),
      readyToMergeCount: countReadyPrs(liveStorePrs, state.githubSnapshotPrs),
      openDecisionCount,
      topicsLive,
      topicsBoardRevision,
      topicsSnapshotRevision: state.topicsSnapshotRevision,
      githubStoreLive,
      activeView: state.activeView,
      seedM1Defaults,
      setStepStatus,
      publishGitHubSnapshot: publishGitHubSnapshotHandler(state),
      publishTopicsSnapshot: publishTopicsSnapshotHandler(state),
      publishRunScorecard: publishRunScorecardHandler(state),
      addWatchedPr: addWatchedPrHandler(state),
      removeWatchedPr,
      annotatePr,
      addTopic: addTopicHandler(state),
      removeTopic,
      addTopicQuestion: addTopicQuestionHandler(state),
      toggleTopicQuestion,
      addDecision: addDecisionHandler(state),
      updateDecision,

      [UI]: (
        <cf-theme theme={{ density: "comfortable", borderRadius: "8px" }}>
          <cf-screen style="font-size:1rem;">
            <cf-vstack
              gap="4"
              style="max-width:1180px;margin:0 auto;padding:16px;"
            >
              <cf-card>
                <cf-vstack gap="3" style="padding:14px;">
                  <cf-hstack
                    justify="between"
                    align="center"
                    gap="3"
                    style="flex-wrap:wrap;"
                  >
                    <cf-vstack gap="1">
                      <cf-heading level={1} noMargin>{state.title}</cf-heading>
                      <cf-text variant="body-compact" tone="muted">
                        Compiled Row v2 · Watershed Topics &amp; cf-github-store
                        {viewerName !== "" ? ` · ${viewerName}` : ""}
                      </cf-text>
                    </cf-vstack>
                    <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                      {!state.seeded && canEdit && (
                        <cf-button
                          size="sm"
                          variant="solid"
                          color="primary"
                          aria-label="Load M1 catalog"
                          onClick={seedM1Defaults}
                        >
                          Load M1 Catalog
                        </cf-button>
                      )}
                      <span style={semanticPillStyle("green")}>
                        {state.steps.filter((s) => s.status === "passing-live")
                          .length}/{state.steps.length} passing live
                      </span>
                      <span style={semanticPillStyle("neutral")}>
                        {countUniquePrs(liveStorePrs, state.githubSnapshotPrs)}
                        {" "}
                        PRs
                      </span>
                      <span
                        style={semanticPillStyle(
                          openDecisionCount > 0 ? "red" : "green",
                        )}
                      >
                        {openDecisionCount} open decisions
                      </span>
                    </cf-hstack>
                  </cf-hstack>

                  <cf-hstack
                    justify="between"
                    align="center"
                    gap="3"
                    style="flex-wrap:wrap;"
                  >
                    <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "matrix")}
                        aria-label="Milestone Readiness"
                        onClick={() => selectView({ view: "matrix" })}
                      >
                        Milestone Readiness
                      </cf-button>
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "prs")}
                        aria-label="PR Pipeline"
                        onClick={() => selectView({ view: "prs" })}
                      >
                        PR Pipeline
                      </cf-button>
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "topics")}
                        aria-label="Topics Pulse"
                        onClick={() => selectView({ view: "topics" })}
                      >
                        Topics Pulse ({state.trackedTopics.length})
                      </cf-button>
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "decisions")}
                        aria-label="Decision Queue"
                        onClick={() => selectView({ view: "decisions" })}
                      >
                        Decision Queue
                      </cf-button>
                    </cf-hstack>
                    <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                      <select
                        aria-label="Filter by track"
                        value={state.trackFilter}
                        onChange={setTrackFilterHandler(state)}
                        style="padding:6px 10px;border-radius:6px;border:1px solid #cbd5e1;"
                      >
                        <option value="all">All tracks</option>
                        <option value="s1">Story 1 (Japan)</option>
                        <option value="s2">Story 2 (Milo)</option>
                        <option value="s3">Story 3 (Team)</option>
                        <option value="m0">M0 Baseline</option>
                        <option value="overlap">Cross-Team Overlap</option>
                      </select>
                      <cf-input
                        aria-label="Search tracker"
                        placeholder="Search..."
                        value={state.searchQuery}
                        oncf-input={setSearchQueryHandler(state)}
                        style="min-width:200px;"
                      />
                    </cf-hstack>
                  </cf-hstack>
                </cf-vstack>
              </cf-card>

              <div style={editorWrapStyle(canEdit && state.draftId !== "")}>
                <cf-card>
                  <cf-hstack
                    gap="2"
                    align="center"
                    style="padding:12px 14px;flex-wrap:wrap;"
                  >
                    <cf-text variant="body-compact" style="font-weight:700;">
                      Edit {state.draftId}:
                    </cf-text>
                    <cf-input
                      aria-label="Status or priority"
                      placeholder={state.activeView === "matrix"
                        ? "passing-live | merged | open-pr | blocked"
                        : state.activeView === "prs"
                        ? "high | normal | low"
                        : "open | decided | deferred"}
                      value={state.draftStatus}
                      oncf-input={setDraftStatusHandler(state)}
                      style="min-width:190px;"
                    />
                    <cf-input
                      aria-label="Item note"
                      placeholder="Note or rationale..."
                      value={state.draftNote}
                      oncf-input={setDraftNoteHandler(state)}
                      style="flex:1;min-width:180px;"
                    />
                    {state.activeView === "matrix" && (
                      <cf-button
                        size="sm"
                        variant="solid"
                        color="primary"
                        aria-label="Save step"
                        onClick={() =>
                          setStepStatus({
                            stepId: state.draftId,
                            status: state.draftStatus,
                            note: state.draftNote,
                          })}
                      >
                        Save
                      </cf-button>
                    )}
                    {state.activeView === "prs" && (
                      <cf-button
                        size="sm"
                        variant="solid"
                        color="primary"
                        aria-label="Save PR note"
                        onClick={() =>
                          annotatePr({
                            key: state.draftId,
                            priority: parsePriorityLevel(state.draftStatus) ??
                              "normal",
                            note: state.draftNote,
                          })}
                      >
                        Save
                      </cf-button>
                    )}
                    {state.activeView === "decisions" && (
                      <cf-button
                        size="sm"
                        variant="solid"
                        color="primary"
                        aria-label="Save decision"
                        onClick={() =>
                          updateDecision({
                            decisionId: state.draftId,
                            status: parseDecisionStatus(state.draftStatus) ??
                              "open",
                            decisionNote: state.draftNote,
                          })}
                      >
                        Save
                      </cf-button>
                    )}
                    <cf-button
                      size="sm"
                      variant="ghost"
                      aria-label="Close editor"
                      onClick={() =>
                        toggleEditor({
                          id: "",
                          status: "",
                          note: "",
                        })}
                    >
                      Close
                    </cf-button>
                  </cf-hstack>
                </cf-card>
              </div>

              {state.activeView === "matrix" && (
                <MatrixView
                  steps={state.steps}
                  runScorecards={state.runScorecards}
                  canEdit={canEdit}
                  trackFilter={state.trackFilter}
                  needle={needle}
                  editingStepId={state.draftId}
                  onToggleEditor={toggleEditor}
                />
              )}

              {state.activeView === "prs" && (
                <PrPipelineView
                  githubStoreLive={githubStoreLive}
                  liveStoreCount={liveStorePrs.length}
                  liveStoreMarkdown={formatLiveStoreMarkdown(liveStorePrs)}
                  githubSnapshotPrs={state.githubSnapshotPrs}
                  prAnnotations={state.prAnnotations}
                  watchedPrs={state.watchedPrs}
                  githubGeneratedAt={state.githubGeneratedAt}
                  githubSource={state.githubSource}
                  canEdit={canEdit}
                  trackFilter={state.trackFilter}
                  needle={needle}
                  editingPrKey={state.draftId}
                  removeWatchedPr={removeWatchedPr}
                  onToggleAnnotator={toggleEditor}
                />
              )}

              {state.activeView === "topics" && (
                <TopicsView
                  topicsLive={topicsLive}
                  boardRevision={topicsBoardRevision}
                  snapshotRevision={state.topicsSnapshotRevision}
                  liveTopicsMarkdown={formatLiveTopicsMarkdown(
                    liveTopicActivity,
                  )}
                  trackedTopics={state.trackedTopics}
                  topicsSnapshot={state.topicsSnapshot}
                  topicQuestions={state.topicQuestions}
                  canEdit={canEdit}
                  needle={needle}
                  removeTopic={removeTopic}
                  toggleTopicQuestion={toggleTopicQuestion}
                />
              )}

              {state.activeView === "decisions" && (
                <DecisionsView
                  decisions={state.decisions}
                  canEdit={canEdit}
                  trackFilter={state.trackFilter}
                  needle={needle}
                  editingDecisionId={state.draftId}
                  onToggleEditor={toggleEditor}
                />
              )}
            </cf-vstack>
          </cf-screen>
        </cf-theme>
      ),
    };
  },
);

export default M1Tracker;
