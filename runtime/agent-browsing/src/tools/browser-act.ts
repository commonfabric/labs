/**
 * The main agent's blind actions on a locked-down session: it aims an action
 * at a node reference a logged-in agent returned, states a goal, and gives a
 * value it composed or a reference to a released one. The harness checks the
 * action as `../browsing/actions.ts` describes before it happens, and tells
 * the main agent which step refused, never why a checker did.
 */

import type { JSONSchema } from "@commonfabric/api";

import type { BrowsingAccess } from "../browsing/access.ts";
import {
  BLIND_ACTIONS,
  type BlindActionDeps,
  type BlindActionRequest,
  type BlindValue,
  type BrowsingRefusal,
  performBlindAction,
} from "../browsing/actions.ts";
import type { BrowsingSessions } from "../browsing/sessions.ts";
import { isTypedDate } from "../browsing/typed-answer.ts";
import { browsingCeilingOf, browsingInertLabel } from "../cfc-browsing.ts";
import { BROWSER_HOST_KEYS } from "../contracts/browser-host.ts";
import type { IFCLabel } from "../labels.ts";
import type { HarnessToolContext, HarnessToolDefinition } from "./types.ts";

/**
 * What a `browser_act` call carries. The harness checks only that a call's
 * input is an object, so a field the tool reads as a reference or an address
 * is whatever the model sent until the tool checks it.
 */
export interface BrowserActToolInput {
  session?: string;
  action?: string;
  node?: string;
  value?: unknown;
  valueRef?: unknown;
  key?: string;
  url?: unknown;
  urlRef?: unknown;
  goal?: string;
}

/** What `browser_act` returns. */
export type BrowserActToolOutput =
  | {
    outputId: string;
    status: "ok";

    /** Whether the session is away from its site after the action. */
    away: boolean;
    cfc?: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "error";
    code:
      | "invalid_input"
      | "not_allowed"
      | "refused"
      | "failed"
      | "above_ceiling";
    message: string;

    /** The step that refused the action. */
    refusedAt?: string;
    cfc?: { observedLabel: IFCLabel };
  };

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    session: {
      type: "string",
      description: "The locked-down session to act in.",
    },
    action: {
      type: "string",
      enum: [...BLIND_ACTIONS],
      description: "The action to take.",
    },
    node: {
      type: "string",
      description:
        "For every action but open: a node reference a logged-in agent on this session returned.",
    },
    value: {
      anyOf: [{ type: "number" }, { type: "string" }],
      description:
        "For fill, type, and select: a number, a calendar date as YYYY-MM-DD, or text you compose, which every checker judges.",
    },
    valueRef: {
      type: "string",
      description:
        "For fill, type, and select, instead of value: a value reference from loom_search_released or state_need for this session's site, one state_need released to the task, or the card- reference that stands for a payment card number the person wrote, for a card-number field.",
    },
    key: {
      type: "string",
      enum: [...BROWSER_HOST_KEYS],
      description: "For press: the key to press on the node.",
    },
    url: {
      type: "string",
      description: "For open: an http(s) address on the session's site.",
    },
    urlRef: {
      type: "string",
      description:
        "For open, instead of url: a URL reference an agent returned.",
    },
    goal: {
      type: "string",
      description:
        "What the action is for, in the person's terms. The consent and checker agents judge the action against it.",
    },
  },
  required: ["session", "action", "goal"],
  additionalProperties: false,
};

/** The fields each action reads, beyond the session, action, and goal. */
const ACTION_FIELDS: Record<typeof BLIND_ACTIONS[number], readonly string[]> = {
  click: ["node"],
  check: ["node"],
  press: ["node", "key"],
  select: ["node", "value", "valueRef"],
  fill: ["node", "value", "valueRef"],
  type: ["node", "value", "valueRef"],
  open: ["url", "urlRef"],
};

export const browserActTool: HarnessToolDefinition<
  BrowserActToolInput,
  BrowserActToolOutput
