/**
 * The local job API: HTTP on a private Unix socket, the one door local
 * callers hand the runner work through. Reaching the socket is the
 * authority — it is created mode 0600 beside a token file of the same mode,
 * and every request carries that token as a bearer — so a caller that can
 * name a profile is one the host let in. The routes:
 *
 * - `GET /health` — the lane is serving.
 * - `POST /jobs` — enqueue `{caller, profile, idempotencyKey, task,
 *   instructions?, context?, quotedContext?, resultSchema?, tools?, maxModelTurns?,
 *   maxInputBytes?, maxOutputTokens?, imageAttachments?, depth?, tags?,
 *   domains?, reasoningEffort?, browserHost?, inputs?, foreignSpaces?,
 *   interactive?, hostMounts?, promptConfidentiality?}`,
 *   where `inputs` maps a name to a piece address and `foreignSpaces` a
 *   space DID an input names to the origin serving it;
 *   answers `201` with the new job, or `200` with the one the key already
 *   names for the same request.
 *   `promptConfidentiality` is a list of CFC confidentiality clauses, the
 *   label of what the caller put in the prompt; the runner hands it to the
 *   harness in a run manifest. A job that declares none runs with no prompt
 *   label, and a write its catalog gives a `sink` is refused unless its task
 *   is a direct command. `[]` declares the prompt holds nothing confidential.
 *   The runner cannot check the claim; only a caller holding the socket's
 *   token makes it, and nothing a job's run does changes it.
 *   `interactive` is a boolean: these jobs are ordered first and may use
 *   the slot held for them when the lane has at least two slots.
 *   `quotedContext` is a JSON object the model receives in a user message
 *   before the task. Harness guidance may follow the snapshot. When present,
 *   `context` is job metadata. Otherwise the model receives `context`, less
 *   the command host's ids, in its instructions. The main agent of a browsing
 *   run that a job starts receives neither field.
 *   A follow-up replaces that snapshot, clearing it if the field is omitted.
 *   `context.browsingScope`, when present, names the conversation whose
 *   browsing scope the job's sessions belong to, a nonempty string of at
 *   most 200 characters; no model is shown it.
 *   `hostMounts` selects profile mounts by `{name, mode?}`; `mode` is
 *   `readonly` or `writable` and may only lower the profile's access.
 *   Omission retains every profile mount; `[]` grants none. A profile's
 *   outbox is selected by the name `outbox`, and only as writable. Mount selection
 *   participates in idempotency and is inherited by follow-ups. An ungranted
 *   name or writable access to a readonly grant is `400 beyond_profile`.
 * - `GET /jobs?limit=n` — the newest matching jobs, with optional `caller`
 *   and `profile` filters. `contextKey` and `contextValue` together match a
 *   top-level context string or a string member of its array, as given or
 *   with each payment card number described as the store writes it, so a value
 *   shaped like a card number also matches the jobs that hold another ending
 *   in the same four digits: the store holds a `context` described, since
 *   one given without `quotedContext` is shown to models. Values
 *   may be empty and have at most 4,096 UTF-16 code units; names and cursor ids
 *   are nonempty and have at most 200. `nextCursor` is the id of the last
 *   returned job when more match, otherwise null; pass it as
 *   `before` with the same filters to continue. New jobs do not shift pages.
 *   These are read filters on the private socket, not authority grants.
 * - `GET /jobs/<id>` — one job.
 * - `POST /jobs/<id>/messages` — accept `{caller, idempotencyKey, message,
 *   instructions?, quotedContext?, imageAttachments?, inputs?, foreignSpaces?, context?,
 *   promptConfidentiality?}` on the conversation's head, where `context.directCommand.person` says that
 *   `message` is exactly what that person typed, so a runner whose jobs may browse
 *   in sessions mints an intent over it; returns `{message, job}`,
 *   `201` on acceptance or `200` on replay.
 *   A message's `promptConfidentiality` must be the one the conversation's
 *   first job declared, and absent when it declared none:
 *   `409 prompt_label_mismatch` otherwise.
 * - `POST /jobs/<id>/cancel` — ask a job to stop.
 * - `POST /wants/<id>/changed` — exactly `{person, live, grant}`, which the
 *   command host sends whenever a want that has had a job changes status or
 *   confirmed stance: `person` a DID, `live` a boolean, and `grant` the words
 *   the want's standing grant covers now, or `null` when it gives none. It is
 *   the want's whole state, so sending it again changes nothing. The grant
 *   holds only while the want is live, and only for those words. Once it does
 *   not, a running job whose `context.standingGrants` names the want loses its
 *   grant for good: a request to the person made under it is withdrawn, an
 *   action judged under it is not sent, and no later check accepts it. A
 *   queued job starts with the grant unless the latest call for the want
 *   does not give it for the job's words. When `live` is false, each of the person's browsing scopes
 *   whose latest job runs the want has ended, with the runner's record of its
 *   sessions, and a running job in one of them lists and reaches none of its
 *   locked-down sessions. Answers `200 {ok: true}`.
 * - `GET /jobs/<id>/events?after=<seq>` — the job's events after `seq` as
 *   server-sent events, then each new one as it is appended, ending after
 *   the job's terminal state. `Last-Event-ID` resumes the same way.
 * - `GET /jobs/<id>/browser/stream` — for a job that declared a browser
 *   host, its operations as server-sent events (`request`, `withdraw`,
 *   `close`); a later attach replaces an earlier one and is sent what is
 *   still owed first (`./browser-host.ts`).
 * - `POST /jobs/<id>/browser/result` — `{id, result}`, the host's answer to
 *   one operation.
 * - `POST /jobs/<id>/browser/detach` — the host ended the job's browser on
 *   its own: every operation, outstanding or later, ends `session-ended`. It
 *   succeeds for a job with no browser host, or one already detached, and
 *   changes nothing there.
 *
 * The API hands out jobs, messages and events as the store holds them, so no
 * answer holds a payment card number: the store describes each, by words that
 * show only its last four digits, in every string and field name it writes
 * but those that hold ids, tokens, digests, codes and labels (`./store.ts`).
 * Only the
 * browser host's stream carries a number the person wrote, into the field it
 * is entered in.
 *
 * A schema-less job answers with its final assistant text. The durable event
 * stream includes whole root assistant `text {turn, text, label?}` messages
 * and cumulative `usage {usage, coverage}` after each model call. A `text`,
 * `step` or `command` event carries `label`, the label of the model context
 * it was written in, when the run tracks one.
 *
 * When the command host that launched the runner declares, with
 * `--host-sends-wants`, that it sends these calls after every start, the jobs
 * a starting runner finds queued that read the person's consent wait until it
 * has sent what it owed:
 *
 * - `POST /wants/delivered` — `{}`, which the command host sends when it has
 *   sent every `POST /wants/<id>/changed` it owed, as it does each time it
 *   sees a runner start. Those jobs start then; at any other time it changes
 *   nothing. Answers `200 {ok: true}`.
 *
 * A refusal is `{ok: false, code, error}` with a 4xx status.
 */

