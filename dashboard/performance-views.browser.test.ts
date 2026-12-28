import { assert } from "@std/assert";
import { test } from "@commonfabric/test-support/test";
import { HISTORY_ROW_RULES } from "./chart-layout.ts";

test("a benchmark row shows a long name in full", () => {
  const host = document.createElement("div");
  host.style.width = "600px";
  const shadow = host.attachShadow({ mode: "open" });
  document.body.append(host);
  try {
    for (
      const name of [
        "open the board in the web page, server just started ".repeat(4),
        "openTheBoardInTheWebPage".repeat(12),
      ]
    ) {
      shadow.innerHTML =
        `<style>${HISTORY_ROW_RULES}</style><div class="brow">` +
        `<div class="bspark"></div><div class="bmeta">` +
        `<span class="bname">${name}</span><span class="bval">979ms</span>` +
        `</div></div>`;
      const label = shadow.querySelector<HTMLElement>(".bname")!;
      const row = shadow.querySelector<HTMLElement>(".brow")!;
      assert(label.offsetHeight > 30, "the name takes one line");
      assert(label.scrollWidth <= label.clientWidth, "the name is cut off");
      assert(
        label.getBoundingClientRect().bottom <=
          row.getBoundingClientRect().bottom,
        "the name runs out of its row",
      );
    }
  } finally {
    host.remove();
  }
});
