/** Exercises typed GETs against a queue of offline HTTP bodies. */

import { mock, test, wait } from "@commonfabric/pattern-language/test";

import FetchExample from "./fetch-mock.ts";

/** The example resource supplies both required fields in one response. */
export const example = test("reads the example answer and label", (t) => {
  const a = t.owner("Ada");
  const data = FetchExample({});
  return [
    mock("http", { ok: '{"answer":42,"label":"mocked"}' }),
    a.sees(data.url, "/api/example"),
    a.sees(data.pending, true),
    a.sees(data.result, undefined),
    wait(1),
    a.sees(data.result, { answer: 42, label: "mocked" }),
    a.sees(data.pending, false),
    a.sees(data.error, undefined),
  ];
});

/** Idle reads leave the first body queued and clearing drops the last result. */
export const selection = test("fetches only the selected path", (t) => {
  const a = t.owner("Ada");
  const data = FetchExample({ url: "" });
  return [
    mock("http", { ok: '{"answer":0,"label":"first"}' }),
    mock("http", { ok: '{"answer":-3,"label":"second"}' }),
    a.sees(data.pending, false),
    a.sees(data.result, undefined),
    a.sees(data.error, undefined),
    wait(1),
    a.sends(data.select, { url: "  " }),
    a.sees(data.pending, false),
    wait(1),
    a.sends(data.select, { url: "/api/one" }),
    a.sees(data.pending, true),
    wait(1),
    a.sees(data.result, { answer: 0, label: "first" }),
    a.sends(data.select, { url: "/api/two" }),
    a.sees(data.result, undefined),
    a.sees(data.pending, true),
    wait(1),
    a.sees(data.result, { answer: -3, label: "second" }),
    a.sends(data.select, { url: "" }),
    a.sees(data.pending, false),
    a.sees(data.result, undefined),
    a.sees(data.error, undefined),
  ];
});

/** Both syntax and schema errors clear before the next request settles. */
export const failures =
  test("recovers from decode and connector errors", (t) => {
    const a = t.owner("Ada");
    const data = FetchExample({});
    return [
      mock("http", { ok: "{" }),
      mock("http", { ok: '{"answer":"42","label":"wrong type"}' }),
      mock("http", { ok: '{"answer":42}' }),
      mock("http", { error: "Timeout" }),
      mock("http", { ok: '{"answer":42,"label":"recovered"}' }),
      a.sees(data.pending, true),
      wait(1),
      a.sees(data.error, "Decode"),
      a.sees(data.result, undefined),
      a.sends(data.select, { url: "/wrong" }),
      a.sees(data.error, undefined),
      a.sees(data.pending, true),
      wait(1),
      a.sees(data.error, "Decode"),
      a.sees(data.result, undefined),
      a.sends(data.select, { url: "/missing" }),
      a.sees(data.pending, true),
      wait(1),
      a.sees(data.error, "Decode"),
      a.sees(data.result, undefined),
      a.sends(data.select, { url: "/slow" }),
      a.sees(data.pending, true),
      wait(1),
      a.sees(data.pending, false),
      a.sees(data.error, "Timeout"),
      a.sees(data.result, undefined),
      a.sends(data.select, { url: "/valid" }),
      a.sees(data.error, undefined),
      a.sees(data.pending, true),
      wait(1),
      a.sees(data.result, { answer: 42, label: "recovered" }),
      a.sees(data.pending, false),
      a.sees(data.error, undefined),
    ];
  });
