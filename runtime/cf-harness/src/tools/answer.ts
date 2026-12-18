/**
 * How a browsing subagent finishes: with a value that matches the schema its
 * asker gave. A value that does not match is refused, and the subagent tries
 * again; an accepted one ends its run. A reference in the answer is checked
 * against what the subagent saw, and reaches the asker as a token.
 *
 * A finder (`state_need`) answers otherwise: with `{ found: false }`, or with
 * `{ found: true, value }` where the value fits its need's schema once code
 * has brought it to the need's level. Its answer holds no reference, and
 * nothing in it is resolved.
 */

import type { JSONSchema } from "@commonfabric/api";
import type { CfcConfClause, IFCLabel } from "@commonfabric/runner/cfc";

import {
  checkTypedAnswer,
  typedAnswerJsonSchema,
  type TypedAnswerResolvers,
} from "../browsing/typed-answer.ts";
import type { BrowsingAccess } from "../browsing/access.ts";
import { generalizeToLevel, validateNeedValue } from "../browsing/needs.ts";
import type { BrowserHostPage } from "../contracts/browser-host.ts";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  BROWSER_OBSERVED_ATOM_TYPE,
  BROWSER_PASSAGE_HARNESS,
  browsingCeilingOf,
  browsingTextDigest,
  urlAddressAtom,
} from "../cfc-browsing.ts";
import type { HarnessToolContext, HarnessToolDefinition } from "./types.ts";

/** What an `answer` call carries. */
export interface AnswerToolInput {
  value: unknown;
}

/** The outcome of an `answer` call. */
export type AnswerToolOutput =
  & (
    | { outputId: string; status: "ok" }
    | {
      outputId: string;
      status: "error";
      code: "invalid_answer" | "not_allowed";
      message: string;
    }
  )
  & {
    /** The label of what checking the answer told of a session's page. */
    cfc?: { observedLabel: IFCLabel };
  };

const answerDescriptor = (value: JSONSchema) => ({
  toolId: "answer" as const,
  title: "Answer",
  description:
    "Finish with your answer as `value`, which must match the schema you were asked for. A refusal says where it does not match; an accepted answer ends your work. This is the only way to finish.",
  effectClass: "read" as const,
  inputSchema: {
    type: "object",
    properties: { value },
    required: ["value"],
    additionalProperties: false,
  } satisfies JSONSchema,
  tags: ["browsing", "result"],
});

export const answerTool: HarnessToolDefinition<
  AnswerToolInput,
  AnswerToolOutput
> = {
  descriptor: answerDescriptor({}),
  descriptorForRuntime: (_runtime, run) =>
    answerDescriptor(
      run.answerJsonSchema ??
        (run.answerSchema === undefined
          ? {}
          : typedAnswerJsonSchema(run.answerSchema)),
    ),
  async invoke(context, input) {
    const outputId = context.nextOutputId("answer");
    const access = context.browsing;
    if (access === undefined || access.role === "main") {
      return {
        outputId,
        status: "error",
        code: "not_allowed",
        message: "answer belongs to a browsing subagent",
      };
    }
    if (access.role === "finder") {
      return finderAnswer(outputId, access, input.value);
    }
    // Whether a node reference names an element tells of the page, so the
    // agent observes what checking it described.
    const observed: CfcConfClause[] = [];
    const checked = await checkTypedAnswer(
      access.answer.schema,
      input.value,
      answerResolvers(context, access, observed),
    );
    const label = observed.length === 0
      ? {}
      : { cfc: { observedLabel: { confidentiality: observed } } };
    if (checked.error !== undefined) {
      return {
        outputId,
        status: "error",
        code: "invalid_answer",
        message: checked.error,
        ...label,
      };
    }
    access.answer.recordAnswer(checked.value);
    return { outputId, status: "ok", ...label };
  },
};

/**
 * The JSON Schema of a finder's answer for a need whose value has the form
 * `value`: the value, or that the search results do not hold it.
 */
export const finderAnswerJsonSchema = (value: JSONSchema): JSONSchema => ({
  type: "object",
  properties: {
    found: {
      type: "boolean",
      description:
        "Whether the search results hold the one thing the need names.",
    },
    value,
  },
  required: ["found"],
  additionalProperties: false,
});

/**
 * Helper for {@link answerTool}, which takes a finder's answer: none, or a
 * candidate that, once code has brought it to the need's level where it has
 * a rule for that, validates against the need's schema. The candidate is
 * recorded as the finder wrote it; the release reduces and validates it
 * again.
 */
