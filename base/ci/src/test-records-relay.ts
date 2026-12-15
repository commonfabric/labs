/**
 * The relay: the one CI principal that writes to the store. Runs in the
 * workflow_run follower with base-repository credentials, walks the
 * test-records-* artifacts of the run attempt that triggered it, composes
 * each artifact's context line from the event payload plus the artifact's
 * own job.json, and creates one gzip-encoded object per artifact. Object
 * names derive from that attempt's start, the run id, and the artifact
 * name, none of which a later attempt changes, so re-running the relay
 * re-ships idempotently: an object that already exists collides on create
 * and is treated as shipped.
 *
 *   records-relay --artifacts <dir>
 *   records-relay --decide <payload> --listing <file>
 *
 * The directory holds one subdirectory per downloaded artifact. The run's
 * facts come from the workflow_run event payload (GITHUB_EVENT_PATH), or
 * from --run-json <file> for a manual re-ship of one attempt. The store is
 * the repository's, and the credential is the federated access token in
 * TEST_RECORDS_GCS_TOKEN.
 * A failed artifact is reported and the relay exits nonzero, visibly;
 * rerunning it re-ships only what is missing.
 *
 * `--decide` is the step ahead of all that, in a job holding no store
 * credential: from the payload and the names of the run's artifacts, one
 * per line of the listing, it prints the lines `decideRun()` describes and
 * the attempt the payload describes, which a workflow appends to
 * `$GITHUB_OUTPUT`, so that the job asking for the credential runs only for
 * a run that ships, and ships exactly the attempt decided on.
 */

