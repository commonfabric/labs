/** Recomputes locals captured by each index and separator. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./main.tsx";

/** Check all seven spans in order, including both inline comparisons. */
export const locals =
  test("moves the selection then replaces the last letter", (t) => {
    const owner = t.owner("Ada");
    const subject = Subject({
      letters: ["a", "b", "c"],
      selection: "b",
      visible: 2,
    });
    return [
      owner.fills(
        control("group", "0 | away | miss | miss | away | off | flex | a"),
        "",
      ),
      owner.fills(
        control("group", "1 | here | match | match | here | on | flex | b"),
        "",
      ),
      owner.fills(
        control("group", "2 | away | miss | miss | away | off | none | c"),
        "",
      ),
      owner.fills(control("note", "a-b-c"), ""),
      owner.fills(control("note", "a+b+c"), ""),
      owner.sends(subject.selectC, {}),
      owner.fills(
        control("group", "0 | away | miss | miss | away | off | flex | a"),
        "",
      ),
      owner.fills(
        control("group", "1 | away | miss | miss | away | off | flex | b"),
        "",
      ),
      owner.fills(
        control("group", "2 | here | match | match | here | on | none | c"),
        "",
      ),
      owner.fills(control("note", "a-b-c"), ""),
      owner.fills(control("note", "a+b+c"), ""),
      owner.sends(subject.renameLast, {}),
      owner.fills(
        control("group", "0 | away | miss | miss | away | off | flex | a"),
        "",
      ),
      owner.fills(
        control("group", "1 | away | miss | miss | away | off | flex | b"),
        "",
      ),
      owner.fills(
        control("group", "2 | away | miss | miss | away | off | none | z"),
        "",
      ),
      owner.fills(control("note", "a-b-z"), ""),
      owner.fills(control("note", "a+b+z"), ""),
    ];
  });
