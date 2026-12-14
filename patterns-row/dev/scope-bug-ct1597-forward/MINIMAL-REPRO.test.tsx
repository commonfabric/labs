/** Renders a per-user name in the question header. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./main.tsx";

/** Both instances keep the body below the header. */
export const header =
  test("renders default and trimmed names with their questions", (t) => {
    const owner = t.owner("Ada");
    const reader = t.reader("Bea");
    const empty = Subject({});
    const named = Subject({ question: "Lunch?", myName: "  Ada  " });
    return [
      owner.sees(empty.name, "ct1597-minimal-repro"),
      owner.fills(
        control("banner", 'Where should we eat? me is: ""', empty),
        "",
      ),
      owner.fills(control("banner", 'Lunch? me is: "Ada"', named), ""),
      owner.fills(
        control("main", "(body — renders below the header)", empty),
        "",
      ),
      owner.fills(
        control("main", "(body — renders below the header)", named),
        "",
      ),
      // The creation input seeds every viewer's slot.
      reader.fills(
        control("banner", 'Where should we eat? me is: ""', empty),
        "",
      ),
      reader.fills(control("banner", 'Lunch? me is: "Ada"', named), ""),
    ];
  });
