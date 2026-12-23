import { button, test } from "@commonfabric/pattern-language/test";
import P from "./offset.tsx";
export const a = test("offset", (t) => {
  const ama = t.owner("Ama");
  const p = P({});
  return [
    ama.presses(button("Room")),
  ];
});
