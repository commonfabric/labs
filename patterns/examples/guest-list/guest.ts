/** Sends each button's row back to the pattern by its frame-local handle. */

import { connect } from "@commonfabric/pattern-language/guest";

import type { ListContract } from "./contract.ts";

connect<ListContract>().then((conn) => {
  const list = document.querySelector("ul")!;
  const render = () => {
    list.replaceChildren();
    for (const row of conn.inputs.items ?? []) {
      const entry = document.createElement("li");
      const select = document.createElement("button");
      select.textContent = "Select";
      select.onclick = () => {
        void conn.verbs.select({ item: conn.rowId(row) });
      };
      const bump = document.createElement("button");
      bump.textContent = "+1";
      bump.onclick = () => {
        void conn.verbs.bump({ item: conn.rowId(row) });
      };
      entry.append(`${row.label} (${row.count}) `, select, bump);
      list.append(entry);
    }
  };
  render();
  conn.onChange(render);
});
