/** Isolated model runs and their labeled return paths to the job agent. */
import type { BrowsingAccess } from "./browsing/access.ts";
import {
  type BrowsingAgentOutcome,
  type BrowsingAgentSpec,
  receiptQuestionOf,
} from "./browsing/agents.ts";
import {
  BROWSING_AGENT_GUIDANCE,
  BROWSING_MAIN_GUIDANCE,
  BROWSING_RUN_SYSTEM_PROMPT,
  READING_RUN_GUIDANCE,
  READING_RUN_SYSTEM_PROMPT,
} from "./browsing/guidance.ts";
import { STATED_NEED } from "./browsing/needs.ts";
import {
  readingNeedText,
  type ReadingRunOutcome,
  type ReadingRunSpec,
  ReadingSlot,
  readingTaskText,
} from "./browsing/reading.ts";
import type { BrowsingSessions } from "./browsing/sessions.ts";
import type {
  BrowsingRunOutcome,
  BrowsingRunRecord,
  BrowsingRunSpec,
  BrowsingStarter,
} from "./browsing/starter.ts";
import {
  browsingCeilingOf,
  browsingHoldsMaterialRisk,
  browsingInertLabel,
  browsingResultConfidentiality,
  joinClauses,
} from "./cfc-browsing.ts";
import type { HarnessTranscriptMessage } from "./contracts/transcript.ts";
import type { CfcConfClause, IFCLabel } from "./labels.ts";
import type { HarnessLoomCommandsConfig } from "./loom-commands.ts";
import { agentAccess, type Observation, Role } from "./roles.ts";
import type { Descriptor } from "./tools/types.ts";

/** The host opens a fresh model session and binds its tool endpoint to call. */
export interface ModelRun {
  run: string;
  role: BrowsingAccess["role"] | "reading";
  system: string;
  task: string;
  tools: Descriptor[];
  model?: string;
  maxModelTurns?: number;
  label: IFCLabel;
  history?: HarnessTranscriptMessage[];
}

/** The position comes from the harness log entry that contains the call. */
export type Call = (
  name: string,
  input: unknown,
  responsePosition?: number,
) => Promise<Observation>;

/** A confirmed model failure is distinct from losing the trusted host. */
export class ModelFailure extends Error {}

/** Only a main agent can finish with prose. */
export interface RunHost {
  run(
    spec: ModelRun,
    call: Call,
    signal: AbortSignal,
  ): Promise<string | undefined>;
  search?: HarnessLoomCommandsConfig;
  checkerModels?: readonly string[];
}

const now = () => new Date().toISOString();
const id = () => crypto.randomUUID();

/** A separate label and capability for each child of this job. */
export class Runs {
  readonly #host: RunHost;
  #previous?: BrowsingRunRecord;
  constructor(host: RunHost, previous?: BrowsingRunRecord) {
    this.#host = host;
    this.#previous = previous;
  }
  get previous() {
    return this.#previous;
  }

