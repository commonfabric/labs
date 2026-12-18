/**
 * Runs one `cf-harness` job from plain inputs to its final answer.
 *
 * A job is a task, the prompt-slot role that task binds as, an optional result
 * schema, and the tools it may use. Everything a job does in the
 * fabric — a fabric session, its read ceiling, the cells it holds as handles —
 * is the optional `fabric` part of its spec, so a job with none runs with no
 * fabric at all. The caller decides what the result becomes: an agent run's
 * executor writes it into the fabric (`agent-run-harness.ts`).
 *
 * The run goes through the harness's own batch entry point,
 * `runCfHarnessCli`, so the session is assembled the way every harness run
 * is. The arguments that entry point takes are built here and nowhere else,
 * so a caller never depends on them.
 */

import { basename, join } from "@std/path";

import type { JSONSchema } from "@commonfabric/api";
import { readHarnessRunArtifacts } from "@commonfabric/cf-harness/artifacts";
import {
  type CfHarnessStructuredResultValidation,
  processCfHarnessCliEnv,
  runCfHarnessCli,
  type RunCfHarnessCliDependencies,
  selectCfHarnessCliSandboxRuntime,
} from "@commonfabric/cf-harness/cli";
import type { MainBrowsingInputs } from "@commonfabric/cf-harness/browsing/access";
import { describeCardNumbers } from "@commonfabric/cf-harness/browsing/card-numbers";
import type { HarnessModelProviderId } from "@commonfabric/cf-harness/config";
import type { HarnessBrowserHost } from "@commonfabric/cf-harness/contracts/browser-host";
import {
  harnessCfcModelContextLabelAssumed,
  harnessCfcModelContextReads,
} from "@commonfabric/cf-harness/contracts/cfc-model-context";
import type { HarnessInlineImageAttachment } from "@commonfabric/cf-harness/contracts/image";
import type { PromptSlotRole } from "@commonfabric/cf-harness/contracts/prompt-slot";
import type { HarnessRunDepth } from "@commonfabric/cf-harness/contracts/run-depth";
import {
  type HarnessRunManifest,
  LOOM_RUN_MANIFEST_TYPE,
} from "@commonfabric/cf-harness/contracts/run-manifest";
import type { HarnessTranscriptEvent } from "@commonfabric/cf-harness/contracts/transcript";
import { createHarnessHandleTable } from "@commonfabric/cf-harness/handle-table";
import {
  type CfHarnessHostMountConfig,
  formatHostMountSpec,
} from "@commonfabric/cf-harness/host-mounts";
import { createHarnessImageAttachmentFromBase64 } from "@commonfabric/cf-harness/image-attachments";
import type {
  HarnessModelLimits,
  HarnessModelUsage,
} from "@commonfabric/cf-harness/model/client";
import {
  CfHarnessPromptLoop,
  type CreateHarnessPromptLoopOptions,
  type HarnessModelUsageUpdate,
  type HarnessPromptLoopResult,
  type HarnessTakenMessage,
  promptLoopModelTurnsFromError,
  type RunHarnessPromptOptions,
  type RunHarnessTranscriptOptions,
} from "@commonfabric/cf-harness/prompt-loop";
import { sumHarnessModelUsage } from "@commonfabric/cf-harness/model/usage";
import { canContinueHarnessRun } from "@commonfabric/cf-harness/run-continuation";
import type {
  HarnessTaskDomain,
  HarnessTaskTag,
} from "@commonfabric/cf-harness/task-classification";
import {
  type AgentRunErrorCode,
  CFC_REFUSED,
  INVALID_RESULT,
  LIMIT_REACHED,
  PROVIDER_FAILURE,
} from "@commonfabric/runner/agent-run";
import {
  type CfcConfClause,
  type CfcObservationMaxConfidentiality,
  CfcReadCeilingError,
  type IFCLabel,
  joinCfcObservedConfidentiality,
} from "@commonfabric/runner/cfc";
import { describeFailure } from "@commonfabric/js-values/describe-failure";

import type { AgentRunReport } from "./agent-runner.ts";

/**
 * Whether `error`, or an error it was thrown for (its `cause`, at any depth),
 * is the read ceiling withholding a value: a run the information-flow rules
 * stopped, rather than one that failed.
 */
const isReadCeilingRefusal = (error: unknown): boolean => {
  const seen = new Set<unknown>();
  for (
    let current = error;
    current instanceof Error && !seen.has(current);
    current = current.cause
  ) {
    if (current instanceof CfcReadCeilingError) return true;
    seen.add(current);
  }
  return false;
};

/** The host command endpoint a job's command tools call. */
export interface HarnessJobCommands {
  /** Base URL of the endpoint: `GET <url>/commands`, `POST <url>/command`. */
  url: string;

  /** The actor every command runs as, passed to the host as given. */
  actor: string;

  /** The host's id for this job, sent on every request. */
  runId: string;

  /** The commands the host names as relevant to this job. */
  relevant?: readonly string[];
}

/** What a job does in the fabric, when it does anything there. */
export interface HarnessJobFabric {
  /** The origin of the toolshed serving the job's space. */
  host: string;

