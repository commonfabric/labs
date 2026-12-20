/** Deterministic event identifiers for Home protocol steps. */

import { createHasher } from "@commonfabric/content-hash";

/** Derives a stable client event ID across devices and protocol retries. */
export function deriveProtocolEventId(
  subjectId: Uint8Array,
  step: string,
): Uint8Array {
  const encoder = new TextEncoder();
  const hash = createHasher();
  // The length keeps the boundary unambiguous even for variable-size IDs.
  hash.update(encoder.encode(`commonfabric/home/v1\0${subjectId.length}\0`));
  hash.update(subjectId);
  hash.update(encoder.encode(step));
  return hash.digest();
}