const finderAnswer = (
  outputId: string,
  access: Extract<BrowsingAccess, { role: "finder" }>,
  answer: unknown,
): AnswerToolOutput => {
  const refuse = (message: string): AnswerToolOutput => ({
    outputId,
    status: "error",
    code: "invalid_answer",
    message,
  });
  if (!isObjectNotArray(answer) || typeof answer.found !== "boolean") {
    return refuse("the answer says whether the value was found");
  }
  if (!answer.found) {
    access.answer.recordAnswer({ found: false });
    return { outputId, status: "ok" };
  }
  const { value } = generalizeToLevel(answer.value, access.need.level, "", []);
  const checked = validateNeedValue(access.schema, value);
  if (checked.error !== undefined) {
    return refuse(checked.error);
  }
  access.answer.recordAnswer({ found: true, value: answer.value });
  return { outputId, status: "ok" };
};

/**
 * Helper for {@link answerTool}, which settles the references an answer
 * names against what the subagent saw. A node reference is settled only in
 * a logged-in agent's or reader's answer, and only for an element of its own
 * session's current page, which the browser host confirms by describing it,
 * and only by an agent that may observe the session; what the description
 * tells goes into `observed`. A URL reference is a token the agent's own
 * `get url` gave it.
 */
const answerResolvers = (
  context: HarnessToolContext,
  access: Exclude<BrowsingAccess, { role: "main" }>,
  observed: CfcConfClause[],
): TypedAnswerResolvers => {
  const { sessions, answer } = access;
  const read = context.toolInputCfcLabel?.confidentiality ?? [];
  return {
    site: (site) => answer.sawSite(site),
    // A passage is text a page showed the agent, shown beside that page's
    // site, and carries what the agent had read and that page's label, which
    // is marked where what the agent had read was labelled by assumption.
    // What it claims of the page is the harness's record of the read, and it
    // claims nothing where the run may have put the text there itself.
    passage: async (text) => {
      const source = answer.passageSource(text);
      if (source === undefined) return undefined;
      const confidentiality = [...read, ...source.confidentiality];
      return sessions.mintRef({
        kind: "passage",
        text: source.passage,
        site: source.site,
        confidentiality,
        ...(context.cfcLabelAssumed?.() === true
          ? { labelAssumed: true as const }
          : {}),
        ...(!source.written
          ? {
            observed: {
              type: BROWSER_OBSERVED_ATOM_TYPE,
              view: "passage",
              viewDigest: await browsingTextDigest(source.spaced),
              site: source.site,
              credentialed: source.credentialed,
              ...(source.secure === true ? { secure: true } : {}),
              observedAt: source.observedAt,
              harness: BROWSER_PASSAGE_HARNESS,
            },
          }
          : {}),
        ...(source.url !== undefined
          ? {
            address: {
              url: source.url,
              confidentiality: [
                ...confidentiality,
                urlAddressAtom(sessions.person, source.site),
              ],
            },
          }
          : {}),
      });
    },
    urlRef: (written) => answer.holdsUrlToken(written) ? written : undefined,
    nodeRef: async (written) => {
      if (
        (access.role !== "logged-in" && access.role !== "reader") ||
        !written.startsWith("@")
      ) {
        return undefined;
      }
      await sessions.answered(access.session);
      const session = sessions.session(access.session);
      if (session === undefined || session.site === null) {
        return undefined;
      }
      // What the agent may not observe it learns nothing of but that, which
      // carries the session's label.
      const ceiling = browsingCeilingOf(access.role, session.site);
      const observe = (page: BrowserHostPage | undefined) => {
        const shown = sessions.contentConfidentialityOf(session, page);
        const admitted = sessions.admits(ceiling, shown);
        for (
          const clause of admitted
            ? shown
            : sessions.confidentialityOf(session, page)
        ) observed.push(clause);
        return admitted ? shown : undefined;
      };
      if (observe(undefined) === undefined) {
        return undefined;
      }
      const described = await sessions.perform(
        access.session,
        { action: "describe", ref: written },
        context.signal,
      );
      const shown = observe(described.page);
      if (shown === undefined) {
        return undefined;
      }
      if (described.status !== "ok" || described.page.away === true) {
        return undefined;
      }
      return sessions.mintRef({
        kind: "node",
        session: access.session,
        ref: written,
        confidentiality: [...read, ...shown],
      });
    },
  };
};
