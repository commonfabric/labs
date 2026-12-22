/** Per-run browser authority. Each role's tool list is also its dispatch table. */
import { isObjectNotArray } from "@commonfabric/js-values/types";

import { type BrowsingAccess, BrowsingAnswerSlot } from "./browsing/access.ts";
import {
  type BrowsingAgentSpec,
  consentVerdictSchema,
  VERDICT_SCHEMA,
} from "./browsing/agents.ts";
import { needJsonSchema } from "./browsing/needs.ts";
import type { BrowsingSessions } from "./browsing/sessions.ts";
import { typedAnswerJsonSchema } from "./browsing/typed-answer.ts";
import { browsingCeilingOf, joinClauses } from "./cfc-browsing.ts";
import type { CfcConfClause, IFCLabel } from "./labels.ts";
import {
  answerDescriptor,
  answerTool,
  finderAnswerJsonSchema,
} from "./tools/answer.ts";
import { askAgentTool } from "./tools/ask-agent.ts";
import { browseTool } from "./tools/browse.ts";
import { browserActTool } from "./tools/browser-act.ts";
import { browserSessionsTool } from "./tools/browser-sessions.ts";
import { giveValueTool } from "./tools/give-value.ts";
import { loomSearchReleasedTool } from "./tools/loom-search-released.ts";
import { pageTool } from "./tools/page.ts";
import { stateNeedTool } from "./tools/state-need.ts";
import type { Descriptor, HarnessToolContext } from "./tools/types.ts";

/** Bind the question to the session the caller selected. */
export function agentAccess(
  sessions: BrowsingSessions,
  spec: BrowsingAgentSpec,
): BrowsingAccess {
  const answer = new BrowsingAnswerSlot(
    spec.role === "consent-checker"
      ? consentVerdictSchema(spec.consent, spec.nameable)
      : "schema" in spec && spec.role !== "finder"
      ? spec.schema
      : VERDICT_SCHEMA,
  );
  switch (spec.role) {
    case "research":
      return { role: spec.role, sessions, answer, handed: spec.session };
    case "consent-checker":
      return { role: spec.role, sessions, answer };
    case "finder":
      return {
        role: spec.role,
        sessions,
        answer,
        need: spec.need,
        schema: spec.schema,
      };
    default:
      return {
        role: spec.role,
        sessions,
        session: spec.session,
        answer,
        scrolls: "scrolls" in spec ? spec.scrolls : undefined,
      };
  }
}

function toolsOf(access: BrowsingAccess) {
  if (access.role === "main") {
    const common = [browserSessionsTool, browserActTool, askAgentTool];
    return access.reading
      ? [...common, giveValueTool]
      : [...common, loomSearchReleasedTool, stateNeedTool];
  }
  const descriptor = answerDescriptor(
    access.role === "finder"
      ? finderAnswerJsonSchema(needJsonSchema(access.schema))
      : typedAnswerJsonSchema(access.answer.schema),
  );
  const answer = {
    descriptor,
    invoke: (context: HarnessToolContext, input: Record<string, unknown>) =>
      answerTool.invoke(context, { value: input.value }),
  };
  switch (access.role) {
    case "research":
      return [answer, browseTool];
    case "finder":
    case "consent-checker":
      return [answer];
    default:
      return [answer, pageTool];
  }
}

/** Only the model view is text. The other fields belong to the trusted host. */
export interface Observation {
  view: Record<string, unknown>;
  label: IFCLabel;
  image?: { base64: string };
  done: boolean;
}

/** One isolated model session. Only questions can run in parallel. */
export class Role {
  readonly #tools: ReturnType<typeof toolsOf>;
  readonly #access: BrowsingAccess;
  readonly #context: (pc: CfcConfClause[]) => HarnessToolContext;
  readonly #ceiling: ReturnType<typeof browsingCeilingOf>;
  readonly #held: CfcConfClause[];
  #lastPosition = -1;
  #responseContext?: CfcConfClause[];
  #active = 0;
  #parallel = false;
  #closed = false;

  constructor(
    access: BrowsingAccess,
    site: string | null | undefined,
    held: CfcConfClause[],
    context: (pc: CfcConfClause[]) => HarnessToolContext,
  ) {
    this.#access = access;
    this.#ceiling = browsingCeilingOf(access.role, site);
    this.#held = held;
    this.#context = context;
    this.#tools = toolsOf(access);
  }
  get descriptors(): Descriptor[] {
    return this.#tools.map((t) => t.descriptor);
  }
  get admitted(): boolean {
    return this.#access.sessions.admits(this.#ceiling, this.#held);
  }
  get active(): boolean {
    return this.#active > 0;
  }

  /** Retire the capability even on model failure. */
  close() {
    this.#closed = true;
  }

  /** Calls in one model response all precede its first observation. */
  #contextAt(position?: number) {
    if (position === undefined) {
      this.#responseContext = undefined;
      return this.#context([...this.#held]);
    }
    if (
      !Number.isSafeInteger(position) || position < 0 ||
      position < this.#lastPosition
    ) {
      throw new Error("Invalid model message position");
    }
    if (position > this.#lastPosition) {
      if (this.active) throw new Error("Overlapping model responses");
      this.#lastPosition = position;
      this.#responseContext = [...this.#held];
    }
    if (!this.#responseContext) throw new Error("Retired model response");
    return this.#context([...this.#responseContext]);
  }

  /** A tool's observation is part of every later response and the final result. */
  async call(
    name: string,
    input: unknown,
    position?: number,
  ): Promise<Observation> {
    const tool = this.#tools.find((t) => t.descriptor.toolId === name);
    if (
      !tool || this.#closed ||
      (this.#active && !(this.#parallel && name === "ask_agent")) ||
      !this.admitted || !isObjectNotArray(input)
    ) throw new Error("Unavailable browsing call");
    const context = this.#contextAt(position);
    context.signal?.throwIfAborted();
    this.#active++;
    this.#parallel = name === "ask_agent";
    try {
      const result: {
        cfc?: { observedLabel: IFCLabel };
        imageAttachment?: { base64: string };
        status: string;
      } = await tool.invoke(context, input);
      const { cfc, imageAttachment, ...view } = result;
      const observed = cfc?.observedLabel ?? {};
      joinClauses(this.#held, observed.confidentiality ?? []);
      if (!this.admitted) {
        throw new Error("Observation exceeds the role ceiling");
      }
      const done = this.#access.role !== "main" &&
        this.#access.answer.answer !== undefined;
      if (done) this.close();
      return {
        view,
        label: { ...observed, confidentiality: [...this.#held] },
        image: imageAttachment,
        done,
      };
    } catch (error) {
      this.close();
      throw error;
    } finally {
      this.#active--;
    }
  }
}
