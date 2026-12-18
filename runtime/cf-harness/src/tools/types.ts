import type { WebFetchPictureRecord } from "./web-fetch.ts";
import type { PreviewService } from "../sandbox/preview-service.ts";
import type { PatternIndexClient } from "@commonfabric/pattern-index/client";
import type { JSONSchema } from "@commonfabric/api";
import type { CfcAtom } from "@commonfabric/api/cfc";
import type {
  CfcConfClause,
  CfcEnforcementMode,
  CfcLabelView,
  IFCLabel,
} from "@commonfabric/runner/cfc";
import type {
  HarnessCfcInvocationContext,
  HarnessCfcInvocationInputLabelPath,
  HarnessCfcInvocationOperation,
} from "../contracts/cfc-invocation-context.ts";
import type {
  HarnessAcquiredSkill,
  HarnessAllowedSkillScript,
  HarnessSkillAcquisition,
  HarnessSkillActivations,
  HarnessSkillRegistry,
  HarnessSkillResourceRead,
  HarnessSkillScriptExecution,
  HarnessSkillScriptExecutionTarget,
} from "../contracts/skill.ts";
import type { HarnessBrowserAccessLease } from "../contracts/browser-access.ts";
import type { HarnessBrowserHost } from "../contracts/browser-host.ts";
import type { BrowsingAccess } from "../browsing/access.ts";
import type { RunBrowsingAgent } from "../browsing/agents.ts";
import type { RunReadingRun } from "../browsing/reading.ts";
import type { BrowsingStartContext } from "../browsing/starter.ts";
import type { TypedAnswerSchema } from "../browsing/typed-answer.ts";
import type { HarnessSubagentProfile } from "../contracts/subagent.ts";
import type { HarnessClientActionRequester } from "../client-actions/coordinator.ts";
import type { HarnessAssignedPiece } from "../contracts/assigned-piece.ts";
import type { HarnessDocsCorpus } from "../docs-corpus/corpus.ts";
import type {
  HarnessResearchHandleValue,
  HarnessResearchRunSummary,
} from "../contracts/research.ts";
import type { HarnessPatternRef } from "../contracts/pattern-refs.ts";
import type { HarnessInputCell } from "../contracts/input-cells.ts";
import type { HarnessWellKnownGrant } from "../contracts/well-known-grants.ts";
import type { HarnessResearchRunner } from "../research/runner.ts";
import type {
  HarnessDocumentReferentDraft,
  HarnessHandleTable,
} from "../contracts/handle-table.ts";
import type { HarnessFabricSession } from "../fabric-session.ts";
import type { openProbeRuntime } from "../pattern-index/probe-runtime.ts";
import type { PatternIndexLedger } from "../pattern-index/ledger.ts";
import type { SkillsShAcquisitionClient } from "../skills-sh/acquisition.ts";
import type { SkillsShSearchClient } from "../skills-sh/search-client.ts";
import type {
  HarnessToolDescriptor,
  HarnessToolEffectClass,
} from "../contracts/tool-descriptor.ts";
import type { ToolOutputId } from "../contracts/tool-result.ts";
import type { HarnessLoomAuthoringConfig } from "../loom-authoring.ts";
import type {
  HarnessLoomCommandsConfig,
  LoomCommandCatalogSource,
} from "../loom-commands.ts";
import type { HarnessLoomRetrievalConfig } from "../loom-retrieval.ts";
import type { ProcessRunner } from "../sandbox/process-runner.ts";
import type {
  SandboxRuntime,
  SandboxRuntimeDescription,
} from "../sandbox/types.ts";

export interface HarnessToolContext {
  runId: string;
  cfcEnforcementMode: CfcEnforcementMode;

  /**
   * Whether the policy gate would admit a side effect on this call, decided
   * as it decides a side-effect tool's. A tool classed as a read that can
   * cause one only on some inputs asks this before causing it; a call made
   * outside the prompt loop leaves it absent, which admits none.
   */
  sideEffectsAuthorized?: boolean;
  skillRegistry?: HarnessSkillRegistry;
  skillActivations?: HarnessSkillActivations;
  allowSkillScripts?: boolean;
  allowedSkillScripts?: readonly HarnessAllowedSkillScript[];
  skillScriptExecutionTarget: HarnessSkillScriptExecutionTarget;
  browserAccess?: HarnessBrowserAccessLease;

