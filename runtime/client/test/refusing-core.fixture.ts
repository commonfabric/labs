import type { Bytes } from "../src/protocol/mod.ts";

/** Returns a browser core that refuses every call with `code`. */
export function refusingCore(code: string): Bytes {
  const text = [...new TextEncoder().encode(code)];
  // A CRAB frame with the error status, the code and an empty detail.
  const reply = [0x43, 0x52, 0x41, 0x42, 1, 1, text.length, 0, 0, 0]
    .concat(text, [0, 0, 0, 0]);
  const name = (value: string) => {
    const bytes = [...new TextEncoder().encode(value)];
    return [bytes.length, ...bytes];
  };
  const list = (items: number[][]) => [items.length, ...items.flat()];
  /** Encodes a signed LEB128 integer. */
  const integer = (value: bigint) => {
    const bytes = [];
    while (true) {
      const byte = Number(value & 127n);
      value >>= 7n;
      if (value === 0n && byte < 64) return [...bytes, byte];
      bytes.push(byte | 128);
    }
  };
  const [i32, i64] = [0x7f, 0x7e];
  const body = (code: number[]) => [code.length + 2, 0, ...code, 0x0b];
  const sections: [number, number[]][] = [
    [
      1,
      list([
        [0x60, 1, i32, 1, i32],
        [0x60, 2, i32, i32, 0],
        [0x60, 2, i32, i32, 1, i64],
      ]),
    ],
    [3, list([[0], [1], [2]])],
    // The memory holds the reply below 64 KiB and each request above that.
    [5, [1, 0, ...integer(1000n)]],
    [
      7,
      list([
        [...name("memory"), 2, 0],
        [...name("alloc"), 0, 0],
        [...name("dealloc"), 0, 1],
        ...["guest_can_write", "deliver", "submit", "tick", "unsubscribe"]
          .map((entry) => [...name(entry), 0, 2]),
      ]),
    ],
    [
      10,
      list([
        body([0x41, ...integer(65536n)]),
        body([]),
        body([0x42, ...integer(16n << 32n | BigInt(reply.length))]),
      ]),
    ],
    [11, [1, 0, 0x41, 16, 0x0b, reply.length, ...reply]],
  ];
  return Uint8Array.from([
    ...[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0],
    ...sections.flatMap(([id, bytes]) => [
      id,
      ...integer(BigInt(bytes.length)),
      ...bytes,
    ]),
  ]);
}
