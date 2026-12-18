/** Tests Quick Add up to the boundary between extraction and value fitting. */

import { mock, test, wait } from "@commonfabric/pattern-language/test";

import { Extraction } from "./extraction.ts";

/** A description costs no request until it is submitted. */
export const proposal =
  test("submits the scales and preserves raw values", (t) => {
    const a = t.owner("Ada");
    const tab = a.session("Other");
    const other = t.writer("Ben");
    const p = Extraction({
      dimensions: [
        {
          name: "Location",
          type: "categorical",
          categories: [
            { label: "Excellent", score: 10 },
            { label: "Good", score: 7 },
            { label: "Fair", score: 4 },
            { label: "Poor", score: 1 },
          ],
          numericMin: 0,
          numericMax: 10,
        },
        {
          name: "Rent",
          type: "numeric",
          categories: [],
          numericMin: 1000,
          numericMax: 3000,
        },
      ],
    });
    return [
      mock("model", {
        ok:
          '{"optionName":"Sunny Loft","extractedValues":[{"dimensionName":"Location","value":"excellent","confidence":"high"},{"dimensionName":"Rent","value":"$2,100","confidence":"medium"},{"dimensionName":"Parking","value":"Yes","confidence":"low"}],"reasoning":"Near the park reads as a great location."}',
      }),
      a.sees(p.pending, false),
      a.sees(p.result, undefined),
      a.sends(p.edit, { value: "   " }),
      a.sends(p.analyzeQuickAdd, undefined),
      a.sees(p.pending, false),
      a.sends(p.edit, { value: " A sunny loft near the park " }),
      a.sees(p.prompt, ""),
      wait(1),
      a.sends(p.analyzeQuickAdd, undefined),
      a.sees(p.prompt, "A sunny loft near the park"),
      a.sees(
        p.system,
        'You are helping fill in a decision rubric.\n\nDimensions:\n- Location (categorical): one of "Excellent" (10 pts), "Good" (7 pts), "Fair" (4 pts), "Poor" (1 pts)\n- Rent (numeric): a number from 1000 to 3000\n\nGiven a description of an option, return:\n1. optionName: a short, suitable name for the option\n2. extractedValues: a value for each dimension the description supports. Use\n   the dimension names exactly; for a categorical dimension use one of its\n   labels exactly; for a numeric one a number within its range. Leave out any\n   dimension the description says nothing about.\n3. A confidence (high, medium, low) for each value\n4. reasoning: one or two sentences on how you read the description',
      ),
      a.sees(p.pending, true),
      a.sends(p.edit, { value: "Another option" }),
      a.sees(p.prompt, "A sunny loft near the park"),
      wait(1),
      a.sees(p.pending, false),
      a.sees(p.error, undefined),
      a.sees(p.result, {
        optionName: "Sunny Loft",
        extractedValues: [
          { dimensionName: "Location", value: "excellent", confidence: "high" },
          { dimensionName: "Rent", value: "$2,100", confidence: "medium" },
          { dimensionName: "Parking", value: "Yes", confidence: "low" },
        ],
        reasoning: "Near the park reads as a great location.",
      }),
      a.sees(p.draft, "Another option"),
      tab.sees(p.draft, ""),
      tab.sees(p.prompt, "A sunny loft near the park"),
      tab.sees(p.result, { optionName: "Sunny Loft" }),
      other.sees(p.system, ""),
      other.sees(p.prompt, ""),
      other.sees(p.result, undefined),
      a.sends(p.clearQuickAdd, undefined),
      a.sees(p.draft, ""),
      a.sees(p.prompt, ""),
      a.sees(p.result, undefined),
      a.sees(p.pending, false),
    ];
  });

/** Invalid confidence is a decode failure even when the number is valid. */
export const errors =
  test("dismisses a failed analysis and accepts a new request", (t) => {
    const a = t.owner("Ada");
    const p = Extraction({
      dimensions: [{
        name: "Rent",
        type: "numeric",
        categories: [],
        numericMin: 1000,
        numericMax: 3000,
      }],
    });
    return [
      mock("model", {
        ok:
          '{"optionName":"Loft","extractedValues":[{"dimensionName":"Rent","value":2100,"confidence":"certain"}],"reasoning":"Listed"}',
      }),
      mock("model", { error: "Timeout" }),
      mock("model", {
        ok:
          '{"optionName":"Cottage","extractedValues":[{"dimensionName":"Rent","value":2250,"confidence":"high"}],"reasoning":"Listed"}',
      }),
      a.sends(p.edit, { value: "Loft" }),
      a.sends(p.analyzeQuickAdd, undefined),
      a.sees(p.pending, true),
      wait(1),
      a.sees(p.result, undefined),
      a.sees(p.error, "Decode"),
      a.sends(p.dismissQuickAdd, undefined),
      a.sees(p.error, undefined),
      a.sees(p.draft, "Loft"),
      a.sends(p.edit, { value: "A houseboat" }),
      a.sends(p.analyzeQuickAdd, undefined),
      a.sees(p.pending, true),
      wait(1),
      a.sees(p.error, "Timeout"),
      a.sees(p.pending, false),
      a.sends(p.dismissQuickAdd, undefined),
      a.sees(p.draft, "A houseboat"),
      a.sees(p.prompt, ""),
      a.sends(p.edit, { value: "Cottage" }),
      a.sends(p.analyzeQuickAdd, undefined),
      a.sees(p.pending, true),
      wait(1),
      a.sees(p.result, {
        optionName: "Cottage",
        extractedValues: [{ value: 2250, confidence: "high" }],
      }),
      a.sees(p.error, undefined),
    ];
  });

/** The empty scale prompt still allows naming a proposed option. */
export const empty =
  test("asks for no values when there are no dimensions", (t) => {
    const a = t.owner("Ada");
    const p = Extraction({});
    return [
      mock("model", {
        ok: '{"optionName":"Park","extractedValues":[],"reasoning":"Outside"}',
      }),
      a.sends(p.edit, { value: "Picnic in the park" }),
      a.sends(p.analyzeQuickAdd, undefined),
      a.sees(
        p.system,
        "You are helping fill in a decision rubric that has no dimensions yet.\nGiven a description of an option, give it a short, suitable name, return an\nempty extractedValues list, and explain your reading in one sentence.",
      ),
      a.sees(p.pending, true),
      wait(1),
      a.sees(p.result, {
        optionName: "Park",
        extractedValues: [],
        reasoning: "Outside",
      }),
    ];
  });

/** Dismissing an error permits another request for the same draft. */
export const retry = test("retries unchanged text after a timeout", (t) => {
  const a = t.owner("Ada");
  const p = Extraction({});
  return [
    mock("model", { error: "Timeout" }),
    mock("model", {
      ok: '{"optionName":"Loft","extractedValues":[],"reasoning":"Listed"}',
    }),
    a.sends(p.edit, { value: "Loft" }),
    a.sends(p.analyzeQuickAdd, undefined),
    a.sees(p.pending, true),
    wait(1),
    a.sees(p.error, "Timeout"),
    a.sends(p.dismissQuickAdd, undefined),
    a.sees(p.draft, "Loft"),
    a.sends(p.analyzeQuickAdd, undefined),
    a.sees(p.prompt, "Loft"),
    a.sees(p.pending, true),
    wait(1),
    a.sees(p.error, undefined),
    a.sees(p.result, {
      optionName: "Loft",
      extractedValues: [],
      reasoning: "Listed",
    }),
  ];
});
