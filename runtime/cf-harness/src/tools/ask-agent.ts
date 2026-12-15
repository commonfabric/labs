/**
 * How the main agent asks a browsing subagent a question: a research agent,
 * which reads the web in the read-only session it is handed, or a logged-in
 * agent, which reads exactly one locked-down session. A question that hands
 * a logged-in agent hits of the person's data released to its site starts a
 * reader instead, which does not scroll outside a reading run. The main agent
 * gives the schema of the answer it wants, and gets back a typed value or
 * nothing.
 *
 * A question carries everything the main agent has read, so it goes only to
 * an agent whose ceiling admits that.
 *
 * The main agent of a reading run (CFC BD36) asks logged-in agents alone.
 * The only value it may hand one is the reference that stands for its need's
 * text, and the only released value its question then holds is that text, so
 * the agent reads as a reader that may scroll. Each answer it is given is
 * kept for `give_value`, by the output that returned it.
 */

import type { JSONSchema } from "@commonfabric/api";
import type { IFCLabel } from "@commonfabric/runner/cfc";

import {
  parseTypedAnswerSchema,
  typedAnswerSchemaHas,
} from "../browsing/typed-answer.ts";
import type { BrowsingAgentSpec } from "../browsing/agents.ts";
import type { BrowsingValueRef } from "../browsing/sessions.ts";
import {
  browsingCeilingOf,
  browsingHoldsReleasedValue,
  browsingInertLabel,
  browsingReleasableToResearch,
  browsingReleasableToSite,
} from "../cfc-browsing.ts";
import type { HarnessToolDefinition } from "./types.ts";

/** What an `ask_agent` call carries. */
export interface AskAgentToolInput {
  role?: string;
  session?: string;
  question?: string;
  answer?: unknown;
  values?: unknown;
}

/** What `ask_agent` returns. */
export type AskAgentToolOutput =
  | {
    outputId: string;
    status: "answered";

    /** The typed answer, with references as tokens. */
    value: unknown;
    cfc?: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "no-answer";
    message: string;
    cfc?: { observedLabel: IFCLabel };
  }
  | {
    outputId: string;
    status: "error";
    code: "invalid_input" | "not_allowed" | "above_ceiling";
    message: string;
    cfc?: { observedLabel: IFCLabel };
  };

/** What the main agent may observe. */
const MAIN_CEILING = browsingCeilingOf("main");

const LEAF_SCHEMA_DESCRIPTION =
  'One of {"type":"boolean"}, {"type":"number"}, {"type":"date"}, {"type":"enum","values":[...]}, {"type":"site"}, {"type":"url-ref"}, {"type":"node-ref"}, or {"type":"passage"}.';

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    role: {
      type: "string",
      enum: ["research", "logged-in"],
      description:
        "research reads the web in the read-only session you hand it and may run script; logged-in reads one locked-down session and nothing else.",
    },
    session: {
      type: "string",
      description:
        "The read-only session a research agent browses, or the locked-down session a logged-in agent reads.",
    },
    question: {
      type: "string",
      description:
        "The question, with everything the agent needs: it sees nothing of this conversation.",
    },
    answer: {
      type: "object",
      description:
        `The schema of the answer. A value: ${LEAF_SCHEMA_DESCRIPTION} Or {"type":"record","fields":{name: value, ...}}, or {"type":"list","items": value or record,"maxItems": up to 50}. Only a logged-in agent may answer with a node-ref, which names an element you can act on with browser_act. A passage is up to 500 characters of the page's own text, such as a name and an address, which you receive as a passage- token you cite in your answer to the person; you never read it. There is no other free text.`,
    },
    values: {
      type: "array",
      items: { type: "string" },
      description:
        "Value references the agent may read. For a research agent: values state_need released to the task, which your question names by their references, such as a postal code to search near. For a logged-in agent: values from loom_search_released for its session's site, which it reads without scrolling, such as a code inside a message the site sent. In a reading run, only the one reference your task gives you to what its need asks for, with which a logged-in agent may still scroll.",
    },
  },
  required: ["role", "session", "question", "answer"],
  additionalProperties: false,
};

export const askAgentTool: HarnessToolDefinition<
  AskAgentToolInput,
  AskAgentToolOutput