  /**
   * The browser host attached to the run, when one is: the `browser` tool
   * executes every action in its session rather than through the Browser
   * Access lease, and a value a handle resolves to reaches a page as a handle
   * value, which the host keeps out of later observations.
   */
  browserHost?: HarnessBrowserHost;

  /**
   * What the run may do in a browser host's sessions, when it has any: its
   * role in agent browsing, the sessions it may address, and the answer a
   * browsing subagent owes.
   */
  browsing?: BrowsingAccess;

  /**
   * Starts a browsing subagent and settles when it finishes. Undefined for an
   * invocation outside a prompt loop, which has no model to spend.
   */
  runBrowsingAgent?: RunBrowsingAgent;

  /**
   * Reads a need's value at the site it names, in a reading run (CFC BD36),
   * and settles when the run ends. Undefined outside a prompt loop, and for a
   * run that may not start one.
   */
  runReadingRun?: RunReadingRun;

  /**
   * How a job's agent starts browsing runs (CFC BD33), when its job may: the
   * job's browsing scope and the prompt loop's means of running one.
   */
  browsingStart?: BrowsingStartContext;

  /**
   * The models the checker agents of a blind action may run on, one for each
   * model family the run's provider offers, the run's own first.
   */
  browsingCheckerModels?: readonly string[];

  /**
   * Origins a value materialized from a handle may be sent to. Absent or
   * empty means none: materialization is default-deny by destination, and a
   * tool that would send a handle's value somewhere refuses rather than
   * asking the model where it meant.
   */
  handleValueOrigins?: readonly string[];

  /**
   * The run's handle table, as it stands at the invocation. Undefined until
   * the run mints its first handle. `describe_handle` reads it directly, and
   * value-handle consumers use it to prove membership and enforce entry
   * capabilities. Ordinary tool inputs see general tokens resolved to
   * addresses by the prompt loop; restricted tokens remain opaque.
   */
  handleTable?: HarnessHandleTable;

  /**
   * The references granted to the run, each already a general handle in
   * {@link handleTable}. A grant pairs its token with a name a model may be
   * handed, which is what lets a tool say which handle is which without
   * describing every one.
   */
  wellKnownGrants?: readonly HarnessWellKnownGrant[];

  /**
   * The run's trusted Fabric session, lazy and cached by the engine.
   * Undefined when the run has no fabric session configured, which also
   * keeps `run_pattern` and `acquire_skill` out of the tool surface.
   */
  getFabricSession?: () => Promise<HarnessFabricSession>;

  /** Host-configured deployment target, without its identity key path. */
  fabricSessionTarget?: {
    /** Toolshed API base URL for the run. */
    apiUrl: string;

    /** Configured space name or DID for the run. */
    space: string;
  };

  /**
   * Opens the render gate's probe runtime; `openProbeRuntime` by default. A
   * test replaces it to see what the gate opens the probe under.
   */
  openProbeRuntime?: typeof openProbeRuntime;

  /**
   * The run's pattern-index client, lazy and cached by the engine.
   * Undefined when the run has no pattern index configured, which also keeps
   * `search_patterns` and `record_feedback` out of the tool surface and
   * `run_pattern`'s `patternId` argument unusable.
   */
  getPatternIndexClient?: () => Promise<PatternIndexClient>;

  /**
   * The run's documentation corpus, lazy and cached by the engine. Undefined
   * when the run configures no corpus root.
   */
  getDocsCorpus?: () => Promise<HarnessDocsCorpus>;

  /**
   * Runs one bounded Common Fabric research loop on the trusted host side.
   * Undefined for an invocation outside a prompt loop, which has no model to
   * spend.
   */
  runResearch?: HarnessResearchRunner;

  /** Prior admitted kits retained by this run for follow-up and delegation. */
  researchRuns?: readonly HarnessResearchRunSummary[];

  /** Current user goal supplied by the host, independent of the research question. */
  researchGoal?: string;

