#!/usr/bin/env -S deno run --allow-net=127.0.0.1
//
// Verifies that each of the running Deno's TLS clients lists the hybrid
// post-quantum key exchange X25519MLKEM768 first and sends its first key share
// for it. A server that honors the client's order otherwise negotiates a
// classical key exchange. CI runs this under the Deno that mise.toml pins.
//
// Each client connects to a local TCP listener, which reads the ClientHello
// and closes the connection without answering, so every handshake fails. The
// offer is the ClientHello's supported groups and the groups it sends key
// shares for, each in the order the ClientHello lists them.
//
// Usage: deno run --allow-net=127.0.0.1 ./tasks/check-deno-tls.ts

// deno-lint-ignore no-external-import -- the node:https client is one of those checked.
import https from "node:https";

export const X25519MLKEM768 = 0x11ec;

const GROUP_NAMES: Record<number, string> = {
  0x0017: "secp256r1",
  0x0018: "secp384r1",
  0x001d: "x25519",
  [X25519MLKEM768]: "X25519MLKEM768",
};

const HANDSHAKE_RECORD = 0x16;
const CLIENT_HELLO = 0x01;

export interface ClientHelloOffer {
  groups: number[];
  keyShares: number[];
}

/** The IANA name of a TLS group, or its number in hexadecimal. */
export function groupName(group: number): string {
  return GROUP_NAMES[group] ?? `0x${group.toString(16).padStart(4, "0")}`;
}

function u16(bytes: Uint8Array, at: number): number {
  return (bytes[at] << 8) | bytes[at + 1];
}

function u24(bytes: Uint8Array, at: number): number {
  return (bytes[at] << 16) | u16(bytes, at + 1);
}

function concat(a: Uint8Array, b: Uint8Array): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(a.length + b.length);
  out.set(a);
  out.set(b, a.length);
  return out;
}

/** Reads the supported groups and the key share groups of a ClientHello body. */
export function parseClientHello(hello: Uint8Array): ClientHelloOffer {
  let at = 2 + 32; // legacy_version, random
  at += 1 + hello[at]; // legacy_session_id
  at += 2 + u16(hello, at); // cipher_suites
  at += 1 + hello[at]; // legacy_compression_methods
  const end = at + 2 + u16(hello, at);
  at += 2;
  const offer: ClientHelloOffer = { groups: [], keyShares: [] };
  while (at < end) {
    const type = u16(hello, at);
    const data = hello.subarray(at + 4, at + 4 + u16(hello, at + 2));
    at += 4 + data.length;
    if (type === 0x000a) { // supported_groups
      for (let i = 2; i < data.length; i += 2) offer.groups.push(u16(data, i));
    } else if (type === 0x0033) { // key_share
      for (let i = 2; i < data.length; i += 4 + u16(data, i + 2)) {
        offer.keyShares.push(u16(data, i));
      }
    }
  }
  return offer;
}

/**
 * Reads the body of a connection's first handshake message, which may span
 * several records and reads. Returns undefined when the connection closes
 * before the message is complete, and throws when the connection sends
 * something other than a ClientHello.
 */
async function readClientHello(
  conn: Deno.Conn,
): Promise<Uint8Array | undefined> {
  let received = new Uint8Array(0);
  let handshake = new Uint8Array(0);
  const chunk = new Uint8Array(4096);
  while (handshake.length < 4 || handshake.length < 4 + u24(handshake, 1)) {
    if (received.length > 0 && received[0] !== HANDSHAKE_RECORD) {
      throw new Error(`record type ${received[0]} is not a handshake`);
    }
    if (received.length >= 5 && received.length >= 5 + u16(received, 3)) {
      const length = u16(received, 3);
      handshake = concat(handshake, received.subarray(5, 5 + length));
      received = received.slice(5 + length);
      continue;
    }
    const count = await conn.read(chunk);
    if (count === null) return undefined;
    received = concat(received, chunk.subarray(0, count));
  }
  if (handshake[0] !== CLIENT_HELLO) {
    throw new Error(`handshake type ${handshake[0]} is not a ClientHello`);
  }
  return handshake.subarray(4, 4 + u24(handshake, 1));
}

