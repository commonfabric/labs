/** Displays the pattern's count and sends one increment per click. */

import { connect } from "@commonfabric/pattern-language/guest";

import type { CounterContract } from "./contract.ts";

connect<CounterContract>().then((guest) => {
  const count = document.getElementById("count")!;
  const render = () => {
    count.textContent = String(guest.inputs.count ?? "");
  };
  render();
  guest.onChange(render);
  document.getElementById("step")!.addEventListener("click", () => {
    void guest.verbs.increment({ by: 1 });
  });
});
