/**
 * Shared helpers for the continuous-integration tasks that talk to GitHub,
 * name coverage figures, or read a pull request's coverage acceptances.
 * Every request names the repository it is about, `owner/name`, which is
 * the one the run is hosted in (`hostRepository()`).
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";

//
// Config (from environment)
//

/** The token a job hands its steps, which every request carries by default. */
export const TOKEN = Deno.env.get("GITHUB_TOKEN");

/**
 * The repository, `owner/name`, a request to GitHub is about: the one
 * `GITHUB_REPOSITORY` says hosts the run, else `name`, the repository's own.
 * A fork's runs read and comment in the fork, while their records still
 * name `name`.
 */
export function hostRepository(
  name: string,
  env: (name: string) => string | undefined = Deno.env.get,
): string {
  const hosted = env("GITHUB_REPOSITORY");
  return hosted === undefined || hosted.length === 0 ? name : hosted;
}

/** What every coverage-debt metric's name starts with. */
const COVERAGE_METRIC_PREFIX = "coverage-debt:";

/**
 * The group of the repository-wide coverage figure, the total over every
 * source group, which no source group may therefore be named.
 */
export const WORKSPACE_GROUP = "workspace";

/**
 * Hidden marker that opens the coverage gate's pull-request comment. It is
 * how the poster finds the one comment to update rather than posting
 * another.
 */
export const COVERAGE_SUGGESTION_MARKER = "<!-- coverage-debt-suggestion -->";

/**
 * The file the coverage gate writes its pending pull-request comment to.
 * The gate runs on `pull_request`, where a fork's pull request gets a
 * read-only token and cannot comment, so the file travels as the
 * `coverage-comment` artifact and the Pull Request Comments workflow posts
 * it from the base repository's context with a write token.
 */
export const COVERAGE_COMMENT_FILE = "coverage-comment.json";

/**
 * The pull-request comment the coverage gate hands to the poster. Either
 * body opens with {@link COVERAGE_SUGGESTION_MARKER}.
 */
export interface CoverageCommentPayload {
  /** The pull request the comment belongs to. */
  prNumber: number;

  /**
   * Whether the gate passed. A `regressed` body is posted, or replaces the
   * marked comment's body. A `resolved` body only ever replaces a marked
   * comment's body: a pull request the gate never failed is told nothing.
   */
  state: "regressed" | "resolved";

  /** The whole comment. */
  body: string;
}

//
// Types
//

export interface WorkflowRun {
  id: number;
  html_url: string;
  head_sha: string;

  /** The branch the run's head commit is on. */
  head_branch?: string;

  created_at: string;

  /**
   * When the latest attempt started. A re-run moves this and leaves
   * `created_at` where it was, so the two straddle a UTC midnight for a
   * run re-run the next day.
   */
  run_started_at?: string;

  /** `queued`, `in_progress` or `completed`, among others GitHub names. */
  status?: string;

  conclusion: string;
  event: string;
}

export interface Artifact {
  id: number;
  name: string;
  size_in_bytes: number;
  expired: boolean;
}

interface ArtifactsResponse {
  total_count?: number;
  artifacts: Artifact[];
}

/** The login every comment a workflow token posts is written under. */
export const WORKFLOW_AUTHOR = "github-actions[bot]";

export interface IssueComment {
  id: number;
  body: string;

  /**
   * The login the comment was written under. A token that may comment may
   * also edit any comment on the pull request, and every review app on it
   * writes as a bot, so anything that edits its own comment in place has
   * to know which login is its own.
   */
  author?: string;
}

//
// GitHub API helpers
//

/** Which token a request to GitHub carries. */
export interface TokenOptions {
  /** The bearer token sent, `GITHUB_TOKEN` when absent or undefined. */
  token?: string | undefined;
}

function apiHeaders(token: string | undefined): Record<string, string> {
  return {
    Accept: "application/vnd.github+json",
    Authorization: `Bearer ${token}`,
    "X-GitHub-Api-Version": "2022-11-28",
  };
}