  /** The space the job's fabric session opens. */
  space: string;

  /** The PKCS#8 key file of the identity the job reads and writes as. */
  identityKeyPath: string;

  /** The fabric session's read ceiling. */
  maxConfidentiality: CfcObservationMaxConfidentiality;

  /**
   * The caveat kinds the run's observation policy admits beside that ceiling,
   * from any source (CFC §18.3).
   */
  caveatKinds?: readonly string[];

  /** Input cells the model holds as handles: name to rendered reference. */
  inputs: Readonly<Record<string, string>>;

  /**
   * Other spaces the session may reach, each a DID mapped to the host serving
   * it: where a piece handed in as an input lives outside the job's space.
   */
  foreignSpaces?: Readonly<Record<string, string>>;
}

/** One job, as plain data. */
export interface HarnessJobSpec extends HarnessModelLimits {
  /** The submitted task text. */
  task: string;

  /** Data for the current turn, quoted separately from the task and instructions. */
  quotedContext?: Record<string, unknown>;

  /** Gives the opening task to the model by file. Follow-ups keep their message inline. */
  taskDelivery?: "file";

  /** The predecessor's run root, whose checkpoint seeds this follow-up. */
  continueFrom?: { runRoot: string };

  /** Inline host-owned images, snapshotted into this job workspace. */
  imageAttachments?: readonly HarnessInlineImageAttachment[];

  /**
   * The prompt-slot role the task binds as. It is the job's authority: a
   * `direct-command` task may use write-class tools under the enforcing CFC
   * modes, and a `context` task may not, except a `run_command` write whose
   * command declares a `sink` its run's label fits, under `enforce-explicit`
   * (see {@link promptConfidentiality}); `enforce-strict` refuses that too.
   * Only the spec sets it; nothing in the task text can.
   */
  taskRole: PromptSlotRole;

  /**
   * The confidentiality of what the host put in the job's prompt: its task,
   * quoted context and instructions, and every message it adds. The runner
   * hands it to the harness in a run manifest, where it lets a write the
   * job's command catalog gives a `sink` be admitted by its label from a task
   * that is not a direct command. Absent, the job declares nothing: the
   * harness then knows no label for the run and refuses those writes, which
   * no default would make safe. `[]` says the prompt holds nothing
   * confidential.
   *
   * It is a claim the harness cannot check: a caller that declares `[]` over
   * a prompt holding a stranger's mail gets writes admitted that its true
   * label would refuse. Only the caller that assembled the prompt makes it,
   * the authenticated submitter of the job (for Loom, CFS), through the
   * request; nothing the run controls (a tool's output, a child, a message)
   * sets or lowers it.
   */
  promptConfidentiality?: readonly CfcConfClause[];

  /** The submitted result schema; absent when the answer is final assistant text. */
  resultSchema?: JSONSchema;

  /** Whether this job offers the host-provided milestone tool. */
  progress?: boolean;

  /** The tools the job may use; a schema adds `submit_result`. */
  tools: readonly string[];

  /** Host directories granted to this run's sandbox. */
  hostMounts?: readonly CfHarnessHostMountConfig[];

  /**
   * The subagent profiles `delegate_task` may spawn; none when absent. A job
   * that browses through a host names `browser` here and `delegate_task` in
   * its tools.
   */
  subagentProfiles?: readonly string[];

  /** Model name passed to `cf-harness`. */
  model?: string;

  /**
   * The model provider passed to `cf-harness`; absent, the harness resolves
   * its own. A follow-up naming one other than its predecessor's recorded
   * provider is refused before any model call.
   */
  modelProvider?: HarnessModelProviderId;

  /** The job's system prompt: framing the task's author supplies. */
  instructions?: string;

  /** The most model turns the job may take; the harness's own when absent. */
  maxModelTurns?: number;

  /** How far to take the task; the harness's default when absent. */
  depth?: HarnessRunDepth;

  /**
   * The task's kinds of work, in place of the harness's classification; an
   * empty list states none and leaves them to the harness.
   */
  taskTags?: readonly HarnessTaskTag[];

  /** Where the task's work happens, in place of the harness's; `[]` is none. */
  taskDomains?: readonly HarnessTaskDomain[];

  /** The provider reasoning effort; the provider's default when absent. */
  reasoningEffort?: string;

  /**
   * The provider prompt-cache key the job's model calls carry, shared with
   * every other run that names it; the run's own id when absent, so a run
   * then reuses the cache only within itself.
   */
  cacheAffinityKey?: string;

  /** The host-owned file backing the read-only Loom tools. */
  loomRetrievalConfigPath?: string;

  /**
   * The host file the run appends a line to for each picture `web_fetch`
   * receives to save, outside the workspace and every sandbox mount.
   */
  webFetchRecordPath?: string;

  /**
   * The host's command endpoint behind `list_commands` and `run_command`,
   * the actor commands run as, and the id the host attributes them to.
   */
  commands?: HarnessJobCommands;

  /** The job's fabric session and input cells; absent for a job with none. */
  fabric?: HarnessJobFabric;

