/** Encodes and decodes the UTF-16LE payload of ABI text fields. */

/** Maximum code units in a text value, including unpaired surrogates. */
export const MAX_TEXT_UNITS = 1_048_576;

/** Encodes each code unit, preserving the BOM and unpaired surrogates. */
export function encodeText(value) {
  if (value.length > MAX_TEXT_UNITS) {
    throw new RangeError("ABI text exceeds its limit");
  }
  const bytes = new Uint8Array(value.length * 2);
  const view = new DataView(bytes.buffer);
  for (let index = 0; index < value.length; index++) {
    view.setUint16(index * 2, value.charCodeAt(index), true);
  }
  return bytes;
}

/** Decodes a bounded payload of complete code units from the host buffer. */
export function decodeText(bytes) {
  const count = bytes.byteLength / 2;
  if (!Number.isInteger(count) || count > MAX_TEXT_UNITS) {
    throw new RangeError("invalid ABI text length");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let result = "";
  for (let index = 0; index < count; index++) {
    result += String.fromCharCode(view.getUint16(index * 2, true));
  }
  return result;
}
