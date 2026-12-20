/** Records the time of each invocation of a shared counter. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./test-cross-piece-server.tsx";

/** The empty message gives way to exactly one list item per send. */
export const invocations = test("logs two calls to the counter", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ counter: 0, invocationLog: [] });
  return [
    owner.sees(subject.name, "Cross-Piece Test Server"),
    owner.sees(subject.counter, 0),
    owner.sees(subject.invocationLog, []),
    owner.fills(control("status", "Counter Value: 0"), ""),
    owner.fills(control("note", "No invocations yet"), ""),
    owner.lacks(control("listitem", "Invocation 1")),
    owner.sends(subject.incrementCounter, {}),
    owner.sees(subject.counter, 1),
    owner.sees(subject.invocationLog, ["Invoked at 2023-11-14T22:13:20.000Z"]),
    owner.fills(control("status", "Counter Value: 1"), ""),
    owner.lacks(control("note", "No invocations yet")),
    owner.fills(control("listitem", "Invocation 1"), ""),
    owner.lacks(control("listitem", "Invocation 2")),
    owner.sends(subject.incrementCounter, {}),
    owner.sees(subject.counter, 2),
    owner.sees(subject.invocationLog, (rows) => rows.length === 2),
    owner.fills(control("listitem", "Invocation 1"), ""),
    owner.fills(control("listitem", "Invocation 2"), ""),
    owner.lacks(control("listitem", "Invocation 3")),
  ];
});