  /**
   * The pattern index `search_patterns`, `record_feedback` and a
   * `pattern-author` child search. The harness signs its requests with the
   * fabric identity, so a spec naming one has a fabric part.
   */
  patternIndexUrl?: string;

  /**
   * Whether the job contributes what it authors to the pattern index; the
   * harness publishes unless this is `false`.
   */
  patternIndexPublish?: boolean;

  /** `"agent"`: the job is a person's own agent making patterns for them (`--pattern-index-origin`). */
  patternIndexOrigin?: "agent";
}

/**
 * The gateway's settings in the runner's environment, which a job pinned to
 * `openai-codex` runs without: the harness refuses a gateway URL or auth mode
 * beside that provider.
 */
export const HARNESS_GATEWAY_ENV_KEYS = [
  "CF_HARNESS_GATEWAY_BASE_URL",
  "CF_HARNESS_GATEWAY_AUTH_MODE",
] as const;

/**
 * The harness settings a job never takes from its environment: each grants
 * a run a fabric session or a setting of one, a Loom transport, a pattern
 * index, or a CFC enforcement mode. A job's authority is its spec, and the
 * runner's environment is not a grant, so these are removed from whatever
 * environment the harness is handed; the enforcement mode is then the one
 * `argvOf` pins.
 */
export const HARNESS_JOB_GRANT_ENV_KEYS = [
  "CF_HARNESS_FABRIC_API_URL",
  "CF_HARNESS_FABRIC_IDENTITY",
  "CF_HARNESS_FABRIC_SPACE",
  "CF_HARNESS_FABRIC_FOREIGN_SPACES",
  "CF_HARNESS_FABRIC_CFC_ENFORCEMENT_MODE",
  "CF_HARNESS_FABRIC_CFC_FLOW_LABELS",
  "CF_HARNESS_FABRIC_CFC_POSTURE",
  // `CF_CFC_MODE`, the fabric runtime's own dial, which the CLI reads as a
  // fallback for this one, stays: the mode `argvOf` pins outranks both.
  "CF_HARNESS_CFC_ENFORCEMENT_MODE",
  "CF_HARNESS_SPACE_DB",
  "CF_HARNESS_LOOM_AUTHORING_CONFIG",
  "CF_HARNESS_LOOM_RETRIEVAL_CONFIG",
  "CF_HARNESS_PATTERN_INDEX_URL",
  "CF_HARNESS_PATTERN_INDEX_PUBLISH",
  "CF_HARNESS_PATTERN_INDEX_PUBLISH_DISCOVERABLE",
] as const;

/**
 * The CFC enforcement mode every job runs at. The spec's `taskRole` decides
 * which tools a job may use only under an enforcing mode, so the mode is
 * the job's own, pinned here, never a dial inherited from the process.
 */
export const HARNESS_JOB_CFC_ENFORCEMENT_MODE = "enforce-explicit";

/** The prompt of a job whose task is given by file. */
const TASK_FILE_PROMPT =
  "Your task is in .job-task in the workspace. Follow the job instructions to use it.";

/** What a job runs with besides its spec. */
export interface HarnessJobOptions {
  /**
   * The job's artifact parent and default workspace parent. Its basename
   * identifies the job and names its result file inside `.job-results`.
   */
  runRoot: string;

  /** The conversation's workspace; a new workspace under `runRoot` by default. */
  workspace?: string;

  /**
   * Takes caller messages for the next model turn, in acceptance order.
   * Each becomes a user message at that turn's boundary, and an intent the
   * command host minted over one is consent for what follows it.
   */
  takeMessages?: (
    turn: number,
  ) => readonly HarnessTakenMessage[] | Promise<readonly HarnessTakenMessage[]>;

  /** Aborts the job. */
  signal: AbortSignal;

  /**
   * Called on each transcript event the harness persists, before it is passed
   * on, with the label of the model context its message was written in when
   * the run tracks one: the root loop's, or a child's.
   */
  onEvent?: (event: HarnessTranscriptEvent) => Promise<void> | void;

  /** Records the artifact root before this job starts its model loop. */
  onStart?: (runRoot: string) => void;

  /** Publishes opt-in milestones with their observation context. */
  onProgress?: RunCfHarnessCliDependencies["reportProgress"];

  /** Cumulative usage after a completed model call, with its accounting scope. */
  onUsage?: (update: {
    usage?: HarnessModelUsage;
    coverage: NonNullable<AgentRunReport["usageCoverage"]>;
  }) => Promise<void> | void;

  /** The harness's own seams; `createPromptLoop` replaces the model loop. */
  harnessDeps?: RunCfHarnessCliDependencies;

  /** The client hosting the job's browser, for a job that declared one. */
  browserHost?: HarnessBrowserHost;

  /**
   * What the job knows about the person for the browsing runs its agent
   * starts: its consent, the person's DID, and where receipts go. Read only
   * with {@link browserHost}. Each receipt reaches `onReceipt` with its label
   * joined with that of the model context of the agent that recorded it, a
   * run's main agent or the job's own, when it was recorded.
   */
  browsing?: MainBrowsingInputs;

  /** Operator-facing lines the harness prints. */
  report?: (message: string) => void;
}