  /** Existing CFC label on a research task and its accumulated model context. */
  researchTaskCfcLabel?: IFCLabel;

  /**
   * The label of this tool call's input: the prompt slot's influence joined
   * with everything the run's model context has observed, which is what a
   * model-authored argument can carry. Absent when neither carries a label.
   */
  toolInputCfcLabel?: IFCLabel;

  /**
   * Whether the label of what the run's calls carry is known: the host
   * declared the prompt's (`LoomRunManifestCfc.promptConfidentiality`) and
   * nothing reached the model under an assumed label
   * (`harnessCfcModelContextLabelAssumed`).
   */
  cfcLabelKnown?(): boolean;

  /**
   * Whether something reached the run's model under an assumed label
   * (`harnessCfcModelContextLabelAssumed`), so that `toolInputCfcLabel` is
   * only what is known of the label of what the run's calls carry.
   */
  cfcLabelAssumed?(): boolean;

  /** Pattern attachments resolved by the host before the first model turn. */
  patternRefs?: readonly HarnessPatternRef[];

  /** Explicit input-cell attachments established for the calling run. */
  inputCells?: readonly HarnessInputCell[];

  /** Retains a successful naming receipt for the next session turn. */
  recordAssignedPiece?(piece: HarnessAssignedPiece): void;

  /** Adds one admitted kit and its trusted records to durable run state. */
  recordResearchRun?(run: HarnessResearchRunSummary): void | Promise<void>;

  /** Counts a bounded research call that returned no implementation kit. */
  recordResearchFailure?(): void | Promise<void>;

  /**
   * The run's skills.sh discovery client, lazy and cached by the engine.
   * Undefined when no remote skill registry is configured, which also keeps
   * `search_skills` out of the tool surface.
   */
  getSkillsShSearchClient?: () => Promise<SkillsShSearchClient>;

  /**
   * The run's host-side pinned acquisition client. Undefined when external
   * skill acquisition is not configured, which keeps `acquire_skill` absent.
   */
  getSkillsShAcquisitionClient?: () => Promise<SkillsShAcquisitionClient>;

  /**
   * Mints the sole capability that may enter delegate_task.skillHandle,
   * recording where the caller fetched the value from. The provenance is
   * mandatory because the mint is reachable only from the acquisition step,
   * which always knows it, and an entry without it could name no commit when
   * the handle is later delegated.
   */
  mintSkillContextHandle?(
    ref: string,
    acquisition: HarnessSkillAcquisition,
  ): Promise<string>;

  /**
   * Whether a pattern the model authored and ran successfully is published
   * back to the index. Absent or `false` makes the run a reader of the index
   * only; the client is still there, since a run that does not publish still
   * searches, runs, and votes.
   */
  patternIndexPublishEnabled?: boolean;

  /**
   * Whether a successful authored pattern is offered to search immediately.
   * Absent or `false` records it without making it discoverable.
   */
  patternIndexPublishDiscoverable?: boolean;

  /**
   * `"agent"` when the run is a person's own agent making patterns for them
   * (`HarnessPatternIndexConfig.origin`); absent for any other run.
   */
  patternIndexOrigin?: "agent";

  /**
   * Where this run's writes to the pattern index go: a pattern it authored is
   * held there until the session ends, so search is offered one candidate per
   * capability while the index still records every iteration, and a report
   * about an indexed pattern it ran is sent from there — see
   * `pattern-index/ledger.ts`. Absent when the run has no index, and absent
   * for a tool invoked outside the engine, which neither publishes nor
   * reports.
   */
  patternIndexLedger?: PatternIndexLedger;

  /**
   * What this run was asked to do, in the words it was asked in. A published
   * pattern carries it as the request it answers, which is what the index
   * ranks a later search against. Absent when the run has no such text.
   */
  taskText?: string;

  /**
   * The prompt loop's run-level abort signal, when the invocation came
   * through the loop. The only cancellation source a tool may honor, with
   * one exception: `weaver_action` waits on a person and is bounded by the
   * host's idle timeout as well. Tools are free to ignore it.
   */
  signal?: AbortSignal;

