/** A single queued answer must survive both idle reads and blank submissions. */

import {
  control,
  field,
  mock,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Chat from "./main.tsx";

/** Checks the question and response in the view and through the public outputs. */
export const questions =
  test("replaces an answer with a failed request", (t) => {
    const a = t.owner("Ada");
    const chat = Chat({ title: "Ask anything" });
    return [
      mock("model", { ok: "4." }),
      a.sees(chat.name, "Ask anything"),
      a.sees(
        chat.system,
        "You are a helpful assistant. Answer questions clearly and concisely.",
      ),
      a.fills(control("heading", "Ask anything"), ""),
      a.sees(chat.question, ""),
      a.lacks(control("heading", "Your Question:")),
      a.sees(chat.pending, false),
      a.sees(chat.response, undefined),
      a.sees(chat.error, undefined),
      wait(1),
      a.fills(field("Question"), "   "),
      a.presses(control("form", "Ask")),
      a.sees(chat.question, ""),
      a.lacks(control("heading", "Your Question:")),
      a.lacks(control("status", "Thinking...")),
      wait(1),
      a.fills(field("Question"), "  What is 2+2?  "),
      a.presses(control("form", "Ask")),
      a.sees(chat.pending, true),
      a.fills(control("status", "Thinking..."), ""),
      wait(1),
      a.sees(chat.question, "What is 2+2?"),
      a.fills(control("heading", "Your Question:"), ""),
      a.fills(control("blockquote", "What is 2+2?"), ""),
      a.sees(chat.response, "4."),
      a.fills(control("heading", "LLM Response:"), ""),
      a.fills(control("note", "4."), ""),
      a.lacks(control("status", "Thinking...")),
      mock("model", { error: "Timeout" }),
      a.fills(field("Question"), "And 3+3?"),
      a.presses(control("form", "Ask")),
      a.sees(chat.pending, true),
      a.sees(chat.response, undefined),
      a.lacks(control("note", "4.")),
      wait(1),
      a.sees(chat.question, "And 3+3?"),
      a.fills(control("blockquote", "And 3+3?"), ""),
      a.lacks(control("blockquote", "What is 2+2?")),
      a.sees(chat.response, undefined),
      a.sees(chat.error, "Timeout"),
      a.sees(chat.pending, false),
      a.lacks(control("heading", "LLM Response:")),
      a.lacks(control("status", "Thinking...")),
    ];
  });

/** A blank submission in a second tab cannot take the first tab's draft. */
export const drafts = test("submits only this session's question", (t) => {
  const a = t.owner("Ada");
  const other = a.session("Other");
  const chat = Chat({});
  return [
    a.sees(chat.name, "LLM Test"),
    a.fills(control("heading", "LLM Test"), ""),
    mock("model", { ok: "Paris" }),
    a.fills(field("Question"), "Capital of France?"),
    other.presses(control("form", "Ask")),
    other.sees(chat.question, ""),
    a.presses(control("form", "Ask")),
    a.sees(chat.pending, true),
    wait(1),
    other.sees(chat.response, "Paris"),
    other.fills(field("Question"), "   "),
    other.presses(control("form", "Ask")),
    a.sees(chat.question, "Capital of France?"),
    a.sees(chat.response, "Paris"),
  ];
});

/** The same submission contract applies to callers and to the form. */
export const send =
  test("accepts a writer's message and refuses a reader", (t) => {
    const a = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Eve");
    const chat = Chat({});
    return [
      mock("model", { ok: "4." }),
      writer.sends(chat.ask, { detail: { message: "   " } }),
      a.sees(chat.question, ""),
      a.sees(chat.pending, false),
      wait(1),
      writer.sends(chat.ask, { detail: { message: "  What is 2+2?  " } }),
      a.sees(chat.question, "What is 2+2?"),
      a.sees(chat.pending, true),
      wait(1),
      a.sees(chat.response, "4."),
      reader.sends(chat.ask, { detail: { message: "Change it" } }).refused(
        "policy",
      ),
      a.sees(chat.question, "What is 2+2?"),
      mock("model", { error: "Timeout" }),
      writer.sends(chat.ask, { detail: { message: "And 3+3?" } }),
      a.sees(chat.pending, true),
      wait(1),
      a.sees(chat.response, undefined),
      a.sees(chat.error, "Timeout"),
    ];
  });
