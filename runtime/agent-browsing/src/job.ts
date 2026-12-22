/** The trusted job boundary for a Weaver-hosted browsing conversation. */
import { isObjectNotArray } from "@commonfabric/js-values/types";

import { mainBrowsingAccess } from "./browsing/access.ts";
import { consentVerdictOf } from "./browsing/agents.ts";
import { BROWSING_STARTER_GUIDANCE } from "./browsing/guidance.ts";
import {
  declaresBrowsingScopes,
  declaresBrowsingSessions,
} from "./browsing/host-sessions.ts";
import { MAX_TASK_RELEASES } from "./browsing/needs.ts";
import { MemoryScopeRecord } from "./browsing/scope-record.ts";
import { BrowsingStarter, continuableRun } from "./browsing/starter.ts";
import { browsingCeilingOf, joinClauses } from "./cfc-browsing.ts";
import {
  type HarnessBrowserHost,
  isBrowserHostSessionName,
  isBrowserHostSite,
  isHttpsSite,
} from "./contracts/browser-host.ts";
import type { BrowsingReceipt } from "./contracts/browsing-receipt.ts";
import type { HarnessTranscriptMessage } from "./contracts/transcript.ts";
import { type CfcConfClause, parseIfcLabel } from "./labels.ts";
import { type RunHost, Runs } from "./runs.ts";
import { startBrowsingTool } from "./tools/start-browsing.ts";

/** Trusted callbacks are bound to a single authenticated job by the runner. */
export interface JobHost extends RunHost {
  browser: HarnessBrowserHost;
  receipt(receipt: BrowsingReceipt): Promise<void>;
}

function text(value: unknown): string {
  if (typeof value !== "string" || !value.trim()) {
    throw new Error("Missing job identity or words");
  }
  return value;
}

function clauses(label: unknown) {
  const { confidentiality } = parseIfcLabel(label);
  if (!confidentiality) throw new Error("Missing confidentiality");
  return confidentiality;
}

function history(value: unknown): HarnessTranscriptMessage[] {
  if (!Array.isArray(value)) throw new Error("Missing browsing history");
  return value.map((m) => {
    if (!isObjectNotArray(m) || typeof m.content !== "string") {
      throw new Error("Invalid message");
    }
    if (
      m.turnLocal !== undefined && (m.role !== "user" || m.turnLocal !== true)
    ) {
      throw new Error("Invalid turn-local message");
    }
    const content = m.content;
    switch (m.role) {
      case "user":
        return {
          role: "user",
          content,
          ...(m.turnLocal === true ? { turnLocal: true as const } : {}),
        };
      case "assistant": {
        if (m.toolCalls === undefined) return { role: "assistant", content };
        if (!Array.isArray(m.toolCalls)) throw new Error("Missing tool calls");
        return {
          role: "assistant",
          content,
          toolCalls: m.toolCalls.map((c) => {
            if (
              !isObjectNotArray(c) || !isObjectNotArray(c.function)
            ) throw new Error("Invalid call");
            return {
              type: "function",
              id: text(c.id),
              function: {
                name: text(c.function.name),
                arguments: text(c.function.arguments),
              },
            };
          }),
        };
      }
      case "tool":
        return {
          role: "tool",
          content,
          toolName: text(m.toolName),
          toolCallId: text(m.toolCallId),
        };
      default:
        throw new Error("Invalid history role");
    }
  });
}

/** One consent lifetime. A checkpoint never carries consent or a held value. */
export class BrowsingJob {
  readonly #grant = new AbortController();
  readonly #scope = new AbortController();
  readonly #record = new MemoryScopeRecord();
  readonly #starter: BrowsingStarter;
  readonly #runs: Runs;
  readonly #id: string;
  readonly #seen = new Set<string>();
  readonly #held: CfcConfClause[] = [];
  #active?: AbortController;
  #closed = false;
  #failed = false;
  #receiptFailed = false;

