/** The byte transport for an authenticated compiled-row session. */

import type { Bytes } from "../protocol/mod.ts";

/** Connection and message notifications in transport order. */
export interface RowTransportListener {
  connected(connected: boolean): void;
  receive(bytes: Bytes): void;
  fail(error: Error): void;
}

/** A reconnectable, binary, ordered connection owned by one host. */
export interface RowTransport {
  /** Registers the listener and reports the initial connection state inline. */
  listen(listener: RowTransportListener): () => void;

  /** Sends one message if connected and returns whether it was accepted. */
  send(bytes: Bytes): boolean;

  /** Releases the connection permanently. */
  close(): void;
}

/**
 * Carries binary messages over a browser WebSocket. The session opener supplies
 * a socket after any application-level authentication, and supplies its
 * replacement on reconnect.
 */
export class WebSocketRowTransport implements RowTransport {
  #listener: RowTransportListener | undefined;
  #socket: WebSocket | undefined;
  #removeSocketListeners: (() => void) | undefined;
  #closed = false;
  #connected = false;

  /** Constructs an instance with an optional authenticated session socket. */
  constructor(socket?: WebSocket) {
    if (socket) this.connect(socket);
  }

  /** Attaches the socket for the next connection. */
  connect(socket: WebSocket): void {
    if (this.#closed) throw new Error("Row transport is closed");
    if (this.#socket === socket) return;
    this.#dropSocket();
    this.#socket = socket;
    socket.binaryType = "arraybuffer";
    const open = () => this.#setConnected(true);
    const close = () => this.#dropSocket();
    const receive = (event: MessageEvent) => {
      if (event.data instanceof ArrayBuffer) {
        this.#listener?.receive(new Uint8Array(event.data));
      } else {
        this.#listener?.fail(new TypeError("Expected binary WebSocket data"));
      }
    };
    socket.addEventListener("open", open);
    socket.addEventListener("close", close);
    socket.addEventListener("message", receive);
    this.#removeSocketListeners = () => {
      socket.removeEventListener("open", open);
      socket.removeEventListener("close", close);
      socket.removeEventListener("message", receive);
    };
    this.#setConnected(socket.readyState === WebSocket.OPEN);
  }

  /** @inheritDoc */
  listen(listener: RowTransportListener): () => void {
    if (this.#closed || this.#listener) {
      throw new Error("Row transport cannot attach a listener");
    }
    this.#listener = listener;
    listener.connected(this.#connected);
    return () => {
      if (this.#listener === listener) this.#listener = undefined;
    };
  }

  /** @inheritDoc */
  send(bytes: Bytes): boolean {
    const socket = this.#socket;
    if (socket?.readyState !== WebSocket.OPEN) return false;
    socket.send(bytes);
    return true;
  }

  /** @inheritDoc */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#dropSocket();
    this.#listener = undefined;
  }

  #dropSocket(): void {
    const socket = this.#socket;
    this.#socket = undefined;
    this.#removeSocketListeners?.();
    this.#removeSocketListeners = undefined;
    socket?.close();
    this.#setConnected(false);
  }

  #setConnected(connected: boolean): void {
    if (this.#connected === connected) return;
    this.#connected = connected;
    this.#listener?.connected(connected);
  }
}
