/** Compiled Row Runtime v2 tests for dynamic cross-space source linking. */

import { test } from "@commonfabric/pattern-language/test";
import { EvalRunStoreFixture } from "./eval-run-store.fixture.ts";
import { GithubStoreFixture } from "./github-store.fixture.ts";
import { M1Tracker } from "./main.tsx";
import { TopicsBoardFixture } from "./topics-board.fixture.ts";

export const dynamicLiveSourceLinking = test(
  "links TopicsBoard, cf-github-store, and EvalRunStore dynamically via verbs and reacts to EvalRunStore updates",
  (t) => {
    const owner = t.owner("Gideon");
    const reader = t.reader("Teammate");
    const board = TopicsBoardFixture({});
    const gh = GithubStoreFixture({});
    const evalStore = EvalRunStoreFixture({});
    const app = M1Tracker({});
    return [
      owner.sees(app.topicsLive, false),
      owner.sees(app.githubStoreLive, false),
      owner.sees(app.evalRunStoreLive, false),
      // Reader cannot relink sources.
      reader.sends(app.linkSources, { topicsBoard: board }).refused("policy"),
      // Owner links all three sources dynamically after instantiation.
      owner.sends(app.linkSources, {
        topicsBoard: board,
        githubStore: gh,
        evalRunStore: evalStore,
      }),
      owner.sees(app.topicsLive, true),
      owner.sends(gh.publish, { rows: [] }),
      owner.sees(app.githubStoreLive, true),
      owner.sees(app.evalRunStoreLive, true),
      owner.sends(evalStore.recordRun, {
        suite: "s1",
        runId: "run-6",
        runLabel: "Story 1 Run 6",
        date: "2026-12-22",
        commit: "b388c2e0ad",
        passed: 15,
        failed: 0,
        summary: "All 15 steps passing on row runtime.",
      }),
      owner.sees(app.evalRunCount, 1),
      reader.sees(app.evalRunStoreLive, true),
      reader.sees(app.evalRunCount, 1),
      // Unlinking clears evalRunStoreLive cleanly.
      owner.sends(app.linkSources, { clearEvalRunStore: true }),
      owner.sees(app.evalRunStoreLive, false),
      owner.sees(app.evalRunCount, 0),
    ];
  },
);
