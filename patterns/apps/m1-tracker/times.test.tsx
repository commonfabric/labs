/** The tracker reads the time of an event, which counts seconds, as a date. */

import { test, wait } from "@commonfabric/pattern-language/test";
import { M1Tracker } from "./main.tsx";

export const snapshotWithoutTime = test(
  "dates a snapshot without a time by its import",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({});
    // The test starts on November 14, 2023, at 22:13:20 UTC.
    return [
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2023-11-14T22:00:00Z",
        source: "sync-m1",
        pullRequests: [],
      }),
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "",
        source: "sync-m1",
        pullRequests: [],
      }),
      owner.sees(app.activity, [{ body: "Synced GitHub PR snapshot (0 PRs)" }, {
        body: "Synced GitHub PR snapshot (0 PRs)",
      }]),
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2023-11-14T22:10:00Z",
        source: "sync-m1",
        pullRequests: [],
      }),
      owner.sees(app.activity, [{ body: "Synced GitHub PR snapshot (0 PRs)" }, {
        body: "Synced GitHub PR snapshot (0 PRs)",
      }]),
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2023-11-14T22:20:00Z",
        source: "sync-m1",
        pullRequests: [],
      }),
      owner.sees(app.activity, [{ body: "Synced GitHub PR snapshot (0 PRs)" }, {
        body: "Synced GitHub PR snapshot (0 PRs)",
      }, { body: "Synced GitHub PR snapshot (0 PRs)" }]),
    ];
  },
);

export const snapshotAfterEarlyTime = test(
  "replaces a snapshot that is stored with a time in 1970",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({ githubGeneratedAt: "1970-01-20T16:13:20.000Z" });
    return [
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2023-11-14T22:00:00Z",
        source: "sync-m1",
        pullRequests: [],
      }),
      owner.sees(app.activity, [{ body: "Synced GitHub PR snapshot (0 PRs)" }]),
      owner.sends(app.publishGitHubSnapshot, {
        generatedAt: "2023-11-14T21:00:00Z",
        source: "sync-m1",
        pullRequests: [],
      }),
      owner.sees(app.activity, [{ body: "Synced GitHub PR snapshot (0 PRs)" }]),
    ];
  },
);

export const scorecardWithoutDate = test(
  "gives a scorecard without a date the present day",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({});
    return [
      owner.sends(app.publishRunScorecard, {
        track: "s1",
        runLabel: "Run 1",
        date: "",
        commit: "",
        passed: 1,
        failed: 0,
        summary: "",
      }),
      owner.sees(app.runScorecards, [{ date: "2023-11-14" }]),
    ];
  },
);

export const decisionsByTime = test(
  "lists the open decision that changed last first",
  (t) => {
    const owner = t.owner("Gideon");
    const app = M1Tracker({});
    return [
      owner.sends(app.seedM1Defaults, undefined),
      // The catalog dates its decisions December 16, 2026, in milliseconds.
      wait({ days: 1200 }),
      owner.sends(app.updateDecision, {
        decisionId: "dec-tm-numbering",
        status: "open",
        decisionNote: "Still open",
      }),
      owner.sees(app.decisions, [
        { id: "dec-tm-numbering" },
        { id: "dec-r3-shared-artifact" },
        { id: "dec-s2-dup-card" },
        { id: "dec-s3-rung3-key" },
      ]),
      wait({ days: 1 }),
      owner.sends(app.updateDecision, {
        decisionId: "dec-s3-rung3-key",
        status: "open",
        decisionNote: "Still open",
      }),
      owner.sees(app.decisions, [
        { id: "dec-s3-rung3-key" },
        { id: "dec-tm-numbering" },
        { id: "dec-r3-shared-artifact" },
        { id: "dec-s2-dup-card" },
      ]),
    ];
  },
);