  /**
   * The host's door for asking the person's client to act and waiting for
   * the answer. Absent unless the host opted this run in, and always absent
   * from a subagent.
   */
  requestClientActions?: HarnessClientActionRequester;

  /** The service owned by this root author job. */
  previewService?: Promise<PreviewService>;

  sandbox: SandboxRuntime;

  /**
   * Builds the runtime of one sealed call, whose every channel out is off;
   * absent where the run cannot build one. The caller closes what it gets.
   */
  sealedSandboxRuntime?: () => SandboxRuntime;
  hostProcessRunner: ProcessRunner;

  /** Host-owned Loom command routing, absent when the run has no grant. */
  loomAuthoring?: HarnessLoomAuthoringConfig;

  /** Host-owned Loom retrieval routing, absent when the run has no grant. */
  loomRetrieval?: HarnessLoomRetrievalConfig;

  /** Host-owned command endpoint, absent when the run has no grant. */
  loomCommands?: HarnessLoomCommandsConfig;

  /**
   * The run's command catalog, read from the host on first use and held by
   * the engine for the run, which both command tools share. Absent without
   * {@link loomCommands}; a context built outside the engine may leave it
   * out too, and the command tools then read the host's catalog for each
   * call.
   */
  loomCommandCatalog?: LoomCommandCatalogSource;

  /**
   * Registers content a tool observed as a referent the run holds, and
   * returns its token. Absent outside a run that keeps a handle table.
   */
  mintReferentHandle?(referent: HarnessDocumentReferentDraft): Promise<string>;

  /**
   * Registers an admitted research kit's content as the research referent
   * the run holds, under the kit's label, and returns its token. The research
   * tool's admission is its caller. Absent outside a run that keeps a handle
   * table.
   */
  mintResearchHandle?(
    value: HarnessResearchHandleValue,
    label: IFCLabel,
  ): Promise<string>;

  /** Opt-in host return channel; false reports a recoverable publication failure. */
  reportProgress?: (message: string) => Promise<void | boolean>;

  /**
   * Where the run's structured result goes, absent when the run was
   * configured with no schema. `record` writes a validated value where the
   * file-based path leaves one, and reports whether it replaced an earlier
   * one.
   */
  structuredResult?: {
    schema: JSONSchema;
    record(value: unknown): Promise<{ replaced: boolean }>;
  };

  /**
   * The run's observation ceiling: the fabric session's read ceiling, met
   * with the run manifest's where one names any. A tool that admits values
   * from outside the fabric — Loom rows — measures their labels against it
   * before they enter model context. Absent is no ceiling, which admits
   * every readable label.
   */
  cfcReadMaxConfidentiality?: readonly CfcConfClause[];

  /**
   * The caveat kinds the run's observation policy admits beside that ceiling,
   * from any source (CFC §18.3). Loom rows are measured against both
   * (`clausesOutsideObservationBound`).
   */
  cfcReadCaveatKinds?: readonly string[];
  currentDir: string;
  workspaceHostPath?: string;
  resolvePath(path: string): string;
  resolveHostPath(path: string): string;
  resolveHostRootPath(path: string): string;
  isHostPathWithinWorkspace(path: string): Promise<boolean>;
  isHostPathWithinArtifactRoot(
    path: string,
    options?: { allowMissing?: boolean },
  ): Promise<boolean>;

  /**
   * Host directory for image-attachment snapshots (under the artifact
   * root). Undefined when the run has no artifact store; attachments then
   * stay locked to their source file's bytes.
   */
  imageAttachmentSnapshotDir?: string;

  setCurrentDir(path: string): void;
  nextOutputId(toolId: string): ToolOutputId;
  now(): string;
  recordSkillResourceRead(read: HarnessSkillResourceRead): Promise<void>;

  /**
   * Records a picture `web_fetch` saved, where the host asked for a record
   * of them. Settles once the record is written; a call outside an engine
   * leaves it absent.
   */
  recordWebFetchPicture?(record: WebFetchPictureRecord): Promise<void>;
  recordSkillScriptExecution(
    execution: HarnessSkillScriptExecution,
  ): Promise<void>;

