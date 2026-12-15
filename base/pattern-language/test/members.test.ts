import { evaluatePlainSource } from "@commonfabric/pattern-compiler";
import { members, type Principal } from "@commonfabric/pattern-language";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { withPlainEvalIntegrity } from "../src/plain-eval.ts";

describe("members()", () => {
  it("reads the fixture's current or referenced space for this evaluation only", () => {
    const room = {};
    const owner = {} as Principal;
    const entries: ReturnType<typeof members> = [
      { subject: owner, role: "owner" },
      { subject: undefined, role: "sender" },
    ];
    const fixture = Object.assign(() => false, {
      members: (ref?: object) => ref === room ? entries : entries.slice(0, 1),
    });
    withPlainEvalIntegrity(fixture, () => {
      expect(members()).toEqual([entries[0]]);
      expect(members(room)).toEqual(entries);
    });
    expect(evaluatePlainSource(
      [[room], members],
      "(rooms, list) => [list().length, ...rooms.map(room => list(room).length)]",
      fixture,
    )).toEqual([1, 2]);
    expect(() => members()).toThrow("member list");
  });
});
