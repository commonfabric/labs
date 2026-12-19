import { evaluatePlainSource } from "@commonfabric/pattern-compiler";
import { expect } from "@std/expect";

import { open, TITLE } from "@commonfabric/pattern-language";
import { describe, it } from "@commonfabric/test-support/test";

describe("T-LANG-31 plain evaluation", () => {
  it("returns the room itself and reads the current title", () => {
    const room = { title: "First" };
    const evaluate = () => ({ [TITLE]: room.title, choose: () => open(room) });
    expect(evaluate().choose()).toBe(room);
    expect(
      evaluatePlainSource(
        [room, open, TITLE],
        "(room,open,TITLE)=>{const applied = {[TITLE]:room.title};return [open(room).title, applied[TITLE]];}",
      ),
    ).toEqual(["First", "First"]);
    expect(evaluate()[TITLE]).toBe("First");
    room.title = "Second";
    expect(evaluate()[TITLE]).toBe("Second");
  });
});
