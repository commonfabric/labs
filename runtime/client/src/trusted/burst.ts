/** CLIENT-113 first-immediate signing for a single replacement setter. */
import type { SigningKey } from "../identity/mod.ts";
import type { Bytes } from "../protocol/mod.ts";
import {
  authenticate,
  encodeMicro,
  encodeSigned,
  initialHead,
  type LiveBurst,
  type Opening,
  recover,
  type ReplayBurst,
  type Session,
  sign,
  spaceDigest,
  stepHead,
  type Target,
} from "./interaction.ts";

interface Active {
  live: LiveBurst;
  replay: ReplayBurst;
  bytes: number;
}

/** A session owns the counters so concurrent handlers never share a slot. */
export interface Sender {
  binding: Session;
  generation?: bigint;
  key: SigningKey;
  nextSlot(): number;
  nextSequence(): bigint;
  send(bytes: Bytes): void;
}

/** Owns the open chain and all unacknowledged rotated arguments. */
export class Setter {
  readonly #sender: Sender;
  readonly #space: Bytes;
  readonly #plan: Bytes;
  readonly #target: Target;
  readonly #pending: ReplayBurst[] = [];
  #active?: Active;
  #last?: number;
  #timer?: ReturnType<typeof setTimeout>;

  constructor(sender: Sender, space: Bytes, plan: Bytes, target: Target) {
    if (!sender.binding.welcome) throw new TypeError("Missing burst limits");
    this.#sender = sender;
    this.#space = space.slice();
    this.#plan = plan.slice();
    this.#target = structuredClone(target);
  }

  /** Returns a recoverable copy, including any unsealed steps. */
  get pending() {
    return structuredClone(
      this.#active ? [...this.#pending, this.#active.replay] : this.#pending,
    );
  }