/**
 * A passage a job's result cites (CFC BD34): its reference as the result
 * writes it, `[[<ref>]]`, the site of the page it was selected from, its text
 * with its line breaks, and its label: the confidentiality of what its
 * subagent had read, and as integrity the `BrowserObserved` atom that says
 * what a reader may believe of where the text came from, which is absent
 * where an agent of the run may have put the text into the page.
 * `labelAssumed` is present where the subagent's own label was assumed
 * (`harnessCfcModelContextLabelAssumed`), so that `label`, and the address's
 * label, are only what is known of the label. `address` is the page's
 * address, without its fragment or any user name or password, under its own
 * label, which only the person's display admits (CFC BD24, BD34), so that it
 * can link to the page; it is absent where the host reported the page by its
 * origin alone or the harness could not parse it. The runner keeps these
 * with the job. CFC BD35 lets a later job of the same person read the text
 * where its ceiling admits its label, and the atom, which names neither the
 * address nor a digest of it; nothing in this runtime reads a stored passage
 * in a later job yet.
 */
export interface HarnessJobPassage {
  ref: string;
  site: string;
  text: string;
  label: IFCLabel;
  labelAssumed?: true;
  address?: { url: string; label: IFCLabel };
}

/** How a job ended. */
export type HarnessJobResult =
  & {
    report?: AgentRunReport;

    /** Whether the run left a complete checkpoint a follow-up can use. */
    recordedRun?: boolean;
  }
  & (
    | {
      outcome: "completed";

      /** Validated JSON for a schema, or the final assistant text without one. */
      structuredResult: unknown;

      /** The label of all the run read, and so of its result. */
      label?: IFCLabel;

      /**
       * Present where something reached the run's model under an assumed
       * label (`harnessCfcModelContextLabelAssumed`): `label` is then only
       * what is known of the label.
       */
      labelAssumed?: true;

      /**
       * The passages the result cites, in the order first cited, for the
       * person's display, and kept so that a later job of theirs whose
       * ceiling admits each one's label may read it (CFC BD34, BD35), which
       * nothing here does yet.
       */
      passages?: HarnessJobPassage[];

      /** The handles the job held, for resolving those the result names. */
      handleTable: ReturnType<typeof createHarnessHandleTable>;
    }
    | {
      outcome: "failed";
      errorCode: AgentRunErrorCode;

      /**
       * Why, where the harness said: for `INVALID_RESULT`, that no result
       * was submitted, or the field the schema refused and the reason; for a
       * run that ended on a thrown error, that error described. That text
       * is unlabelled and may carry host detail: it is for the job's owner
       * and operator, never for a model or a share.
       */
      errorDetail?: string;
    }
    | { outcome: "cancelled" }
  );

/**
 * `browsing` with each receipt it records labeled before it reaches its
 * `onReceipt`: the receipt's own label, what decided it, joined with that of
 * the model context of the agent that recorded it, which `modelLabel` reads
 * when the receipt is recorded. What that agent wrote, a question, a goal or
 * a task text, carries the second.
 */
const labelingReceipts = (
  browsing: MainBrowsingInputs,
  modelLabel: () => IFCLabel | undefined,
): MainBrowsingInputs => {
  const { onReceipt } = browsing;
  return onReceipt === undefined ? browsing : {
    ...browsing,
    onReceipt: (receipt) => {
      const model = modelLabel();
      return onReceipt(
        receipt.label === undefined && model === undefined ? receipt : {
          ...receipt,
          label: {
            confidentiality: [
              ...joinCfcObservedConfidentiality([
                receipt.label?.confidentiality,
                model?.confidentiality,
              ]),
            ],
          },
        },
      );
    },
  };
};

/** Helper for the job, which reports the tool calls and artifacts of a run. */
const runStateReport = (
  runState: HarnessPromptLoopResult["runState"],
): AgentRunReport => ({
  toolCalls: runState.toolOutputs.length,
  ...harnessCfcModelContextReads(
    runState.cfcModelContext,
    runState.toolOutputs,
  ),
  ...(runState.artifactRoot !== undefined
    ? { runRef: runState.artifactRoot }
    : {}),
});

/** Helper for the job, which turns a loop result into a report. */
const reportOf = (result: HarnessPromptLoopResult): AgentRunReport => {
  const usage = result.totalUsage ?? result.usage;
  return {
    ...(usage !== undefined
      ? {
        usage: { ...usage },
        usageCoverage: result.totalUsage !== undefined
          ? "including-descendants"
          : "direct",
      }
      : {}),
    modelTurns: result.modelTurns,
    ...(result.modelResponses !== undefined
      ? {
        modelResponses: result.modelResponses,
        actualModels: result.actualModels,
        modelAttributionComplete: result.modelAttributionComplete,
      }
      : {}),
    ...runStateReport(result.runState),
  };
};

/**
 * Helper for the job, which builds the harness's arguments from the spec.
 * The `--fabric-*` and `--input-cell` arguments appear exactly when the spec
 * has a fabric part, and `--pattern-index-url` when it names an index.
 */