import {
  HARNESS_RUN_DEPTHS,
  parseHarnessRunDepth,
} from "@commonfabric/cf-harness/contracts/run-depth";
import {
  HARNESS_TASK_DOMAINS,
  HARNESS_TASK_TAGS,
} from "@commonfabric/cf-harness/task-classification";
import type { HarnessInlineImageAttachment } from "@commonfabric/cf-harness/contracts/image";
import { decodeHarnessInlineImage } from "@commonfabric/cf-harness/image-attachments";
import { normalizeLoomRunManifest } from "@commonfabric/cf-harness/contracts/run-manifest";
import type { CfcConfClause } from "@commonfabric/runner/cfc";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import type { LocalJobBrowserHost } from "./browser-host.ts";
import {
  narrowLocalJobProfile,
  REASONING_EFFORTS,
  reasoningEffortOf,
} from "./profiles.ts";
import type {
  LocalJobHostMountSelection,
  LocalJobProfiles,
} from "./profiles.ts";
import {
  BROWSING_SCOPE_KEY,
  directCommandPersonOf,
  LOCAL_JOB_TERMINAL_STATES,
  type LocalJobAttachments,
  type LocalJobEvent,
  type LocalJobMessageRequest,
  type LocalJobRequest,
  type LocalJobStore,
  type LocalJobWantChange,
  readsConsent,
} from "./store.ts";

/** Longest idempotency key, caller or profile name a request may carry. */
const MAX_NAME_LENGTH = 200;

/** Largest context value accepted by a listing query, in UTF-16 code units. */
const MAX_CONTEXT_VALUE_LENGTH = 4096;

/** Largest JSON enqueue or message body accepted by the private socket. */
const MAX_ENQUEUE_BYTES = 1024 * 1024;

/** How often an open event stream says it is alive when nothing happens. */
export const LOCAL_JOB_HEARTBEAT_MS = 15_000;

/**
 * The largest browser result body a host may post: a screenshot rides in it
 * as base64. The console's own cap.
 */
export const LOCAL_BROWSER_RESULT_MAX_BYTES = 32 * 1024 * 1024;

import type { RunnerHealth } from "./readiness.ts";

/** What the API answers requests with. */
export interface LocalJobApiOptions {
  store: LocalJobStore;
  profiles: LocalJobProfiles;

  /** The bearer token every request must carry. */
  token: string;

  /** Starts queued jobs; called after an enqueue. */
  kick: () => void;

  /** Asks a job to stop. */
  cancel: (id: string) => unknown;

  /** Takes what the command host says of a want. */
  wantChanged: (change: LocalJobWantChange) => void;

  /**
   * The browser host of a job that declared one. Without one, the stream and
   * result routes answer 409, and a detach succeeds and changes nothing.
   */
  browserHost?: (id: string) => LocalJobBrowserHost | undefined;

  /** Whether the runner's Fabric lane is running, for `/health`. */
  fabricLane?: () => boolean;

  /** Readiness and configuration of the serving runner. */
  health?: () => RunnerHealth;

  /** The keep-alive interval of an event stream. */
  heartbeatMs?: number;

  /** Aborted when the service stops; every open event stream then ends. */
  stopping?: AbortSignal;
}

/** Helper for answers, which writes a JSON body with `status`. */
const json = (status: number, body: unknown): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

