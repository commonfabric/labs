// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Artifacts M1 Project Tracker — Level 2 Compiled Row Runtime v2 Pattern.
 *
 * First-class SQLite `PerSpace` row tables + live cross-space `InstanceRef`
 * bindings to Watershed's single Topics board and CFS's `cf-github-store`,
 * composed with four modular view sub-patterns.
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
  countReadyPrs,
  mergePullRequests,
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
  selectViewHandler,
  setSearchQueryHandler,
  setStepStatusHandler,
  setTrackFilterHandler,
  toggleTopicQuestionHandler,
  updateDecisionHandler,
} from "./mutations.ts";
import type {
  M1TrackerState,
  TopicsBoardActivityRow,
  TopicsBoardTopicRow,
} from "./types.ts";
import {
  quickUpdateStepHandler,
  uiAddDecisionHandler,
  uiAddTopicHandler,
  uiAddTopicQuestionHandler,
  uiAddWatchedPrHandler,
  uiAnnotatePrHandler,
  uiUpdateDecisionHandler,
} from "./ui-handlers.ts";
import { DecisionsView } from "./view-decisions.tsx";
import {
  formatLiveStoreMarkdown,
  tabColor,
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
    const removeWatchedPr = removeWatchedPrHandler(state);
    const removeTopic = removeTopicHandler(state);
    const toggleTopicQuestion = toggleTopicQuestionHandler(state);
    const selectView = selectViewHandler(state);
    const setTrackFilter = setTrackFilterHandler(state);
    const setSearchQuery = setSearchQueryHandler(state);

    const quickUpdateStep = quickUpdateStepHandler(state);
    const uiAnnotatePr = uiAnnotatePrHandler(state);
    const uiAddWatchedPr = uiAddWatchedPrHandler(state);
    const uiAddTopic = uiAddTopicHandler(state);
    const uiAddTopicQuestion = uiAddTopicQuestionHandler(state);
    const uiAddDecision = uiAddDecisionHandler(state);
    const uiUpdateDecision = uiUpdateDecisionHandler(state);

    const emptyAct: TopicsBoardActivityRow[] = [];
    const emptyTop: TopicsBoardTopicRow[] = [];
    const topicsBoard = state.topicsBoard;
    const topicsLive = topicsBoard !== undefined &&
      !isUnavailable(topicsBoard.revision);
    const topicsBoardRevision =
      topicsBoard !== undefined && !isUnavailable(topicsBoard.revision)
        ? topicsBoard.revision
        : 0;
    const liveTopicActivity = (
      topicsBoard !== undefined && !isUnavailable(topicsBoard.activity)
        ? topicsBoard.activity
        : undefined
    ) ?? emptyAct;
    const liveTopicBodies = (
      topicsBoard !== undefined && !isUnavailable(topicsBoard.topics)
        ? topicsBoard.topics
        : undefined
    ) ?? emptyTop;

    const githubStore = state.githubStore;
    const githubStoreLive = githubStore !== undefined &&
      !isUnavailable(githubStore.available) &&
      githubStore.available === true &&
      !isUnavailable(githubStore.pullRequests);
    const liveStorePrs = githubStore !== undefined && githubStoreLive &&
        !isUnavailable(githubStore.pullRequests)
      ? githubStore.pullRequests
      : [];

    const needle = state.searchQuery.trim().toLowerCase();

    return {
      [TITLE]: state.title,
      name: state.title,
      seeded: state.seeded,
      activity: state.activity,
      steps: state.steps,
      runScorecards: state.runScorecards,
      pullRequests: mergePullRequests(liveStorePrs, state.githubSnapshotPrs),
      watchedPrs: state.watchedPrs.map((w) => ({
        addedAt: w.addedAt,
        key: w.key,
        number: w.number,
        reason: w.reason,
        repo: w.repo,
        track: w.track,
      })),
      trackedTopics: state.trackedTopics,
      topicRollups: buildTopicRollups(
        state.trackedTopics,
        topicsLive,
        liveTopicActivity,
        liveTopicBodies,
        state.topicsSnapshot,
      ),
      topicQuestions: state.topicQuestions,
      decisions: sortDecisions(state.decisions),
      readyToMergeCount: countReadyPrs(liveStorePrs, state.githubSnapshotPrs),
      openDecisionCount: state.decisions.filter((d) => d.status === "open")
        .length,
      topicsLive,
      topicsBoardRevision,
      topicsSnapshotRevision: state.topicsSnapshotRevision,
      githubStoreLive,
      activeView: state.activeView,
      seedM1Defaults,
      setStepStatus: setStepStatusHandler(state),
      publishGitHubSnapshot: publishGitHubSnapshotHandler(state),
      publishTopicsSnapshot: publishTopicsSnapshotHandler(state),
      publishRunScorecard: publishRunScorecardHandler(state),
      addWatchedPr: addWatchedPrHandler(state),
      removeWatchedPr,
      annotatePr: annotatePrHandler(state),
      addTopic: addTopicHandler(state),
      removeTopic,
      addTopicQuestion: addTopicQuestionHandler(state),
      toggleTopicQuestion,
      addDecision: addDecisionHandler(state),
      updateDecision: updateDecisionHandler(state),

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
                        {state.githubSnapshotPrs.length + liveStorePrs.length}
                        {" "}
                        PRs
                      </span>
                      <span
                        style={semanticPillStyle(
                          state.decisions.filter((d) => d.status === "open")
                              .length > 0
                            ? "red"
                            : "green",
                        )}
                      >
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
                        color={tabColor(state.activeView, "matrix")}
                        aria-label="Milestone Readiness"
                        onClick={() => selectView({ view: "matrix" })}
                      >
                        Milestone Readiness
                      </cf-button>
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "prs")}
                        color={tabColor(state.activeView, "prs")}
                        aria-label="PR Pipeline"
                        onClick={() => selectView({ view: "prs" })}
                      >
                        PR Pipeline ({state.githubSnapshotPrs.length +
                          liveStorePrs.length})
                      </cf-button>
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "topics")}
                        color={tabColor(state.activeView, "topics")}
                        aria-label="Topics Pulse"
                        onClick={() => selectView({ view: "topics" })}
                      >
                        Topics Pulse ({state.trackedTopics.length})
                      </cf-button>
                      <cf-button
                        size="sm"
                        variant={tabVariant(state.activeView, "decisions")}
                        color={tabColor(state.activeView, "decisions")}
                        aria-label="Decision Queue"
                        onClick={() => selectView({ view: "decisions" })}
                      >
                        Decision Queue ({state.decisions.filter((d) =>
                          d.status === "open"
                        ).length})
                      </cf-button>
                    </cf-hstack>
                    <cf-hstack gap="2" align="center" style="flex-wrap:wrap;">
                      <select
                        aria-label="Filter by track"
                        value={state.trackFilter}
                        onChange={setTrackFilter}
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
                        oncf-input={setSearchQuery}
                        style="min-width:200px;"
                      />
                    </cf-hstack>
                  </cf-hstack>
                </cf-vstack>
              </cf-card>

              {state.activeView === "matrix" && (
                <MatrixView
                  steps={state.steps}
                  runScorecards={state.runScorecards}
                  canEdit={canEdit}
                  trackFilter={state.trackFilter}
                  needle={needle}
                  onSaveStep={quickUpdateStep}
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
                  annotatePr={uiAnnotatePr}
                  addWatchedPr={uiAddWatchedPr}
                  removeWatchedPr={removeWatchedPr}
                />
              )}

              {state.activeView === "topics" && (
                <TopicsView
                  topicsLive={topicsLive}
                  boardRevision={topicsBoardRevision}
                  snapshotRevision={state.topicsSnapshotRevision}
                  trackedTopics={state.trackedTopics}
                  topicsSnapshot={state.topicsSnapshot}
                  topicQuestions={state.topicQuestions}
                  canEdit={canEdit}
                  needle={needle}
                  addTopic={uiAddTopic}
                  removeTopic={removeTopic}
                  addTopicQuestion={uiAddTopicQuestion}
                  toggleTopicQuestion={toggleTopicQuestion}
                />
              )}

              {state.activeView === "decisions" && (
                <DecisionsView
                  decisions={state.decisions}
                  canEdit={canEdit}
                  trackFilter={state.trackFilter}
                  needle={needle}
                  addDecision={uiAddDecision}
                  updateDecision={uiUpdateDecision}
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