> = {
  descriptor: {
    toolId: "browser_act",
    title: "Browser Act",
    description:
      "Take one action on a locked-down session without seeing it: click, check, select, press, fill, or type, aimed at a node reference a logged-in agent returned, or open an address on the session's site. State the goal. Before it happens, the harness checks the references and the value's label, the person's consent, and, for an action on an element, the verdicts of checker agents. A refusal names the step that refused.",
    effectClass: "side-effect",
    inputSchema: INPUT_SCHEMA,
    tags: ["browser", "browsing"],
  },
  async invoke(context, input) {
    const outputId = context.nextOutputId("browser_act");
    const refuse = (
      message: string,
      code: "invalid_input" | "not_allowed" = "invalid_input",
    ): BrowserActToolOutput => ({ outputId, status: "error", code, message });
    const access = context.browsing;
    if (access?.role !== "main") {
      return refuse("browser_act belongs to the main agent", "not_allowed");
    }
    if (access.sessions.namesPassage(JSON.stringify(input))) {
      return refuse(
        "a passage reference goes only into your answer to the person",
        "not_allowed",
      );
    }
    const request = parseRequest(input);
    if (request.error !== undefined) {
      return refuse(request.error);
    }
    const deps = browsingActionDeps(context, access, true);
    if (deps.error !== undefined) {
      return refuse(deps.error, "not_allowed");
    }
    const outcome = await performBlindAction(deps.deps, request.request);
    if (outcome.outcome !== "performed") {
      return browsingRefusalOutput(access.sessions, outputId, outcome);
    }
    return access.sessions.admits(MAIN_CEILING, outcome.confidentiality)
      ? {
        outputId,
        status: "ok",
        away: outcome.away,
        cfc: {
          observedLabel: browsingInertLabel(outcome.confidentiality),
        },
      }
      : {
        outputId,
        status: "error",
        code: "above_ceiling",
        message:
          "the action ran, but your ceiling does not admit what its page shows",
        cfc: {
          observedLabel: browsingInertLabel(outcome.confidentiality),
        },
      };
  },
};

/** What the main agent may observe. */
const MAIN_CEILING = browsingCeilingOf("main");

/**
 * The output of a refused or failed action, sign-in, hand-off, or opening of a
 * session: the step that refused, never a checker's reasoning, under the
 * label of what decided it.
 */
export const browsingRefusalOutput = (
  sessions: BrowsingSessions,
  outputId: string,
  outcome: BrowsingRefusal,
): {
  outputId: string;
  status: "error";
  code: "refused" | "failed" | "above_ceiling";
  message: string;
  refusedAt?: string;
  cfc?: { observedLabel: IFCLabel };
} => {
  const label = outcome.confidentiality.length === 0 ? {} : {
    cfc: { observedLabel: browsingInertLabel(outcome.confidentiality) },
  };
  // A refusal the main agent may not observe tells it nothing but that, not
  // even which step refused.
  if (!sessions.admits(MAIN_CEILING, outcome.confidentiality)) {
    return {
      outputId,
      status: "error",
      code: "above_ceiling",
      message: "it was not completed, and your ceiling does not admit why",
      ...label,
    };
  }
  return outcome.outcome === "refused"
    ? {
      outputId,
      status: "error",
      code: "refused",
      refusedAt: outcome.step,
      message: outcome.reason,
      ...label,
    }
    : {
      outputId,
      status: "error",
      code: "failed",
      message: `the browser host answered ${outcome.code}`,
      ...label,
    };
};

/**
 * What the action pipeline needs from the run, or why this run cannot act:
 * when `needsAgents`, it needs a way to start the agents that check an
 * action, which only a prompt loop supplies.
 */