import { join } from "@std/path";
import { ulid } from "@std/ulid";
import {
  buildObjectBody,
  ciObjectName,
  createObject,
  type Environment,
  gzipText,
  isSeed,
  parseRecordLine,
  readEnv,
  RECORD_SCHEMA_VERSION,
  type RunContext,
  shippedArtifact,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { field, type Json, objectOf } from "./json.ts";
import { ciSubmissionsPrefix, type RecordsRepository } from "./record-store.ts";

/** The run facts the relay needs from the workflow_run payload. */
export interface RunFacts {
  workflowRunId: string;
  runAttempt: number;
  workflow: string;
  event: string;
  headSha: string;
  headBranch?: string;

  /**
   * When this attempt started. A later attempt reports a later start for
   * the run, but never changes this attempt's.
   */
  runStartedAt: string;

  /** True when the head repository differs from the base repository. */
  fork: boolean;

  /** Numeric id of the user whose push or pull request ran, when known. */
  actorId?: string;

  /** Numeric id of the account that owns the head repository, when known. */
  headOwnerId?: string;
}

/** Extracts the run facts from a workflow_run event payload. */
export function runFactsOfPayload(payload: Json): RunFacts {
  const raw = objectOf(field(payload, "workflow_run") ?? payload) ?? {};
  const { id, head_sha: headSha, run_started_at: runStartedAt, name } = raw;
  if (
    (typeof id !== "number" && typeof id !== "string") ||
    typeof headSha !== "string" || typeof runStartedAt !== "string" ||
    typeof name !== "string"
  ) {
    throw new Error("the workflow_run payload is missing run facts");
  }
  const headRepository = field(raw.head_repository, "full_name");
  const baseRepository = field(raw.repository, "full_name");
  const facts: RunFacts = {
    workflowRunId: String(id),
    runAttempt: typeof raw.run_attempt === "number" ? raw.run_attempt : 1,
    workflow: name,
    event: typeof raw.event === "string" ? raw.event : "unknown",
    headSha,
    runStartedAt,
    // Fork when the repositories provably differ; a payload without both
    // names reads as a fork, so a run this repository cannot place never
    // stands as a baseline.
    fork: typeof headRepository === "string" &&
        typeof baseRepository === "string"
      ? headRepository !== baseRepository
      : true,
  };
  if (typeof raw.head_branch === "string" && raw.head_branch.length > 0) {
    facts.headBranch = raw.head_branch;
  }
  const actorId = field(raw.actor, "id");
  if (typeof actorId === "number" || typeof actorId === "string") {
    facts.actorId = String(actorId);
  }
  const headOwnerId = field(field(raw.head_repository, "owner"), "id");
  if (typeof headOwnerId === "number" || typeof headOwnerId === "string") {
    facts.headOwnerId = String(headOwnerId);
  }
  return facts;
}

/**
 * Whether a run's artifacts ship at all. Same-repository runs always
 * ship: only people with write access can create them. A fork run ships
 * only when the account owning the fork and the run's actor, both from the
 * trusted payload, are on the team's member list. The fork's owner decides
 * whose code the run executed, and the actor alone does not: a member who
 * updates a non-member's pull request branch is that run's actor. So the
 * public, immutable store accepts content from team members' own forks and
 * nothing from anyone else's. An empty list, or a run with no readable
 * owner or actor, fails closed.
 */
export function shouldShipRun(
  run: RunFacts,
  memberActorIds: ReadonlySet<string>,
): boolean {
  if (!run.fork) return true;
  if (run.actorId === undefined || run.headOwnerId === undefined) {
    return false;
  }
  return memberActorIds.has(run.actorId) &&
    memberActorIds.has(run.headOwnerId);
}

/** What begins the name of every artifact the shipping action uploads. */
const TEST_RECORDS_ARTIFACT_PREFIX = "test-records-";

/** What `--decide` says about a run, for the job that would ship it. */
export interface Decision {
  /**
   * Whether the run ships: it passes `shouldShipRun()`, and the attempt
   * decided on uploaded at least one test-records artifact, so the job
   * holding the credential has something to do.
   */
  ships: boolean;

  /**
   * The name of the run's one test-records artifact, where it has exactly
   * one. The download puts each of several artifacts in a directory named
   * after it, and a lone one's files in the directory it is given, so the
   * job downloading it gives a lone one a directory of its name.
   */
  lone?: string;
}

/**
 * What the run `run` comes to, given the team's member list and the names
 * of every artifact the run uploaded, in any attempt. Names the shipping
 * action did not give, such as the lanes' coverage, are not the relay's.
 * The run ships when its attempt uploaded one of its own; another
 * attempt's are that attempt's relay's to ship, but the download fetches
 * them too. One naming no attempt no relay can ship, so it throws.
 */
export function decideRun(
  run: RunFacts,
  memberActorIds: ReadonlySet<string>,
  artifactNames: readonly string[],
): Decision {
  const shipped = artifactNames.filter((name) =>
    name.startsWith(TEST_RECORDS_ARTIFACT_PREFIX)
  );
  const attempts = shipped.map((name) => {
    const attempt = shippedArtifact(name)?.attempt;
    if (attempt === undefined) throw new Error(`${name} names no attempt`);
    return attempt;
  });
  const ships = attempts.includes(run.runAttempt) &&
    shouldShipRun(run, memberActorIds);
  const [lone, ...others] = shipped;
  return ships && lone !== undefined && others.length === 0
    ? { ships, lone }
    : { ships };
}

interface ArtifactFacts {
  job?: string;
  shard?: string;
  commit?: string;
  headCommit?: string;
  os?: string;
  arch?: string;
  denoVersion?: string;
  shuffleSeed?: number;
}

function artifactFactsOf(json: Json): ArtifactFacts {
  const raw = objectOf(json) ?? {};
  const facts: ArtifactFacts = {};
  for (
    const key of [
      "job",
      "shard",
      "commit",
      "headCommit",
      "os",
      "arch",
      "denoVersion",
    ] as const
  ) {
    const v = raw[key];
    if (typeof v === "string" && v.length > 0) facts[key] = v;
  }
  if (isSeed(raw.shuffleSeed)) facts.shuffleSeed = raw.shuffleSeed;
  return facts;
}

/**
 * Composes the context line for one artifact of a run of the repository
 * named `repo`. Run identity comes from the trusted event payload; the
 * merge commit the jobs checked out, and the machine facts, come from the
 * artifact's job.json since the payload does not carry them.
 */
export function composeCiContext(
  repo: string,
  run: RunFacts,
  artifact: ArtifactFacts,
  artifactName: string,
): RunContext {
  const context: RunContext = {
    schema: RECORD_SCHEMA_VERSION,
    line: "context",
    reportId: ulid(),
    repo,
    commit: artifact.commit ?? run.headSha,
    dirty: false,
    env: "ci",
    ci: {
      workflowRunId: run.workflowRunId,
      runAttempt: run.runAttempt,
      workflow: run.workflow,
      job: artifact.job ?? artifactName,
    },
    os: artifact.os ?? "unknown",
    arch: artifact.arch ?? "unknown",
    denoVersion: artifact.denoVersion ?? "unknown",
    startedAt: run.runStartedAt,
  };
  if (run.headBranch !== undefined) context.branch = run.headBranch;
  if (artifact.shuffleSeed !== undefined) {
    context.shuffleSeed = artifact.shuffleSeed;
  }
  if (artifact.shard !== undefined) context.ci!.shard = artifact.shard;
  if (run.event === "pull_request") {
    context.ci!.headCommit = artifact.headCommit ?? run.headSha;
  }
  // Provenance for decision-feeding consumers, from the trusted payload
  // only: the record lines and job facts of a fork run are fork-authored.
  context.ci!.event = run.event;
  context.ci!.fork = run.fork;
  return context;
}

// The gather step always writes records.ndjson, empty or not, so an
// artifact without a readable one is truncated; the raised error lands the
// artifact in the failed list rather than shipping a context-only object
// that would read as a run with no tests.
async function readArtifactRecords(dir: string): Promise<TestRecord[]> {
  const records: TestRecord[] = [];
  const text = await Deno.readTextFile(join(dir, "records.ndjson"));
  for (const line of text.split("\n")) {
    if (line.length === 0) continue;
    const record = parseRecordLine(line);
    if (record === undefined) {
      console.warn(`test records: dropped a line no reader accepts in ${dir}`);
      continue;
    }
    records.push(record);
  }
  return records;
}

export interface RelayOptions extends Pick<RelayDeps, "repository" | "fetch"> {
  artifactsDir: string;
  run: RunFacts;
  token: string;
}

/**
 * Ships every artifact directory the run's attempt produced; returns the
 * names that failed. An artifact's name ends in `-a<attempt>`, and one
 * another attempt produced is left to the relay that attempt triggered,
 * whose payload carries that attempt's start. A name with no attempt
 * cannot be dated, so it fails. So does a file beside the artifact
 * directories, such as a lone artifact unpacked into the directory itself.
 */
export async function relayArtifacts(options: RelayOptions): Promise<string[]> {
  const { name: repo, store } = options.repository;
  const failed: string[] = [];
  const names: string[] = [];
  for await (const entry of Deno.readDir(options.artifactsDir)) {
    if (!entry.isDirectory) {
      console.error(
        `test records: ${entry.name} lies outside every artifact directory`,
      );
      failed.push(entry.name);
      continue;
    }
    const attempt = shippedArtifact(entry.name)?.attempt;
    if (attempt === undefined) {
      console.error(`test records: ${entry.name} names no attempt`);
      failed.push(entry.name);
    } else if (attempt === options.run.runAttempt) {
      names.push(entry.name);
    } else {
      console.log(`test records: ${entry.name} is another attempt's`);
    }
  }
  names.sort();
  if (names.length === 0) {
    console.log(
      "test records: the attempt produced no test-records artifacts",
    );
    return failed;
  }
  for (const name of names) {
    const dir = join(options.artifactsDir, name);
    try {
      let facts: ArtifactFacts = {};
      try {
        facts = artifactFactsOf(
          JSON.parse(await Deno.readTextFile(join(dir, "job.json"))),
        );
      } catch {
        console.warn(`test records: ${name} has no readable job.json`);
      }
      const records = await readArtifactRecords(dir);
      const context = composeCiContext(repo, options.run, facts, name);
      const body = buildObjectBody(context, records);
      const gzipped = await gzipText(body);
      const objectName = `${ciSubmissionsPrefix(store)}/` + ciObjectName({
        runStartedAt: options.run.runStartedAt,
        workflowRunId: options.run.workflowRunId,
        artifactName: name,
      });
      const result = await createObject({
        bucket: store.bucket,
        name: objectName,
        body: gzipped,
        token: options.token,
        contentType: "application/x-ndjson",
        contentEncoding: "gzip",
        fetch: options.fetch,
      });
      console.log(
        `test records: ${name}: ${records.length} record(s) ` +
          `${result === "created" ? "shipped to" : "already at"} ${objectName}`,
      );
    } catch (error) {
      console.error(`test records: shipping ${name} failed: ${error}`);
      failed.push(name);
    }
  }
  return failed;
}

const USAGE = "usage: records-relay --artifacts <dir> [--run-json <file>]\n" +
  "       records-relay --decide <payload> --listing <file>";

/** Parses the command line; undefined means a malformed one. */
export function parseRelayArgs(
  argsIn: readonly string[],
): { artifactsDir: string; runJson?: string } | undefined {
  let artifactsDir: string | undefined;
  let runJson: string | undefined;
  const args = [...argsIn];
  while (args.length > 0) {
    const flag = args.shift()!;
    const value = args.shift();
    if (value === undefined) return undefined;
    switch (flag) {
      case "--artifacts":
        artifactsDir = value;
        break;
      case "--run-json":
        runJson = value;
        break;
      default:
        return undefined;
    }
  }
  if (artifactsDir === undefined) return undefined;
  return { artifactsDir, ...(runJson === undefined ? {} : { runJson }) };
}

/**
 * The payload and the listing a `--decide` command line names; undefined for
 * any other command line.
 */
export function parseDecideArgs(
  args: readonly string[],
): { payload: string; listing: string } | undefined {
  const [decide, payload, list, listing, ...rest] = args;
  return decide === "--decide" && payload !== undefined &&
      list === "--listing" && listing !== undefined && rest.length === 0
    ? { payload, listing }
    : undefined;
}

/** The member list an environment carries: comma-separated numeric ids. */
export function memberActorIdsOf(
  env: Environment = Deno.env.get,
): Set<string> {
  return new Set(
    (readEnv("TEST_RECORDS_MEMBER_ACTOR_IDS", env) ?? "")
      .split(",")
      .map((id) => id.trim())
      .filter((id) => id.length > 0),
  );
}

/** What the relay is handed. */
export interface RelayDeps {
  /** The repository every context names, whose store takes the objects. */
  repository: RecordsRepository;

  /**
   * Where the event payload's path, the member list, and the write token
   * are read from; the process's environment where not given.
   */
  env?: Environment;

  /** What creates the objects; the global `fetch` where not given. */
  fetch?: typeof fetch;

  /** Where `--decide` prints its lines; standard output where not given. */
  print?: (line: string) => void;
}

/**
 * The whole relay run a command line asks for: reads the payload, applies
 * the member gate, and ships every artifact to the repository's store, or
 * under `--decide` prints whether it would. Returns the process's exit
 * code, 2 for a malformed command line.
 *
 * @throws where no payload is named, or no write token is set, for a run
 * that would ship, where the payload or listing `--decide` names cannot be
 * read, and where the listing names an artifact `decideRun()` refuses.
 */
export async function main(
  args: readonly string[],
  deps: RelayDeps,
): Promise<number> {
  const { env = Deno.env.get, print = console.log, ...shipping } = deps;
  const deciding = parseDecideArgs(args);
  if (deciding !== undefined) {
    const run = runFactsOfPayload(
      JSON.parse(await Deno.readTextFile(deciding.payload)),
    );
    const listed = (await Deno.readTextFile(deciding.listing)).split("\n")
      .filter((name) => name.length > 0);
    const { ships, lone } = decideRun(run, memberActorIdsOf(env), listed);
    console.error(
      `test records: run ${run.workflowRunId} ` +
        (ships ? "ships" : "ships nothing") + ` from ${listed.length} ` +
        "artifact(s)",
    );
    print(`ships=${ships}`);
    print(`attempt=${run.runAttempt}`);
    if (lone !== undefined) print(`lone=${lone}`);
    return 0;
  }
  const parsed = parseRelayArgs(args);
  if (parsed === undefined) {
    console.error(USAGE);
    return 2;
  }
  const payloadPath = parsed.runJson ?? readEnv("GITHUB_EVENT_PATH", env);
  if (payloadPath === undefined) {
    throw new Error("no event payload: set GITHUB_EVENT_PATH or --run-json");
  }
  const run = runFactsOfPayload(
    JSON.parse(await Deno.readTextFile(payloadPath)),
  );
  if (!shouldShipRun(run, memberActorIdsOf(env))) {
    console.log(
      `test records: run ${run.workflowRunId} is a fork run whose fork ` +
        "owner or actor is not on the team member list; nothing ships.",
    );
    return 0;
  }
  const token = readEnv("TEST_RECORDS_GCS_TOKEN", env);
  if (token === undefined || token.length === 0) {
    throw new Error("TEST_RECORDS_GCS_TOKEN is not set");
  }
  const failed = await relayArtifacts({
    ...shipping,
    artifactsDir: parsed.artifactsDir,
    run,
    token,
  });
  if (failed.length > 0) {
    console.error(
      `test records: ${failed.length} artifact(s) failed: ${failed.join(", ")}`,
    );
    return 1;
  }
  return 0;
}