/** Helper for answers, which writes a refusal. */
const refuse = (status: number, code: string, error: string): Response =>
  json(status, { ok: false, code, error });

/**
 * Whether `field` is a name a request may carry: a nonempty string of at most
 * {@link MAX_NAME_LENGTH} characters.
 */
const isName = (field: unknown): field is string =>
  typeof field === "string" && field.length > 0 &&
  field.length <= MAX_NAME_LENGTH;

/** Reads only inline image bytes; a caller can never name a host file. */
const imagesOf = (
  value: unknown,
): HarnessInlineImageAttachment[] | undefined => {
  if (value === undefined) return undefined;
  if (!Array.isArray(value) || value.length > 8) {
    throw new Error(
      "`imageAttachments` must contain at most eight inline images.",
    );
  }
  return value.map((image: unknown) => {
    if (
      !isObjectNotArray(image) ||
      !("base64" in image) || typeof image.base64 !== "string" ||
      !("mediaType" in image) ||
      (image.mediaType !== "image/png" && image.mediaType !== "image/jpeg" &&
        image.mediaType !== "image/gif" && image.mediaType !== "image/webp") ||
      Object.keys(image).some((key) => key !== "base64" && key !== "mediaType")
    ) {
      throw new Error("Each image must contain only `mediaType` and `base64`.");
    }
    const result: HarnessInlineImageAttachment = {
      base64: image.base64,
      mediaType: image.mediaType,
    };
    decodeHarnessInlineImage(result);
    return result;
  });
};

/**
 * `value` as a list of `vocabulary` words, each once, or undefined when it is
 * not a list of them.
 */
const listOf = <T extends string>(
  value: unknown,
  vocabulary: readonly T[],
): T[] | undefined => {
  if (!Array.isArray(value)) return undefined;
  const words = value.map((item) => vocabulary.find((word) => word === item));
  return words.every((word) => word !== undefined)
    ? [...new Set(words.filter((word) => word !== undefined))]
    : undefined;
};

/**
 * Reads a declared prompt label with the harness's own parser, so what the
 * runner accepts is what the harness will. `undefined` when none is given.
 */
const promptLabelOf = (
  value: unknown,
): { label?: CfcConfClause[] } | { error: string } => {
  if (value === undefined) return {};
  try {
    const label = normalizeLoomRunManifest({
      source: "agent-runner",
      cfc: { promptConfidentiality: value },
    }).cfc?.promptConfidentiality;
    return { label: label === undefined ? undefined : [...label] };
  } catch (error) {
    return {
      error:
        "`promptConfidentiality` must be a list of CFC confidentiality clauses: " +
        describeFailure(error),
    };
  }
};

/** Reads attachments with the same bounds and shapes on both routes. */
const attachmentsOf = (
  { quotedContext, imageAttachments, inputs, foreignSpaces }: Record<
    string,
    unknown
  >,
): LocalJobAttachments | { error: string } => {
  if (quotedContext !== undefined && !isObjectNotArray(quotedContext)) {
    return { error: "`quotedContext` must be a JSON object." };
  }
  let images: HarnessInlineImageAttachment[] | undefined;
  try {
    images = imagesOf(imageAttachments);
  } catch (error) {
    return { error: describeFailure(error) };
  }
  if (
    inputs !== undefined &&
    (!isObjectNotArray(inputs) ||
      !Object.values(inputs).every((address) =>
        typeof address === "string" && address.length > 0
      ))
  ) {
    return { error: "`inputs` must map names to piece addresses." };
  }
  if (
    foreignSpaces !== undefined &&
    (!isObjectNotArray(foreignSpaces) ||
      !Object.values(foreignSpaces).every((host) =>
        typeof host === "string" && host.length > 0
      ))
  ) {
    return { error: "`foreignSpaces` must map space DIDs to host origins." };
  }
  return {
    ...(quotedContext !== undefined ? { quotedContext } : {}),
    ...(images !== undefined ? { imageAttachments: images } : {}),
    ...(inputs !== undefined
      ? { inputs: inputs as Record<string, string> }
      : {}),
    ...(foreignSpaces !== undefined
      ? { foreignSpaces: foreignSpaces as Record<string, string> }
      : {}),
  };
};

