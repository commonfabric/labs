/** A connection's request identifiers also identify its event streams. */

import type {
  EventFrame,
  Methods,
  NoticeFrame,
  RequestId,
  Response,
} from "../generated/protocol.ts";

/** Opens one connection and rejects outstanding requests when it ends. */
export function control(
  receive: (frame: EventFrame | NoticeFrame) => void,
  disconnected: () => void,
) {
  const socket = new WebSocket(`ws://${location.host}/control`);
  const pending = new Map<RequestId, (response?: Response) => void>();
  let sequence = 0;
  socket.onclose = () => {
    for (const finish of pending.values()) finish();
    pending.clear();
    disconnected();
  };
  socket.onmessage = ({ data }) => {
    const frame: Response | EventFrame | NoticeFrame = JSON.parse(data);
    if ("follow" in frame) {
      receive(frame);
    } else {
      pending.get(frame.id)?.(frame);
      pending.delete(frame.id);
    }
  };

  /** Pairs each response with the method that determines its result type. */
  function request<K extends keyof Methods>(
    method: K,
    params: Methods[K]["params"],
    id?: RequestId,
  ): Promise<Methods[K]["result"]>;
  function request(
    method: keyof Methods,
    params: object,
    id = String(++sequence),
  ) {
    return new Promise<unknown>((resolve, reject) => {
      if (socket.readyState !== WebSocket.OPEN) {
        reject(new Error("Connection closed."));
        return;
      }
      socket.send(JSON.stringify({ id, method, params }));
      pending.set(id, (response) => {
        if (!response) reject(new Error("Connection closed."));
        else if ("error" in response) {
          reject(
            new Error(`${response.error.class} · ${response.error.message}`),
          );
        } else resolve(response.result);
      });
    });
  }

  return {
    request,
    close: () => socket.close(),
    ready: new Promise<void>((resolve, reject) => {
      socket.onopen = () => resolve();
      socket.onerror = () =>
        reject(new Error("Could not connect to the harness."));
    }),
  };
}
