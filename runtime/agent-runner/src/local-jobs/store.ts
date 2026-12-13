/**
 * The durable store of the runner's local jobs: one SQLite file the runner
 * alone writes, holding each job's request, state, result and the ordered
 * events a caller watches it by.
 *
 * A job moves `queued` → `running` → one of `completed`, `failed`,
 * `cancelled`, `interrupted`. Every move, and everything a job reports while
 * it runs, is appended as an event with the next `seq` for that job, in the
 * same transaction as the move, so a caller that has read up to `seq` and
 * asks for what follows misses nothing. Messages wait on the conversation's
 * newest job, are delivered at a turn boundary, or open or move to its
 * follow-up when it ends with a recorded run. Pending messages receive their
 * outcome before the terminal event, which is always the job's last event.
 * A caller may name the conversation a job belongs to, and of the jobs so
 * named at most one is queued or running at a time.
 *
 * A job found `running` when the store opens was cut off by a stop or a
 * crash. It is ended `interrupted` and never run again: a job may already
 * have changed things through its commands, and running it twice could do
 * them twice.
 */

import {
  type BrowsingScopeRecord,
  type BrowsingScopeSession,
  MemoryScopeRecord,
} from "@commonfabric/cf-harness/browsing/scope-record";
import type { HarnessInlineImageAttachment } from "@commonfabric/cf-harness/contracts/image";
import type { HarnessRunDepth } from "@commonfabric/cf-harness/contracts/run-depth";
import type { HarnessTakenMessage } from "@commonfabric/cf-harness/prompt-loop";
import type { HarnessModelLimits } from "@commonfabric/cf-harness/model/client";
import type {
  HarnessTaskDomain,
  HarnessTaskTag,
} from "@commonfabric/cf-harness/task-classification";
import { sha256 } from "@commonfabric/content-hash";
import { hashStringOf } from "@commonfabric/data-model";
import type { CfcConfClause } from "@commonfabric/runner/cfc";
import { encodeHex } from "@std/encoding/hex";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { Database } from "@db/sqlite";
import { declaresBrowsingSessions } from "@commonfabric/cf-harness/browsing/host-sessions";

import type {
  LocalJobHostMountSelection,
  ReasoningEffort,
} from "./profiles.ts";

/** A job's state. */
export type LocalJobState =
  | "queued"
  | "running"
  | "completed"
  | "failed"
  | "cancelled"
  | "interrupted";

/** The states no later write moves a job out of. */
export const LOCAL_JOB_TERMINAL_STATES: ReadonlySet<LocalJobState> = new Set([
  "completed",
  "failed",
  "cancelled",
  "interrupted",
]);

/** The error code of a job a stop or a crash cut off. */
export const RUNNER_RESTARTED = "RUNNER_RESTARTED";

/** What a caller asked for: everything but who asked and under which key. */
export interface LocalJobRequest extends HarnessModelLimits {
  task: string;
  instructions?: string;
  context?: unknown;
  /** The model-visible snapshot for this turn. When supplied, context is job metadata only. */
  quotedContext?: Record<string, unknown>;
  resultSchema?: unknown;
  tools?: string[];
  maxModelTurns?: number;
  imageAttachments?: HarnessInlineImageAttachment[];

  /** Selected profile mounts, retained with the request across follow-ups. */
  hostMounts?: LocalJobHostMountSelection[];

  /** A person is waiting: ordered first and eligible for the reserved slot. */
  interactive?: boolean;

  /**
   * The caller's name for the conversation the job belongs to, which its
   * follow-ups keep. The store adds a job to a named conversation only when
   * none of that conversation's jobs is queued or running.
   */
  conversation?: string;

  /** How far the caller wants the job taken; the harness's default when absent. */
  depth?: HarnessRunDepth;

  /** The task's kinds of work, in place of the harness's classification. */
  tags?: HarnessTaskTag[];

  /** Where the task's work happens, in place of the harness's; `[]` is none. */
  domains?: HarnessTaskDomain[];

  /**
   * The reasoning effort the job runs at, no more than its profile's; the
   * profile's when absent.
   */
  reasoningEffort?: ReasoningEffort;

  /**
   * The caller can host the job's browser. `sessions: true` says that the host
   * keeps named sessions; the rest of it is not read, and declaring it is what
   * counts, as on the console's task route.
   */
  browserHost?: Record<string, unknown>;

  /**
   * Pieces the job holds from its first turn, by the name the model sees:
   * each address becomes an input cell, and the model a handle to it. Only a
   * profile with a fabric session holds them, and only pieces in its space.
   */
  inputs?: Record<string, string>;

  /**
   * Where each space an input names outside the profile's own is served: a
   * space DID mapped to its toolshed's origin. The job is routed there for
   * that space and nowhere else.
   */
  foreignSpaces?: Record<string, string>;
}

/** One event of a job, in `seq` order. */
export interface LocalJobEvent {
  seq: number;
  at: string;
  kind: string;
  body: Record<string, unknown>;
}

/** Attachment fields shared by enqueue and follow-up messages. */
export type LocalJobAttachments = Pick<
  LocalJobRequest,
  "imageAttachments" | "inputs" | "foreignSpaces" | "quotedContext"
>;

/** A caller's message, with its current delivery outcome. */
export interface LocalJobMessage extends LocalJobAttachments {
  key: string;
  target: string;
  message: string;
  instructions?: string;

  /** The intent the runner minted over `message`, if it minted one. */
  authorizedBy?: string;
  acceptedAt: string;
  delivery: "pending" | "delivered" | "follow-up" | "dropped";
  jobId: string;
  turn?: number;
  reason?: "cancelled" | "not_continuable" | "interrupted";
}

/** The body a caller sends to the message route. */
export interface LocalJobMessageRequest extends LocalJobAttachments {
  caller: string;
  idempotencyKey: string;
  message: string;
  instructions?: string;

  /**
   * Set when the command host vouches that `message` is exactly what the
   * person typed, so that the runner mints an intent over it: consent for
   * what the run does after it, as a job's own intent is.
   */
  directCommand?: { person: string };
}

/** An intent the runner minted over words the person typed. */
export interface LocalJobIntent {
  id: string;

  /** The person, as a DID. */
  person: string;

  /** The SHA-256 of the words, in hex. */
  promptDigest: string;
  mintedAt: string;
}

/**
 * The key of a job's `context` through which the command host names the
 * conversation, as it knows it, whose browsing scope the job's sessions
 * belong to. It is the host's, not the screen's, whether or not the job
 * browses.
 */
export const BROWSING_SCOPE_KEY = "browsingScope";

/**
 * The one want a job's `context.wants` names, as the command host's id for
 * it, or `undefined` when it names none or more than one.
 */
export const wantOf = (context: unknown): string | undefined => {
  const wants = isObjectNotArray(context) ? context.wants : undefined;
  const [want] = Array.isArray(wants) && wants.length === 1 ? wants : [];
  return typeof want === "string" && want !== "" ? want : undefined;
};

/**
 * The standing grant a job's `context` names: the one well-formed entry of its
 * `standingGrants`, or `undefined` for none, a malformed one, or more than
 * one, since a job runs one want.
 */
export const standingGrantOf = (
  context: unknown,
): { want: string; text: string } | undefined => {
  const grants = isObjectNotArray(context) ? context.standingGrants : undefined;
  const [grant] = Array.isArray(grants) && grants.length === 1 ? grants : [];
  return isObjectNotArray(grant) && typeof grant.want === "string" &&
      typeof grant.text === "string"
    ? { want: grant.want, text: grant.text }
    : undefined;
};

/**
 * The browsing scope a job's `context` names: its {@link BROWSING_SCOPE_KEY},
 * or else its one want, or `undefined` when it names neither.
 */
export const browsingScopeOf = (context: unknown): string | undefined => {
  const named = isObjectNotArray(context)
    ? context[BROWSING_SCOPE_KEY]
    : undefined;
  return typeof named === "string" ? named : wantOf(context);
};