  /**
   * Writes one acquired skill's scripts where a run holding its handle can
   * execute them, and records where they went. Absent for a run that can
   * write no artifacts, which acquires instructions and no script.
   *
   * @throws Error when a mount of this run's sandbox covers the directory,
   * since a script the acquiring run can read is one its planner can read.
   */
  materializeAcquiredSkill?(options: {
    registryId: string;
    commitSha: string;
    scripts: readonly {
      path: string;
      bytes: Uint8Array;
      valueDigest: string;
    }[];
  }): Promise<HarnessAcquiredSkill>;

  /** The skills this run has acquired scripts for, as it stands. */
  acquiredSkills?: readonly HarnessAcquiredSkill[];

  createCfcInvocationContext(options: {
    toolId: string;
    toolOutputId?: ToolOutputId;
    operation: HarnessCfcInvocationOperation;
    cwd: string;
    command?: string;
    argv?: readonly string[];
    args?: readonly string[];
    stdin?: string | Uint8Array;
    env?: Record<string, string>;
    cfcInputLabels?: CfcLabelView;
    cfcInputLabelPaths?: readonly HarnessCfcInvocationInputLabelPath[];
    cfcPromptSlotInputLabelPaths?:
      readonly HarnessCfcInvocationInputLabelPath[];
    cfcModelContextInputLabelPaths?:
      readonly HarnessCfcInvocationInputLabelPath[];
  }): Promise<HarnessCfcInvocationContext>;
}

/** What about a run decides the descriptor a tool offers it. */
export interface HarnessToolRun {
  cfcEnforcementMode: CfcEnforcementMode;

  /** Whether a browser host carries out the run's browser actions. */
  browserHost?: boolean;

  /**
   * The schema of the answer a browsing subagent owes, which the `answer`
   * tool tells its model.
   */
  answerSchema?: TypedAnswerSchema;

  /**
   * The JSON Schema of the answer a finder owes, which takes the place of
   * {@link answerSchema} for it.
   */
  answerJsonSchema?: JSONSchema;

  /** The subagent profiles the run may delegate to. */
  subagentProfiles?: readonly HarnessSubagentProfile[];
}

export interface HarnessToolDefinition<Input = unknown, Output = unknown> {
  descriptor: HarnessToolDescriptor;

  /**
   * The descriptor a run on this sandbox runtime offers the model, for a
   * tool whose inputs depend on what the runtime can do in this run. A tool
   * without it offers `descriptor` to every run. Everything that is not the
   * model's view of the tool (its id, its effect class) is read from
   * `descriptor`.
   */
  descriptorForRuntime?(
    runtime: SandboxRuntimeDescription,
    run: HarnessToolRun,
  ): HarnessToolDescriptor;

  /**
   * The effect class of one call, for a tool whose effect depends on its
   * input. Policy gates and records the call under this class instead of
   * `descriptor.effectClass`, so a call that reaches outside the run is
   * authorized as one even when the tool's ordinary calls are reads. A tool
   * without it has the descriptor's class for every call.
   */
  effectClassOf?(
    input: Record<string, unknown>,
    context: HarnessToolContext,
  ): HarnessToolEffectClass | Promise<HarnessToolEffectClass>;

  /**
   * The label of the place one call writes into, for a tool whose writes
   * land where a host declares a label: its confidentiality is the most a
   * written value may carry, its integrity what a value must carry. Policy
   * admits a `write` the prompt slot alone would not when the run's label
   * fits it. `undefined` when any part of the call writes somewhere that
   * declares no label; a tool without it declares none for any call.
   */
  sinkOf?(
    input: Record<string, unknown>,
    context: HarnessToolContext,
  ): Promise<HarnessToolSink | undefined>;

  invoke(context: HarnessToolContext, input: Input): Promise<Output>;
}

/** The label a call's writes land under (see `HarnessToolDefinition.sinkOf`). */
export interface HarnessToolSink {
  confidentiality: readonly CfcConfClause[];
  integrity: readonly CfcAtom[];
}

export const createUnimplementedToolError = (toolId: string): Error =>
  new Error(`${toolId} is not implemented yet`);
