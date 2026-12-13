/** Server-side review issuance for one authenticated session. */

import type { Review } from "./review.ts";

/** The host decides the principal and the confidentiality class of the claim. */
interface Authority {
  session: string;
  /** Digest of the session signing key authenticated by the challenge. */
  principal_key: number[];
  claim_class: number;
}

/** Snapshot passed only to the native verifier, never supplied by the event. */
type RecordForReview = Authority & Omit<Review, "inputs"> & {
  issued_at: number;
  expires_at: number;
};

/**
 * Keeps immutable snapshots until their deadline. Losing the session invalidates
 * outstanding reviews. Successful use is recorded separately by the store.
 */
export class ReviewBook {
  readonly #records = new Map<string, RecordForReview>();
  readonly #authority: Authority;

  constructor(authority: Authority) {
    this.#authority = structuredClone(authority);
  }

  /** Issues a challenge from server declarations and the authorized row. */
  issue(details: Omit<Review, "nonce">, lifetimeMs: number): Review {
    const issued_at = Date.now();
    const expires_at = issued_at + lifetimeMs;
    if (!Number.isSafeInteger(expires_at) || lifetimeMs <= 0) {
      throw new RangeError("Invalid review lifetime");
    }
    for (const [key, record] of this.#records) {
      if (record.expires_at < issued_at) this.#records.delete(key);
    }
    const nonce = crypto.randomUUID();
    const { inputs, ...snapshot } = structuredClone(details);
    this.#records.set(nonce, {
      ...snapshot,
      ...this.#authority,
      nonce,
      issued_at,
      expires_at,
    });
    return structuredClone({ ...snapshot, inputs, nonce });
  }

  /** Returns a copy. The kernel verifies the nonce, signed fields and time. */
  lookup(nonce: string) {
    return structuredClone(this.#records.get(nonce));
  }
}
