/**
 * `give_value`: the main agent of a reading run gives its need the value a
 * logged-in agent's answer holds, or none (CFC §13.13.19.13, BD36). It names
 * the answer by the output that returned it, and a field of a record, and
 * never writes the value: the harness takes it from the answer, with the text
 * of each passage the answer selected in place of the passage's reference.
 * The value then carries the label of what its agent read, and each
 * passage's.
 */

import type { JSONSchema } from "@commonfabric/api";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import type { BrowsingSessions } from "../browsing/sessions.ts";
import type { CfcConfClause } from "../labels.ts";
import type { HarnessToolDefinition } from "./types.ts";

/** What a `give_value` call carries. */
export interface GiveValueToolInput {
  found?: boolean;
  answer?: string;
  field?: string;
}

/** What `give_value` returns. */
export type GiveValueToolOutput =
  | { outputId: string; status: "ok" }
  | {
    outputId: string;
    status: "error";
    code: "invalid_input" | "not_allowed";
    message: string;
  };

const INPUT_SCHEMA: JSONSchema = {
  type: "object",
  properties: {
    found: {
      type: "boolean",
      description: "Whether an answer holds the value the need names.",
    },
    answer: {
      type: "string",
      description:
        "With found true: the outputId of the ask_agent call whose answer holds the value.",
    },
    field: {
      type: "string",
      description:
        "Where that answer is a record: the name of the field that holds the value.",
    },
  },
  required: ["found"],
  additionalProperties: false,
};

export const giveValueTool: HarnessToolDefinition<
  GiveValueToolInput,
  GiveValueToolOutput
> = {
  descriptor: {
    toolId: "give_value",
    title: "Give Value",
    description:
      "Give the need you read for the value a logged-in agent's answer holds, by that answer's outputId and, for a record, its field; or found false where the site does not show it. You never write the value: a passage in the answer gives its text. A later call replaces an earlier one.",
    effectClass: "read",
    inputSchema: INPUT_SCHEMA,
    tags: ["browsing", "result"],
  },
  invoke(context, input) {
    const outputId = context.nextOutputId("give_value");
    const fail = (
      message: string,
      code: "invalid_input" | "not_allowed" = "invalid_input",
    ): Promise<GiveValueToolOutput> =>
      Promise.resolve({ outputId, status: "error", code, message });
    const access = context.browsing;
    const slot = access?.role === "main" ? access.reading : undefined;
    if (access?.role !== "main" || slot === undefined) {
      return fail(
        "give_value belongs to the main agent of a reading run",
        "not_allowed",
      );
    }
    if (typeof input.found !== "boolean") {
      return fail("found is true or false");
    }
    if (!input.found) {
      if (input.answer !== undefined || input.field !== undefined) {
        return fail("found false names no answer and no field");
      }
      slot.give(undefined);
      return Promise.resolve({ outputId, status: "ok" });
    }
    const answer = typeof input.answer === "string"
      ? slot.answer(input.answer)
      : undefined;
    if (answer === undefined) {
      return fail("answer is the outputId of an answer a logged-in agent gave");
    }
    let chosen = answer.value;
    if (input.field !== undefined) {
      if (
        typeof input.field !== "string" || !isObjectNotArray(chosen) ||
        !Object.hasOwn(chosen, input.field)
      ) {
        return fail("field names a field of that answer, which is a record");
      }
      chosen = chosen[input.field];
    }
    const passages: CfcConfClause[] = [];
    const resolved = resolvePassages(
      access.sessions,
      slot.site,
      chosen,
      passages,
    );
    if (resolved.error !== undefined) {
      return fail(resolved.error);
    }
    slot.give({
      value: resolved.value,
      confidentiality: [...answer.confidentiality, ...passages],
      author: answer.subagent,
    });
    return Promise.resolve({ outputId, status: "ok" });
  },
};

/**
 * Helper for {@link giveValueTool}, which returns `value` with each passage
 * reference in it replaced by the passage's text, adding each passage's label
 * to `labels`, or says why it cannot: it holds a passage of another site, or
 * a reference of another kind, which names nothing the need could be given.
 */
const resolvePassages = (
  sessions: BrowsingSessions,
  site: string,
  value: unknown,
  labels: CfcConfClause[],
): { value: unknown; error?: undefined } | { error: string } => {
  if (typeof value === "string") {
    const passage = sessions.passageRef(value);
    if (passage !== undefined) {
      if (passage.labelAssumed) {
        return { error: "the passage has an assumed label" };
      }
      if (passage.site !== site) {
        return { error: "the passage is from another site" };
      }
      for (const clause of passage.confidentiality) labels.push(clause);
      return { value: passage.text };
    }
    return sessions.holdsRef(value)
      ? { error: "the value holds a reference that is not a passage" }
      : { value };
  }
  if (Array.isArray(value)) {
    const items: unknown[] = [];
    for (const item of value) {
      const resolved = resolvePassages(sessions, site, item, labels);
      if (resolved.error !== undefined) return resolved;
      items.push(resolved.value);
    }
    return { value: items };
  }
  if (isObjectNotArray(value)) {
    const entries: [string, unknown][] = [];
    for (const [name, field] of Object.entries(value)) {
      const resolved = resolvePassages(sessions, site, field, labels);
      if (resolved.error !== undefined) return resolved;
      entries.push([name, resolved.value]);
    }
    return { value: Object.fromEntries(entries) };
  }
  return { value };
};
