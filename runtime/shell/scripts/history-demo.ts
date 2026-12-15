/** Mounts projected text rows and argument-free verbs from a directory instance. */

import { RowDriver } from "@commonfabric/lib-shell/row";

import { SigningKey } from "../../row-client/src/identity/mod.ts";
import {
  HistoryScrubberController,
  mountHistoryScrubber,
  projectedHistoryView,
} from "../src/row/history-scrubber.ts";
import { projectedRows } from "../src/row/projected-rows.ts";

const params = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
if (!params.has("owner")) {
  document.querySelector("section")!.textContent =
    "Open the private link from the demo terminal.";
} else {
  await start(params);
}

/** Opens the disposable owner session after removing its fragment. */
async function start(params: URLSearchParams) {
  const key = new SigningKey(Uint8Array.fromHex(params.get("owner")!));
  params.delete("owner");
  const driver = await RowDriver.connectDirectory(
    location.origin,
    key,
    params.get("identity")!,
    params.get("space")!,
  );
  const app = document.querySelector("section")!;
  const render = projectedRows(app);
  const view = projectedHistoryView(driver, {
    instance: params.get("instance")!,
    view: Number(params.get("view")),
    subId: 1,
    window: { cursor: new Uint8Array(), count: 65536 },
  }, render);
  const controller = new HistoryScrubberController(driver, view);
  controller.addEventListener(
    "change",
    () => app.inert = controller.state.busy,
  );
  await mountHistoryScrubber(document.querySelector("header")!, controller);
}
