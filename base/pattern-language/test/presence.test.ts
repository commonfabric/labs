import {
  type Presence,
  present,
  type Principal,
} from "@commonfabric/pattern-language";
import { PlainPresence } from "@commonfabric/pattern-language/plain-eval";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

describe("present()", () => {
  it("keeps entries per tab and owner through updates, clear and leave", () => {
    const rooms = new PlainPresence();
    const board = {};
    const viewer = {} as Principal;
    const first = rooms.join(viewer);
    const second = rooms.join(viewer);
    const third = rooms.join({} as Principal);
    interface State {
      pointer: Presence<number>;
      online: Presence<boolean>;
    }
    const defaults: State = { pointer: undefined, online: true };
    const a = first.bind(board, defaults);
    const b = second.bind(board, defaults);
    const c = third.bind(board, defaults);
    expect(present(c.online).map((row) => row.own)).toEqual([
      false,
      false,
      true,
    ]);
    a.pointer = 1;
    b.pointer = 1;
    c.pointer = 2;
    a.pointer = 3;
    expect(
      present(b.pointer).map((
        row,
      ) => [row.value, row.own, row.principal === viewer]),
    ).toEqual([
      [3, false, true],
      [1, true, true],
      [2, false, false],
    ]);
    expect(present(first.bind({}, defaults).pointer)).toEqual([]);
    b.pointer = undefined;
    third.leave();
    expect(present(b.pointer)).toEqual([{
      principal: viewer,
      own: false,
      value: 3,
    }]);
    expect(present(a.online)).toHaveLength(2);
    expect(() => c.pointer).toThrow("ended");
  });
});