  async #run(
    access: BrowsingAccess,
    site: string | null | undefined,
    held: CfcConfClause[],
    spec: Omit<ModelRun, "tools" | "label">,
    signal: AbortSignal,
    history?: HarnessTranscriptMessage[],
  ) {
    const { sessions } = access;
    const stop = new AbortController();
    const lifetime = AbortSignal.any([signal, stop.signal]);
    const role = new Role(access, site, held, (pc) => ({
      runId: spec.run,
      signal: lifetime,
      now,
      nextOutputId: id,
      toolInputCfcLabel: { confidentiality: pc },
      cfcLabelAssumed: () => false,
      browsing: access,
      loomCommands: this.#host.search,
      browsingCheckerModels: this.#host.checkerModels,
      runBrowsingAgent: (agent) =>
        this.agent(sessions, agent, spec.run, pc, lifetime),
      runReadingRun: (read) => this.read(sessions, read, spec.run, lifetime),
    }));
    if (!role.admitted) throw new Error("The prompt exceeds the role ceiling");
    const calls = new Set<Promise<Observation>>();
    const invoke: Call = async (name, input, position) => {
      const record = (view: unknown) => {
        if (!history) return;
        const call = id();
        history.push({
          role: "assistant",
          content: "",
          toolCalls: [{
            type: "function",
            id: call,
            function: { name, arguments: JSON.stringify(input) },
          }],
        }, {
          role: "tool",
          toolName: name,
          toolCallId: call,
          content: JSON.stringify(view),
        });
      };
      try {
        const result = await role.call(name, input, position);
        record(result.view);
        return result;
      } catch (error) {
        if (signal.aborted && error === signal.reason) {
          record({
            status: "interrupted",
            message: "The effect is unknown. Do not repeat this action.",
          });
        }
        throw error;
      }
    };
    try {
      signal.throwIfAborted();
      const text = await this.#host.run({
        ...spec,
        label: { confidentiality: [...held] },
        tools: role.descriptors,
      }, (name, input, position) => {
        const pending = invoke(name, input, position);
        calls.add(pending);
        pending.then(() => calls.delete(pending), () => {
          calls.delete(pending);
          stop.abort();
        });
        return pending;
      }, lifetime);
      lifetime.throwIfAborted();
      if (role.active || calls.size) {
        throw new Error("A model finished during a tool call");
      }
      return text;
    } finally {
      role.close();
      stop.abort();
      await Promise.allSettled(calls);
    }
  }

  /** The caller's context and everything the question shows travel together. */
  async agent(
    sessions: BrowsingSessions,
    spec: BrowsingAgentSpec,
    parent: string,
    context: readonly CfcConfClause[],
    signal: AbortSignal,
  ): Promise<BrowsingAgentOutcome> {
    const access = agentAccess(sessions, spec);
    if (access.role === "main") throw new Error("Expected a browsing subagent");
    const { answer } = access;
    const site = spec.role === "consent-checker"
      ? spec.site
      : "session" in spec && spec.session
      ? sessions.session(spec.session)?.site
      : null;
    const held = [...context];
    joinClauses(held, spec.shown ?? []);
    const run = id();
    if (!sessions.admits(browsingCeilingOf(spec.role, site), held)) {
      return { id: run, status: "no-answer", confidentiality: [] };
    }
    const role = spec.role;
    const guidance = "scrolls" in spec && spec.scrolls ? "logged-in" : role;
    const system = [
      "You are a browsing subagent in a fresh context. Only your task tells you about the conversation that started you.",
      ...BROWSING_AGENT_GUIDANCE[guidance],
    ].join("\n");
    const task = "schema" in spec && role !== "finder"
      ? spec.question + "\nAnswer schema\n" + JSON.stringify(spec.schema)
      : spec.question;
    const schema = spec.role === "finder" ? spec.need.schema : answer.schema;
    await sessions.receipt({
      type: "subagent",
      at: now(),
      run: parent,
      id: run,
      role,
      session: "session" in spec ? spec.session : undefined,
      question: receiptQuestionOf(spec),
      schema,
      label: { confidentiality: [...held] },
    });
    await this.#run(access, site, held, {
      run,
      role,
      task,
      system,
      maxModelTurns: 32,
      model: "model" in spec ? spec.model : undefined,
    }, signal);

    const outcome: BrowsingAgentOutcome = answer.answer === undefined
      ? { id: run, status: "no-answer", confidentiality: held }
      : {
        id: run,
        status: "answered",
        value: answer.answer.value,
        confidentiality: held,
      };
    // Only answers to the main agent's questions may include a value.
    // A finder sees private candidates and checkers see private instructions.
    const visible =
      (role === "research" || role === "logged-in" || role === "reader") &&
      sessions.admits(browsingCeilingOf("main"), held);
    await sessions.receipt({
      type: "answer",
      at: now(),
      run: parent,
      subagent: run,
      status: outcome.status,
      ...(visible && outcome.status === "answered"
        ? { value: outcome.value }
        : {}),
      label: { confidentiality: [...held] },
    });
    return outcome;
  }

  /** Only the labeled main history may continue in this browsing scope. */
  async main(
    starter: BrowsingStarter,
    spec: BrowsingRunSpec,
    signal: AbortSignal,
  ): Promise<BrowsingRunOutcome> {
    const sessions = starter.sessions;
    const held = [...spec.confidentiality];
    if (spec.earlier) {
      joinClauses(held, spec.earlier.modelContext.label.confidentiality);
    }
    const history = [...spec.earlier?.transcript ?? []];
    const task = spec.task;
    const run = id();
    const system = [BROWSING_RUN_SYSTEM_PROMPT, BROWSING_MAIN_GUIDANCE].join(
      "\n",
    );
    starter.noteMain(() => ({ confidentiality: [...held] }));
    history.push({ role: "user", content: task });
    let answer;
    try {
      answer = await this.#run(
        { role: "main", sessions },
        null,
        held,
        { run, system, task, role: "main", history: spec.earlier?.transcript },
        signal,
        history,
      );
    } catch (error) {
      if (!signal.aborted || error !== signal.reason) throw error;
    }
    if (answer?.trim()) history.push({ role: "assistant", content: answer });
    this.#previous = {
      transcript: history,
      modelContext: {
        type: "cf-harness.cfc-model-context",
        version: 1,
        updatedAt: now(),
        observations: [],
        label: { confidentiality: [...held] },
      },
    };
    if (signal.aborted) return { status: "interrupted", confidentiality: held };
    return answer?.trim()
      ? { status: "answered", answer, confidentiality: held }
      : { status: "no-answer", confidentiality: held };
  }

  /** A reading run owns a temporary scope even if opening its page fails. */
  async read(
    parent: BrowsingSessions,
    spec: ReadingRunSpec,
    owner: string,
    signal: AbortSignal,
  ): Promise<ReadingRunOutcome> {
    const { need } = spec;
    const site = need.at.site;
    const scope = "reading-" + id();
    const sessions = parent.readingScope(scope, spec.consentEnds);
    const run = id();
    const session = sessions.newSessionName("locked-down");
    const what = browsingHoldsMaterialRisk(spec.taskLabel)
      ? sessions.mintRef({
        kind: "value",
        value: need.what,
        content: readingNeedText(need),
        description: "what the need asks for, and its form",
        confidentiality: spec.taskLabel,
        release: { site, by: STATED_NEED, intentId: spec.intentId },
      })
      : undefined;
    const slot = new ReadingSlot(site, spec.taskLabel, what);
    const task = readingTaskText(need, spec.schema, session, what);
    const held = browsingInertLabel(spec.taskLabel).confidentiality ?? [];
    const observed: CfcConfClause[] = [];
    let outcome: ReadingRunOutcome = { id: run, status: "failed", observed };
    try {
      const opened = await sessions.perform(session, {
        action: "session-open",
        kind: "locked-down",
        url: site + "/",
      }, signal);
      if (opened.status !== "ok" || sessions.session(session)?.site !== site) {
        joinClauses(
          observed,
          browsingResultConfidentiality(opened.page?.sites ?? [site], []),
        );
        return outcome;
      }
      const system = [READING_RUN_SYSTEM_PROMPT, READING_RUN_GUIDANCE].join(
        "\n",
      );
      try {
        await this.#run({ role: "main", sessions, reading: slot }, site, held, {
          run,
          system,
          task,
          role: "reading",
        }, signal);
      } catch (error) {
        if (signal.aborted || !(error instanceof ModelFailure)) throw error;
        return outcome;
      }
      outcome = slot.given
        ? { id: run, status: "found", ...slot.given, observed }
        : { id: run, status: "none", observed };
      return outcome;
    } finally {
      joinClauses(observed, slot.withoutTask(held));
      joinClauses(observed, slot.given?.confidentiality ?? []);
      await sessions.closeAll();
      const label = [...spec.taskLabel];
      joinClauses(label, observed);
      await parent.receipt({
        type: "reading",
        at: now(),
        run: owner,
        id: run,
        scope,
        site,
        need,
        task,
        evidence: [spec.evidence],
        outcome: outcome.status,
        label: { confidentiality: label },
      });
    }
  }
}