/** Helper for enqueue, which reads a request body or names what is wrong. */
const enqueueRequestOf = (
  value: unknown,
):
  | {
    caller: string;
    profile: string;
    idempotencyKey: string;
    request: LocalJobRequest;
  }
  | { error: string } => {
  if (!isObjectNotArray(value)) return { error: "The body must be an object." };
  const {
    caller,
    profile,
    idempotencyKey,
    task,
    instructions,
    context,
    resultSchema,
    tools,
    maxModelTurns,
    maxInputBytes,
    maxOutputTokens,
    depth,
    tags,
    domains,
    reasoningEffort,
    browserHost,
    interactive,
    hostMounts,
    promptConfidentiality,
  } = value as Record<string, unknown>;
  if (!isName(caller) || !isName(profile) || !isName(idempotencyKey)) {
    return {
      error:
        "`caller`, `profile` and `idempotencyKey` must be nonempty strings.",
    };
  }
  if (typeof task !== "string" || task.length === 0) {
    return { error: "`task` must be a nonempty string." };
  }
  if (interactive !== undefined && typeof interactive !== "boolean") {
    return { error: "`interactive` must be a boolean." };
  }
  if (instructions !== undefined && typeof instructions !== "string") {
    return { error: "`instructions` must be a string." };
  }
  // For a job whose consent it reads, the runner mints the job's intent
  // itself, from the command host's word that the task is exactly the
  // person's, so a context that names an intent, a word of the wrong shape, or
  // a word for someone other than the job's person is refused rather than
  // ignored.
  if (
    readsConsent({ browserHost, context }) && isObjectNotArray(context) &&
    ("authorizedBy" in context ||
      ("directCommand" in context &&
        (directCommandPersonOf(context) === undefined ||
          ("person" in context &&
            context.person !== directCommandPersonOf(context)))))
  ) {
    return {
      error:
        "`context.directCommand` must be `{ person }`, a DID naming the job's `person`, and `context` may not name an intent.",
    };
  }
  // The browsing scope is the command host's name for the conversation, which
  // keys the record of its sessions; a malformed one is refused, not ignored.
  if (
    isObjectNotArray(context) && BROWSING_SCOPE_KEY in context &&
    !isName(context[BROWSING_SCOPE_KEY])
  ) {
    return {
      error:
        "`context.browsingScope` must be a nonempty string of at most 200 characters.",
    };
  }
  if (
    resultSchema !== undefined && !isObjectNotArray(resultSchema) &&
    typeof resultSchema !== "boolean"
  ) {
    return { error: "`resultSchema` must be a JSON schema." };
  }
  if (
    tools !== undefined &&
    (!Array.isArray(tools) || !tools.every((tool) => typeof tool === "string"))
  ) {
    return { error: "`tools` must be a list of tool names." };
  }
  if (
    maxModelTurns !== undefined &&
    (typeof maxModelTurns !== "number" || !Number.isInteger(maxModelTurns) ||
      maxModelTurns < 1)
  ) {
    return { error: "`maxModelTurns` must be a whole number of 1 or more." };
  }
  for (
    const [name, limit] of [["maxInputBytes", maxInputBytes], [
      "maxOutputTokens",
      maxOutputTokens,
    ]]
  ) {
    const minimum = name === "maxOutputTokens" ? 16 : 1;
    if (
      limit !== undefined &&
      (typeof limit !== "number" || !Number.isSafeInteger(limit) ||
        limit < minimum)
    ) {
      return {
        error: `\`${name}\` must be a safe whole number of ${minimum} or more.`,
      };
    }
  }
  const runDepth = parseHarnessRunDepth(depth);
  if (depth !== undefined && runDepth === undefined) {
    return {
      error: `\`depth\` must be one of ${HARNESS_RUN_DEPTHS.join(", ")}.`,
    };
  }
  const taskTags = listOf(tags, HARNESS_TASK_TAGS);
  if (tags !== undefined && (taskTags === undefined || taskTags.length === 0)) {
    return {
      error: `\`tags\` must be a nonempty list of ${
        HARNESS_TASK_TAGS.join(", ")
      }.`,
    };
  }
  const taskDomains = listOf(domains, HARNESS_TASK_DOMAINS);
  if (domains !== undefined && taskDomains === undefined) {
    return {
      error: `\`domains\` must be a list of ${
        HARNESS_TASK_DOMAINS.join(", ")
      }.`,
    };
  }
  const effort = reasoningEffortOf(reasoningEffort);
  if (reasoningEffort !== undefined && effort === undefined) {
    return {
      error: `\`reasoningEffort\` must be one of ${
        REASONING_EFFORTS.join(", ")
      }.`,
    };
  }
  if (browserHost !== undefined && !isObjectNotArray(browserHost)) {
    return { error: "`browserHost` must be an object." };
  }
  let mounts: LocalJobHostMountSelection[] | undefined;
  if (hostMounts !== undefined) {
    if (!Array.isArray(hostMounts)) {
      return { error: "`hostMounts` must be a list of {name, mode?}." };
    }
    mounts = [];
    const names = new Set<string>();
    for (const mount of hostMounts) {
      if (
        !isObjectNotArray(mount) || typeof mount.name !== "string" ||
        mount.name.length === 0 || names.has(mount.name) ||
        (mount.mode !== undefined && mount.mode !== "readonly" &&
          mount.mode !== "writable") ||
        Object.keys(mount).some((key) => key !== "name" && key !== "mode")
      ) {
        return {
          error:
            "`hostMounts` entries must have unique names and an optional readonly or writable mode.",
        };
      }
      names.add(mount.name);
      mounts.push({
        name: mount.name,
        ...(mount.mode !== undefined ? { mode: mount.mode } : {}),
      });
    }
  }
  const attachments = attachmentsOf(value);
  if ("error" in attachments) return attachments;
  const prompt = promptLabelOf(promptConfidentiality);
  if ("error" in prompt) return prompt;
  return {
    caller: caller as string,
    profile: profile as string,
    idempotencyKey: idempotencyKey as string,
    request: {
      task,
      ...(prompt.label !== undefined
        ? { promptConfidentiality: prompt.label }
        : {}),
      ...(interactive !== undefined ? { interactive } : {}),
      ...(mounts !== undefined ? { hostMounts: mounts } : {}),
      ...attachments,
      ...(instructions !== undefined ? { instructions } : {}),
      ...(context !== undefined ? { context } : {}),
      ...(resultSchema !== undefined ? { resultSchema } : {}),
      ...(tools !== undefined ? { tools: tools as string[] } : {}),
      ...(maxModelTurns !== undefined ? { maxModelTurns } : {}),
      ...(typeof maxInputBytes === "number" ? { maxInputBytes } : {}),
      ...(typeof maxOutputTokens === "number" ? { maxOutputTokens } : {}),
      ...(runDepth !== undefined ? { depth: runDepth } : {}),
      ...(taskTags !== undefined ? { tags: taskTags } : {}),
      ...(taskDomains !== undefined ? { domains: taskDomains } : {}),
      ...(effort !== undefined ? { reasoningEffort: effort } : {}),
      ...(browserHost !== undefined
        ? { browserHost: browserHost as Record<string, unknown> }
        : {}),
    },
  };
};

