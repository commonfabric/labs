/** Checks the prompt boundaries and the treatment of incomplete budgets. */

import { test } from "@commonfabric/pattern-language/test";

import Suggestion from "./suggestion.ts";

/** A topic separates the two parts of the prompt. */
export const detailed =
  test("names the topic between request and details", (t) => {
    const owner = t.owner("Ada");
    const app = Suggestion({});
    return [
      owner.sends(app.prepare, {
        topic: "a picnic",
        request: "Plan: ",
        details: ". Keep it short.",
      }),
      owner.sees(app.prompt, "Plan: a picnic. Keep it short."),
    ];
  });

/** Details are optional. */
export const brief = test("needs no details", (t) => {
  const owner = t.owner("Ada");
  const app = Suggestion({});
  return [
    owner.sends(app.prepare, { topic: "tides", request: "Summarize " }),
    owner.sees(app.prompt, "Summarize tides"),
  ];
});

/** Empty or absent topics suppress the whole request. */
export const noTopic = test("leaves the prompt empty without a topic", (t) => {
  const owner = t.owner("Ada");
  const blank = Suggestion({ prompt: "Previous" });
  const missing = Suggestion({ prompt: "Previous" });
  return [
    owner.sends(blank.prepare, {
      topic: "",
      request: "Plan: ",
      details: ". Keep it short.",
    }),
    owner.sees(blank.prompt, ""),
    owner.sends(missing.prepare, { request: "Plan: " }),
    owner.sees(missing.prompt, ""),
  ];
});

/** All lines contribute to the total. */
export const full = test("adds every amount", (t) => {
  const owner = t.owner("Ada");
  const app = Suggestion({});
  return [
    owner.sends(app.add, { amount: 120 }),
    owner.sends(app.add, { amount: 80 }),
    owner.sends(app.add, { amount: 5 }),
    owner.sees(app.count, 3),
    owner.sees(app.total, 205),
  ];
});

/** An incomplete line leaves the sum unchanged. */
export const missing = test("counts a missing amount as zero", (t) => {
  const owner = t.owner("Ada");
  const app = Suggestion({});
  return [
    owner.sends(app.add, { amount: 40 }),
    owner.sends(app.add, {}),
    owner.sees(app.count, 2),
    owner.sees(app.total, 40),
  ];
});

/** An empty budget has no cost. */
export const empty = test("returns zero for no items", (t) => {
  const owner = t.owner("Ada");
  const app = Suggestion({});
  return [owner.sees(app.total, 0)];
});

/** A reader can check the estimate but cannot edit the request or amounts. */
export const access = test("shares estimates and protects the request", (t) => {
  const owner = t.owner("Ada");
  const reader = t.reader("Ben");
  const app = Suggestion({});
  return [
    owner.sends(app.prepare, { request: "Plan: ", topic: " " }),
    reader.sees(app.prompt, "Plan:  "),
    owner.sends(app.add, { amount: 3.5 }),
    owner.sends(app.add, { amount: -1 }),
    reader.sees(app.total, 2.5),
    reader.sends(app.prepare, { request: "Replace" }).refused("policy"),
    reader.sends(app.add, { amount: 1 }).refused("policy"),
    owner.sees(app.prompt, "Plan:  "),
    owner.sees(app.total, 2.5),
  ];
});
