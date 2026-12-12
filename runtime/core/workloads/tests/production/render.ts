/** Applies captured WebSocket deliveries to a fresh release Wasm and DOM. */

import { browserCoreCodec } from "../../../abi/browser-codec.ts";
import {
  bindWasmCore,
  FrameReader,
  Renderer,
} from "../../../../row-client/src/mod.ts";
import { readCoreReply } from "../../../../row-client/src/protocol/binary.ts";
import { testDom } from "../../../../row-client/test/dom.ts";

const bytes = await Deno.readFile(
  "runtime/core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm",
);
const wasm = await WebAssembly.instantiate(bytes, {});
const core = bindWasmCore(wasm.instance.exports);
const { document, root } = testDom();
const renderer = new Renderer(document, root);
const frames = new FrameReader(await Deno.readFile(Deno.args[0]), "payload");
let sequence = 0n;
const views = [];
for (const bytes of frames.list(() => frames.blob())) {
  const delivery = browserCoreCodec.encodeDelivery(bytes, ++sequence, "live");
  browserCoreCodec.decodeDelivery(
    readCoreReply(await core.deliver(delivery)),
    sequence,
  );
  const batch = browserCoreCodec.decodeChanges(
    readCoreReply(await core.tick(Date.now())),
  );
  for (const t of batch.templates ?? []) {
    renderer.registerTemplate(t.key, t.definition, t.constants);
  }
  const issues = renderer.apply(batch.changes);
  if (issues.length) throw new Error(JSON.stringify(issues));
  views.push(root.textContent);
}
console.log(JSON.stringify(views));
