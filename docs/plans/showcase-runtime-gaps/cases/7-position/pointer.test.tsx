import { button, test } from "@commonfabric/pattern-language/test";
import P from "./pointer.tsx";
export const a = test("pointer", (t) => {
  const ama = t.owner("Ama");
  const p = P({});
  return [
    ama.presses(button("Room")),
  ];
});
