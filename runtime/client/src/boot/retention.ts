/** Retained state for an embedding host across authenticated sessions. */

import { sha256 } from "@commonfabric/content-hash";

import { discontinuity } from "../host/transport.ts";
import type { Bytes, Positions } from "../protocol/mod.ts";

/** The confirmed rows and applied cursor of one subscription. */
interface Image {
  /** Opaque confirmed row bytes, excluding predictions. */
  rows: Bytes;
  /** The exact position those rows represent. */
  positions: Positions;
}

/** Copies only the position fields allowed to cross the session boundary. */
function copy({ rows, positions: { space, user, generation } }: Image): Image {
  return { rows: rows.slice(), positions: { space, user, generation } };
}

/** A deployment's immutable content and principal-scoped subscription images. */
export class SessionRetention {
  readonly #content = new Map<string, Bytes>();
  readonly #spaces = new Map<string, Map<string, Image>>();
  #principal?: string;

  /** Starts a session, dropping every subscription on a principal change. */
  begin(principal: string) {
    if (!principal) throw new TypeError("Missing session principal");
    if (principal !== this.#principal) this.#spaces.clear();
    this.#principal = principal;
  }

  /** Retains a plan or file only under its verified digest. */
  keep(hash: string, bytes: Bytes) {
    if (sha256(bytes).toHex() !== hash) {
      throw new Error("Content digest mismatch");
    }
    this.#content.set(hash, bytes.slice());
  }

  /** Returns an owned copy of a plan or file. */
  content(hash: string) {
    return this.#content.get(hash)?.slice();
  }

  /** Stores a confirmed baseline under the host's stable subscription key. */
  remember(space: string, key: string, image: Image) {
    if (!this.#principal || image.positions.generation === undefined) {
      throw new Error("Missing subscription principal or generation");
    }
    this.resume(space, key, image.positions);
    let views = this.#spaces.get(space);
    if (!views) this.#spaces.set(space, views = new Map());
    views.set(key, copy(image));
  }

  /** Discards the whole space if the server presents a different history. */
  resume(space: string, key: string, head: Positions) {
    const views = this.#spaces.get(space);
    if (!views) return;
    const held = views.get(key);
    const first = views.values().next().value;
    if (
      first?.positions.generation !== head.generation ||
      discontinuity(held?.positions, head)
    ) {
      this.#spaces.delete(space);
      return;
    }
    return held && copy(held);
  }
}