  constructor(options: unknown, host: JobHost) {
    if (
      !isObjectNotArray(options) ||
      !declaresBrowsingSessions(options.browserHost) ||
      options.taskRole !== "direct-command" ||
      typeof options.givenMore !== "boolean"
    ) throw new Error("Job cannot host browsing");
    const person = text(options.person);
    const browsingScope = text(options.browsingScope);
    const task = text(options.task);
    this.#id = text(options.job);
    const authorizedBy = options.authorizedBy === undefined
      ? undefined
      : text(options.authorizedBy);
    const grant = options.grant;
    if (
      grant !== undefined && (!isObjectNotArray(grant) || grant.text !== task)
    ) throw new Error("Standing grant mismatch");
    const checkpoint = options.checkpoint;
    if (checkpoint !== undefined) {
      if (
        !isObjectNotArray(checkpoint) || checkpoint.person !== person ||
        checkpoint.browsingScope !== browsingScope ||
        checkpoint.labelAssumed !== false ||
        !Array.isArray(checkpoint.sessions)
      ) throw new Error("Wrong browsing scope");
      this.#record.join(undefined, clauses(checkpoint.label));
      for (const item of checkpoint.sessions) {
        if (
          !isObjectNotArray(item) || !isBrowserHostSessionName(item.name) ||
          !isBrowserHostSite(item.site) || !isHttpsSite(item.site)
        ) throw new Error("Invalid locked session");
        this.#record.opened({ name: item.name, site: item.site });
        this.#record.join(item.name, clauses(item.label));
      }
    }
    const main = mainBrowsingAccess(host.browser, {
      person,
      browsingScope,
      authorizedBy,
      standingGrants: grant === undefined
        ? []
        : [{ want: text(grant.want), text: task }],
      readingScopes: declaresBrowsingScopes(options.browserHost),
      scopeRecord: this.#record,
      scopeEnds: this.#scope.signal,
      standingGrantEnds: this.#grant.signal,
      onReceipt: async (r) => {
        const confidentiality = [...r.label?.confidentiality ?? []];
        joinClauses(
          confidentiality,
          this.#starter.mainLabel?.confidentiality ?? this.#held,
        );
        try {
          await host.receipt({ ...r, label: { ...r.label, confidentiality } });
        } catch (error) {
          // A withdrawn model can stop awaiting a tool before its receipt settles.
          this.#receiptFailed = true;
          this.close();
          throw error;
        }
      },
    }, task);
    if (!main) throw new Error("Missing consent");
    const { sessions } = main;
    this.#starter = new BrowsingStarter({
      sessions,
      words: sessions.referenceCards(task, true),
      givenMore: options.givenMore || checkpoint !== undefined,
    });
    let previous;
    if (isObjectNotArray(checkpoint) && checkpoint.history !== undefined) {
      const held = clauses(checkpoint.historyLabel);
      const count = checkpoint.needs;
      if (
        typeof count !== "number" || !Number.isInteger(count) || count < 0 ||
        count > MAX_TASK_RELEASES ||
        !sessions.admits(browsingCeilingOf("main"), held)
      ) throw new Error("Cannot continue this browsing run");
      for (let i = 0; i < count; i++) sessions.needs.claimTaskNeed();
      previous = continuableRun({
        runState: {
          browses: sessions.task,
          cfcModelContext: {
            label: { confidentiality: held },
            type: "cf-harness.cfc-model-context",
            version: 1,
            observations: [],
            updatedAt: new Date().toISOString(),
          },
        },
        transcript: history(checkpoint.history),
      }, sessions.task);
      if (!previous?.transcript.length) throw new Error("Empty history");
    }
    this.#runs = new Runs(host, previous);
  }

  /** The parent receives just the starter tool and the consented, masked text. */
  get opening() {
    return {
      task: this.#starter.latestWords,
      guidance: BROWSING_STARTER_GUIDANCE,
      tools: [startBrowsingTool.descriptor],
    };
  }

  /** An unfinished action can still change both the session and its label. */
  checkpoint() {
    return this.#active ? null : this.#snapshot();
  }

  #snapshot() {
    if (this.#failed || this.#scope.signal.aborted) return null;
    const record = this.#record;
    const { sessions } = this.#starter;
    const previous = this.#runs.previous;
    return {
      ...sessions.task,
      labelAssumed: false,
      label: { confidentiality: record.labelOf(undefined) },
      sessions: record.sessions().map((s) => ({
        ...s,
        label: { confidentiality: record.labelOf(s.name) },
      })),
      history: previous?.transcript,
      historyLabel: previous?.modelContext.label,
      needs: sessions.needs.taskNeeds,
    };
  }

  /** Only the owner's display may resolve a passage. */
  passages(answer: string) {
    return this.#starter.sessions.passagesIn(answer).map((
      { ref, site, text, confidentiality, observed, address, labelAssumed },
    ) => ({
      ref,
      site,
      text,
      label: { confidentiality, integrity: observed ? [observed] : undefined },
      labelAssumed: labelAssumed === true,
      address: address
        ? {
          url: address.url,
          label: { confidentiality: address.confidentiality },
        }
        : undefined,
    }));
  }

  /** Mask surrounding context without granting authority over it. */
  mask(words: string) {
    return this.#starter.sessions.referenceCards(words, false);
  }

  /** A withdrawn want cannot restore a grant to a running job. */
  revoke(endScope: boolean) {
    this.#grant.abort();
    if (endScope) this.#scope.abort();
  }

  /** Stop the active request without changing the person's consent. */
  interrupt() {
    this.#active?.abort();
  }

  /** Stop a running child before delivering the person's next words. */
  message(words: string, authorizedBy?: string) {
    if (this.#closed) throw new Error("Closed job");
    this.interrupt();
    return this.#starter.noteMessage(
      text(words),
      authorizedBy === undefined ? undefined : text(authorizedBy),
    );
  }

  /** End the job. The Weaver detach ends the job's read-only sessions. */
  close() {
    this.#closed = true;
    if (this.#active) this.#failed = true;
    this.#active?.abort();
  }

  /** The runner supplies the complete label of the starter's prior observations. */
  async start(request: unknown) {
    if (
      this.#closed || this.#active || !isObjectNotArray(request) ||
      request.labelAssumed !== false ||
      typeof request.observedOutput !== "boolean" ||
      !isObjectNotArray(request.input)
    ) throw new Error("Unavailable start");
    const call = text(request.call);
    if (this.#seen.has(call)) throw new Error("Duplicate start");
    this.#seen.add(call);
    joinClauses(this.#held, clauses(request.label));
    const stop = this.#active = new AbortController();
    const starter = this.#starter;
    const { sessions } = starter;
    const runs = this.#runs;
    const signal = stop.signal;
    try {
      const { cfc, ...view } = await startBrowsingTool.invoke({
        signal,
        runId: this.#id,
        now: () => new Date().toISOString(),
        nextOutputId: () => call,
        toolInputCfcLabel: { confidentiality: [...this.#held] },
        cfcLabelAssumed: () => false,
        browsingStart: {
          starter,
          observedOutput: request.observedOutput || this.#seen.size > 1,
          continuation: () =>
            Promise.resolve(
              this.#scope.signal.aborted ? undefined : runs.previous,
            ),
          judge: async (consent, question, told, site) =>
            consentVerdictOf(
              consent,
              await runs.agent(
                sessions,
                { role: "consent-checker", site, question, consent },
                this.#id,
                told,
                signal,
              ),
              (intent) => sessions.holdsConsent(intent),
            ),
          read: (spec) => runs.read(sessions, spec, this.#id, signal),
          runMain: (spec) => runs.main(starter, spec, signal),
        },
      }, request.input);
      if (this.#receiptFailed) throw new Error("Receipt not recorded");
      joinClauses(this.#held, cfc?.observedLabel.confidentiality ?? []);
      return {
        view,
        label: { confidentiality: [...this.#held] },
        checkpoint: this.#snapshot(),
      };
    } catch (error) {
      // Consent checks and temporary reading runs can be interrupted before
      // the main run starts. A receipt failure must still end the job.
      if (signal.aborted && error === signal.reason && !this.#closed) {
        return {
          view: { outputId: call, status: "interrupted" as const },
          label: { confidentiality: [...this.#held] },
          checkpoint: this.#snapshot(),
        };
      }
      // An effect may have reached the host before a receipt or reply failed.
      // Never continue or export uncertain state.
      this.#failed = true;
      this.close();
      throw error;
    } finally {
      this.#active = undefined;
    }
  }
}