> = {
  descriptor: {
    toolId: "ask_agent",
    title: "Ask Agent",
    description:
      "Ask a browsing agent one question about one session and get back a typed answer matching the schema you give, or no answer. A research agent reads the web in a read-only session; a logged-in agent reads a locked-down session, which may show the person's account, and can return node references to act on with browser_act.",
    effectClass: "side-effect",
    inputSchema: INPUT_SCHEMA,
    tags: ["browser", "browsing", "subagent"],
  },
  async invoke(context, input) {
    const outputId = context.nextOutputId("ask_agent");
    const refuse = (
      message: string,
      code: "invalid_input" | "not_allowed" | "above_ceiling" = "invalid_input",
    ): AskAgentToolOutput => ({ outputId, status: "error", code, message });
    const access = context.browsing;
    if (access?.role !== "main") {
      return refuse("ask_agent belongs to the main agent", "not_allowed");
    }
    if (access.sessions.namesPassage(JSON.stringify(input))) {
      return refuse(
        "a passage reference goes only into your answer to the person",
        "not_allowed",
      );
    }
    if (context.runBrowsingAgent === undefined) {
      return refuse("this run cannot start agents", "not_allowed");
    }
    const { sessions, reading } = access;
    const { role, session, question } = input;
    if (typeof question !== "string" || question.trim() === "") {
      return refuse("ask_agent asks a question");
    }
    const parsed = parseTypedAnswerSchema(input.answer);
    if (parsed.error !== undefined) {
      return refuse(`answer: ${parsed.error}`);
    }
    const { schema } = parsed;
    if (role === "research" && reading !== undefined) {
      return refuse(
        "a reading run asks only logged-in agents about its session",
        "not_allowed",
      );
    }
    if (session !== undefined) {
      // The person's answer to a request to act in the session changes its
      // page, and the page decides what its agent may be asked.
      await sessions.answered(session);
    }
    const record = session === undefined
      ? undefined
      : sessions.session(session);
    if (session === undefined || record === undefined) {
      return refuse("ask_agent names an open session");
    }
    const tokens = input.values ?? [];
    if (
      !Array.isArray(tokens) ||
      !tokens.every((token) => typeof token === "string")
    ) {
      return refuse("values is a list of value references");
    }
    const asked = context.toolInputCfcLabel?.confidentiality ?? [];
    let spec: BrowsingAgentSpec;
    if (role === "research") {
      if (record.kind !== "read-only") {
        return refuse(
          "a research agent is handed only a read-only session",
          "not_allowed",
        );
      }
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/125
      // A research agent is handed only what was released to the task: the
      // value of a stated need, which its sessions may send to any site.
      const handed: { token: string; released: BrowsingValueRef }[] = [];
      for (const token of tokens) {
        const released = sessions.valueRef(token);
        if (
          released === undefined || released.release.site !== null ||
          released.value === undefined ||
          !sessions.holdsConsent(released.release.intentId)
        ) {
          return refuse(
            "a research agent is handed only values state_need released to the task, under consent this run holds",
            "not_allowed",
          );
        }
        handed.push({ token, released });
      }
      if (typedAnswerSchemaHas(schema, "node-ref")) {
        return refuse(
          "only a logged-in agent answers with node references",
          "not_allowed",
        );
      }
      const shown = handed.flatMap(({ released }) => released.confidentiality);
      if (
        !browsingReleasableToResearch([...asked, ...shown], sessions.task)
      ) {
        return refuse(
          "a research agent's session sends its question to the sites it visits, and you hold what you read in the person's accounts or data",
          "not_allowed",
        );
      }
      spec = {
        role,
        session,
        ...(shown.length > 0 ? { shown } : {}),
        question: handed.length === 0 ? question : [
          question,
          "",
          "Values of the person's that the question names by reference, released for this task:",
          ...handed.map(({ token, released }) =>
            `${token}: ${JSON.stringify(released.value)}`
          ),
        ].join("\n"),
        schema,
      };
    } else if (role === "logged-in") {
      if (record.kind !== "locked-down" || record.site === null) {
        return refuse(
          "a logged-in agent is given exactly one locked-down session",
          "not_allowed",
        );
      }
      const site = record.site;
      // A main agent that may not observe the session learns nothing of it,
      // not even whether its page loaded over verified TLS.
      const shows = sessions.confidentialityOf(record, undefined);
      if (!sessions.admits(MAIN_CEILING, shows)) {
        return {
          ...refuse(
            "your ceiling does not admit what the session shows",
            "above_ceiling",
          ),
          cfc: { observedLabel: browsingInertLabel(shows) },
        };
      }
      const handed: BrowsingValueRef[] = [];
      for (const token of tokens) {
        const released = sessions.valueRef(token);
        if (
          released === undefined || released.release.site !== site ||
          !sessions.holdsConsent(released.release.intentId) ||
          (reading !== undefined && token !== reading.what)
        ) {
          return refuse(
            reading === undefined
              ? "each value is one loom_search_released released to the session's site, under consent this run holds"
              : "the only value a reading run hands an agent is the reference to what its need asks for",
            "not_allowed",
          );
        }
        handed.push(released);
      }
      const carried = [
        ...asked,
        ...handed.flatMap((released) => released.confidentiality),
      ];
      // The question goes to the site with the agent's scrolls, so what it
      // carries of the person's needs the session's verified audience.
      if (
        !browsingReleasableToSite(
          carried,
          site,
          sessions.task,
          record.verified,
        )
      ) {
        // Whether the session's page loaded over verified TLS is page state.
        return {
          ...refuse(
            "this agent's session may receive nothing of other sites, nor anything of the person's before its page loads over verified TLS, and you hold such things",
            "not_allowed",
          ),
          cfc: { observedLabel: { confidentiality: shows } },
        };
      }
      // An agent holding a released value reads without scrolling, since the
      // page observes a scroll, unless it is a reading run's, whose only
      // released value was released to the site before the run started.
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
      const shown = handed.flatMap((released) => released.confidentiality);
      const reader = browsingHoldsReleasedValue(carried);
      const scrolls = reader && reading !== undefined &&
        !browsingHoldsReleasedValue(reading.withoutTask(carried));
      spec = {
        role: reader ? "reader" : "logged-in",
        session,
        ...(scrolls ? { scrolls: true as const } : {}),
        ...(shown.length > 0 ? { shown } : {}),
        question: handed.length === 0 ? question : [
          question,
          "",
          reading === undefined
            ? "Hits of the person's data, released to this site, which you may read to answer:"
            : "What the question names by reference, which you may read to answer:",
          ...handed.map((released) =>
            reading === undefined
              ? released.content
              : `${reading.what}: ${released.content}`
          ),
        ].join("\n"),
        schema,
      };
    } else {
      return refuse("role is research or logged-in");
    }
    const outcome = await context.runBrowsingAgent(spec, context.signal);
    const fits = sessions.admits(MAIN_CEILING, outcome.confidentiality);
    // The receipt is the person's own record; an answer the main agent's
    // ceiling does not admit is recorded without its value.
    await sessions.receipt({
      type: "answer",
      at: new Date().toISOString(),
      run: context.runId,
      subagent: outcome.id,
      status: outcome.status,
      ...(outcome.status === "answered" && fits
        ? { value: outcome.value }
        : {}),
      label: { confidentiality: [...outcome.confidentiality] },
    });
    if (!fits) {
      return {
        ...refuse(
          "the agent finished, but your ceiling does not admit what its answer was derived from",
          "above_ceiling",
        ),
        cfc: { observedLabel: browsingInertLabel(outcome.confidentiality) },
      };
    }
    if (outcome.status === "answered") {
      reading?.recordAnswer(outputId, {
        value: outcome.value,
        confidentiality: outcome.confidentiality,
        subagent: outcome.id,
      });
    }
    if (outcome.status !== "answered") {
      return {
        outputId,
        status: "no-answer",
        message: "the agent finished without an answer that matched the schema",
        cfc: {
          observedLabel: browsingInertLabel(outcome.confidentiality),
        },
      };
    }
    // A site can spell words, so only an answer without one is inert, and
    // the holder of a URL reference learns its site.
    const hasSitePath = typedAnswerSchemaHas(schema, "site") ||
      typedAnswerSchemaHas(schema, "url-ref");
    return {
      outputId,
      status: "answered",
      value: outcome.value,
      cfc: {
        observedLabel: hasSitePath
          ? { confidentiality: [...outcome.confidentiality] }
          : browsingInertLabel(outcome.confidentiality),
      },
    };
  },
};
