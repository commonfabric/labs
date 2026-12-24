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
  PILL_GREEN,
  PILL_NEUTRAL,
  sortDecisions,
} from "./helpers.ts";
import {
  addDecisionHandler,
  addTopicHandler,
  addTopicQuestionHandler,
  addWatchedPrHandler,
  annotatePrHandler,
  linkSourcesHandler,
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
import { countReadyPrs, mergePullRequests } from "./pr-readiness.ts";
import type {
  GithubStorePr,
  M1TrackerState,
  TopicsBoardActivityRow,
} from "./types.ts";
import {
  selectViewHandler,
  setDraftIdHandler,
  setDraftNoteHandler,
  setDraftStatusHandler,
  setSearchQueryHandler,
  setTrackFilterHandler,
  toggleEditorHandler,
  toggleScorecardHistoryHandler,
} from "./ui-handlers.ts";
import { DecisionsView } from "./view-decisions.tsx";
import {
  editorWrapStyle,
  formatLiveStoreMarkdown,
  formatLiveTopicsMarkdown,
  readEvalRunCount,
  readEvalRunStoreLive,
  readEvalRunSummaryMarkdown,
  readGithubStoreLive,
  readTopicsLive,
  readTopicsRevision,
  tabVariant,
  viewerDisplayName,
} from "./view-helpers.ts";
import { MatrixView } from "./view-matrix.tsx";
import { PrPipelineView } from "./view-prs.tsx";
import { TopicsView } from "./view-topics.tsx";

function livePrsOf(store: M1TrackerState["githubStore"]): GithubStorePr[] {
  const empty: GithubStorePr[] = [];
  if (store === undefined) return empty;
  const avail = store.available;
  if (isUnavailable(avail) || avail !== true) return empty;
  const items = store.pullRequestItems;
  return isUnavailable(items) ? empty : items;
}

function liveActOf(
  board: M1TrackerState["topicsBoard"],
): TopicsBoardActivityRow[] {
  const empty: TopicsBoardActivityRow[] = [];
  if (board === undefined || isUnavailable(board.revision)) return empty;
  const act = board.activity;
  return (isUnavailable(act) ? undefined : act) ?? empty;
}

export const M1Tracker = pattern(
  (state: PatternState<M1TrackerState>, { viewer }) => {
    const seedM1Defaults = seedM1DefaultsHandler(state);
    const setStepStatus = setStepStatusHandler(state);
    const addWatchedPr = addWatchedPrHandler(state);
    const removeWatchedPr = removeWatchedPrHandler(state);
    const annotatePr = annotatePrHandler(state);
    const addTopic = addTopicHandler(state);
    const removeTopic = removeTopicHandler(state);
    const addTopicQuestion = addTopicQuestionHandler(state);
    const toggleTopicQuestion = toggleTopicQuestionHandler(state);
    const addDecision = addDecisionHandler(state);
    const updateDecision = updateDecisionHandler(state);
    const selectView = selectViewHandler(state);
    const toggleEditor = toggleEditorHandler(state);
    const toggleScorecardHistory = toggleScorecardHistoryHandler(state);
    const evalRunStoreLive = readEvalRunStoreLive(state.evalRunStore);

    return {
      [TITLE]: state.title,
      name: state.title,
      seeded: state.seeded,
      activity: state.activity,
      steps: state.steps,
      runScorecards: state.runScorecards,
      pullRequests: mergePullRequests(
        livePrsOf(state.githubStore),
        state.githubSnapshotPrs,
      ),
      watchedPrs: state.watchedPrs,
      trackedTopics: state.trackedTopics,
      topicRollups: buildTopicRollups(
        state.trackedTopics,
        liveActOf(state.topicsBoard),
        state.topicsSnapshot,
      ),
      topicQuestions: state.topicQuestions,
      decisions: sortDecisions(state.decisions),
      readyToMergeCount: countReadyPrs(
        livePrsOf(state.githubStore),
        state.githubSnapshotPrs,
      ),
      openDecisionCount:
        state.decisions.filter((d) => d.status === "open").length,
      topicsLive: readTopicsLive(state.topicsBoard),
      topicsBoardRevision: readTopicsRevision(state.topicsBoard),
      topicsSnapshotRevision: state.topicsSnapshotRevision,
      githubStoreLive: readGithubStoreLive(state.githubStore),
      evalRunStoreLive,
      evalRunCount: readEvalRunCount(state.evalRunStore),
      activeView: state.activeView,
      seedM1Defaults,
      setStepStatus,
      publishGitHubSnapshot: publishGitHubSnapshotHandler(state),
      publishTopicsSnapshot: publishTopicsSnapshotHandler(state),
      publishRunScorecard: publishRunScorecardHandler(state),
      addWatchedPr,
      removeWatchedPr,
      annotatePr,
      addTopic,
      removeTopic,
      addTopicQuestion,
      toggleTopicQuestion,
      addDecision,
      updateDecision,
      toggleEditor,
      toggleScorecardHistory,
      linkSources: linkSourcesHandler(state),
      expandedScorecardTrack: state.expandedScorecardTrack,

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
                        {viewerDisplayName(state.profile, viewer) !== ""
                          ? ` · ${viewerDisplayName(state.profile, viewer)}`
                          : ""}
                      </cf-text>
                    </cf-vstack>
                    <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                      <div
                        style={editorWrapStyle(
                          !state.seeded &&
                            (myRole() === "owner" || myRole() === "writer"),
                        )}
                      >
                        <cf-button
                          size="sm"
                          variant="solid"
                          color="primary"
                          aria-label="Load M1 catalog"
                          onClick={seedM1Defaults}
                        >
                          Load M1 Catalog
                        </cf-button>
                      </div>
                      <span style={PILL_GREEN}>
                        {state.steps.length} steps
                      </span>
                      <span style={PILL_NEUTRAL}>
                        {state.githubSnapshotPrs.length} synced PRs
                      </span>
                      <span style={PILL_NEUTRAL}>
                        {state.decisions.filter((d) => d.status === "open")
                          .length} open decisions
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

              <div
                style={editorWrapStyle(
                  (myRole() === "owner" || myRole() === "writer") &&
                    (state.activeView !== "matrix" || state.draftId !== ""),
                )}
              >
                <cf-card>
                  <cf-hstack
                    gap="2"
                    align="center"
                    style="padding:12px 14px;flex-wrap:wrap;"
                  >
                    <cf-text variant="body-compact" style="font-weight:700;">
                      {state.activeView === "matrix"
                        ? `Edit ${state.draftId}:`
                        : state.activeView === "prs"
                        ? "PR Watch / Note:"
                        : state.activeView === "topics"
                        ? "Topic / Question:"
                        : "Decision:"}
                    </cf-text>
                    <div
                      style={editorWrapStyle(state.activeView !== "matrix")}
                    >
                      <cf-input
                        aria-label="Item ID or title"
                        placeholder="PR key / Topic # / Title"
                        value={state.draftId}
                        oncf-input={setDraftIdHandler(state)}
                        style="min-width:170px;"
                      />
                    </div>
                    <cf-input
                      aria-label="Status or priority"
                      placeholder="Status / priority / reason / label..."
                      value={state.draftStatus}
                      oncf-input={setDraftStatusHandler(state)}
                      style="min-width:190px;"
                    />
                    <cf-input
                      aria-label="Item note"
                      placeholder="Note, role, or recommendation..."
                      value={state.draftNote}
                      oncf-input={setDraftNoteHandler(state)}
                      style="flex:1;min-width:180px;"
                    />
                    <div
                      style={editorWrapStyle(state.activeView === "matrix")}
                    >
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
                    </div>
                    <div style={editorWrapStyle(state.activeView === "prs")}>
                      <cf-hstack gap="2" align="center">
                        <cf-button
                          size="sm"
                          variant="solid"
                          color="primary"
                          aria-label="Add watched PR"
                          onClick={() =>
                            addWatchedPr({
                              pr: state.draftId,
                              track: "overlap",
                              reason: state.draftStatus,
                            })}
                        >
                          Watch PR
                        </cf-button>
                        <cf-button
                          size="sm"
                          variant="outline"
                          aria-label="Save PR note"
                          onClick={() =>
                            annotatePr({
                              key: state.draftId,
                              priority: state.draftStatus || "normal",
                              note: state.draftNote,
                            })}
                        >
                          Save Note
                        </cf-button>
                      </cf-hstack>
                    </div>
                    <div style={editorWrapStyle(state.activeView === "topics")}>
                      <cf-hstack gap="2" align="center">
                        <cf-button
                          size="sm"
                          variant="solid"
                          color="primary"
                          aria-label="Add tracked topic"
                          onClick={() =>
                            addTopic({
                              number: Number(state.draftId),
                              label: state.draftStatus,
                              role: state.draftNote,
                            })}
                        >
                          Track Topic
                        </cf-button>
                        <cf-button
                          size="sm"
                          variant="outline"
                          aria-label="Pin topic question"
                          onClick={() =>
                            addTopicQuestion({
                              topicNumber: Number(state.draftId),
                              question: state.draftStatus,
                              note: state.draftNote,
                            })}
                        >
                          Pin Question
                        </cf-button>
                      </cf-hstack>
                    </div>
                    <div
                      style={editorWrapStyle(state.activeView === "decisions")}
                    >
                      <cf-hstack gap="2" align="center">
                        <cf-button
                          size="sm"
                          variant="solid"
                          color="primary"
                          aria-label="Add decision"
                          onClick={() =>
                            addDecision({
                              title: state.draftId,
                              track: "overlap",
                              context: state.draftStatus,
                              recommendation: state.draftNote,
                              relatedRef: "",
                            })}
                        >
                          Add Decision
                        </cf-button>
                        <cf-button
                          size="sm"
                          variant="outline"
                          aria-label="Save decision"
                          onClick={() =>
                            updateDecision({
                              decisionId: state.draftId,
                              status: state.draftStatus || "open",
                              decisionNote: state.draftNote,
                            })}
                        >
                          Save Decision
                        </cf-button>
                      </cf-hstack>
                    </div>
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
                      Clear
                    </cf-button>
                  </cf-hstack>
                </cf-card>
              </div>

              <div style={editorWrapStyle(state.activeView === "matrix")}>
                <div
                  role="region"
                  aria-label="Live EvalRunStore banner"
                  style={editorWrapStyle(evalRunStoreLive)}
                >
                  <cf-card style="margin-bottom:14px;">
                    <cf-vstack gap="2" style="padding:14px;">
                      <cf-hstack justify="between" align="center" gap="2">
                        <cf-heading level={2} noMargin>
                          Live EvalRunStore (Latest Per Suite)
                        </cf-heading>
                        <span style={PILL_GREEN}>Live EvalRunStore bound</span>
                      </cf-hstack>
                      <cf-markdown
                        content={readEvalRunSummaryMarkdown(state.evalRunStore)}
                      />
                    </cf-vstack>
                  </cf-card>
                </div>
                <MatrixView
                  steps={state.steps}
                  runScorecards={state.runScorecards}
                  canEdit={myRole() === "owner" || myRole() === "writer"}
                  trackFilter={state.trackFilter}
                  needle={state.searchQuery.trim().toLowerCase()}
                  editingStepId={state.draftId}
                  expandedScorecardTrack={state.expandedScorecardTrack}
                  onToggleEditor={toggleEditor}
                  onToggleScorecardHistory={toggleScorecardHistory}
                />
              </div>

              <div style={editorWrapStyle(state.activeView === "prs")}>
                <PrPipelineView
                  githubStoreLive={readGithubStoreLive(state.githubStore)}
                  liveStoreMarkdown={formatLiveStoreMarkdown(
                    livePrsOf(state.githubStore),
                  )}
                  githubSnapshotPrs={state.githubSnapshotPrs}
                  prAnnotations={state.prAnnotations}
                  watchedPrs={state.watchedPrs}
                  githubGeneratedAt={state.githubGeneratedAt}
                  githubSource={state.githubSource}
                  canEdit={myRole() === "owner" || myRole() === "writer"}
                  trackFilter={state.trackFilter}
                  needle={state.searchQuery.trim().toLowerCase()}
                  editingPrKey={state.draftId}
                  removeWatchedPr={removeWatchedPr}
                  onToggleAnnotator={toggleEditor}
                />
              </div>

              <div style={editorWrapStyle(state.activeView === "topics")}>
                <TopicsView
                  topicsLive={readTopicsLive(state.topicsBoard)}
                  boardRevision={readTopicsRevision(state.topicsBoard)}
                  snapshotRevision={state.topicsSnapshotRevision}
                  liveTopicsMarkdown={formatLiveTopicsMarkdown(
                    liveActOf(state.topicsBoard),
                  )}
                  trackedTopics={state.trackedTopics}
                  topicsSnapshot={state.topicsSnapshot}
                  topicQuestions={state.topicQuestions}
                  canEdit={myRole() === "owner" || myRole() === "writer"}
                  needle={state.searchQuery.trim().toLowerCase()}
                  removeTopic={removeTopic}
                  toggleTopicQuestion={toggleTopicQuestion}
                />
              </div>

              <div style={editorWrapStyle(state.activeView === "decisions")}>
                <DecisionsView
                  decisions={state.decisions}
                  canEdit={myRole() === "owner" || myRole() === "writer"}
                  trackFilter={state.trackFilter}
                  needle={state.searchQuery.trim().toLowerCase()}
                  editingDecisionId={state.draftId}
                  onToggleEditor={toggleEditor}
                />
              </div>
            </cf-vstack>
          </cf-screen>
        </cf-theme>
      ),
    };
  },
);

export default M1Tracker;
