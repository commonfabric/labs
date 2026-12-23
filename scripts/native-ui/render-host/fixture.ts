/** Makes small successful CRAB replies for isolated WebView checks. */

import { FrameWriter } from "../../../runtime/client/src/protocol/binary.ts";

/** Encodes the fixture's template registration and root mount. */
export function mount(
  write: (w: FrameWriter) => void,
  constants: string[] = [],
) {
  const w = new FrameWriter();
  const hash = new Uint8Array(32).fill(42);
  w.u8(0);
  w.u32(1);
  w.bytes(hash);
  w.u32(7);
  w.u32(3);
  write(w);
  w.u32(0);
  w.u32(constants.length);
  for (const [id, value] of constants.entries()) {
    w.u32(id);
    w.u8(4);
    w.text(value);
  }
  w.u32(1);
  w.u8(0);
  w.u32(11);
  w.bytes(hash);
  w.u32(7);
  w.u8(0);
  return w.finish().toBase64();
}

export function binding(w: FrameWriter, name: string, reviewed = false) {
  w.u32(1);
  w.text(name);
  const hash = new Uint8Array(32).fill(42);
  w.u8(reviewed ? 3 : 0);
  w.u32(8);
  if (reviewed) {
    w.u32(9);
    w.bytes(hash);
    w.u32(0);
  }
  w.u32(0);
  w.u32(0);
  w.u32(0);
  w.u32(0);
  w.u8(0);
}

export function button(reviewed: boolean) {
  const declarations = reviewed
    ? Object.entries({
      "data-ui-action": "Choose",
      "data-ui-event-integrity": "Choice",
      "data-ui-pattern": "Choice",
    })
    : [];
  return mount((w) => {
    w.u8(7);
    w.text("cf-button");
    w.u32(declarations.length);
    for (const [id, [name]] of declarations.entries()) {
      w.text(name);
      w.u8(0);
      w.u32(id);
    }
    binding(w, "click", reviewed);
    w.u32(1);
    w.u8(1);
    w.text("Choose");
  }, declarations.map(([, value]) => value));
}