/**
 * What the command host says of one of a person's wants, whole, whenever its
 * status or confirmed stance changes.
 */
export interface LocalJobWantChange {
  /** The want's id. */
  want: string;

  /** The person, as a DID. */
  person: string;

  /** Whether the want is still live. */
  live: boolean;

  /**
   * The words the want's standing grant covers now, or `null` when it gives
   * none; it gives none while the want is not live.
   */
  grant: string | null;
}

/**
 * The person a job's or message's `context.directCommand` names, when the
 * command host vouches its words are exactly the person's: `{ person }`, a
 * DID, and nothing else. A word of any other shape names nobody.
 */
export const directCommandPersonOf = (context: unknown): string | undefined => {
  if (!isObjectNotArray(context) || !isObjectNotArray(context.directCommand)) {
    return undefined;
  }
  const { person, ...rest } = context.directCommand;
  return typeof person === "string" && person.startsWith("did:") &&
      Object.keys(rest).length === 0
    ? person
    : undefined;
};

/**
 * The person a job's `context` is for: the one its direct command names, or
 * else its `person`, a DID.
 */
export const personOf = (context: unknown): string | undefined => {
  const commanded = directCommandPersonOf(context);
  if (commanded !== undefined || !isObjectNotArray(context)) return commanded;
  const { person } = context;
  return typeof person === "string" && person.startsWith("did:")
    ? person
    : undefined;
};

/**
 * Whether the runner reads the person's consent in a job's `context`, and in
 * the messages to its conversation: where the job's browser host keeps sessions
 * and the command host names the person. Any other job is as it was before
 * sessions.
 */
export const readsConsent = (
  request: { browserHost?: unknown; context?: unknown },
): boolean =>
  declaresBrowsingSessions(request.browserHost) &&
  personOf(request.context) !== undefined;

/**
 * A refusal to add a job: one the host's profiles do not admit, or one named
 * into a conversation that holds a job which has not ended.
 */
export interface LocalJobEnqueueRefusal {
  code: "unknown_profile" | "beyond_profile" | "conversation_busy";
  error: string;
}

/** Asks whether the host's profiles admit a job about to be added. */
export type LocalJobEnqueueAdmission = (
  profile: string,
  request: LocalJobRequest,
) => LocalJobEnqueueRefusal | undefined;

/** A refusal to accept a message. */
export interface LocalJobMessageRefusal {
  code:
    | "not_found"
    | "not_callers"
    | "not_continuable"
    | "follow_up_only"
    | "conversation_busy"
    | "another_person"
    | "beyond_profile"
    | "unknown_profile"
    | "idempotency_conflict";
  error: string;
}

/** A job as a caller reads it. */
export interface LocalJob {
  id: string;
  caller: string;
  profile: string;
  idempotencyKey: string;
  request: LocalJobRequest;
  state: LocalJobState;

  /**
   * The intent the runner minted over the job's task, or that the message
   * opening a follow-up job carried: the run's consent.
   */
  authorizedBy?: string;

  /**
   * Set when the runner read the person's consent as it added the job, as
   * {@link readsConsent} decides, or the message that opened it; a job that a
   * runner which predates sessions added has none.
   */
  readsConsent?: true;

  /**
   * Whether the job's agent started a browsing run (CFC BD33): set when the
   * first starts, before anything the run did reaches the job's record, and
   * never cleared.
   */
  browses?: true;

  /** The predecessor whose recorded run this job continues. */
  continues?: string;

  /** This job's sole follow-up, once one has opened. */
  continuedBy?: string;

  /** The message that opened this follow-up. */
  openedBy?: LocalJobMessage;

  /** Current records of messages that waited on this job, in acceptance order. */
  messages: LocalJobMessage[];

  /** The `seq` of the job's latest event. */
  seq: number;

  /**
   * The tool the job is using, from its latest `step` event; `returned`
   * when that call has returned and its loop's model is working.
   */
  step?: Record<string, unknown>;

  /** Every command the job ran, from its `command` events, in order. */
  commands: Record<string, unknown>[];

  /**
   * Every receipt of the job's browsing, from its `receipt` events, in
   * order, when it has any: each browsing run its agent started or was
   * refused, each subagent a run started, each typed answer, each need, and
   * each proposed action with its verdicts and outcome.
   */
  receipts?: Record<string, unknown>[];

  /**
   * The passages the job's result cites, `{ ref, site, text, label }`, for
   * the person's display alone (CFC BD34).
   */
  passages?: Record<string, unknown>[];

  /** The job's validated result or final text, once it completed. */
  result?: unknown;

  errorCode?: string;

  /** What the run said of its error, from the job's final `state` event. */
  errorDetail?: string;

  /** Usage, turns and tool calls, once the job ran. */
  report?: Record<string, unknown>;

  cancelRequestedAt?: string;
  createdAt: string;
  startedAt?: string;
  finishedAt?: string;
}

/** The ending a running job is given. */
export interface LocalJobEnding {
  /** Whether the run left a complete checkpoint a follow-up can use. */
  recordedRun?: boolean;

  state: "completed" | "failed" | "cancelled" | "interrupted";
  result?: unknown;
  errorCode?: string;
  errorDetail?: string;
  report?: Record<string, unknown>;
}

const PRAGMAS = `
  PRAGMA journal_mode = WAL;
  PRAGMA synchronous = FULL;
  PRAGMA busy_timeout = 5000;
  PRAGMA foreign_keys = ON;
`;

const INIT = `
CREATE TABLE IF NOT EXISTS jobs (
  id TEXT PRIMARY KEY,
  caller TEXT NOT NULL,
  profile TEXT NOT NULL,
  idempotency_key TEXT NOT NULL,
  request_json TEXT NOT NULL,
  state TEXT NOT NULL,
  cancel_requested_at TEXT,
  attempt INTEGER NOT NULL DEFAULT 0,
  result_json TEXT,
  error_code TEXT,
  report_json TEXT,
  created_at TEXT NOT NULL,
  started_at TEXT,
  finished_at TEXT,
  continues TEXT REFERENCES jobs (id),
  recorded_run INTEGER NOT NULL DEFAULT 0,
  run_root TEXT,
  UNIQUE (caller, idempotency_key)
);
CREATE TABLE IF NOT EXISTS job_events (
  job_id TEXT NOT NULL REFERENCES jobs (id),
  seq INTEGER NOT NULL,
  at TEXT NOT NULL,
  kind TEXT NOT NULL,
  body_json TEXT NOT NULL,
  PRIMARY KEY (job_id, seq)
);
CREATE TABLE IF NOT EXISTS intents (
  id TEXT PRIMARY KEY,
  job TEXT NOT NULL REFERENCES jobs (id),
  person TEXT NOT NULL,
  prompt_digest TEXT NOT NULL,
  minted_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS messages (
  seq INTEGER PRIMARY KEY,
  caller TEXT NOT NULL,
  idempotency_key TEXT NOT NULL,
  target TEXT NOT NULL REFERENCES jobs (id),
  message TEXT NOT NULL,
  instructions TEXT,
  attachments_json TEXT NOT NULL DEFAULT '{}',
  authorized_by TEXT,
  accepted_at TEXT NOT NULL,
  holder TEXT NOT NULL REFERENCES jobs (id),
  delivery TEXT NOT NULL,
  turn INTEGER,
  reason TEXT,
  opened_job TEXT REFERENCES jobs (id),
  after_cancel INTEGER NOT NULL DEFAULT 0,
  UNIQUE (caller, idempotency_key)
);
CREATE TABLE IF NOT EXISTS browsing_scopes (
  person TEXT NOT NULL,
  scope TEXT NOT NULL,
  sessions INTEGER NOT NULL,
  used INTEGER NOT NULL,
  record_json TEXT NOT NULL,
  PRIMARY KEY (person, scope)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS wants (
  person TEXT NOT NULL,
  want TEXT NOT NULL,
  live INTEGER NOT NULL,
  grant_text TEXT,
  PRIMARY KEY (person, want)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS messages_holder ON messages (holder, delivery, seq);
CREATE UNIQUE INDEX IF NOT EXISTS messages_opened_job ON messages (opened_job);
CREATE INDEX IF NOT EXISTS jobs_state ON jobs (state, created_at);
`;