const GITHUB_GET_MAX_ATTEMPTS = 4;
const GITHUB_GET_RETRY_BASE_DELAY_MS = 250;
const GITHUB_GET_RETRY_MAX_DELAY_MS = 5_000;
const RETRYABLE_GITHUB_STATUSES = new Set([408, 429, 500, 502, 503, 504]);
const RETRYABLE_ARTIFACT_DOWNLOAD_STATUSES = new Set([
  ...RETRYABLE_GITHUB_STATUSES,
  403,
  404,
]);

function retryAfterDelayMs(value: string | null): number | undefined {
  if (value == null) return undefined;

  const seconds = Number(value);
  if (Number.isFinite(seconds)) {
    return Math.max(0, seconds * 1_000);
  }

  const dateMs = Date.parse(value);
  if (Number.isFinite(dateMs)) {
    return Math.max(0, dateMs - Date.now());
  }

  return undefined;
}

/**
 * How long to wait before the attempt after `attempt`. A `Retry-After` header
 * on the response that failed sets the delay when GitHub sends one; without a
 * response, or without that header, the delay doubles with each attempt. Both
 * are capped.
 */
function githubRetryDelayMs(attempt: number, resp?: Response): number {
  const retryAfter = resp
    ? retryAfterDelayMs(resp.headers.get("retry-after"))
    : undefined;
  return Math.min(
    retryAfter ?? GITHUB_GET_RETRY_BASE_DELAY_MS * 2 ** (attempt - 1),
    GITHUB_GET_RETRY_MAX_DELAY_MS,
  );
}