/** Connects one of Deno's TLS clients to a port on 127.0.0.1. */
export type TlsClient = (port: number) => Promise<void>;

/** What a listener read from one connection. */
interface ConnectionRead {
  hello?: Uint8Array;
  error?: string;
}

/**
 * Runs `connect` against a listener that reads each connection's
 * ClientHello. Returns the offers read, the errors met reading the other
 * connections, and how `connect` failed, if it did. A client can open more
 * than one connection.
 */
export async function captureOffers(
  connect: TlsClient,
): Promise<{ offers: ClientHelloOffer[]; errors: string[]; failure?: string }> {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const reads: Promise<ConnectionRead>[] = [];
  const accepting = (async () => {
    for await (const conn of listener) {
      reads.push(
        readClientHello(conn).then(
          (hello) => ({ hello }),
          (error) => ({ error: String(error) }),
        ).finally(() => conn.close()),
      );
    }
  })();
  let failure: string | undefined;
  try {
    await connect(listener.addr.port);
  } catch (error) {
    failure = String(error);
  } finally {
    listener.close();
  }
  await accepting;
  const results = await Promise.all(reads);
  return {
    offers: results.flatMap(({ hello }) =>
      hello ? [parseClientHello(hello)] : []
    ),
    errors: results.flatMap(({ error }) => error ? [error] : []),
    failure,
  };
}

/** Each of Deno's TLS clients, connecting to a port on 127.0.0.1. */
export const TLS_CLIENTS: Record<string, TlsClient> = {
  "fetch": async (port) => {
    await fetch(`https://127.0.0.1:${port}/`);
  },
  "fetch with Deno.createHttpClient": async (port) => {
    const client = Deno.createHttpClient({});
    const init: RequestInit & { client: Deno.HttpClient } = { client };
    try {
      await fetch(`https://127.0.0.1:${port}/`, init);
    } finally {
      client.close();
    }
  },
  "Deno.connectTls": async (port) => {
    const conn = await Deno.connectTls({ hostname: "127.0.0.1", port });
    try {
      await conn.handshake();
    } finally {
      conn.close();
    }
  },
  "WebSocket": (port) =>
    new Promise((resolve, reject) => {
      const socket = new WebSocket(`wss://127.0.0.1:${port}/`);
      socket.onopen = () => resolve();
      socket.onerror = (event) =>
        reject(
          new Error(event instanceof ErrorEvent ? event.message : event.type),
        );
    }),
  "node:https": (port) =>
    new Promise((resolve, reject) => {
      https.get(`https://127.0.0.1:${port}/`, () => resolve()).on(
        "error",
        reject,
      );
    }),
};

/**
 * Describes each client in `clients` whose ClientHello does not list
 * X25519MLKEM768 first or does not send its first key share for it. An empty
 * result means every client offers X25519MLKEM768 first.
 */
export async function findTlsOfferProblems(
  clients: Record<string, TlsClient> = TLS_CLIENTS,
): Promise<string[]> {
  const problems: string[] = [];
  for (const [name, connect] of Object.entries(clients)) {
    const { offers, errors, failure } = await captureOffers(connect);
    for (const error of errors) problems.push(`${name}: ${error}`);
    if (offers.length === 0 && errors.length === 0) {
      problems.push(
        `${name} sent no ClientHello` + (failure ? ` (${failure})` : ""),
      );
    }
    for (const { groups, keyShares } of offers) {
      if (groups[0] !== X25519MLKEM768 || keyShares[0] !== X25519MLKEM768) {
        problems.push(
          `${name} lists the groups ${groups.map(groupName).join(", ")} ` +
            `and sends key shares for ${keyShares.map(groupName).join(", ")}`,
        );
      }
    }
  }
  return problems;
}

export async function main(
  clients: Record<string, TlsClient> = TLS_CLIENTS,
): Promise<number> {
  const problems = await findTlsOfferProblems(clients);
  if (problems.length > 0) {
    console.error("This Deno's TLS clients do not offer X25519MLKEM768 first:");
    for (const problem of problems) {
      console.error(`  - ${problem}`);
    }
    return 1;
  }
  console.log(`Deno ${Deno.version.deno} offers X25519MLKEM768 first.`);
  return 0;
}

if (import.meta.main) Deno.exit(await main());