/** A `jobs` row as SQLite returns it. */
interface JobRow {
  continues: string | null;
  conversation: string | null;
  authorized_by: string | null;
  reads_consent: number;
  browses: number;
  recorded_run: number;
  run_root: string | null;
  id: string;
  caller: string;
  profile: string;
  idempotency_key: string;
  request_json: string;
  state: LocalJobState;
  cancel_requested_at: string | null;
  result_json: string | null;
  error_code: string | null;
  report_json: string | null;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
}

/** A message row as SQLite returns it. */
interface MessageRow {
  seq: number;
  caller: string;
  idempotency_key: string;
  target: string;
  message: string;
  instructions: string | null;
  attachments_json: string;
  authorized_by: string | null;
  reads_consent: number;
  accepted_at: string;
  holder: string;
  delivery: LocalJobMessage["delivery"];
  turn: number | null;
  reason: LocalJobMessage["reason"] | null;
  opened_job: string | null;
  after_cancel: number;
}

/** An event row as SQLite returns it. */
interface EventRow {
  seq: number;
  at: string;
  kind: string;
  body_json: string;
}

/** What the store keeps of a browsing scope for its later jobs, as JSON. */
interface KeptBrowsingScope {
  label: readonly CfcConfClause[];
  sessions: (BrowsingScopeSession & { label: readonly CfcConfClause[] })[];
}

/** A browsing scope that jobs hold. */
interface OpenBrowsingScope {
  record: MemoryScopeRecord;
  holders: number;

  /** What is kept of it, if anything is. */
  kept: string | undefined;
}

/** The store, over one SQLite database it owns. */
export class LocalJobStore {
  #appended: [string, LocalJobEvent][] = [];
  #notifications: [string, LocalJobEvent][] = [];
  #notifying = false;
  #database: Database;
  #now: () => Date;
  #newId: () => string;

  #listeners = new Set<(jobId: string, event: LocalJobEvent) => void>();

  /** The browsing scopes that jobs hold, by person and scope. */
  #browsingScopes = new Map<string, OpenBrowsingScope>();

  /**
   * The queued jobs that read the person's consent, as {@link recover} found
   * them, which wait until the command host has told the runner what changed
   * of its wants ({@link wantsDelivered}).
   */
  #awaitingWants = new Set<string>();

  /** Whether the command host has said so since the store opened. */
  #delivered = false;

  /**
   * Constructs an instance over an open database. Use `open` to create the
   * database and its tables.
   */
  constructor(
    database: Database,
    options: {
      now?: () => Date;
      newId?: () => string;
    } = {},
  ) {
    this.#database = database;
    this.#now = options.now ?? (() => new Date());
    this.#newId = options.newId ?? (() => `job-${crypto.randomUUID()}`);
  }

  //
  // Instance members
  //

  /** Closes the database. */
  close(): void {
    this.#database.close();
  }