/** Resolves after `ms` milliseconds, or at once when `ms` is not positive. */
function sleep(ms: number): Promise<void> {
  if (ms <= 0) return Promise.resolve();
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** How a retrying request waits between attempts. */
export interface RetryOptions {
  /** Waits out the delay before the next attempt, in milliseconds. */
  sleep?: (ms: number) => Promise<void>;
}

/**
 * Whether `resp` is GitHub applying a request limit. It answers both its
 * primary and its secondary limits with 403 or 429, and the two statuses are
 * read differently because only one of them means anything else.
 *
 * 429 is too many requests and nothing besides, so the status settles it. The
 * rate-limit headers are documented as optional, and a response carrying none
 * of them is still a limit.
 *
 * 403 is also how GitHub refuses a request the token may not make, and an
 * artifact download reaches storage that answers 403 for a signed URL that has
 * expired. So there the evidence has to come from somewhere: no requests left
 * in the window, a wait to observe, or `body` saying outright that this is a
 * limit, which is how GitHub words a secondary limit that carries neither
 * header. A 403 offering none of the three is taken at its word as a refusal,
 * because reporting a permission failure as a limit would promise the author a
 * re-run that clears it.
 */
function isRateLimitResponse(resp: Response, body: string): boolean {
  if (resp.status === 429) return true;
  if (resp.status !== 403) return false;
  return isOverPrimaryRateLimit(resp) ||
    resp.headers.get("retry-after") !== null ||
    RATE_LIMIT_BODY.test(body);
}

/**
 * How GitHub words a limit in the body of a refusal that carries none of the
 * rate-limit headers. Consulted only for a 403, where the status settles
 * nothing on its own.
 */
const RATE_LIMIT_BODY = /\b(rate limit|abuse detection)\b/i;

/**
 * Whether `resp` spent the last request of its window. Such a limit resets
 * minutes to an hour out, so no retry within one job can clear it.
 */
function isOverPrimaryRateLimit(resp: Response): boolean {
  return resp.headers.get("x-ratelimit-remaining") === "0";
}

/**
 * Whether `resp` is a limit that asks for a wait rather than one that has
 * spent the window. Such a limit often clears inside the job, so it is worth
 * another attempt whichever status it arrives under — and an attempt that
 * succeeds is a pull request held to its baseline rather than passed ungated.
 */
function isSecondaryRateLimit(resp: Response, body: string): boolean {
  return isRateLimitResponse(resp, body) && !isOverPrimaryRateLimit(resp);
}

/**
 * Helper for the GitHub client, which composes the error a refusal raises. A
 * limit says so in its message, because a 403 read there would otherwise pass
 * for a permission failure.
 */
function githubApiError(
  resp: Response,
  path: string,
  method: "GET" | "POST" | "PATCH",
  body: string,
): Error {
  const statusText = resp.statusText ? ` ${resp.statusText}` : "";
  return new Error(
    `GitHub API ${method} ${resp.status}${statusText}${
      isRateLimitResponse(resp, body) ? " (rate limit)" : ""
    }: ${path}`,
  );
}

/**
 * Whether a thrown GitHub error is the interface saying the thing asked
 * for is not there, as against saying it could not answer. The two call
 * for different things, and only the first is an answer.
 */
export function isNotFound(error: unknown): boolean {
  return /^GitHub API (?:GET|POST|PATCH) 404\b/.test(
    describeFailure(error),
  );
}

/** How much of a refusal's body is read to tell what kind of refusal it is. */
const MAX_REFUSAL_BODY_BYTES = 4096;

/**
 * How long that body has to arrive. Reaching the end of it costs the check
 * nothing: the classification falls back to what the status and the headers
 * say, which is the whole of the evidence anywhere else. So this bounds an
 * enrichment rather than an operation whose success anything waits on, and a
 * refusal that never arrives cannot leave the check hanging on a connection
 * the runner would otherwise hold open to the job's own limit.
 */
const REFUSAL_BODY_BUDGET_MS = 2_000;

/** Reads up to {@link MAX_REFUSAL_BODY_BYTES} of `reader`, decoded. */
async function drainRefusalBody(
  reader: ReadableStreamDefaultReader<Uint8Array<ArrayBuffer>>,
): Promise<string> {
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  let read = 0;
  while (read < MAX_REFUSAL_BODY_BYTES) {
    const { done, value } = await reader.read();
    if (done) break;
    chunks.push(value);
    read += value.length;
  }
  return await new Blob(chunks).text();
}

/**
 * Takes a refusal's body, far enough to tell what kind of refusal it is. The
 * text is evidence for {@link isRateLimitResponse} and reaches no message: an
 * error names the status and the path, so a body holding an upstream request,
 * a data URI or a page of markup is never copied into a log.
 *
 * Answers with the empty string wherever the body cannot be had — absent,
 * unreadable, or slower than its budget — which leaves the status and the
 * headers to classify the refusal on their own.
 */
async function readRefusalBody(resp: Response): Promise<string> {
  const reader = resp.body?.getReader();
  if (!reader) return "";

  let expire: ReturnType<typeof setTimeout> | undefined;
  const budget = new Promise<string>((resolve) => {
    expire = setTimeout(() => resolve(""), REFUSAL_BODY_BUDGET_MS);
  });

  try {
    return await Promise.race([drainRefusalBody(reader), budget]);
  } catch {
    return "";
  } finally {
    clearTimeout(expire);
    // Ask the connection to release, and settle a read still outstanding
    // against a body that never arrived. Do not wait for an underlying source
    // whose cancellation itself never settles: that would escape the budget
    // this cleanup follows.
    void reader.cancel().catch(() => {});
  }
}

export async function githubGet<T>(
  path: string,
  { sleep: wait = sleep, token = TOKEN }: RetryOptions & TokenOptions = {},
): Promise<T> {
  const url = path.startsWith("http") ? path : `https://api.github.com${path}`;
  for (let attempt = 1;; attempt++) {
    let resp: Response;
    try {
      resp = await fetch(url, { headers: apiHeaders(token) });
    } catch (error) {
      if (attempt === GITHUB_GET_MAX_ATTEMPTS) throw error;
      await wait(githubRetryDelayMs(attempt));
      continue;
    }

    if (resp.ok) return resp.json();

    const refusal = await readRefusalBody(resp);
    // A secondary limit is worth another attempt whatever status carries it,
    // which is why it is named here beside the statuses that are retried by
    // their own nature. A spent window is not, and an ordinary refusal will
    // not answer differently for being asked again.
    const worthRetrying = RETRYABLE_GITHUB_STATUSES.has(resp.status) ||
      isSecondaryRateLimit(resp, refusal);
    if (
      !worthRetrying ||
      isOverPrimaryRateLimit(resp) ||
      attempt === GITHUB_GET_MAX_ATTEMPTS
    ) {
      throw githubApiError(resp, path, "GET", refusal);
    }

    await wait(githubRetryDelayMs(attempt, resp));
  }
}

export async function githubPost<T>(
  path: string,
  body: Record<string, unknown>,
  { token = TOKEN }: TokenOptions = {},
): Promise<T> {
  const resp = await fetch(`https://api.github.com${path}`, {
    method: "POST",
    headers: { ...apiHeaders(token), "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!resp.ok) {
    throw githubApiError(resp, path, "POST", await readRefusalBody(resp));
  }
  return resp.json();
}

export async function githubPatch<T>(
  path: string,
  body: Record<string, unknown>,
  { token = TOKEN }: TokenOptions = {},
): Promise<T> {
  const resp = await fetch(`https://api.github.com${path}`, {
    method: "PATCH",
    headers: { ...apiHeaders(token), "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!resp.ok) {
    throw githubApiError(resp, path, "PATCH", await readRefusalBody(resp));
  }
  return resp.json();
}

//
// Fetch artifacts
//

/** Every artifact run `runId` of the repository `repo` uploaded. */
export async function fetchArtifactsForRun(
  repo: string,
  runId: number,
  options: TokenOptions = {},
): Promise<Artifact[]> {
  const artifacts: Artifact[] = [];
  const perPage = 100;

  for (let page = 1;; page++) {
    const data = await githubGet<ArtifactsResponse>(
      `/repos/${repo}/actions/runs/${runId}/artifacts?per_page=${perPage}&page=${page}`,
      options,
    );
    for (const artifact of data.artifacts) artifacts.push(artifact);

    const last = typeof data.total_count === "number"
      ? artifacts.length >= data.total_count
      : data.artifacts.length < perPage;
    if (data.artifacts.length === 0 || last) break;
  }

  return artifacts;
}

/** What extracting one downloaded artifact zip produced. */
type ArtifactExtraction =
  | { extracted: true; tmpDir: string }
  | { extracted: false; error: string };

/**
 * Write the artifact zip carried by `resp` into a fresh temporary directory and
 * unzip it there, returning the directory. When either step fails the directory
 * is removed again and the failure is described for the caller's attempt log.
 * A directory that is still there but cannot be removed is named in that
 * description after the failure itself, so the attempt still counts as a
 * failed one; one that is already gone needs no removing.
 */
async function extractArtifactZip(
  resp: Response,
  tmpPrefix: string,
  removeDirectory: (path: string) => Promise<void>,
): Promise<ArtifactExtraction> {
  const tmpDir = await Deno.makeTempDir({ prefix: tmpPrefix });
  const zipPath = `${tmpDir}/artifact.zip`;

  let error: string;
  try {
    const data = new Uint8Array(await resp.arrayBuffer());
    await Deno.writeFile(zipPath, data);

    const unzip = new Deno.Command("unzip", {
      args: ["-o", zipPath, "-d", tmpDir],
      stdout: "null",
      stderr: "piped",
    });
    const result = await unzip.output();
    if (result.success) {
      return { extracted: true, tmpDir };
    }

    const stderr = new TextDecoder().decode(result.stderr).trim();
    error = `unzip failed with exit code ${result.code}${
      stderr ? `: ${stderr}` : ""
    }`;
  } catch (caught) {
    error = `${caught}`;
  }

  try {
    await removeDirectory(tmpDir);
  } catch (cause) {
    if (!(cause instanceof Deno.errors.NotFound)) {
      error += `, and ${tmpDir} could not be removed: ${cause}`;
    }
  }
  return { extracted: false, error };
}

/** What {@link downloadAndExtractArtifact} takes beyond retries and a token. */
export interface ArtifactDownloadOptions extends RetryOptions, TokenOptions {
  /**
   * Removes a directory and everything in it; `Deno.remove()`, recursively,
   * when absent.
   */
  removeDirectory?: (path: string) => Promise<void>;
}

export async function downloadAndExtractArtifact(
  repo: string,
  artifactId: number,
  tmpPrefix: string,
  {
    sleep: wait = sleep,
    removeDirectory = (path) => Deno.remove(path, { recursive: true }),
    token = TOKEN,
  }: ArtifactDownloadOptions = {},
): Promise<string | null> {
  const artifactPath = `/repos/${repo}/actions/artifacts/${artifactId}/zip`;
  const url = `https://api.github.com${artifactPath}`;
  let lastError = "unknown error";
  const attemptErrors: string[] = [];
  const recordFailure = (attempt: number, message: string) => {
    lastError = message;
    attemptErrors.push(`attempt ${attempt}: ${message}`);
  };

  for (let attempt = 1; attempt <= GITHUB_GET_MAX_ATTEMPTS; attempt++) {
    let resp: Response;
    try {
      resp = await fetch(url, { headers: apiHeaders(token) });
    } catch (error) {
      recordFailure(attempt, `fetch failed: ${error}`);
      if (attempt === GITHUB_GET_MAX_ATTEMPTS) break;
      await wait(githubRetryDelayMs(attempt));
      continue;
    }

    if (!resp.ok) {
      const statusText = resp.statusText ? ` ${resp.statusText}` : "";
      const failure =
        `GitHub artifact download ${resp.status}${statusText}: ${artifactPath}`;
      recordFailure(attempt, failure);
      const rateLimited = isRateLimitResponse(
        resp,
        await readRefusalBody(resp),
      );
      const overPrimaryLimit = isOverPrimaryRateLimit(resp);
      // A limit is the one refusal this does not report as a missing
      // artifact: GitHub declining to answer says nothing about whether the
      // artifact is there.
      if (
        rateLimited &&
        (overPrimaryLimit || attempt === GITHUB_GET_MAX_ATTEMPTS)
      ) {
        throw new Error(`${failure} (rate limit)`);
      }
      if (
        attempt === GITHUB_GET_MAX_ATTEMPTS ||
        !RETRYABLE_ARTIFACT_DOWNLOAD_STATUSES.has(resp.status)
      ) {
        break;
      }
      await wait(githubRetryDelayMs(attempt, resp));
      continue;
    }

    const extraction = await extractArtifactZip(
      resp,
      tmpPrefix,
      removeDirectory,
    );
    if (extraction.extracted) return extraction.tmpDir;
    recordFailure(attempt, extraction.error);

    if (attempt < GITHUB_GET_MAX_ATTEMPTS) {
      await wait(githubRetryDelayMs(attempt));
    }
  }

  console.warn(
    `  Warning: could not download/extract artifact ${artifactId} (${artifactPath}) after ${GITHUB_GET_MAX_ATTEMPTS} attempt(s): ${lastError}`,
  );
  console.warn(
    `  Artifact download attempts: ${attemptErrors.join(" | ")}`,
  );
  return null;
}

//
// Coverage metric names
//

/** What every coverage-debt metric's name ends with. */
const COVERAGE_METRIC_SUFFIX = " uncovered lines";

/** The metric a source group's uncovered lines are counted in. */
export function coverageMetricForGroup(group: string): string {
  return `${COVERAGE_METRIC_PREFIX} ${group}${COVERAGE_METRIC_SUFFIX}`;
}

/**
 * The source groups whose figures a change to `filenames` moves, as
 * `groupOf`, a repository's `CoverageSources.group`, names them.
 */
export function coverageGroupsForChangedFiles(
  filenames: Iterable<string>,
  groupOf: (path: string) => string | undefined,
): Set<string> {
  const groups = new Set<string>();
  for (const filename of filenames) {
    const group = groupOf(filename.replaceAll("\\", "/"));
    if (group !== undefined) groups.add(group);
  }
  return groups;
}

//
// PR helpers
//

/** Fetch every issue comment on a PR (PR conversation comments) of `repo`. */
export async function fetchIssueComments(
  repo: string,
  issueNumber: number,
  options: TokenOptions = {},
): Promise<IssueComment[]> {
  const comments: IssueComment[] = [];
  const perPage = 100;

  for (let page = 1;; page++) {
    const data = await githubGet<
      { id: number; body: string | null; user?: { login?: string } }[]
    >(
      `/repos/${repo}/issues/${issueNumber}/comments?per_page=${perPage}&page=${page}`,
      options,
    );
    for (const comment of data) {
      comments.push({
        id: comment.id,
        body: comment.body ?? "",
        ...(comment.user?.login === undefined
          ? {}
          : { author: comment.user.login }),
      });
    }
    if (data.length < perPage) break;
  }

  return comments;
}

//
// Coverage acceptances
//

/**
 * Each `ACCEPT_COVERAGE_DEBT:` marker that starts a line, and the rest of that
 * line. An acceptance is written flush against the left margin, which is what
 * lets a description also talk about the mechanism: the marker named in a
 * sentence is prose, and an indented example of one is an example. Neither is
 * read as an acceptance, and neither is reported as a malformed one.
 */
const COVERAGE_ACCEPTANCE_MARKER = /^ACCEPT_COVERAGE_DEBT:[^\n]*/gm;

/** The name and the rise a well-formed acceptance gives. */
const COVERAGE_ACCEPTANCE_TERMS =
  /^ACCEPT_COVERAGE_DEBT:[ \t]*(\S+)[ \t]*\+[ \t]*(\d+)[ \t]*lines?\b/;

/**
 * What an acceptance may name: a member, which is a top-level name or a
 * path. Which names a measured set scores is the gate's question, and it
 * reports an acceptance naming none of them.
 */
const COVERAGE_ACCEPTANCE_NAME = /^[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/;

/**
 * Each `ACCEPT_COVERAGE_DEBT:` acceptance in a pull request's description, as
 * the name it gives against the lines it allows. The name is read as written;
 * which names mean anything is the reader's question.
 *
 * Throws on a marker it cannot read, and on two markers naming one thing,
 * since the author meant one number and would be given the other.
 */
export function acceptedCoverageDebt(body: string): Map<string, number> {
  const accepted = new Map<string, number>();
  for (const marker of body.match(COVERAGE_ACCEPTANCE_MARKER) ?? []) {
    const terms = COVERAGE_ACCEPTANCE_TERMS.exec(marker);
    if (terms === null) {
      throw new Error(
        `Invalid ACCEPT_COVERAGE_DEBT acceptance "${marker.trim()}": write it ` +
          "as `ACCEPT_COVERAGE_DEBT: <member> +N lines`, where N is how " +
          "many lines above the baseline to allow the rise.",
      );
    }
    const name = terms[1]!;
    if (!COVERAGE_ACCEPTANCE_NAME.test(name)) {
      throw new Error(
        `Invalid ACCEPT_COVERAGE_DEBT acceptance for "${name}": name a ` +
          "member, as a name or a path of names such as `lib/parser`.",
      );
    }
    const lines = parseInt(terms[2]!, 10);
    const already = accepted.get(name);
    if (already !== undefined) {
      throw new Error(
        `Two ACCEPT_COVERAGE_DEBT acceptances name "${name}", for ` +
          `${already} and ${lines} lines. Write one, for the whole rise ` +
          `you are accepting.`,
      );
    }
    accepted.set(name, lines);
  }
  return accepted;
}
