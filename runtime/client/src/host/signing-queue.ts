/** The order of the messages that one session signs and sends. */

import type { Bytes } from "../protocol/mod.ts";

/**
 * Numbers the signed messages of a session and sends each before it signs the
 * next. A key that signs at once sends within the call, and a key that answers
 * with a promise holds later messages back until its message is sent.
 */
export class SigningQueue {
  #sequence = 0n;
  #last?: Promise<void>;

  /**
   * Settles once the messages waiting now are sent or have failed, and never
   * rejects. It is `undefined` where none waits.
   */
  get pending() {
    return this.#last;
  }

  /**
   * Signs a message with the next sequence number and passes it to `send`,
   * after every earlier message.
   *
   * @returns What `send` returns, in a promise where the call had to wait.
   */
  next<T>(
    sign: (sequence: bigint) => Bytes | Promise<Bytes>,
    send: (bytes: Bytes) => T,
  ): T | Promise<T> {
    return this.run<T>(() => {
      const signed = sign(++this.#sequence);
      return signed instanceof Promise ? signed.then(send) : send(signed);
    });
  }

  /**
   * Runs `action` after every earlier message, which is at once where none
   * waits for its signature. An action that fails does not stop later ones.
   *
   * @returns What `action` returns, in a promise where the call had to wait.
   */
  run<T>(action: () => T | Promise<T>): T | Promise<T> {
    const result = this.#last ? this.#last.then(action) : action();
    if (result instanceof Promise) {
      const done = () => {
        if (this.#last === last) this.#last = undefined;
      };
      const last: Promise<void> = result.then(done, done);
      this.#last = last;
    }
    return result;
  }
}

const queues = new WeakMap<WebSocket, SigningQueue>();

/** Makes `queue` the order of the session that signs on `socket`. */
export function bindSigningQueue(socket: WebSocket, queue: SigningQueue) {
  queues.set(socket, queue);
}

/** Returns the order of the session that signs on `socket`, if one does. */
export function signingQueue(socket: WebSocket) {
  return queues.get(socket);
}

/** Closes `socket` after the messages its session is still signing. */
export function closeInOrder(socket: WebSocket) {
  const queue = signingQueue(socket);
  if (queue) queue.run(() => socket.close());
  else socket.close();
}
