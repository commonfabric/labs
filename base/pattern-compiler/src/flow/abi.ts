/** Adapts a caller-supplied kernel byte exchange to the portable flow decision. */
import type { LabelExpr, PolicyDef } from "../plan/schema.ts";
import { flowCheck } from "../plan/schema.ts";
import { Writer } from "../plan/wire.ts";

/** A source and destination in the plan's policy namespace. */
export interface FlowPair {
  readonly source: LabelExpr;
  readonly destination: LabelExpr;
}

/** The three answers from check_flows. */
export type FlowVerdict = "Allowed" | "Refused" | "NotStatic";

/** The compiler delegates every label comparison to its host. */
export type FlowDecider = (
  policies: ReadonlyMap<number, PolicyDef>,
  pairs: readonly FlowPair[],
) => readonly FlowVerdict[];

/** Frames portable expressions, splits requests at ABI limits and checks every reply. */
export function kernelFlowDecider(
  exchange: (input: Uint8Array) => Uint8Array,
): FlowDecider {
  const header = Uint8Array.of(67, 82, 65, 66, 1);
  return (policies, pairs) => {
    const result: FlowVerdict[] = [];
    for (let start = 0; start < pairs.length; start += 128) {
      const batch = pairs.slice(start, start + 128);
      const writer = new Writer();
      writer.bytes(header);
      flowCheck.write(writer, { policies, pairs: batch });
      const bytes = exchange(writer.finish());
      if (
        !header.every((b, i) => bytes[i] === b) || bytes[5] !== 0 ||
        bytes.length !== 10 + batch.length ||
        new DataView(bytes.buffer, bytes.byteOffset).getUint32(6, true) !==
          batch.length
      ) {
        throw new Error(
          "Invalid check_flows reply: " +
            new TextDecoder().decode(bytes.slice(6, 160)),
        );
      }
      for (const code of bytes.subarray(10)) {
        const verdict = (["Allowed", "Refused", "NotStatic"] as const)[code];
        if (!verdict) throw new Error("Unknown kernel flow verdict.");
        result.push(verdict);
      }
    }
    return result;
  };
}

/** Uses the tooling build's single input and output slots. */
export async function loadFlowDecider(
  wasm: Uint8Array<ArrayBuffer>,
): Promise<FlowDecider> {
  const { instance } = await WebAssembly.instantiate(wasm);
  const { memory, alloc, dealloc, check_flows } = instance.exports as {
    memory: WebAssembly.Memory;
    alloc: (length: number) => number;
    dealloc: (address: number, length: number) => void;
    check_flows: (address: number, length: number) => bigint;
  };
  return kernelFlowDecider((bytes) => {
    const address = alloc(bytes.length) >>> 0;
    if (!address) throw new Error("Cannot allocate flow request.");
    new Uint8Array(memory.buffer, address, bytes.length).set(bytes);
    const packed = BigInt.asUintN(64, check_flows(address, bytes.length));
    const offset = Number(packed >> 32n), length = Number(packed & 0xffffffffn);
    try {
      return new Uint8Array(memory.buffer, offset, length).slice();
    } finally {
      dealloc(offset, length);
    }
  });
}