/** Reads a message body, preserving absent versus supplied instructions. */
const messageRequestOf = (value: unknown, reads: boolean):
  | LocalJobMessageRequest
  | { error: string } => {
  if (!isObjectNotArray(value)) return { error: "The body must be an object." };
  const {
    caller,
    idempotencyKey,
    message,
    instructions,
    context: given,
    promptConfidentiality,
  } = value as Record<string, unknown>;
  const context = reads ? given : undefined;
  if (
    typeof caller !== "string" || caller.length === 0 ||
    caller.length > MAX_NAME_LENGTH ||
    typeof idempotencyKey !== "string" || idempotencyKey.length === 0 ||
    idempotencyKey.length > MAX_NAME_LENGTH ||
    typeof message !== "string" || message.length === 0 ||
    (instructions !== undefined && typeof instructions !== "string")
  ) {
    return {
      error:
        "`caller`, `idempotencyKey` and `message` must be nonempty strings; `instructions` must be a string when supplied.",
    };
  }
  const attachments = attachmentsOf(value);
  if ("error" in attachments) return attachments;
  const prompt = promptLabelOf(promptConfidentiality);
  if ("error" in prompt) return prompt;
  // The command host's word that the message is exactly what the person
  // typed, over which the runner mints an intent: consent for what follows
  // it, so a malformed one is refused, not dropped. A message's context
  // carries nothing else, so a key it does not know is refused too.
  const person = directCommandPersonOf(context);
  if (
    context !== undefined &&
    (!isObjectNotArray(context) ||
      Object.keys(context).some((key) => key !== "directCommand") ||
      ("directCommand" in context && person === undefined))
  ) {
    return {
      error:
        "`context` must be an object holding only `directCommand: { person }`, a DID.",
    };
  }
  return {
    caller,
    idempotencyKey,
    message,
    ...attachments,
    ...(instructions !== undefined ? { instructions } : {}),
    ...(prompt.label !== undefined
      ? { promptConfidentiality: prompt.label }
      : {}),
    ...(person !== undefined ? { directCommand: { person } } : {}),
  };
};

/** Accepts a bounded message and starts any follow-up it opens. */
const acceptMessage = async (
  options: LocalJobApiOptions,
  id: string,
  request: Request,
): Promise<Response> => {
  if (
    Number(request.headers.get("content-length") ?? "0") > MAX_ENQUEUE_BYTES
  ) return refuse(413, "too_large", "The message is too large.");
  let text: string | undefined;
  try {
    text = await boundedBodyText(request, MAX_ENQUEUE_BYTES);
  } catch {
    return refuse(400, "invalid_request", "The body could not be read.");
  }
  if (text === undefined) {
    return refuse(413, "too_large", "The message is too large.");
  }
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return refuse(400, "invalid_request", "The body must be JSON.");
  }
  const conversation = options.store.conversation(id);
  const read = messageRequestOf(
    body,
    conversation !== undefined && readsConsent(conversation.head.request),
  );
  if ("error" in read) return refuse(400, "invalid_request", read.error);
  const accepted = options.store.acceptMessage(id, read, {
    validateFollowUp: (name, request) => {
      const profile = options.profiles.get(name);
      if (profile === undefined) {
        return {
          code: "unknown_profile",
          error: "The host no longer names the head's profile.",
        };
      }
      const narrowed = narrowLocalJobProfile(profile, request);
      return "refusal" in narrowed
        ? { code: "beyond_profile", error: narrowed.refusal }
        : undefined;
    },
  });
  if ("code" in accepted) {
    const status = accepted.code === "not_found"
      ? 404
      : accepted.code === "not_callers" || accepted.code === "another_person"
      ? 403
      : accepted.code === "unknown_profile" ||
          accepted.code === "beyond_profile"
      ? 400
      : 409;
    return refuse(status, accepted.code, accepted.error);
  }
  if (accepted.created) options.kick();
  return json(accepted.created ? 201 : 200, {
    message: accepted.message,
    job: accepted.job,
  });
};

/**
 * Helper for `POST /wants/<id>/changed`, which reads what the command host
 * says of want `want`, or names what is wrong.
 */