  /**
   * Calls `listener` with every event appended from now on, after its
   * transaction commits. Returns the call that stops it.
   */
  subscribe(
    listener: (jobId: string, event: LocalJobEvent) => void,
  ): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  /**
   * Adds a job, or returns the one `caller` already added under
   * `idempotencyKey` when its request is the same; `created` says which. A
   * key that already names a different request is a `conflict`, and adds
   * nothing. A job to be added is refused, adding nothing, when it names a
   * conversation that holds a job which has not ended, and then when `admit`
   * refuses it. Both are asked about a job only when it would be added, so a
   * request the store already holds is answered with its job whatever runs in
   * its conversation and whatever the host's profiles say now.
   */
  enqueue(
    caller: string,
    profile: string,
    idempotencyKey: string,
    request: LocalJobRequest,
    options: { admit?: LocalJobEnqueueAdmission } = {},
  ):
    | { job: LocalJob; created: boolean }
    | { conflict: string }
    | { refusal: LocalJobEnqueueRefusal } {
    const { context } = request;
    const reads = readsConsent(request);
    if (
      reads && isObjectNotArray(context) &&
      "directCommand" in context
    ) {
      const commanded = directCommandPersonOf(context);
      if (commanded === undefined) {
        throw new Error("a job's direct command names no person");
      }
      if ("person" in context && context.person !== commanded) {
        throw new Error("a job's direct command names another person");
      }
    }
    const result = this.#write(():
      | { id: string; created: boolean }
      | { conflict: string }
      | { refusal: LocalJobEnqueueRefusal } => {
      const conflict = {
        conflict:
          `The idempotency key \`${idempotencyKey}\` already names a different request.`,
      };
      if (this.#messageRow(caller, idempotencyKey) !== undefined) {
        return conflict;
      }
      const existing = this.#database.prepare(`
        SELECT * FROM jobs WHERE caller = :caller AND idempotency_key = :key
      `).get({ caller, key: idempotencyKey }) as JobRow | undefined;
      if (existing !== undefined) {
        if (
          existing.profile !== profile ||
          hashStringOf(JSON.parse(existing.request_json)) !==
            hashStringOf(JSON.parse(JSON.stringify(request)))
        ) return conflict;
        return { id: existing.id, created: false };
      }
      const busy = this.#busy(caller, request.conversation);
      if (busy !== undefined) return { refusal: busy };
      const refusal = options.admit?.(profile, request);
      if (refusal !== undefined) return { refusal };
      const at = this.#now().toISOString();
      const id = this.#insert(
        caller,
        profile,
        idempotencyKey,
        request,
        at,
        reads,
      );
      const person = directCommandPersonOf(request.context);
      if (reads && person !== undefined) {
        this.#database.prepare(
          "UPDATE jobs SET authorized_by = :intent WHERE id = :id",
        ).run({ id, intent: this.#mintIntent(id, person, request.task, at) });
      }
      return { id, created: true };
    });
    return "conflict" in result || "refusal" in result
      ? result
      : { job: this.get(result.id)!, created: result.created };
  }

  /** Names the first and current jobs, visiting each conversation link once. */
  conversation(id: string): { root: LocalJob; head: LocalJob } | undefined {
    const target = this.#row(id);
    if (target === undefined) return undefined;
    let root = target;
    while (root.continues !== null) {
      const prior = this.#row(root.continues);
      if (prior === undefined) {
        throw new Error("Cannot find the conversation's predecessor job.");
      }
      root = prior;
    }
    let head = target;
    for (;;) {
      const next = this.#database.prepare(
        "SELECT * FROM jobs WHERE continues = :id",
      ).get({ id: head.id }) as JobRow | undefined;
      if (next === undefined) break;
      head = next;
    }
    return { root: this.#view(root), head: this.#view(head) };
  }

  /** Records that a running job's agent started a browsing run. */
  recordBrowses(id: string): void {
    this.#database.prepare("UPDATE jobs SET browses = 1 WHERE id = :id").run({
      id,
    });
  }

  /**
   * The record of `person`'s browsing scope `scope`, which every job of the
   * scope adds to, and which the jobs that hold it at once share. Each disposes
   * of its own as it ends. What the record says of the scope's open sessions is
   * kept for later jobs until the scope ends ({@link wantChanged}). A later job
   * of a scope that has ended starts with no session, and can address none the
   * scope had.
   */
  openBrowsingScope(
    person: string,
    scope: string,
  ): BrowsingScopeRecord & Disposable {
    const key = JSON.stringify([person, scope]);
    const open = this.#browsingScopes.get(key) ??
      this.#loadBrowsingScope(person, scope);
    this.#browsingScopes.set(key, open);
    open.holders += 1;
    const { record } = open;
    const changed = () => {
      if (this.#browsingScopes.get(key) === open) {
        this.#saveBrowsingScope(person, scope, open);
      }
    };
    return {
      sessions: () => record.sessions(),
      opened: (session) => {
        record.opened(session);
        changed();
      },
      closed: (name) => {
        record.closed(name);
        changed();
      },
      labelOf: (session) => record.labelOf(session),
      join: (session, clauses) => {
        record.join(session, clauses);
        changed();
      },
      [Symbol.dispose]: () => {
        open.holders -= 1;
        if (open.holders === 0 && this.#browsingScopes.get(key) === open) {
          this.#browsingScopes.delete(key);
        }
      },
    };
  }

  /**
   * Records what the command host says of a want, `change`, which stays its
   * latest word until the next. Its standing grant holds only while the want
   * is live, and only for the words `change.grant`, so a job whose `context`
   * names the grant holds it only when the latest word, if there is one,
   * gives it for the job's words ({@link standingGrantEnded}). When
   * the want is no longer live, each of the person's browsing scopes whose
   * latest job runs it has ended, and its record with it: a job that still
   * holds the record adds to it no more. Returns the running jobs whose
   * standing grant has ended, and those whose scope has, which only the lane
   * can tell.
   */
  wantChanged(
    change: LocalJobWantChange,
  ): { grantEnded: string[]; scopeEnded: string[] } {
    const { want, person, live, grant } = change;
    const ended = this.#write(() => {
      this.#database.prepare(
        "INSERT OR REPLACE INTO wants (person, want, live, grant_text) VALUES (:person, :want, :live, :grant)",
      ).run({ person, want, live: live ? 1 : 0, grant });
      const scopes = live ? [] : this.#scopesEndedBy(person, want);
      for (const scope of scopes) {
        this.#database.prepare(
          "DELETE FROM browsing_scopes WHERE person = :person AND scope = :scope",
        ).run({ person, scope });
      }
      const grantEnded: string[] = [];
      const scopeEnded: string[] = [];
      const running = this.#database.prepare(
        "SELECT id, request_json FROM jobs WHERE state = 'running'",
      ).all() as Pick<JobRow, "id" | "request_json">[];
      for (const { id, request_json } of running) {
        const request = JSON.parse(request_json) as LocalJobRequest;
        if (personOf(request.context) !== person) continue;
        const scope = browsingScopeOf(request.context);
        if (scope !== undefined && scopes.includes(scope)) scopeEnded.push(id);
        if (
          standingGrantOf(request.context)?.want === want &&
          this.standingGrantEnded(request)
        ) {
          grantEnded.push(id);
        }
      }
      return { grantEnded, scopeEnded, scopes };
    });
    for (const scope of ended.scopes) {
      this.#browsingScopes.delete(JSON.stringify([person, scope]));
    }
    return { grantEnded: ended.grantEnded, scopeEnded: ended.scopeEnded };
  }

  /** Records the harness artifact root while its job is running. */
  recordRunRoot(id: string, runRoot: string): void {
    this.#database.prepare(
      "UPDATE jobs SET run_root = :runRoot WHERE id = :id AND state = 'running'",
    ).run({ id, runRoot });
  }

  /** The runs whose durable checkpoints recovery must inspect. */
  runningRuns(): { id: string; runRoot?: string }[] {
    const rows = this.#database.prepare(
      "SELECT id, run_root FROM jobs WHERE state = 'running'",
    ).all() as { id: string; run_root: string | null }[];
    return rows.map((row) => ({
      id: row.id,
      ...(row.run_root === null ? {} : { runRoot: row.run_root }),
    }));
  }

  /**
   * Accepts or replays a caller's message in conversation order. Replay is
   * resolved before the head or its state; only a new follow-up checks the
   * host's profile availability.
   */
  acceptMessage(
    target: string,
    request: LocalJobMessageRequest,
    options: {
      validateFollowUp?: (
        profile: string,
        request: LocalJobRequest,
      ) => LocalJobMessageRefusal | undefined;
    } = {},
  ):
    | { message: LocalJobMessage; job: LocalJob; created: boolean }
    | LocalJobMessageRefusal {
    const attachments = JSON.stringify({
      quotedContext: request.quotedContext,
      imageAttachments: request.imageAttachments,
      inputs: request.inputs,
      foreignSpaces: request.foreignSpaces,
    });
    const hasAttachments = attachments !== "{}";
    const result = this.#write(
      (): { created: boolean } | LocalJobMessageRefusal => {
        const {
          caller,
          idempotencyKey: key,
          message,
          instructions,
          directCommand: commanded,
        } = request;
        const conversation = this.conversation(target);
        const reads = conversation !== undefined &&
          readsConsent(conversation.head.request);
        const directCommand = reads ? commanded : undefined;
        const conflict: LocalJobMessageRefusal = {
          code: "idempotency_conflict",
          error: "The key already names another request.",
        };
        const existing = this.#messageRow(caller, key);
        if (existing !== undefined) {
          return existing.target === target && existing.message === message &&
              existing.instructions === (instructions ?? null) &&
              // A retry must vouch as the first did. A message accepted
              // without reading consent vouched for nothing, so a retry of
              // it passes.
              (existing.reads_consent === 0 ||
                (existing.authorized_by === null
                  ? directCommand === undefined
                  : this.intent(existing.authorized_by)?.person ===
                    directCommand?.person)) &&
              hashStringOf(JSON.parse(existing.attachments_json)) ===
                hashStringOf(JSON.parse(attachments))
            ? { created: false }
            : conflict;
        }
        if (
          this.#database.prepare(
            "SELECT id FROM jobs WHERE caller = :caller AND idempotency_key = :key",
          ).get({ caller, key }) !== undefined
        ) return conflict;
        const targetRow = this.#row(target);
        if (targetRow === undefined) {
          return { code: "not_found", error: "No such job." };
        }
        if (targetRow.caller !== caller) {
          return {
            code: "not_callers",
            error: "The job belongs to another caller.",
          };
        }
        const head = this.#row(this.conversation(target)!.head.id)!;
        const headRequest: LocalJobRequest = JSON.parse(head.request_json);
        const person = personOf(headRequest.context);
        if (
          directCommand !== undefined && person !== undefined &&
          directCommand.person !== person
        ) {
          return {
            code: "another_person",
            error:
              "The direct command names someone other than the job's person.",
          };
        }
        const finished = LOCAL_JOB_TERMINAL_STATES.has(head.state);
        if (
          finished && head.recorded_run === 0
        ) {
          return {
            code: "not_continuable",
            error: "The head has no recorded run to continue.",
          };
        }
        if (!finished && head.cancel_requested_at === null) {
          if (instructions !== undefined || hasAttachments) {
            return {
              code: "follow_up_only",
              error: "Instructions and attachments require a follow-up.",
            };
          }
        }
        if (finished) {
          const busy = this.#busy(caller, headRequest.conversation);
          if (busy !== undefined) return busy;
        }
        if (finished || hasAttachments) {
          const refusal = options.validateFollowUp?.(
            head.profile,
            localJobRunRequestOf(
              this.#followUpRequestOf(headRequest, request),
              request,
            ),
          );
          if (refusal !== undefined) return refusal;
        }
        const at = this.#now().toISOString();
        const authorizedBy = directCommand === undefined
          ? undefined
          : this.#mintIntent(head.id, directCommand.person, message, at);
        this.#database.prepare(`
        INSERT INTO messages (caller, idempotency_key, target, message, instructions, attachments_json,
          authorized_by, reads_consent, accepted_at, holder, delivery, after_cancel)
        VALUES (:caller, :key, :target, :message, :instructions, :attachments, :authorizedBy, :reads, :at,
          :holder, 'pending', :after)
      `).run({
            caller,
            key,
            target,
            message,
            instructions: instructions ?? null,
            attachments,
            authorizedBy: authorizedBy ?? null,
            reads: reads ? 1 : 0,
            at,
            holder: head.id,
            after: head.cancel_requested_at === null ? 0 : 1,
          });
        if (finished) {
          this.#openFollowUp(head, this.#messageRow(caller, key)!, at);
        } else {
          this.#append(
            head.id,
            "message",
            { key, delivery: "pending" },
            at,
          );
        }
        return { created: true };
      },
    );
    if ("code" in result) return result;
    const message = messageOf(
      this.#messageRow(request.caller, request.idempotencyKey)!,
    );
    return { message, job: this.get(message.jobId)!, created: result.created };
  }

  /**
   * Takes the answerable prefix of waiting messages for a running turn. With
   * `admits`, takes it up to the first that `admits` does not let into the run,
   * and gives each message with the intent the runner minted over it.
   */
  takeMessages(id: string, turn: number): string[];
  takeMessages(
    id: string,
    turn: number,
    admits: (message: LocalJobMessage) => boolean,
  ): HarnessTakenMessage[];
  takeMessages(
    id: string,
    turn: number,
    admits?: (message: LocalJobMessage) => boolean,
  ): HarnessTakenMessage[] {
    return this.#write(() => {
      if (this.#row(id)?.state !== "running") return [];
      const taken: HarnessTakenMessage[] = [];
      for (const row of this.#waiting(id)) {
        if (
          row.instructions !== null || row.attachments_json !== "{}" ||
          row.after_cancel !== 0 || admits?.(messageOf(row)) === false
        ) break;
        this.#database.prepare(
          "UPDATE messages SET delivery = 'delivered', turn = :turn WHERE seq = :seq",
        ).run({ turn, seq: row.seq });
        this.#append(id, "message", {
          key: row.idempotency_key,
          delivery: "delivered",
          turn,
        }, this.#now().toISOString());
        taken.push(
          admits === undefined || row.authorized_by === null
            ? row.message
            : { content: row.message, authorizedBy: row.authorized_by },
        );
      }
      return taken;
    });
  }

  /** The intent the runner minted under `id`, or `undefined`. */
  intent(id: string): LocalJobIntent | undefined {
    const row = this.#database.prepare(
      "SELECT * FROM intents WHERE id = :id",
    ).get({ id }) as
      | { id: string; person: string; prompt_digest: string; minted_at: string }
      | undefined;
    return row === undefined ? undefined : {
      id: row.id,
      person: row.person,
      promptDigest: row.prompt_digest,
      mintedAt: row.minted_at,
    };
  }

  /** The job named `id`, or `undefined`. */
  get(id: string): LocalJob | undefined {
    const row = this.#database.prepare("SELECT * FROM jobs WHERE id = :id")
      .get({ id }) as JobRow | undefined;
    return row === undefined ? undefined : this.#view(row);
  }

  /**
   * The newest `limit` jobs, newest first: only `of.caller`'s and only
   * `of.profile`'s where `of` names them. A context filter matches a top-level
   * string field or a string member of its array. `of.conversation` keeps the
   * jobs named into that conversation, which is one conversation only beside
   * `of.caller`, since each caller names its own. `before` names the last job
   * of the preceding page; all filters apply before the limit.
   */
  list(
    limit: number,
    of: {
      caller?: string;
      profile?: string;
      conversation?: string;
      contextKey?: string;
      contextValue?: string;
      before?: string;
    } = {},
  ): LocalJob[] {
    // The conversation is compared directly, so that its index serves the read.
    const named = of.conversation === undefined
      ? {}
      : { conversation: of.conversation };
    return (this.#database.prepare(`
      SELECT * FROM jobs
      WHERE ${
      of.conversation === undefined ? "" : "conversation = :conversation AND"
    } (:caller IS NULL OR caller = :caller)
        AND (:profile IS NULL OR profile = :profile)
        AND (:contextKey IS NULL OR (
          json_type(jobs.request_json, '$.context.' || :contextKey) IN ('text', 'array')
          AND EXISTS (
          SELECT 1 FROM json_each(jobs.request_json, '$.context.' || :contextKey)
          WHERE type = 'text' AND value = :contextValue
        )))
        AND (:before IS NULL OR (created_at, rowid) < (
          SELECT created_at, rowid FROM jobs WHERE id = :before
        ))
      ORDER BY created_at DESC, rowid DESC LIMIT :limit
    `).all({
      limit,
      caller: of.caller ?? null,
      profile: of.profile ?? null,
      contextKey: of.contextKey ?? null,
      contextValue: of.contextValue ?? null,
      before: of.before ?? null,
      ...named,
    }) as JobRow[]).map((row) => this.#view(row));
  }

  /** The events of job `id` after `seq`, in order. */
  events(id: string, after = 0): LocalJobEvent[] {
    return (this.#database.prepare(`
      SELECT seq, at, kind, body_json FROM job_events
      WHERE job_id = :id AND seq > :after ORDER BY seq
    `).all({ id, after }) as EventRow[]).map(eventOf);
  }

  /**
   * Appends a progress event a running job reports and
   * returns it; `undefined` when the job is not running.
   */
  report(
    id: string,
    kind: "step" | "command" | "text" | "usage" | "receipt" | "passage",
    body: Record<string, unknown>,
  ): LocalJobEvent | undefined {
    const appended = this.#write(() => {
      const row = this.#row(id);
      if (row?.state !== "running") return [];
      return [this.#append(id, kind, body, this.#now().toISOString())];
    });
    return appended[0];
  }

  /**
   * Asks for job `id` to stop. A queued job ends `cancelled` at once; a
   * running one is marked, and ends when its run stops. Returns the job, or
   * `undefined` when there is none.
   */
  requestCancel(id: string): LocalJob | undefined {
    const at = this.#now().toISOString();
    this.#write(() => {
      const row = this.#row(id);
      if (row === undefined || LOCAL_JOB_TERMINAL_STATES.has(row.state)) {
        return [];
      }
      if (row.cancel_requested_at !== null) return [];
      if (row.state === "queued") {
        this.#database.prepare(`
          UPDATE jobs SET state = 'cancelled', cancel_requested_at = :at,
            finished_at = :at WHERE id = :id
        `).run({ id, at });
        this.#settleMessages(row, "cancelled", false, at);
        return [this.#append(id, "state", { state: "cancelled" }, at)];
      }
      this.#database.prepare(
        "UPDATE jobs SET cancel_requested_at = :at WHERE id = :id",
      ).run({ id, at });
      return [this.#append(id, "cancel", { requestedAt: at }, at)];
    });
    return this.get(id);
  }

  /**
   * Records that the command host has told the runner of every change to its
   * wants that it owed, so that the jobs {@link recover} held start, or none
   * is held. Returns whether any were held.
   */
  wantsDelivered(): boolean {
    this.#delivered = true;
    const held = this.#awaitingWants.size > 0;
    this.#awaitingWants.clear();
    return held;
  }

  /**
   * Moves a queued job to `running`, interactive first and oldest within
   * each class. `interactiveOnly` holds background jobs in the queue, and
   * {@link recover} holds some until the command host is heard from.
   */
  claimNext(interactiveOnly = false): LocalJob | undefined {
    const at = this.#now().toISOString();
    let claimed: string | undefined;
    this.#write(() => {
      const row = this.#database.prepare(`
        SELECT id FROM jobs WHERE state = 'queued'
          AND (:interactive_only = 0 OR json_extract(request_json, '$.interactive') = 1)
          AND id NOT IN (SELECT value FROM json_each(:waiting))
        ORDER BY COALESCE(json_extract(request_json, '$.interactive'), 0) DESC,
          created_at, rowid LIMIT 1
      `).get({
        interactive_only: interactiveOnly ? 1 : 0,
        waiting: JSON.stringify([...this.#awaitingWants]),
      }) as
        | { id: string }
        | undefined;
      if (row === undefined) return [];
      claimed = row.id;
      this.#database.prepare(`
        UPDATE jobs SET state = 'running', started_at = :at,
          attempt = attempt + 1 WHERE id = :id
      `).run({ id: row.id, at });
      return [this.#append(row.id, "state", { state: "running" }, at)];
    });
    if (claimed === undefined) return undefined;
    return this.get(claimed);
  }

  /**
   * Ends running job `id`. A job asked to stop ends `cancelled` whatever its
   * run reported. Returns the job, or `undefined` when it was not running.
   */
  finish(id: string, ending: LocalJobEnding): LocalJob | undefined {
    const at = this.#now().toISOString();
    const appended = this.#write(() => {
      const row = this.#row(id);
      if (row?.state !== "running") return [];
      const state = row.cancel_requested_at !== null
        ? "cancelled"
        : ending.state;
      const completed = state === "completed";
      const recorded = ending.recordedRun === true;
      this.#database.prepare(`
        UPDATE jobs SET state = :state, result_json = :result,
          error_code = :error_code, report_json = :report, finished_at = :at, recorded_run = :recorded
        WHERE id = :id
      `).run({
        id,
        state,
        recorded: recorded ? 1 : 0,
        result: completed ? JSON.stringify(ending.result ?? null) : null,
        error_code: completed || state === "cancelled"
          ? null
          : ending.errorCode ?? null,
        report: ending.report === undefined
          ? null
          : JSON.stringify(ending.report),
        at,
      });
      this.#settleMessages(row, state, recorded, at);
      return [this.#append(
        id,
        "state",
        {
          state,
          ...(!completed && state !== "cancelled"
            ? {
              ...(ending.errorCode !== undefined
                ? { errorCode: ending.errorCode }
                : {}),
              ...(ending.errorDetail !== undefined
                ? { errorDetail: ending.errorDetail }
                : {}),
            }
            : {}),
        },
        at,
      )];
    });
    if (appended.length === 0) return undefined;
    return this.get(id);
  }

  /**
   * Ends every job found `running` as `interrupted`, with `RUNNER_RESTARTED`,
   * and returns their ids. `continuable` names runs whose artifacts the lane
   * checked; their waiting messages can open follow-ups in this transaction.
   * The runner calls it once, before it claims anything. When the command
   * host that launched the runner declares that it sends what changes of its
   * wants after every start (`hostSendsWants`), a queued job that reads the
   * person's consent, a follow-up this opens among them, waits until the
   * command host says it has told the runner of each change to a want that
   * the runner could not hear while it was down ({@link wantsDelivered}).
   */
  recover(
    continuable: ReadonlySet<string> = new Set(),
    hostSendsWants = false,
  ): string[] {
    const at = this.#now().toISOString();
    const ids: string[] = [];
    this.#write(() => {
      const rows = this.#database.prepare(
        "SELECT * FROM jobs WHERE state = 'running'",
      ).all() as JobRow[];
      const appended = rows.map((row) => {
        const { id } = row;
        ids.push(id);
        this.#database.prepare(`
          UPDATE jobs SET state = 'interrupted', error_code = :code, recorded_run = :recorded,
            report_json = :report, finished_at = :at WHERE id = :id
        `).run({
          id,
          code: RUNNER_RESTARTED,
          at,
          recorded: continuable.has(id) ? 1 : 0,
          report: row.run_root === null ? row.report_json : JSON.stringify({
            ...(row.report_json === null ? {} : JSON.parse(row.report_json)),
            runRef: row.run_root,
          }),
        });
        this.#settleMessages(row, "interrupted", continuable.has(id), at);
        return this.#append(
          id,
          "state",
          { state: "interrupted", errorCode: RUNNER_RESTARTED },
          at,
        );
      });
      const waiting = this.#database.prepare(
        "SELECT id FROM jobs WHERE state = 'queued' AND reads_consent = 1",
      ).all() as Pick<JobRow, "id">[];
      for (const { id } of waiting) {
        if (hostSendsWants && !this.#delivered) this.#awaitingWants.add(id);
      }
      return appended;
    });
    return ids;
  }

  /** Inserts an enqueue or a follow-up with its initial state event. */
  #insert(
    caller: string,
    profile: string,
    key: string,
    request: LocalJobRequest,
    at: string,
    reads: boolean,
    continues?: string,
  ): string {
    const id = this.#newId();
    this.#database.prepare(
      `INSERT INTO jobs (id, caller, profile, idempotency_key,
      request_json, state, created_at, continues, reads_consent, conversation)
      VALUES (:id, :caller, :profile, :key, :request, 'queued', :at, :continues, :reads, :conversation)`,
    )
      .run({
        id,
        caller,
        profile,
        key,
        request: JSON.stringify(request),
        at,
        continues: continues ?? null,
        reads: reads ? 1 : 0,
        conversation: request.conversation ?? null,
      });
    this.#append(id, "state", { state: "queued" }, at);
    return id;
  }

  /**
   * Records an intent over `text`, words `person` typed for `job`, and
   * returns its id.
   */
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
  #mintIntent(job: string, person: string, text: string, at: string): string {
    const id = `intent_${
      encodeHex(crypto.getRandomValues(new Uint8Array(12)))
    }`;
    this.#database.prepare(
      `INSERT INTO intents (id, job, person, prompt_digest, minted_at)
      VALUES (:id, :job, :person, :digest, :at)`,
    ).run({
      id,
      job,
      person,
      digest: encodeHex(sha256(new TextEncoder().encode(text))),
      at,
    });
    return id;
  }

  /** Reads a message by its caller's key inside a transaction. */
  #messageRow(caller: string, key: string): MessageRow | undefined {
    return this.#database.prepare(
      "SELECT * FROM messages WHERE caller = :caller AND idempotency_key = :key",
    ).get({ caller, key }) as MessageRow | undefined;
  }

  /** Reads a holder's waiting messages in acceptance order. */
  #waiting(id: string): MessageRow[] {
    return this.#database.prepare(
      "SELECT * FROM messages WHERE holder = :id AND delivery = 'pending' ORDER BY seq",
    ).all({ id }) as MessageRow[];
  }

  /**
   * Helper for follow-ups: {@link followUpRequestOf}, less what consented where
   * the runner reads consent for `request`, so that an earlier job's command or
   * grant never authorizes a later one, even one opened from a message that a
   * runner which predates sessions accepted.
   */
  #followUpRequestOf(
    request: LocalJobRequest,
    message: Parameters<typeof followUpRequestOf>[1],
  ): LocalJobRequest {
    return followUpRequestOf(
      readsConsent(request) ? withoutConsent(request) : request,
      message,
    );
  }

  /** Opens the sole follow-up and records the message that opened it. */
  #openFollowUp(head: JobRow, message: MessageRow, at: string): string {
    const request: LocalJobRequest = JSON.parse(head.request_json);
    const id = this.#insert(
      head.caller,
      head.profile,
      message.idempotency_key,
      this.#followUpRequestOf(request, messageOf(message)),
      at,
      message.reads_consent === 1,
      head.id,
    );
    // The follow-up job's consent is the intent minted over the words that
    // opened it, never the earlier job's.
    this.#database.prepare(
      "UPDATE jobs SET authorized_by = :intent WHERE id = :id",
    ).run({ id, intent: message.authorized_by });
    this.#database.prepare(
      "UPDATE messages SET holder = :id, opened_job = :id, delivery = 'follow-up', after_cancel = 0 WHERE seq = :seq",
    ).run({ id, seq: message.seq });
    return id;
  }

  /** Gives waiting messages their outcome before the holder's terminal event. */
  #settleMessages(
    row: JobRow,
    state: LocalJobState,
    recorded: boolean,
    at: string,
  ): void {
    let followUp: string | undefined;
    for (const message of this.#waiting(row.id)) {
      const reason = state === "cancelled" && message.after_cancel === 0
        ? "cancelled"
        : !recorded
        ? state === "interrupted" ? "interrupted" : "not_continuable"
        : undefined;
      const key = message.idempotency_key;
      if (reason !== undefined) {
        this.#database.prepare(
          "UPDATE messages SET delivery = 'dropped', reason = :reason WHERE seq = :seq",
        ).run({ reason, seq: message.seq });
        this.#append(
          row.id,
          "message",
          { key, delivery: "dropped", reason },
          at,
        );
      } else if (followUp === undefined) {
        followUp = this.#openFollowUp(row, message, at);
        this.#append(row.id, "message", {
          key,
          delivery: "follow-up",
          jobId: followUp,
        }, at);
      } else {
        this.#database.prepare(
          "UPDATE messages SET holder = :id, after_cancel = 0 WHERE seq = :seq",
        ).run({ id: followUp, seq: message.seq });
        this.#append(row.id, "message", {
          key,
          delivery: "moved",
          jobId: followUp,
        }, at);
        this.#append(followUp, "message", { key, delivery: "pending" }, at);
      }
    }
  }

  /** Helper for `openBrowsingScope`, which reads what is kept of a scope. */
  #loadBrowsingScope(person: string, scope: string): OpenBrowsingScope {
    const row = this.#database.prepare(
      "SELECT record_json FROM browsing_scopes WHERE person = :person AND scope = :scope",
    ).get({ person, scope }) as { record_json: string } | undefined;
    const record = new MemoryScopeRecord();
    if (row !== undefined) {
      const kept = JSON.parse(row.record_json) as KeptBrowsingScope;
      record.join(undefined, kept.label);
      for (const { label, ...session } of kept.sessions) {
        record.opened(session);
        record.join(session.name, label);
      }
    }
    return { record, holders: 0, kept: row?.record_json };
  }

  /** Helper for `openBrowsingScope`, which keeps a scope that has changed. */
  #saveBrowsingScope(
    person: string,
    scope: string,
    open: OpenBrowsingScope,
  ): void {
    const { record } = open;
    const now: KeptBrowsingScope = {
      label: record.labelOf(undefined),
      sessions: record.sessions().map((session) => ({
        ...session,
        label: record.labelOf(session.name),
      })),
    };
    const json = JSON.stringify(now);
    if (json === open.kept) {
      return;
    }
    this.#write(() => {
      // `sessions` and `used` are what a runner that bounded how many records
      // it kept reads, should one open the store.
      this.#database.prepare(
        "INSERT OR REPLACE INTO browsing_scopes (person, scope, record_json, sessions, used) VALUES (:person, :scope, :json, :sessions, (SELECT coalesce(max(used), 0) + 1 FROM browsing_scopes))",
      ).run({ person, scope, json, sessions: now.sessions.length });
    });
    open.kept = json;
  }

  /**
   * Whether the command host's latest word on the want whose standing grant
   * `request` names does not give it for the grant's words, so that a job of
   * `request` holds no grant.
   */
  standingGrantEnded(request: LocalJobRequest): boolean {
    const grant = standingGrantOf(request.context);
    const person = personOf(request.context);
    if (grant === undefined || person === undefined) return false;
    const latest = this.#database.prepare(
      "SELECT live, grant_text FROM wants WHERE person = :person AND want = :want",
    ).get({ person, want: grant.want }) as
      | { live: number; grant_text: string | null }
      | undefined;
    return latest !== undefined &&
      (latest.live === 0 || latest.grant_text !== grant.text);
  }

  /**
   * Whether `person`'s browsing scope `scope` has ended: the want of its
   * latest job is no longer live, as the command host last said.
   */
  browsingScopeEnded(person: string, scope: string): boolean {
    const want = this.#latestWantOf(person, scope);
    return want !== undefined &&
      this.#database.prepare(
          "SELECT 1 FROM wants WHERE person = :person AND want = :want AND live = 0",
        ).get({ person, want }) !== undefined;
  }

  /**
   * Helper for `wantChanged`, which names `person`'s browsing scopes whose
   * latest job runs `want`.
   */
  #scopesEndedBy(person: string, want: string): string[] {
    const rows = this.#database.prepare(
      "SELECT request_json FROM jobs WHERE json_extract(request_json, '$.context.wants[0]') = :want",
    ).all({ want }) as Pick<JobRow, "request_json">[];
    const scopes = new Set<string>();
    for (const { request_json } of rows) {
      const { context } = JSON.parse(request_json) as LocalJobRequest;
      const scope = browsingScopeOf(context);
      if (
        personOf(context) === person && wantOf(context) === want &&
        scope !== undefined
      ) {
        scopes.add(scope);
      }
    }
    return [...scopes].filter((scope) =>
      this.#latestWantOf(person, scope) === want
    );
  }

  /**
   * Helper for `#scopesEndedBy`, which names the want of the latest job of
   * `person`'s browsing scope `scope`, as {@link browsingScopeOf} decides a
   * job's scope.
   */
  #latestWantOf(person: string, scope: string): string | undefined {
    // The query narrows the jobs to those that may be of the scope, and
    // `browsingScopeOf` decides.
    const candidates = this.#database.prepare(`
      SELECT request_json FROM jobs
      WHERE coalesce(json_extract(request_json, '$.context.${BROWSING_SCOPE_KEY}'),
        json_extract(request_json, '$.context.wants[0]')) = :scope
      ORDER BY created_at DESC, rowid DESC
    `).all({ scope }) as Pick<JobRow, "request_json">[];
    for (const { request_json } of candidates) {
      const { context } = JSON.parse(request_json) as LocalJobRequest;
      if (personOf(context) === person && browsingScopeOf(context) === scope) {
        return wantOf(context);
      }
    }
    return undefined;
  }

  /** Helper for writes, which runs `body` in one immediate transaction. */
  #write<T>(body: () => T): T {
    this.#appended = [];
    let result: T;
    try {
      result = this.#database.transaction(body).immediate();
      for (const event of this.#appended) this.#notifications.push(event);
    } finally {
      this.#appended = [];
    }
    if (!this.#notifying) {
      this.#notifying = true;
      try {
        while (this.#notifications.length) {
          const [id, event] = this.#notifications.shift()!;
          this.#notify(id, [event]);
        }
      } finally {
        this.#notifying = false;
      }
    }
    return result;
  }

  /**
   * Helper for writes, which refuses a job about to be added to `caller`'s
   * `conversation` while one of that conversation's jobs is queued or running.
   */
  #busy(
    caller: string,
    conversation: string | undefined,
  ): { code: "conversation_busy"; error: string } | undefined {
    if (conversation === undefined) return undefined;
    const live = this.#database.prepare(`
      SELECT id FROM jobs
      WHERE conversation = :conversation AND caller = :caller
        AND state IN ('queued', 'running')
    `).get({ caller, conversation }) as { id: string } | undefined;
    return live === undefined ? undefined : {
      code: "conversation_busy",
      error:
        `Job \`${live.id}\` of conversation \`${conversation}\` has not ended.`,
    };
  }

