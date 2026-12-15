/**
 * Posts the pull-request comment the coverage gate wrote.
 *
 * The gate, `./coverage-gate`, runs on the `pull_request` event, where a
 * fork's pull request gets a read-only token and cannot be commented on. It
 * writes the comment it wants posted to `COVERAGE_COMMENT_FILE`, which
 * travels as an artifact, and a workflow running from the base repository's
 * context with a write token runs this.
 *
 * A pull request has at most one coverage comment: the one carrying
 * `COVERAGE_SUGGESTION_MARKER` that a workflow wrote. Another author's comment
 * may quote the marker, and is never edited. A `regressed` payload posts that
 * comment, or replaces its body. A `resolved` payload replaces its body where
 * there is one, and posts nothing where there is not, since a pull request the
 * gate never failed has nothing to be told. An absent or invalid payload is
 * reported and skipped. Posting is best-effort: a failure to reach GitHub is
 * logged rather than thrown, so the workflow stays green. A missing
 * `GITHUB_TOKEN` or `HEAD_SHA` is a misconfigured workflow rather than a
 * failure of GitHub's, and fails the run.
 *
 * The payload was written by the pull request's own code, and this posts with
 * a write token, so the pull request it names is held to being the one whose
 * run wrote it: its head has to be the commit that run tested. A payload
 * naming any other pull request or issue is refused.
 *
 * Environment:
 *   GITHUB_TOKEN           - Required.
 *   HEAD_SHA               - Required, the head commit the run tested.
 *   COVERAGE_COMMENT_FILE  - Optional, path to the payload file.
 *   GITHUB_REPOSITORY      - Optional, the repository hosting the run and
 *                            the pull request; the repository's own if unset.
 */

import {
  COVERAGE_COMMENT_FILE,
  COVERAGE_SUGGESTION_MARKER,
  type CoverageCommentPayload,
  fetchIssueComments,
  githubGet,
  githubPatch,
  githubPost,
  hostRepository,
  WORKFLOW_AUTHOR,
} from "./ci-check-lib.ts";
import type { RecordsRepository } from "./record-store.ts";

/** What `main()` reads, beyond its command line. */
export interface CommentDeps {
  /** The repository commented on where no run names its host. */
  repository: Pick<RecordsRepository, "name">;

  /** Where the variables above are read from; the process's by default. */
  env?: (name: string) => string | undefined;
}

/**
 * Reads a parsed payload file, or returns undefined for anything that is not
 * a payload. A body that does not open with the marker is not one: posted,
 * it would be a coverage comment that no later run could find to update.
 */
function payloadOf(raw: unknown): CoverageCommentPayload | undefined {
  if (
    typeof raw !== "object" || raw === null || !("prNumber" in raw) ||
    !("state" in raw) || !("body" in raw)
  ) {
    return undefined;
  }
  const { prNumber, state, body } = raw;
  if (
    typeof prNumber !== "number" || !Number.isInteger(prNumber) ||
    prNumber <= 0 || (state !== "regressed" && state !== "resolved") ||
    typeof body !== "string" || !body.startsWith(COVERAGE_SUGGESTION_MARKER)
  ) {
    return undefined;
  }
  return { prNumber, state, body };
}

/**
 * Reads the pending payload and posts or updates the pull request's coverage
 * comment accordingly. The command line `args` is empty; any argument is
 * refused with a usage line and a status of 2. Returns 0 otherwise.
 *
 * @throws where `GITHUB_TOKEN` or `HEAD_SHA` is unset or empty, whatever the
 * payload. Never throws for a missing or invalid payload, or for a failure
 * to reach GitHub; each is logged instead.
 */
export async function main(
  args: readonly string[],
  deps: CommentDeps,
): Promise<number> {
  if (args.length > 0) {
    console.error("post-coverage-comment takes no arguments.");
    return 2;
  }
  const env = deps.env ?? Deno.env.get;
  const token = env("GITHUB_TOKEN");
  if (!token) throw new Error("`GITHUB_TOKEN` is required.");
  const tested = env("HEAD_SHA");
  if (tested === undefined || tested.length === 0) {
    throw new Error(
      "`HEAD_SHA` is required, to know which pull request to post to.",
    );
  }

  const file = env("COVERAGE_COMMENT_FILE") ?? COVERAGE_COMMENT_FILE;
  const repo = hostRepository(deps.repository.name, env);

  let raw: string;
  try {
    raw = await Deno.readTextFile(file);
  } catch {
    console.log(`No ${file} present; nothing to post.`);
    return 0;
  }

  let payload: CoverageCommentPayload | undefined;
  try {
    payload = payloadOf(JSON.parse(raw));
  } catch (error) {
    console.error(`Could not parse ${file}: ${error}`);
    return 0;
  }
  if (payload === undefined) {
    console.error(`Invalid coverage comment payload in ${file}.`);
    return 0;
  }

  const { prNumber, state, body } = payload;
  try {
    const pull = await githubGet<{ head: { sha: string } }>(
      `/repos/${repo}/pulls/${prNumber}`,
      { token },
    );
    if (pull.head.sha !== tested) {
      console.error(
        `The payload names PR #${prNumber}, whose head is ${pull.head.sha}, ` +
          `and the run that wrote it tested ${tested}; nothing is posted.`,
      );
      return 0;
    }
    const marked = (await fetchIssueComments(repo, prNumber, { token })).find(
      (comment) =>
        comment.body.includes(COVERAGE_SUGGESTION_MARKER) &&
        comment.author === WORKFLOW_AUTHOR,
    );
    if (marked === undefined) {
      if (state === "resolved") {
        console.log(
          `No coverage comment on PR #${prNumber}; nothing to resolve.`,
        );
        return 0;
      }
      await githubPost(
        `/repos/${repo}/issues/${prNumber}/comments`,
        { body },
        { token },
      );
      console.log(`Posted coverage comment to PR #${prNumber}.`);
      return 0;
    }
    if (marked.body === body) {
      console.log(`Coverage comment on PR #${prNumber} already up to date.`);
      return 0;
    }
    await githubPatch(
      `/repos/${repo}/issues/comments/${marked.id}`,
      { body },
      { token },
    );
    console.log(`Updated coverage comment on PR #${prNumber}.`);
  } catch (error) {
    console.warn(
      `  Warning: could not post or update coverage comment on PR #${prNumber}: ${error}`,
    );
  }
  return 0;
}
