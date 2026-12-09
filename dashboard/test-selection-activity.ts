/**
 * Shares a selection publisher's current activity between the two dashboard
 * tiles of its repository.
 */

import type { CiDataset } from "./config.ts";
import { RERUN_MS, RunLists } from "./github-runs.ts";
import { dashboardGitHubCredential, github, memo } from "./lib.ts";
import type { Ctx } from "./types.ts";

/** The statuses a run that has not finished is listed under. */
const UNFINISHED = ["queued", "in_progress", "waiting", "requested", "pending"];

/**
 * Returns an activity reader for `dataset`'s tiles to share, or `undefined`
 * for a repository with no selection publisher, whose tiles carry no running
 * badge. The reader keeps one memo for each collection context, and returns
 * whether a publisher run on main is unfinished: one of the runs GitHub could
 * still start again, which reach back RERUN_MS. A run that has been started
 * again since it was read is found through the lists of unfinished runs, which
 * GitHub answers from an index that can be days behind, and is read again by
 * its id.
 */
export function publisherActivity(
  dataset: CiDataset,
): ((ctx: Ctx) => Promise<boolean | undefined>) | undefined {
  const workflow = dataset.selectionWorkflow;
  if (workflow === undefined) return undefined;
  const readers = new WeakMap<Ctx, () => Promise<boolean | undefined>>();
  return (ctx) => {
    let read = readers.get(ctx);
    if (!read) {
      const lists = ctx.runLists ?? new RunLists();
      read = memo(20_000, async () => {
        const credential = dashboardGitHubCredential(ctx);
        if (!credential) return undefined;
        const cutoff = Date.now() - RERUN_MS;
        const runs = await lists.runs(
          (path, options) => github(path, credential, options),
          dataset.repo,
          workflow,
          {
            reader: "publisher activity",
            wants: (run) => run.head_branch === "main",
            recheck: UNFINISHED.map((status) => ({ branch: "main", status })),
            until: (run) => Date.parse(run.created_at) < cutoff,
          },
        );
        return runs.some((run) => run.status !== "completed");
      });
      readers.set(ctx, read);
    }
    return read();
  };
}