  /** Helper for writes, which reads one row inside the open transaction. */
  #row(id: string): JobRow | undefined {
    return this.#database.prepare("SELECT * FROM jobs WHERE id = :id")
      .get({ id }) as JobRow | undefined;
  }

  /** Helper for writes, which appends the job's next event and returns it. */
  #append(
    id: string,
    kind: string,
    body: Record<string, unknown>,
    at: string,
  ): LocalJobEvent {
    const { seq } = this.#database.prepare(`
      SELECT COALESCE(MAX(seq), 0) + 1 AS seq FROM job_events
      WHERE job_id = :id
    `).get({ id }) as { seq: number };
    this.#database.prepare(`
      INSERT INTO job_events (job_id, seq, at, kind, body_json)
      VALUES (:id, :seq, :at, :kind, :body)
    `).run({ id, seq, at, kind, body: JSON.stringify(body) });
    const event = { seq, at, kind, body };
    this.#appended.push([id, event]);
    return event;
  }

  /** Helper for writes, which tells subscribers of committed events. */
  #notify(id: string, events: readonly LocalJobEvent[]): void {
    for (const event of events) {
      for (const listener of this.#listeners) listener(id, event);
    }
  }

  /** Helper for reads, which builds a job's view from its row and events. */
  #view(row: JobRow): LocalJob {
    const events = this.events(row.id);
    const continuedBy = this.#database.prepare(
      "SELECT id FROM jobs WHERE continues = :id",
    ).get({ id: row.id }) as { id: string } | undefined;
    const openedBy = this.#database.prepare(
      "SELECT * FROM messages WHERE opened_job = :id",
    ).get({ id: row.id }) as MessageRow | undefined;
    const messages = this.#database.prepare(`
      SELECT m.* FROM job_events e JOIN messages m
        ON m.caller = :caller
        AND m.idempotency_key = json_extract(e.body_json, '$.key')
      WHERE e.job_id = :id AND e.kind = 'message'
        AND json_extract(e.body_json, '$.delivery') = 'pending'
      ORDER BY m.seq
    `).all({ caller: row.caller, id: row.id }) as MessageRow[];
    const request = JSON.parse(row.request_json) as LocalJobRequest;
    const steps = events.filter((event) => event.kind === "step");
    const receipts = events.filter((event) => event.kind === "receipt").map((
      event,
    ) => event.body);
    const passages = events.filter((event) => event.kind === "passage").map((
      event,
    ) => event.body);
    const errorDetail = events.findLast((event) => event.kind === "state")
      ?.body.errorDetail;
    return {
      id: row.id,
      caller: row.caller,
      profile: row.profile,
      idempotencyKey: row.idempotency_key,
      request,
      state: row.state,
      ...(row.authorized_by !== null
        ? { authorizedBy: row.authorized_by }
        : {}),
      ...(row.reads_consent === 1 ? { readsConsent: true as const } : {}),
      ...(row.browses === 1 ? { browses: true as const } : {}),
      ...(row.continues !== null ? { continues: row.continues } : {}),
      ...(continuedBy !== undefined ? { continuedBy: continuedBy.id } : {}),
      ...(openedBy !== undefined ? { openedBy: messageOf(openedBy) } : {}),
      messages: messages.map(messageOf),
      seq: events.at(-1)?.seq ?? 0,
      ...(steps.length > 0 ? { step: steps.at(-1)!.body } : {}),
      commands: events.filter((event) => event.kind === "command").map((
        event,
      ) => event.body),
      ...(receipts.length > 0 ? { receipts } : {}),
      ...(passages.length > 0 ? { passages } : {}),
      ...(row.result_json !== null
        ? { result: JSON.parse(row.result_json) }
        : {}),
      ...(row.error_code !== null ? { errorCode: row.error_code } : {}),
      ...(typeof errorDetail === "string" ? { errorDetail } : {}),
      ...(row.report_json !== null
        ? { report: JSON.parse(row.report_json) }
        : {}),
      ...(row.cancel_requested_at !== null
        ? { cancelRequestedAt: row.cancel_requested_at }
        : {}),
      createdAt: row.created_at,
      ...(row.started_at !== null ? { startedAt: row.started_at } : {}),
      ...(row.finished_at !== null ? { finishedAt: row.finished_at } : {}),
    };
  }

  //
  // Static members
  //

  /**
   * Opens the store at `path`, creating it when absent; `":memory:"` opens
   * one that lives as long as the process.
   */
  static open(
    path: string,
    options: {
      now?: () => Date;
      newId?: () => string;
    } = {},
  ): LocalJobStore {
    const database = new Database(path, { create: true });
    try {
      database.exec(PRAGMAS);
      database.exec(INIT);
      for (
        const [table, additions] of [
          ["jobs", [
            ["continues", "TEXT REFERENCES jobs (id)"],
            [
              "recorded_run",
              "INTEGER NOT NULL DEFAULT 0",
            ],
            ["run_root", "TEXT"],
            ["authorized_by", "TEXT"],
            ["browses", "INTEGER NOT NULL DEFAULT 0"],
            ["reads_consent", "INTEGER NOT NULL DEFAULT 0"],
            ["conversation", "TEXT"],
          ]],
          ["messages", [
            ["attachments_json", "TEXT NOT NULL DEFAULT '{}'"],
            ["authorized_by", "TEXT"],
            ["reads_consent", "INTEGER NOT NULL DEFAULT 0"],
          ]],
        ] as const
      ) {
        const columns = database.prepare(`PRAGMA table_info(${table})`)
          .all() as { name: string }[];
        for (const [name, declaration] of additions) {
          if (!columns.some((column) => column.name === name)) {
            database.exec(
              `ALTER TABLE ${table} ADD COLUMN ${name} ${declaration}`,
            );
          }
        }
      }
      database.exec(
        "CREATE UNIQUE INDEX IF NOT EXISTS jobs_continues ON jobs (continues)",
      );
      database.exec(
        "CREATE INDEX IF NOT EXISTS jobs_conversation ON jobs (conversation, caller, created_at)",
      );
    } catch (error) {
      database.close();
      throw error;
    }
    return new LocalJobStore(database, options);
  }
}

/** Helper for reads, which decodes one event row. */
const eventOf = (row: EventRow): LocalJobEvent => ({
  seq: row.seq,
  at: row.at,
  kind: row.kind,
  body: JSON.parse(row.body_json),
});

/** Decodes the current public record of a message. */
const messageOf = (row: MessageRow): LocalJobMessage => ({
  key: row.idempotency_key,
  target: row.target,
  message: row.message,
  ...(row.instructions !== null ? { instructions: row.instructions } : {}),
  ...(row.authorized_by !== null ? { authorizedBy: row.authorized_by } : {}),
  ...JSON.parse(row.attachments_json),
  acceptedAt: row.accepted_at,
  delivery: row.delivery,
  jobId: row.holder,
  ...(row.turn !== null ? { turn: row.turn } : {}),
  ...(row.reason !== null ? { reason: row.reason } : {}),
});

/**
 * Adds the opening message's inputs and routes to the conversation's retained
 * request.
 */
const followUpRequestOf = (
  request: LocalJobRequest,
  message: Pick<
    LocalJobMessageRequest,
    "message" | "instructions" | keyof LocalJobAttachments
  >,
): LocalJobRequest => ({
  ...request,
  task: message.message,
  ...(request.quotedContext !== undefined || message.quotedContext !== undefined
    ? { quotedContext: message.quotedContext ?? {} }
    : {}),
  ...(message.instructions === undefined
    ? {}
    : { instructions: message.instructions }),
  ...(message.imageAttachments === undefined
    ? {}
    : { imageAttachments: message.imageAttachments }),
  ...(message.inputs === undefined
    ? {}
    : { inputs: { ...request.inputs, ...message.inputs } }),
  ...(message.foreignSpaces === undefined ? {} : {
    foreignSpaces: { ...request.foreignSpaces, ...message.foreignSpaces },
  }),
});

/**
 * `request` without its task's direct command and the standing grant of the
 * want it ran, which authorize nothing a later message says; the message's own
 * intent, which the follow-up job holds, does. The job is still for the same
 * person.
 */
const withoutConsent = (request: LocalJobRequest): LocalJobRequest => {
  const { context } = request;
  if (!isObjectNotArray(context)) return request;
  const {
    directCommand: _directCommand,
    standingGrants: _standingGrants,
    ...rest
  } = context;
  const person = personOf(context);
  return {
    ...request,
    context: { ...rest, ...(person !== undefined ? { person } : {}) },
  };
};

/** Selects this run's attachments, retaining the request's other bounds. */
export const localJobRunRequestOf = (
  request: LocalJobRequest,
  attachments: LocalJobAttachments | undefined,
): LocalJobRequest => ({
  ...request,
  imageAttachments: attachments?.imageAttachments,
  inputs: attachments?.inputs,
  foreignSpaces: attachments?.foreignSpaces,
});
