/** Quick Add captures the rubric's scales at submission for each user. */

import {
  type Default,
  generateObject,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
} from "@commonfabric/pattern-language";

/** Scale information sent to the model for one dimension. */
type Scale = {
  /** Exact name used to match extracted values. */
  name: string;

  /** Selects the labels or the numeric bounds. */
  type: "categorical" | "numeric";

  /** Choices with their unweighted points. */
  categories: { label: string; score: number }[];

  /** Lower end of a numeric scale. */
  numericMin: number;

  /** Upper end of a numeric scale. */
  numericMax: number;
};

/** A proposal still requires validation against the current dimensions. */
type QuickAddResponse = {
  /** Short name suggested for the option. */
  optionName: string;

  /** Values reported by the model, including any unmatched dimensions. */
  extractedValues: {
    /** Name of the scale the model used. */
    dimensionName: string;

    /** Category label, formatted quantity or numeric measurement. */
    value: string | number;

    /** Model's confidence in this value. */
    confidence: "high" | "medium" | "low";
  }[];

  /** Explanation of the model's reading of the description. */
  reasoning: string;
};

/** Only submitted text participates in demand. */
type Input = {
  /** Scales available at the next submission. */
  dimensions: Default<Scale[], []>;

  /** Description being edited. */
  draft: PerSession<Default<string, "">>;

  /** Description being analyzed. */
  submitted: PerUser<Default<string, "">>;

  /** A new submission after dismissal can retry an unchanged description. */
  attempt: PerUser<Default<number, 0>>;

  /** Instructions for the current analysis. */
  system: PerUser<Default<string, "">>;
};

/** Describes the available labels and numeric ranges in rubric order. */
function buildQuickAddSystemPrompt(dims: Scale[]): string {
  if (dims.length === 0) {
    return `You are helping fill in a decision rubric that has no dimensions yet.
Given a description of an option, give it a short, suitable name, return an
empty extractedValues list, and explain your reading in one sentence.`;
  }
  const lines = dims.map((dim) =>
    dim.type === "categorical"
      ? `- ${dim.name} (categorical): one of ${
        dim.categories.map((c) => `"${c.label}" (${c.score} pts)`).join(", ")
      }`
      : `- ${dim.name} (numeric): a number from ${dim.numericMin} to ${dim.numericMax}`
  );
  return `You are helping fill in a decision rubric.

Dimensions:
${lines.join("\n")}

Given a description of an option, return:
1. optionName: a short, suitable name for the option
2. extractedValues: a value for each dimension the description supports. Use
   the dimension names exactly; for a categorical dimension use one of its
   labels exactly; for a numeric one a number within its range. Leave out any
   dimension the description says nothing about.
3. A confidence (high, medium, low) for each value
4. reasoning: one or two sentences on how you read the description`;
}

const edit = handler<{ value: string }, Input>((e, s) => {
  s.draft = e.value;
});

const analyze = handler<void, Input>((_, s) => {
  const description = s.draft.trim();
  if (description === "") return;
  if (s.submitted === "") s.attempt += 1;
  s.system = buildQuickAddSystemPrompt(s.dimensions);
  s.submitted = description;
});

const dismiss = handler<void, Input>((_, s) => {
  s.submitted = "";
});

const clear = handler<void, Input>((_, s) => {
  s.draft = "";
  s.submitted = "";
});

/** Extracts candidate values without committing them to the ranking. */
export const Extraction = pattern((s: PatternState<Input>) => {
  const reply = generateObject<QuickAddResponse>({
    model: "anthropic:claude-haiku-4-5",
    context: { attempt: s.attempt },
    system: s.system,
    prompt: s.submitted,
  });
  return {
    draft: s.draft,
    prompt: s.submitted,
    system: s.system,
    result: reply.result,
    pending: reply.pending,
    error: reply.error,
    edit: edit(s),
    analyzeQuickAdd: analyze(s),
    dismissQuickAdd: dismiss(s),
    clearQuickAdd: clear(s),
  };
});