const wantChangeOf = (
  want: string,
  value: unknown,
): LocalJobWantChange | { error: string } => {
  if (!isName(want)) {
    return { error: "The want's id must be at most 200 characters." };
  }
  if (!isObjectNotArray(value)) return { error: "The body must be an object." };
  const { person, live, grant, ...rest } = value;
  if (
    typeof person !== "string" || !person.startsWith("did:") ||
    typeof live !== "boolean" ||
    (grant !== null && typeof grant !== "string") ||
    Object.keys(rest).length > 0
  ) {
    return {
      error:
        "The body must be exactly `{person, live, grant}`: a DID, a boolean, and the grant's words or null.",
    };
  }
  return { want, person, live, grant };
};

/**
 * Helper for `POST /wants/<id>/changed`, which hands on what the command host
 * says of want `id`.
 */
const wantChanged = async (
  options: LocalJobApiOptions,
  id: string,
  request: Request,
): Promise<Response> => {
  let text: string | undefined;
  try {
    text = await boundedBodyText(request, MAX_ENQUEUE_BYTES);
  } catch {
    return refuse(400, "invalid_request", "The body could not be read.");
  }
  if (text === undefined) {
    return refuse(413, "too_large", "The body is too large.");
  }
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return refuse(400, "invalid_request", "The body must be JSON.");
  }
  const change = wantChangeOf(id, body);
  if ("error" in change) return refuse(400, "invalid_request", change.error);
  options.wantChanged(change);
  return json(200, { ok: true });
};

/**
 * Helper for `POST /wants/delivered`, which starts the jobs held since the
 * runner started, now that the command host has sent what it owed.
 */
const wantsDelivered = async (
  options: LocalJobApiOptions,
  request: Request,
): Promise<Response> => {
  let body: unknown;
  try {
    body = JSON.parse(await boundedBodyText(request, MAX_NAME_LENGTH) ?? "");
  } catch {
    return refuse(400, "invalid_request", "The body must be `{}`.");
  }
  if (!isObjectNotArray(body) || Object.keys(body).length > 0) {
    return refuse(400, "invalid_request", "The body must be `{}`.");
  }
  if (options.store.wantsDelivered()) options.kick();
  return json(200, { ok: true });
};

/** Helper for the stream, which writes one event as a server-sent event. */
const sse = ({ seq, at, kind, body }: LocalJobEvent): string =>
  `id: ${seq}\nevent: ${kind}\ndata: ${
    JSON.stringify({ seq, at, ...body })
  }\n\n`;

/** Whether an event ends its job's stream. */
const isTerminal = (event: LocalJobEvent): boolean =>
  event.kind === "state" &&
  LOCAL_JOB_TERMINAL_STATES.has(event.body.state as never);

/**
 * Helper for `GET /jobs/<id>/events`, which streams the job's stored events
 * after `after`, then each new one, and ends after its terminal state.
 */
const eventStream = (
  options: LocalJobApiOptions,
  id: string,
  after: number,
  signal: AbortSignal,
): Response => {
  const { store } = options;
  const encoder = new TextEncoder();
  let unsubscribe = () => {};
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  let cleanup = () => {};
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      let closed = false;
      const close = () => {
        cleanup();
        controller.close();
      };
      cleanup = () => {
        closed = true;
        unsubscribe();
        clearInterval(heartbeat);
        signal.removeEventListener("abort", close);
        options.stopping?.removeEventListener("abort", close);
      };
      if (signal.aborted || options.stopping?.aborted) {
        close();
        return;
      }
      const send = (event: LocalJobEvent) => {
        controller.enqueue(encoder.encode(sse(event)));
        if (isTerminal(event)) close();
      };
      // The store tells subscribers of an event as its write commits, and
      // this runs without yielding, so subscribing and then reading what is
      // stored sends every event once: none can land between the two, and
      // the terminal event is the last a job has.
      unsubscribe = store.subscribe((jobId, event) => {
        if (jobId === id) send(event);
      });
      for (const event of store.events(id, after)) send(event);
      if (closed) return;
      if (LOCAL_JOB_TERMINAL_STATES.has(store.get(id)!.state)) {
        close();
        return;
      }
      // A peer that goes silent is the one case a timer is for: the stream
      // says it is alive so a reader can tell a quiet job from a dead socket.
      heartbeat = setInterval(() => {
        if (!closed) controller.enqueue(encoder.encode(": heartbeat\n\n"));
      }, options.heartbeatMs ?? LOCAL_JOB_HEARTBEAT_MS);
      signal.addEventListener("abort", close, { once: true });
      options.stopping?.addEventListener("abort", close, { once: true });
    },
    cancel() {
      cleanup();
    },
  });
  return new Response(body, {
    headers: {
      "content-type": "text/event-stream",
      "cache-control": "no-store",
    },
  });
};

/**
 * Helper for `GET /jobs/<id>/browser/stream`, which passes the host's stream
 * through with a heartbeat, and ends it when the request or the service
 * does. Ending it here leaves the host open for the next attach.
 *
 * SHORTCUT (2026-10-06): this stream and the result route below are the
 * browser host's interim wire; what they simplify, their limit and the way
 * out (one WebSocket on the cf-harness console's frames) are at
 * `LocalJobBrowserHost` (`./browser-host.ts`).
 */
