/** Drives the question tool directly and through a model turn. */

import { mock, test, wait } from "@commonfabric/pattern-language/test";

import { Clarification } from "./question.ts";

/** Omitting options clears any quick choices from the previous question. */
export const questions =
  test("keeps options only for the active question", (t) => {
    const a = t.owner("Ada");
    const p = Clarification({ system: "Clarify the request." });
    return [
      a.sees(p.pendingQuestion, undefined),
      a.sends(p.askUserQuestion, { question: "Which day?" }),
      a.sees(p.pendingQuestion, { question: "Which day?", options: [] }),
      a.sends(p.askUserQuestion, {
        question: "Indoors?",
        options: ["Yes", "No"],
      }),
      a.sees(p.pendingQuestion, {
        question: "Indoors?",
        options: ["Yes", "No"],
      }),
      a.sends(p.askUserQuestion, { question: "Where?" }),
      a.sees(p.pendingQuestion, { question: "Where?", options: [] }),
    ];
  });

/** A tool call updates the same question that the caller reads. */
export const turn = test("records the dialog's clarification", (t) => {
  const a = t.owner("Ada");
  const p = Clarification({ system: "Clarify the request." });
  return [
    mock("model", {
      ok:
        '{"text":"","calls":[{"name":"askUserQuestion","input":{"question":"Which day?","options":["Saturday","Sunday"]}}]}',
    }),
    mock("model", { ok: "Waiting for a day." }),
    a.sees(p.pending, false),
    a.sees(p.messages, []),
    wait(1),
    a.sends(p.addMessage, { text: "Plan a picnic" }),
    a.sees(p.pending, true),
    wait(1),
    a.sees(p.pending, false),
    a.sees(p.pendingQuestion, {
      question: "Which day?",
      options: ["Saturday", "Sunday"],
    }),
    a.sees(p.messages, (rows) => rows[4].text === "Waiting for a day."),
  ];
});

/** Invalid tool input cannot replace a question. */
export const invalid = test("refuses a nontext option", (t) => {
  const a = t.owner("Ada");
  const p = Clarification({ system: "Clarify the request." });
  return [
    a.sends(p.askUserQuestion, { question: "Which day?" }),
    mock("model", {
      ok:
        '{"text":"go","calls":[{"name":"askUserQuestion","input":{"question":"Replace?","options":[1]}}]}',
    }),
    a.sends(p.addMessage, { text: "Plan a picnic" }),
    wait(1),
    a.sees(p.pending, false),
    a.sees(p.messages, (rows) => rows[3].state === "error"),
    a.sees(p.pendingQuestion, { question: "Which day?", options: [] }),
  ];
});