const argvOf = (
  spec: HarnessJobSpec,
  workspace: string,
  artifactRoot: string,
  resultPath: string,
): string[] => [
  "--output-mode",
  "batch",
  "--cfc-enforcement-mode",
  HARNESS_JOB_CFC_ENFORCEMENT_MODE,
  "--workspace",
  workspace,
  ...(spec.hostMounts ?? []).flatMap((mount) => [
    "--host-mount",
    formatHostMountSpec(mount),
  ]),
  "--artifact-root",
  artifactRoot,
  // One word, so that a task starting with `-` still reads as the value
  // rather than as flags of its own.
  `--prompt=${spec.task}`,
  ...(spec.continueFrom !== undefined
    ? ["--continue-run", spec.continueFrom.runRoot]
    : []),
  "--prompt-slot-role",
  spec.taskRole,
  ...(spec.resultSchema === undefined ? [] : [
    "--structured-result-path",
    resultPath,
    "--structured-result-schema",
    JSON.stringify(spec.resultSchema),
  ]),
  ...(spec.fabric !== undefined
    ? [
      "--fabric-api-url",
      spec.fabric.host,
      "--fabric-identity",
      spec.fabric.identityKeyPath,
      "--fabric-space",
      spec.fabric.space,
      "--max-confidentiality",
      JSON.stringify(spec.fabric.maxConfidentiality),
      ...(spec.fabric.caveatKinds !== undefined
        ? ["--admit-caveat-kinds", JSON.stringify(spec.fabric.caveatKinds)]
        : []),
      ...(Object.keys(spec.fabric.foreignSpaces ?? {}).length > 0
        ? [
          "--fabric-foreign-spaces",
          JSON.stringify(spec.fabric.foreignSpaces),
        ]
        : []),
    ]
    : []),
  ...(spec.patternIndexUrl !== undefined
    ? ["--pattern-index-url", spec.patternIndexUrl]
    : []),
  ...(spec.patternIndexPublish === false ? ["--no-pattern-index-publish"] : []),
  ...(spec.patternIndexOrigin === "agent"
    ? ["--pattern-index-origin", "agent"]
    : []),
  ...(spec.loomRetrievalConfigPath !== undefined
    ? ["--loom-retrieval-config", spec.loomRetrievalConfigPath]
    : []),
  ...(spec.webFetchRecordPath !== undefined
    ? ["--web-fetch-record", spec.webFetchRecordPath]
    : []),
  ...(spec.commands !== undefined
    ? [
      "--commands-url",
      spec.commands.url,
      "--commands-actor",
      spec.commands.actor,
      "--commands-run-id",
      spec.commands.runId,
      ...(spec.commands.relevant ?? []).flatMap((id) => [
        "--commands-relevant",
        id,
      ]),
    ]
    : []),
  // One word each, for the reason the prompt is.
  ...(spec.instructions !== undefined
    ? [`--system-prompt=${spec.instructions}`]
    : []),
  ...(spec.maxModelTurns !== undefined
    ? ["--max-model-turns", String(spec.maxModelTurns)]
    : []),
  ...(spec.depth !== undefined ? ["--depth", spec.depth] : []),
  ...(spec.continueFrom === undefined && spec.taskTags !== undefined &&
      spec.taskTags.length > 0
    ? ["--task-tags", spec.taskTags.join(",")]
    : []),
  ...(spec.continueFrom === undefined && spec.taskDomains !== undefined
    ? ["--task-domains", spec.taskDomains.join(",") || "none"]
    : []),
  ...(spec.reasoningEffort !== undefined
    ? ["--reasoning-effort", spec.reasoningEffort]
    : []),
  ...Object.entries(spec.fabric?.inputs ?? {}).flatMap(([name, ref]) => [
    "--input-cell",
    `${name}=${ref}`,
  ]),
  // The job's tools, and the tool it returns its result through.
  ...[
    ...spec.tools.filter((tool) =>
      tool !== "submit_result" && tool !== "report_progress"
    ),
    ...(spec.progress === true ? ["report_progress"] : []),
    ...(spec.resultSchema === undefined ? [] : ["submit_result"]),
  ].flatMap(
    (tool) => ["--allow-tool", tool],
  ),
  ...(spec.subagentProfiles ?? []).flatMap(
    (profile) => ["--allow-subagent-profile", profile],
  ),
  ...(spec.model !== undefined ? ["--model", spec.model] : []),
  ...(spec.modelProvider !== undefined
    ? ["--model-provider", spec.modelProvider]
    : []),
];

/**
 * Helper for the job, which writes the run manifest declaring the label of
 * its prompt, or no label, beside its artifacts and returns its path. The
 * manifest says nothing else: the job's ceiling and enforcement mode are the flags
 * `argvOf` pins, and its source, `agent-runner`, leaves its model
 * credentials to the harness as they are without one.
 */
const writeRunManifest = async (
  spec: HarnessJobSpec,
  runRoot: string,
): Promise<string> => {
  const manifest: HarnessRunManifest = {
    type: LOOM_RUN_MANIFEST_TYPE,
    version: 1,
    source: "agent-runner",
    ...(spec.promptConfidentiality !== undefined
      ? { cfc: { promptConfidentiality: spec.promptConfidentiality } }
      : {}),
  };
  const path = join(runRoot, "run-manifest.json");
  await Deno.mkdir(runRoot, { recursive: true });
  await Deno.writeTextFile(path, JSON.stringify(manifest));
  return path;
};

