/** The socket of a signed-in session, for tests that have no server. */

import { bindSigningSocket } from "../src/host/transport.ts";
import { SigningKey } from "../src/identity/mod.ts";

/** Returns an open socket of a signed-in session, which drops what it sends. */
export function signedSocket(): WebSocket {
  const socket = Object.assign(new EventTarget(), {
    readyState: WebSocket.OPEN,
    url: "wss://server.invalid/socket",
    send() {},
  }) as unknown as WebSocket;
  const key = new SigningKey();
  bindSigningSocket(
    socket,
    {
      kind: "welcome",
      principal: key.did,
      expires: 60000n,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 100n,
      token: new Uint8Array(32),
      limits: { message: 65536, window: 50, eventsPerSecond: 1 },
      serverSignature: new Uint8Array(),
    },
    { sessionSlot: 0, sessionAnchor: new Uint8Array(32) },
    key,
  );
  return socket;
}
