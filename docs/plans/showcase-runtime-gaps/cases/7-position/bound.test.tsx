import { button, test } from "@commonfabric/pattern-language/test";
import P from "./bound.tsx";
export const a = test("bound", (t) => {
  const ama = t.owner("Ama");
  const p = P({});
  return [
    ama.presses(button("Room")),
  ];
});
