import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { FrameReader, FrameWriter } from "./binary.ts";
import { type BlobRef, readBlobRef, UploadedFile } from "./blob.ts";
import { readValue, writeValue } from "./outcome.ts";

const file: BlobRef = {
  kind: "blob",
  hash: "11".repeat(32),
  space: "22".repeat(32),
  mediaType: "image/png",
  size: 12345678901n,
};

describe("file references", () => {
  it("preserves array entries in a stored field without a receipt", () => {
    const field = { kind: "array", items: [file, file] } as const;
    const writer = new FrameWriter("payload");
    writeValue(writer, field);
    const reader = new FrameReader(writer.finish(), "payload");
    expect(readValue(reader)).toEqual(field);
    reader.end();
  });

  it("sends a receipt with the selected file while keeping its name separate", () => {
    const receipt = Uint8Array.of(9, 8, 7);
    const entry = new UploadedFile("a.png", file, receipt);
    const reader = new FrameReader(browserCoreCodec.encodeGesture({
      instance: 1,
      subId: 1,
      bindingIndex: 0,
      eventType: "cf-files",
      handles: {},
      payload: { files: [entry] },
    }, 3));
    expect([reader.u8(), reader.u32(), reader.u32(), reader.text()]).toEqual([
      0,
      1,
      0,
      "cf-files",
    ]);
    expect(reader.u32()).toBe(0);
    expect([reader.u32(), reader.text(), reader.u8(), reader.u32()]).toEqual([
      1,
      "files",
      8,
      1,
    ]);
    expect([reader.u8(), reader.u32(), reader.u32(), reader.u8()]).toEqual([
      9,
      2,
      0,
      28,
    ]);
    expect(readBlobRef(reader)).toEqual(file);
    expect(reader.blob()).toEqual(receipt);
    expect([reader.u32(), reader.u8(), reader.text()]).toEqual([1, 4, "a.png"]);
    // The baselines that the page painted after the person chose the file.
    expect(reader.u32()).toBe(3);
    expect(reader.u32()).toBe(0);
    reader.end();
  });
});