  /** Sends the first input immediately and rotates at every negotiated bound. */
  edit(value: Bytes, now = Date.now()) {
    const { binding, key } = this.#sender;
    const limits = binding.welcome!;
    if (!value.length || value.length > limits.maxUnsealedBytes) {
      throw new RangeError("Invalid setter argument");
    }
    const idle = this.#last === undefined || now - this.#last >= 200;
    if (
      this.#active &&
      (idle ||
        now - Number(this.#active.live.createdAtMs) >= limits.sealAgeMs ||
        this.#active.bytes + value.length > limits.maxUnsealedBytes)
    ) this.seal(now);
    const previous = this.#pending.at(-1)?.burstId;
    let opening: Opening | undefined;
    let active = this.#active;
    if (!active) {
      const replay: ReplayBurst = {
        kind: "replay",
        sentGeneration: this.#sender.generation,
        burstId: crypto.getRandomValues(new Uint8Array(16)),
        afterBurstId: previous,
        createdAtMs: BigInt(now),
        target: this.#target,
        planHash: this.#plan,
        coalescedArgument: value.slice(),
      };
      if (idle && !previous) {
        const event = recover(
          {
            requestId: 0,
            sessionSlot: binding.sessionSlot,
            spaceId: this.#space,
          },
          replay,
          this.#sender.nextSequence(),
        );
        const bytes = encodeSigned(sign(event, binding.sessionAnchor, key));
        this.#pending.push(replay);
        this.#sender.send(bytes);
        this.#last = now;
        return;
      }
      const { burstId, afterBurstId, createdAtMs, planHash, target } = replay;
      opening = {
        burstId,
        afterBurstId,
        createdAtMs,
        planHash,
        target,
        spaceDigest: spaceDigest(this.#space),
      };
      active = {
        replay,
        bytes: 0,
        live: {
          kind: "live",
          burstId,
          afterBurstId,
          createdAtMs,
          planHash,
          burstSlot: this.#sender.nextSlot(),
          toSeq: 0,
          chainHead: initialHead(binding.sessionAnchor, opening),
        },
      };
    }
    const { live } = active;
    const burstSeq = live.toSeq + 1;
    const frame = authenticate({
      sessionSlot: binding.sessionSlot,
      burstSlot: live.burstSlot,
      burstSeq,
      stepBytes: value,
      opening,
    }, limits.microMacKey);
    const head = stepHead(live.chainHead, burstSeq, value);
    this.#sender.send(encodeMicro(frame));
    this.#active = active;
    active.bytes += value.length;
    active.replay.coalescedArgument = value.slice();
    live.chainHead = head;
    live.toSeq = burstSeq;
    this.#last = now;
    clearTimeout(this.#timer);
    if (
      burstSeq >= limits.maxUnsealedFrames ||
      active.bytes >= limits.maxUnsealedBytes
    ) this.seal(now);
    else {this.#timer = setTimeout(
        () => this.seal(),
        Math.min(200, Number(live.createdAtMs) + limits.sealAgeMs - now),
      );}
  }

  /** Seals on blur or close while keeping the retry argument for CALL-10. */
  seal(now = Date.now()) {
    if (!this.#active) return;
    const { binding, key } = this.#sender;
    const { live, replay } = this.#active;
    const seal = sign(
      {
        kind: "seal",
        requestId: 0,
        sessionSlot: binding.sessionSlot,
        spaceDigest: spaceDigest(this.#space),
        burst: live,
        sealedAtMs: BigInt(now),
      },
      binding.sessionAnchor,
      key,
      this.#target,
    );
    this.#sender.send(encodeSigned(seal));
    clearTimeout(this.#timer);
    this.#pending.push(replay);
    this.#active = undefined;
  }

  /** After CALL-18 permits retry, replay only the oldest unsettled burst. */
  replay(sender: Sender = this.#sender) {
    const oldest = this.#pending[0];
    if (!oldest) return;
    const { binding, key } = sender;
    const event = recover(
      { requestId: 0, sessionSlot: binding.sessionSlot, spaceId: this.#space },
      oldest,
      sender.nextSequence(),
    );
    sender.send(encodeSigned(sign(event, binding.sessionAnchor, key)));
    return oldest.burstId.slice();
  }

  /** Retires only the acknowledged retry key, including a refused predecessor. */
  settled(id: Bytes) {
    const i = this.#pending.findIndex((b) => b.burstId.toHex() === id.toHex());
    if (i >= 0) this.#pending.splice(i, 1);
  }

  /** Disconnect retains the open coalesced argument ahead of any successor. */
  disconnect() {
    clearTimeout(this.#timer);
    if (this.#active) this.#pending.push(this.#active.replay);
    this.#active = undefined;
  }
}

/** VIEW-93 overlays are complete cleared projections for a maintained window. */
export class VisibleRows<T> {
  #confirmed: T;
  #remote?: { rev: bigint; rows: T };
  #revision = 0n;

  constructor(rows: T) {
    this.#confirmed = rows;
  }

  /** Trusted actions use this baseline exclusively. */
  get confirmed() {
    return this.#confirmed;
  }

  /** Replays the local queue last on every display. */
  visible<R>(pending: (rows: T) => R) {
    return pending(this.#remote ? this.#remote.rows : this.#confirmed);
  }

  /** A fresh baseline invalidates revisions from the preceding subscription. */
  first(confirmed: T, overlay?: { rev: bigint; rows: T }) {
    this.#confirmed = confirmed;
    this.#revision = overlay?.rev ?? 0n;
    this.#remote = overlay;
  }

  /** A revert carries either a rebased remaining projection or no overlay. */
  provisional(rev: bigint, overlay?: { rows: T }) {
    if (rev <= this.#revision) {
      throw new RangeError("Out-of-order provisional revision");
    }
    this.#revision = rev;
    this.#remote = overlay && { rev, rows: overlay.rows };
  }

  /** A mark-only seal can promote only the revision still on screen. */
  sealed(rev: bigint) {
    if (this.#remote?.rev !== rev) {
      throw new RangeError("Missing provisional revision");
    }
    this.#confirmed = this.#remote.rows;
    this.#remote = undefined;
  }
}