const browserStream = (
  options: LocalJobApiOptions,
  host: LocalJobBrowserHost,
  signal: AbortSignal,
): Response => {
  const encoder = new TextEncoder();
  const source = host.attach().getReader();
  let end = () => {};
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      let ended = false;
      // As on the event stream: a timer only so a reader can tell a quiet
      // host stream from a dead socket.
      const heartbeat = setInterval(() => {
        if (!ended) controller.enqueue(encoder.encode(": heartbeat\n\n"));
      }, options.heartbeatMs ?? LOCAL_JOB_HEARTBEAT_MS);
      end = () => {
        if (ended) return;
        ended = true;
        clearInterval(heartbeat);
        signal.removeEventListener("abort", end);
        options.stopping?.removeEventListener("abort", end);
        source.cancel().catch(() => {});
        try {
          controller.close();
        } catch {
          // The reader already went away.
        }
      };
      if (signal.aborted || options.stopping?.aborted) {
        end();
        return;
      }
      signal.addEventListener("abort", end, { once: true });
      options.stopping?.addEventListener("abort", end, { once: true });
      // The host ends its stream when it replaces or closes it.
      (async () => {
        for (;;) {
          const { done, value } = await source.read();
          if (done || ended) break;
          controller.enqueue(value);
        }
        end();
      })();
    },
    cancel() {
      end();
    },
  });
  return new Response(body, {
    headers: {
      "content-type": "text/event-stream",
      "cache-control": "no-store",
    },
  });
};

/**
 * Helper for request parsing, which reads `request`'s body as text, or
 * returns `undefined` once it runs past `limit` bytes as they arrive, and
 * stops reading it there, whatever length the request declared. The
 * console's `boundedBodyText`.
 */
const boundedBodyText = async (
  request: Request,
  limit: number,
): Promise<string | undefined> => {
  if (request.body === null) return "";
  const decoder = new TextDecoder();
  let text = "";
  let bytes = 0;
  for await (const chunk of request.body) {
    bytes += chunk.byteLength;
    if (bytes > limit) return undefined;
    text += decoder.decode(chunk, { stream: true });
  }
  return text + decoder.decode();
};

/**
 * Helper for `POST /jobs/<id>/browser/result`, which hands the host one
 * answer.
 */
const browserResult = async (
  host: LocalJobBrowserHost,
  request: Request,
): Promise<Response> => {
  const declared = Number(request.headers.get("content-length") ?? "0");
  if (declared > LOCAL_BROWSER_RESULT_MAX_BYTES) {
    return refuse(413, "too_large", "The result is too large.");
  }
  let text: string | undefined;
  try {
    text = await boundedBodyText(request, LOCAL_BROWSER_RESULT_MAX_BYTES);
  } catch {
    return refuse(400, "invalid_request", "The body could not be read.");
  }
  if (text === undefined) {
    return refuse(413, "too_large", "The result is too large.");
  }
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return refuse(400, "invalid_request", "The body must be JSON.");
  }
  if (!isObjectNotArray(body)) {
    return refuse(400, "invalid_request", "The body must be an object.");
  }
  const { id, result } = body as Record<string, unknown>;
  switch (host.acceptResult(id, result)) {
    case "accepted":
      return json(200, { ok: true });
    case "duplicate":
      return json(200, { ok: true, duplicate: true });
    case "invalid":
      return refuse(
        400,
        "invalid_result",
        "That is not a browser result; the operation ends failed.",
      );
    case "unknown":
      return refuse(
        404,
        "unknown_operation",
        "The host holds no such operation.",
      );
  }
};

/**
 * Whether the runner answers a request for `pathname` while it starts: what
 * the command host says of its wants, which it sends as soon as a start
 * writes the token.
 */
export const localJobTakenWhileStarting = (pathname: string): boolean =>
  /^\/wants\/([^/]+\/changed|delivered)$/.test(pathname);

