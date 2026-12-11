/** Encodes recorded ABI calls and decodes observations without a text round trip. */

// The replay runs in Node and compares the binary frames returned by each host.
// deno-lint-ignore no-external-import
import assert from "node:assert/strict";
// deno-lint-ignore no-external-import
import { Buffer } from "node:buffer";

import { decodeText, encodeText } from "../../abi/host-text.mjs";

export const header = Buffer.from("CRAB\x01");
export const byte = (value) => Buffer.from([value]);
export const join = (...parts) => Buffer.concat(parts);

export function u32(value) {
  const buffer = Buffer.alloc(4);
  buffer.writeUInt32LE(value);
  return buffer;
}

function numeric(write, value) {
  const buffer = Buffer.alloc(8);
  buffer[write](value);
  return buffer;
}

export const u64 = (value) => numeric("writeBigUInt64LE", BigInt(value));
export const int = (value) =>
  join(
    byte(2),
    numeric("writeBigInt64LE", BigInt(value)),
  );
export const number = (value) =>
  join(
    byte(3),
    Number.isNaN(value)
      ? u64(0x7ff8000000000000n)
      : numeric("writeDoubleLE", value),
  );
export const boolean = (value) => join(byte(1), byte(Number(value)));
export const text = (value) => {
  const units = encodeText(value);
  return join(byte(4), u32(units.length / 2), units);
};
export const list = (items) => join(u32(items.length), ...items);
export const array = (items) => join(byte(6), list(items));
export const record = (fields) =>
  join(
    byte(7),
    list(fields.map(([key, value]) => join(text(key).subarray(1), value))),
  );
const blob = (bytes) => join(u32(bytes.length), bytes);
export const policy = (value) => blob(Buffer.from(JSON.stringify(value)));

export function batch(handle, entry, rows, budget = 256, labels = []) {
  return join(
    header,
    u32(handle),
    u32(entry),
    u64(budget),
    list(labels.map(policy)),
    list(rows.map(
      (row) =>
        join(...row.map(([value, label = 0]) => join(value, byte(label)))),
    )),
  );
}

export function operation(family, name, args, fuel = 100_000) {
  return join(
    header,
    byte(family),
    blob(Buffer.from(name)),
    u64(fuel),
    list(args),
  );
}

/** A reply decoder that rejects short frames and bytes after the last field. */
export class Reader {
  #bytes;

  constructor(bytes) {
    this.#bytes = bytes;
  }

  take(len) {
    assert.ok(len <= this.#bytes.length, "truncated reply");
    const bytes = this.#bytes.subarray(0, len);
    this.#bytes = this.#bytes.subarray(len);
    return bytes;
  }

  finish() {
    assert.equal(this.#bytes.length, 0, "trailing reply bytes");
  }

  byte() {
    return this.take(1).readUInt8();
  }

  u32() {
    return this.take(4).readUInt32LE();
  }

  u64() {
    return this.take(8).readBigUInt64LE();
  }

  text() {
    return decodeText(this.take(this.u32() * 2));
  }

  blob() {
    return this.take(this.u32());
  }

  policy() {
    return JSON.parse(this.blob().toString("utf8"));
  }

  list(read) {
    return Array.from({ length: this.u32() }, read);
  }

  data() {
    switch (this.byte()) {
      case 0:
        return undefined;
      case 1: {
        const value = this.byte();
        assert.ok(value <= 1, "invalid boolean");
        return Boolean(value);
      }
      case 2:
        return this.take(8).readBigInt64LE();
      case 3:
        return this.take(8).readDoubleLE();
      case 4:
        return this.text();
      case 5:
        return null;
      case 6:
        return this.list(() => this.data());
      case 7:
        return Object.fromEntries(
          this.list(() => [this.text(), this.data()]),
        );
      default:
        throw new Error("unknown data tag in ABI reply");
    }
  }
}

export function response(bytes, failure) {
  const reader = new Reader(bytes);
  assert.deepEqual(reader.take(header.length), header);
  const status = reader.byte();
  if (failure !== undefined) {
    assert.equal(status, 1, `expected ABI failure ${failure}`);
    assert.equal(reader.blob().toString(), failure);
    reader.blob();
    reader.finish();
  } else if (status === 1) {
    throw new Error(`ABI returned ${reader.blob()}: ${reader.blob()}`);
  } else {
    assert.equal(status, 0);
  }
  return reader;
}

export function observations(bytes) {
  const reader = response(bytes);
  const results = reader.list(() => {
    const status = reader.byte();
    assert.ok(status <= 1, "invalid observation status");
    let value;
    let fault;
    if (status === 0) {
      value = reader.data();
    } else {
      fault = reader.byte();
      if (fault === 5) reader.text();
    }
    const label = reader.policy();
    const fuel = reader.u64();
    const fuelLabel = reader.policy();
    return { value, fault, label, fuel, fuelLabel };
  });
  reader.finish();
  return results;
}