/**
 * What every job is started with that decides its sandbox runtime. The
 * argument list is written here, so whoever runs a job selects the runtime
 * through the environment and never by a flag.
 */
const SANDBOX_SELECTION = { sandboxSelectionFlags: false };

/**
 * Derives the sandbox runtime the harness would give a job run with
 * `harnessDeps`, without starting one. A runner calls this as it starts, so
 * that a selection the harness would refuse every job for refuses the runner
 * instead.
 *
 * @throws HarnessControlError where the harness would refuse the job.
 */
export const selectHarnessJobSandboxRuntime = (
  harnessDeps: RunCfHarnessCliDependencies = {},
) => selectCfHarnessCliSandboxRuntime({ ...harnessDeps, ...SANDBOX_SELECTION });

/**
 * Whether the run recorded at `runRoot` holds a checkpoint it can continue
 * from. A run root that is not there recorded nothing to continue.
 *
 * @throws Error when the run's artifacts are there but cannot be read.
 */
export const canContinueRecordedRun = async (
  runRoot: string,
): Promise<boolean> => {
  try {
    return canContinueHarnessRun(await readHarnessRunArtifacts(runRoot));
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
};

/**
 * Whether the run recorded at `runRoot` browsed in sessions as its job's own
 * main agent, as a run of a runner that decided before a job started whether
 * it browsed did. No job goes on from such a run.
 *
 * @throws Error when the run's artifacts are there but cannot be read.
 */
export const recordedRunBrowsed = async (runRoot: string): Promise<boolean> => {
  try {
    return (await readHarnessRunArtifacts(runRoot)).runState.browses !==
      undefined;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
};

/**
 * Runs one job. It ends `completed` with the submitted value or final text and
 * the handles the job held; `cancelled` when its signal aborted; `failed` as
 * `LIMIT_REACHED` when the model-turn limit ended it, as `INVALID_RESULT`,
 * with the validator's reason, when the loop completed without a result
 * satisfying its schema, and as
 * `PROVIDER_FAILURE` when the model or a tool failed, or when a validated
 * result could not be read back.
 *
 * Follow-ups seed a new run from the predecessor's recorded checkpoint.
 */
export const runHarnessJob = async (
  spec: HarnessJobSpec,
  options: HarnessJobOptions,
): Promise<HarnessJobResult> => {
  if (spec.progress === true && options.onProgress === undefined) {
    throw new Error("Progress requires a host publication channel");
  }
  const workspace = options.workspace ?? join(options.runRoot, "workspace");
  await Deno.mkdir(workspace, { recursive: true });
  const resultDir = join(workspace, ".job-results");
  const resultPath = join(resultDir, `${basename(options.runRoot)}.json`);
  // The result file sits in the conversation's workspace, where the model of
  // a later job could read it, so it lasts only while this job runs.
  const removeResultFile = async () => {
    try {
      await Deno.remove(resultPath);
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
  };
  if (spec.resultSchema !== undefined) {
    await Deno.mkdir(resultDir, { recursive: true });
    await removeResultFile();
  }
  // The task file holds the task as the harness gives it to the model, with
  // each payment card number described: one the person wrote in a job that
  // may browse is already its reference, and the workspace outlives the job.
  // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
  const taskFile =
    spec.taskDelivery === "file" && spec.continueFrom === undefined
      ? join(workspace, ".job-task")
      : undefined;
  const argv = argvOf(
    spec,
    workspace,
    join(options.runRoot, "artifacts"),
    resultPath,
  );
  // A follow-up passes one even when it declares no label, so the harness
  // compares its declaration with the run it continues: given none, the
  // harness would take the recorded run's label for the new prompt.
  if (
    spec.promptConfidentiality !== undefined || spec.continueFrom !== undefined
  ) {
    argv.push("--run-manifest", await writeRunManifest(spec, options.runRoot));
  }

  for (const image of spec.imageAttachments ?? []) {
    const snapshot = await createHarnessImageAttachmentFromBase64({
      ...image,
      snapshotDir: join(workspace, ".job-images"),
    });
    argv.push("--image", snapshot.hostPath);
  }

  // The harness builds its loop through this seam, so wrapping it is how the
  // job takes its abort signal, tells the caller of each transcript event the
  // harness persists, and hands back the loop's full result.
  let loopResult: HarnessPromptLoopResult | undefined;
  let loopError: unknown;
  let reportedUsage: HarnessModelUsage | undefined;
  let reportedUsageCoverage: NonNullable<AgentRunReport["usageCoverage"]> =
    "direct";
  const directUsage: (HarnessModelUsage | undefined)[] = [];
  const onModelUsage = async (update: HarnessModelUsageUpdate) => {
    directUsage.push(update.usage);
    reportedUsage = update.totalUsage ??
      (directUsage.some((usage) => usage !== undefined)
        ? sumHarnessModelUsage(directUsage)
        : undefined);
    reportedUsageCoverage = update.totalUsage === undefined
      ? "direct"
      : "including-descendants";
    await options.onUsage?.({
      usage: reportedUsage,
      coverage: reportedUsageCoverage,
    });
  };
  let readRunState:
    | (() => HarnessPromptLoopResult["runState"] | undefined)
    | undefined;
  let readReceiptLabel: (() => IFCLabel | undefined) | undefined;
  let readPassages:
    | ((text: string) => HarnessJobPassage[])
    | undefined;
  let resultValidation: CfHarnessStructuredResultValidation | undefined;
  let refusalDetail: string | undefined;
  const createInnerLoop = options.harnessDeps?.createPromptLoop ??
    ((loopOptions: CreateHarnessPromptLoopOptions) =>
      new CfHarnessPromptLoop(loopOptions));
  const env = { ...(options.harnessDeps?.env ?? processCfHarnessCliEnv()) };
  for (const key of HARNESS_JOB_GRANT_ENV_KEYS) delete env[key];
  if (spec.modelProvider === "openai-codex") {
    // A runner serving gateway profiles too may carry the gateway's settings;
    // the harness refuses them beside `--model-provider openai-codex`.
    for (const key of HARNESS_GATEWAY_ENV_KEYS) delete env[key];
  }
  const deps: RunCfHarnessCliDependencies = {
    ...options.harnessDeps,
    ...SANDBOX_SELECTION,
    quotedContext: spec.quotedContext,
    controlSignal: options.signal,
    reportProgress: spec.progress === true ? options.onProgress : undefined,
    env,
    ...(options.browserHost !== undefined
      ? {
        browserHost: options.browserHost,
        ...(options.browsing !== undefined
          ? {
            browsing: labelingReceipts(
              options.browsing,
              () => readReceiptLabel?.(),
            ),
          }
          : {}),
      }
      : {}),
    io: {
      stdout: (text) => options.report?.(text.trimEnd()),
      stderr: (text) => {
        refusalDetail = text.trimEnd();
        options.report?.(refusalDetail);
      },
    },
    // The caller owns the process's signals and its exit.
    registerSignalHandler: () => () => {},
    exit: () => {},
    onStructuredResultValidation: (validation) => {
      resultValidation = validation;
      options.harnessDeps?.onStructuredResultValidation?.(validation);
    },
    createPromptLoop: (loopOptions) => {
      readRunState = () => loopOptions.engine?.getRunState();
      // A receipt a browsing run records carries the context of its main
      // agent; one the job's agent records, its own.
      readReceiptLabel = () =>
        loopOptions.engine?.browsingStarter?.mainLabel ??
          readRunState?.()?.cfcModelContext?.label;
      readPassages = (text) => {
        const sessions = loopOptions.engine?.browsingStarter?.sessions;
        return sessions !== undefined
          ? sessions.passagesIn(text).map((passage) => ({
            ref: passage.ref,
            site: passage.site,
            text: passage.text,
            label: {
              confidentiality: [...passage.confidentiality],
              ...(passage.observed !== undefined
                ? { integrity: [passage.observed] }
                : {}),
            },
            ...(passage.labelAssumed === true
              ? { labelAssumed: true as const }
              : {}),
            ...(passage.address !== undefined
              ? {
                address: {
                  url: passage.address.url,
                  label: {
                    confidentiality: [...passage.address.confidentiality],
                  },
                },
              }
              : {}),
          }))
          : [];
      };
      const runRoot = readRunState()?.artifactRoot;
      if (runRoot !== undefined) options.onStart?.(runRoot);
      const loop = createInnerLoop({
        ...loopOptions,
        stopOnStructuredResult: true,
        ...(spec.maxInputBytes !== undefined
          ? { maxInputBytes: spec.maxInputBytes }
          : {}),
        ...(spec.maxOutputTokens !== undefined
          ? { maxOutputTokens: spec.maxOutputTokens }
          : {}),
        ...(spec.cacheAffinityKey !== undefined
          ? { cacheAffinityKey: spec.cacheAffinityKey }
          : {}),
      });
      const run = async <
        T extends RunHarnessPromptOptions | RunHarnessTranscriptOptions,
      >(
        runOptions: T,
        invoke: (runOptions: T) => Promise<HarnessPromptLoopResult>,
      ) => {
        const replaying = "transcript" in runOptions;
        let seedEnd = 0;
        try {
          loopResult = await invoke({
            ...runOptions,
            signal: options.signal,
            takeMessages: options.takeMessages,
            onModelUsage: async (update) => {
              await onModelUsage(update);
              await runOptions.onModelUsage?.(update);
            },
            onTranscriptEvent: async (event) => {
              const label = event.subagent === undefined
                ? readRunState?.()?.cfcModelContext?.label
                : event.label;
              const labeled = label === undefined ? event : { ...event, label };
              if (!replaying || event.subagent !== undefined) {
                await options.onEvent?.(labeled);
              } else if (event.seed === true) {
                seedEnd = event.transcript.length;
              } else {
                await options.onEvent?.({
                  ...labeled,
                  transcript: event.transcript.slice(seedEnd),
                });
              }
              await runOptions.onTranscriptEvent?.(event);
            },
          });
          return loopResult;
        } catch (error) {
          loopError = error;
          throw error;
        }
      };
      return {
        runPrompt: (promptOptions) =>
          run(
            promptOptions,
            (wrapped) =>
              taskFile === undefined
                ? loop.runPrompt(wrapped)
                : Deno.writeTextFile(
                  taskFile,
                  describeCardNumbers(wrapped.prompt),
                  { createNew: true, mode: 0o400 },
                ).then(() =>
                  loop.runPrompt({ ...wrapped, prompt: TASK_FILE_PROMPT })
                ),
          ),
        runTranscript: (transcriptOptions) =>
          run(transcriptOptions, (wrapped) => loop.runTranscript(wrapped)),
        // The harness classifies the submitted task before it assembles the prompt.
        ...(loop.classifyTask !== undefined
          ? {
            classifyTask: (task: string) => loop.classifyTask!(task),
          }
          : {}),
      };
    },
  };

  let exitCode: number;
  // The result as the model submitted it, or `undefined` when the job takes
  // none or the file did not read back as JSON.
  let submitted: { value: unknown } | undefined;
  try {
    exitCode = await runCfHarnessCli(argv, deps);
    if (spec.resultSchema !== undefined) {
      submitted = await Deno.readTextFile(resultPath)
        .then((text): { value: unknown } => ({ value: JSON.parse(text) }))
        .catch(() => undefined);
    }
  } finally {
    if (spec.resultSchema !== undefined) await removeResultFile();
  }
  const failedTurns = promptLoopModelTurnsFromError(loopError);
  const failedState = readRunState?.();
  // These are partial measurements, not a completeness claim. A failed
  // provider call may have spent tokens it never reported. Only a loop the
  // harness built counts turns and usage, and that loop has run state.
  const failedReport: AgentRunReport | undefined = failedState !== undefined &&
      (failedTurns !== undefined || reportedUsage !== undefined)
    ? {
      ...(reportedUsage !== undefined
        ? {
          usage: { ...reportedUsage },
          usageCoverage: reportedUsageCoverage,
        }
        : {}),
      ...(failedTurns !== undefined ? { modelTurns: failedTurns } : {}),
      ...runStateReport(failedState),
    }
    : undefined;
  const runRef = loopResult?.runState.artifactRoot ?? failedState?.artifactRoot;
  const recordedRun = runRef !== undefined &&
    await canContinueRecordedRun(runRef);
  const report = loopResult !== undefined
    ? reportOf(loopResult)
    : failedReport ??
      (recordedRun ? { runRef } : undefined);
  if (options.signal.aborted) {
    return {
      outcome: "cancelled",
      recordedRun,
      ...(report !== undefined ? { report } : {}),
    };
  }
  if (loopResult === undefined) {
    // A run that ended on a thrown error says which, so the job's owner can
    // tell a model that failed from a read the runtime withheld.
    const limit = loopError instanceof Error &&
      loopError.message.includes("exceeded max model turns");
    const errorDetail = loopError !== undefined
      ? describeFailure(loopError)
      : refusalDetail;
    return {
      outcome: "failed",
      recordedRun,
      // The ceiling's refusal is decided first: the turn limit is told
      // apart by its message alone, which a wrapping error could repeat.
      errorCode: isReadCeilingRefusal(loopError)
        ? CFC_REFUSED
        : limit
        ? LIMIT_REACHED
        : PROVIDER_FAILURE,
      ...(errorDetail !== undefined ? { errorDetail } : {}),
      ...(report !== undefined ? { report } : {}),
    };
  }
  if (exitCode !== 0) {
    return resultValidation?.status === "invalid"
      ? {
        outcome: "failed",
        recordedRun,
        errorCode: INVALID_RESULT,
        ...(resultValidation.validation_error !== undefined
          ? { errorDetail: resultValidation.validation_error }
          : {}),
        report,
      }
      : { outcome: "failed", errorCode: PROVIDER_FAILURE, report, recordedRun };
  }

  if (spec.resultSchema !== undefined && submitted === undefined) {
    // A result the harness validated became unreadable before it was read.
    return {
      outcome: "failed",
      errorCode: PROVIDER_FAILURE,
      report,
      recordedRun,
    };
  }
  const structuredResult = submitted === undefined
    ? loopResult.finalAssistantText
    : submitted.value;
  const passages = typeof structuredResult === "string"
    ? readPassages?.(structuredResult) ?? []
    : [];
  return {
    outcome: "completed",
    recordedRun,
    structuredResult,
    ...(loopResult.runState.cfcModelContext !== undefined
      ? { label: loopResult.runState.cfcModelContext.label }
      : {}),
    ...(harnessCfcModelContextLabelAssumed(loopResult.runState.cfcModelContext)
      ? { labelAssumed: true as const }
      : {}),
    ...(passages.length > 0 ? { passages } : {}),
    handleTable: loopResult.runState.handleTable ??
      createHarnessHandleTable(loopResult.runState.runId),
    report,
  };
};