export const browsingActionDeps = (
  context: HarnessToolContext,
  access: Extract<BrowsingAccess, { role: "main" }>,
  needsAgents: boolean,
):
  | { deps: BlindActionDeps; error?: undefined }
  | { deps?: undefined; error: string } => {
  const runAgent = context.runBrowsingAgent;
  if (runAgent === undefined && needsAgents) {
    return { error: "this run cannot start the agents that check an action" };
  }
  return {
    deps: {
      sessions: access.sessions,
      runAgent: runAgent ??
        (() => Promise.reject(new Error("this run starts no agents"))),
      runId: context.runId,
      pcConfidentiality: context.toolInputCfcLabel?.confidentiality ?? [],
      checkerModels: context.browsingCheckerModels ?? [],
      now: () => new Date().toISOString(),
      ...(context.signal !== undefined ? { signal: context.signal } : {}),
    },
  };
};

/**
 * Helper for {@link browserActTool}, which reads the call into a request, or
 * says why it describes none.
 */
const parseRequest = (
  input: BrowserActToolInput,
):
  | { request: BlindActionRequest; error?: undefined }
  | { request?: undefined; error: string } => {
  const { session, goal } = input;
  const action = BLIND_ACTIONS.find((known) => known === input.action);
  if (typeof session !== "string" || session === "") {
    return { error: "browser_act names the session it acts in" };
  }
  if (typeof goal !== "string" || goal.trim() === "") {
    return { error: "browser_act states the action's goal" };
  }
  if (action === undefined) {
    return { error: `action must be one of: ${BLIND_ACTIONS.join(", ")}` };
  }
  const allowed = ACTION_FIELDS[action];
  const extra = Object.entries(input).find(([name, value]) =>
    value !== undefined && !["session", "action", "goal"].includes(name) &&
    !allowed.includes(name)
  );
  if (extra !== undefined) {
    return { error: `${extra[0]} does not apply to ${action}` };
  }
  if (action === "open") {
    const { url, urlRef } = input;
    if (url === undefined && urlRef === undefined) {
      return { error: "open takes a url or a urlRef" };
    }
    if (url !== undefined && urlRef !== undefined) {
      return { error: "open takes a url or a urlRef, not both" };
    }
    if (url !== undefined) {
      return typeof url === "string"
        ? { request: { action, session, goal, url: { address: url } } }
        : { error: "url must be a string" };
    }
    return typeof urlRef === "string"
      ? { request: { action, session, goal, url: { token: urlRef } } }
      : { error: "urlRef must be a string" };
  }
  const { node } = input;
  if (typeof node !== "string" || node === "") {
    return { error: `${action} is aimed at a node reference` };
  }
  switch (action) {
    case "click":
    case "check":
      return { request: { action, session, goal, node } };
    case "press":
      return typeof input.key === "string"
        ? { request: { action, session, goal, node, key: input.key } }
        : { error: "press requires a key" };
    case "select":
    case "fill":
    case "type": {
      const value = parseValue(input);
      return value.error !== undefined
        ? value
        : { request: { action, session, goal, node, value: value.value } };
    }
  }
};

/**
 * Helper for {@link parseRequest}, which reads the value an action enters: a
 * reference to a released value, a number, a date, or text the main agent
 * composed, a string of a list it gave an agent included.
 */
const parseValue = (
  input: BrowserActToolInput,
):
  | { value: BlindValue; error?: undefined }
  | { value?: undefined; error: string } => {
  const { value, valueRef } = input;
  if (valueRef !== undefined) {
    if (value !== undefined) {
      return { error: "valueRef stands alone: give it, or a value, not both" };
    }
    return typeof valueRef === "string"
      ? { value: { kind: "ref", token: valueRef } }
      : { error: "valueRef must be a string" };
  }
  if (typeof value === "number") {
    return Number.isFinite(value) &&
        (!Number.isInteger(value) || Number.isSafeInteger(value))
      ? { value: { kind: "typed", text: String(value) } }
      : { error: "a number must be finite and an integer must be safe" };
  }
  if (typeof value !== "string" || value === "") {
    return { error: "the action needs a value or a valueRef" };
  }
  return {
    value: { kind: isTypedDate(value) ? "typed" : "composed", text: value },
  };
};