/** Builds the API's request handler. */
export const createLocalJobApi = (
  options: LocalJobApiOptions,
) =>
async (request: Request): Promise<Response> => {
  if (request.headers.get("authorization") !== `Bearer ${options.token}`) {
    return refuse(401, "unauthorized", "The request carries no valid token.");
  }
  const url = new URL(request.url);
  const parts = url.pathname.split("/").filter((part) => part !== "");
  const { store } = options;

  if (request.method === "GET" && url.pathname === "/health") {
    return json(
      200,
      options.health?.() ?? {
        ok: true,
        lanes: { local: true, fabric: options.fabricLane?.() ?? false },
      },
    );
  }

  if (
    parts[0] === "wants" && parts.length === 3 && parts[2] === "changed" &&
    request.method === "POST"
  ) {
    return await wantChanged(options, parts[1], request);
  }
  if (url.pathname === "/wants/delivered" && request.method === "POST") {
    return await wantsDelivered(options, request);
  }

  if (parts[0] !== "jobs") {
    return refuse(404, "not_found", "No such route.");
  }

  if (parts.length === 1) {
    if (request.method === "GET") {
      const limit = Number(url.searchParams.get("limit") ?? "20");
      if (!Number.isInteger(limit) || limit < 1 || limit > 100) {
        return refuse(
          400,
          "invalid_request",
          "`limit` must be a whole number from 1 to 100.",
        );
      }
      const of: {
        caller?: string;
        profile?: string;
        contextKey?: string;
        contextValue?: string;
        before?: string;
      } = {};
      for (
        const field of [
          "caller",
          "profile",
          "contextKey",
          "contextValue",
          "before",
        ] as const
      ) {
        const named = url.searchParams.getAll(field);
        if (named.length === 0) continue;
        const minLength = field === "contextValue" ? 0 : 1;
        const maxLength = field === "contextValue"
          ? MAX_CONTEXT_VALUE_LENGTH
          : MAX_NAME_LENGTH;
        if (
          named.length > 1 || named[0].length < minLength ||
          named[0].length > maxLength
        ) {
          return refuse(
            400,
            "invalid_request",
            `\`${field}\`, when named, must occur once and contain ${minLength} to ${maxLength} UTF-16 code units.`,
          );
        }
        of[field] = named[0];
      }
      if (
        (of.contextKey === undefined) !== (of.contextValue === undefined) ||
        (of.contextKey !== undefined &&
          !/^[A-Za-z_][A-Za-z0-9_]*$/.test(of.contextKey))
      ) {
        return refuse(
          400,
          "invalid_request",
          "`contextKey` and `contextValue` must be supplied together; the key must be a simple identifier.",
        );
      }
      if (of.before !== undefined && store.get(of.before) === undefined) {
        return refuse(
          400,
          "invalid_request",
          "`before` must name a retained job.",
        );
      }
      const matches = store.list(limit + 1, of);
      const jobs = matches.slice(0, limit);
      return json(200, {
        jobs: jobs,
        nextCursor: matches.length > limit ? jobs[jobs.length - 1].id : null,
      });
    }
    if (request.method === "POST") {
      let body: unknown;
      try {
        const text = await boundedBodyText(request, MAX_ENQUEUE_BYTES);
        if (text === undefined) {
          return refuse(413, "too_large", "The enqueue body is too large.");
        }
        body = JSON.parse(text);
      } catch {
        return refuse(400, "invalid_request", "The body must be JSON.");
      }
      const read = enqueueRequestOf(body);
      if ("error" in read) return refuse(400, "invalid_request", read.error);
      // A request the store already holds is answered with its job, so a
      // caller that lost the reply recovers it after the host's profiles
      // change; only a job to be added is held to them.
      const enqueued = store.enqueue(
        read.caller,
        read.profile,
        read.idempotencyKey,
        read.request,
        {
          admit: (name, request) => {
            const profile = options.profiles.get(name);
            if (profile === undefined) {
              return {
                code: "unknown_profile",
                error: `The host names no profile \`${name}\`.`,
              };
            }
            const narrowed = narrowLocalJobProfile(profile, request);
            return "refusal" in narrowed
              ? { code: "beyond_profile", error: narrowed.refusal }
              : undefined;
          },
        },
      );
      if ("conflict" in enqueued) {
        return refuse(409, "idempotency_conflict", enqueued.conflict);
      }
      if ("refusal" in enqueued) {
        return refuse(400, enqueued.refusal.code, enqueued.refusal.error);
      }
      if (enqueued.created) options.kick();
      return json(enqueued.created ? 201 : 200, {
        job: enqueued.job,
      });
    }
    return refuse(405, "method_not_allowed", "Use GET or POST.");
  }

  const id = parts[1];
  if (
    parts.length === 3 && parts[2] === "messages" && request.method === "POST"
  ) {
    return await acceptMessage(options, id, request);
  }
  const job = store.get(id);
  if (job === undefined) {
    return refuse(404, "not_found", `No job \`${id}\`.`);
  }
  if (parts.length === 2 && request.method === "GET") {
    const browser = options.browserHost?.(id);
    return json(200, {
      job: {
        ...job,
        ...(browser !== undefined ? { browser: browser.view() } : {}),
      },
    });
  }
  if (parts.length === 4 && parts[2] === "browser") {
    const host = options.browserHost?.(id);
    if (parts[3] === "detach" && request.method === "POST") {
      host?.detach();
      return json(200, { ok: true });
    }
    if (host === undefined) {
      return refuse(
        409,
        "no_browser_host",
        `Job \`${id}\` declared no browser host.`,
      );
    }
    if (parts[3] === "stream" && request.method === "GET") {
      return browserStream(options, host, request.signal);
    }
    if (parts[3] === "result" && request.method === "POST") {
      return await browserResult(host, request);
    }
    return refuse(404, "not_found", "No such route.");
  }
  if (
    parts.length === 3 && parts[2] === "cancel" && request.method === "POST"
  ) {
    options.cancel(id);
    return json(200, { job: store.get(id) ?? job });
  }
  if (parts.length === 3 && parts[2] === "events" && request.method === "GET") {
    const after = Number(
      url.searchParams.get("after") ??
        request.headers.get("last-event-id") ?? "0",
    );
    if (!Number.isInteger(after) || after < 0) {
      return refuse(
        400,
        "invalid_request",
        "`after` must be a whole number of 0 or more.",
      );
    }
    return eventStream(options, id, after, request.signal);
  }
  return refuse(404, "not_found", "No such route.");
};
