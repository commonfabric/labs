import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";

import {
  readDenoConfig,
  runDenoCommandWithTemporaryLock,
} from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";
import {
  captureOffers,
  findTlsOfferProblems,
  groupName,
  main,
  parseClientHello,
  type TlsClient,
  X25519MLKEM768,
} from "./check-deno-tls.ts";

const REPO_ROOT = dirname(dirname(fromFileUrl(import.meta.url)));

const X25519 = 0x001d;
const SECP256R1 = 0x0017;
const SECP384R1 = 0x0018;

/**
 * A ClientHello handshake message (header and body) listing `groups` and
 * sending a 32-byte key share for each of `keyShares`.
 */
function clientHello(groups: number[], keyShares: number[]): Uint8Array {
  const u16 = (n: number) => [n >> 8, n & 0xff];
  const groupList = groups.flatMap(u16);
  const shareList = keyShares.flatMap((g) => [
    ...u16(g),
    ...u16(32),
    ...new Array(32).fill(0),
  ]);
  const extensions = [
    ...u16(0x000a),
    ...u16(groupList.length + 2),
    ...u16(groupList.length),
    ...groupList,
    ...u16(0x0033),
    ...u16(shareList.length + 2),
    ...u16(shareList.length),
    ...shareList,
  ];
  const body = [
    ...[0x03, 0x03, ...new Array(32).fill(0)], // legacy_version, random
    0x00, // legacy_session_id
    ...[...u16(2), 0x13, 0x01], // cipher_suites
    ...[0x01, 0x00], // legacy_compression_methods
    ...u16(extensions.length),
    ...extensions,
  ];
  return new Uint8Array([0x01, 0, ...u16(body.length), ...body]);
}

/** `bytes` framed as TLS records of type `type`, cut at each of `cuts`. */
function records(bytes: Uint8Array, cuts: number[], type = 0x16): Uint8Array {
  const out: number[] = [];
  const bounds = [0, ...cuts, bytes.length];
  for (let i = 1; i < bounds.length; i++) {
    const fragment = bytes.subarray(bounds[i - 1], bounds[i]);
    out.push(type, 0x03, 0x01, fragment.length >> 8, fragment.length & 0xff);
    for (const byte of fragment) out.push(byte);
  }
  return new Uint8Array(out);
}

/**
 * Writes each of `writes` in turn to a connection, ends its sending side,
 * and returns once the other end has closed it.
 */
function sending(writes: Uint8Array[]): TlsClient {
  return async (port) => {
    const conn = await Deno.connect({ hostname: "127.0.0.1", port });
    try {
      for (const bytes of writes) {
        for (let at = 0; at < bytes.length;) {
          at += await conn.write(bytes.subarray(at));
        }
      }
      await conn.closeWrite();
      const chunk = new Uint8Array(64);
      while (await conn.read(chunk) !== null);
    } finally {
      conn.close();
    }
  };
}

/** A client that sends a ClientHello listing `groups`, with `keyShares`. */
function offering(
  groups: number[],
  keyShares: number[],
): TlsClient {
  return sending([records(clientHello(groups, keyShares), [])]);
}

describe("check-deno-tls", () => {
  describe("findTlsOfferProblems()", () => {
    it("returns no problems for the running Deno's clients", async () => {
      // Fails under a Deno whose clients list a classical group first, such
      // as 2.9.8.

      expect(await findTlsOfferProblems()).toEqual([]);
    });

    it("returns no problems for X25519MLKEM768 first with its key share", async () => {
      expect(
        await findTlsOfferProblems({
          c: offering([X25519MLKEM768, X25519], [X25519MLKEM768, X25519]),
        }),
      ).toEqual([]);
    });

    it("returns a problem for X25519MLKEM768 first with an x25519 key share", async () => {
      expect(
        await findTlsOfferProblems({
          c: offering([X25519MLKEM768, X25519], [X25519]),
        }),
      ).toEqual([
        "c lists the groups X25519MLKEM768, x25519 and sends key shares for x25519",
      ]);
    });

    it("returns a problem for a classical group first", async () => {
      expect(
        await findTlsOfferProblems({
          c: offering([X25519, X25519MLKEM768], [X25519MLKEM768]),
        }),
      ).toEqual([
        "c lists the groups x25519, X25519MLKEM768 and sends key shares for X25519MLKEM768",
      ]);
    });

    it("returns a problem for each connection of a client that offers a classical group first", async () => {
      const good = offering([X25519MLKEM768], [X25519MLKEM768]);
      const classical = offering([X25519], [X25519]);
      expect(
        await findTlsOfferProblems({
          c: async (port) => {
            await good(port);
            await classical(port);
          },
        }),
      ).toEqual(["c lists the groups x25519 and sends key shares for x25519"]);
    });

    it("returns a problem naming the failure of a client that never connects", async () => {
      expect(
        await findTlsOfferProblems({
          c: () => Promise.reject(new Error("refused")),
        }),
      ).toEqual(["c sent no ClientHello (Error: refused)"]);
    });

    it("returns the error for a record that is not a handshake", async () => {
      // One byte of the record is enough to refuse it.

      const framed = records(clientHello([X25519], [X25519]), [], 0x15);
      expect(
        await findTlsOfferProblems({ c: sending([framed.subarray(0, 1)]) }),
      ).toEqual([
        "c: Error: record type 21 is not a handshake",
      ]);
    });
  });

  describe("captureOffers()", () => {
    it("returns the offer of a ClientHello split across records", async () => {
      const hello = clientHello([X25519MLKEM768, X25519], [X25519MLKEM768]);
      const framed = records(hello, [2, 40]);
      const { offers, errors } = await captureOffers(
        sending([
          framed.subarray(0, 3),
          framed.subarray(3, 50),
          framed.subarray(50),
        ]),
      );
      expect({ offers, errors }).toEqual({
        offers: [{
          groups: [X25519MLKEM768, X25519],
          keyShares: [X25519MLKEM768],
        }],
        errors: [],
      });
    });

    it("returns no offer for a connection closed mid-ClientHello", async () => {
      const framed = records(clientHello([X25519], [X25519]), []);
      const { offers, errors } = await captureOffers(
        sending([framed.subarray(0, 20)]),
      );
      expect({ offers, errors }).toEqual({ offers: [], errors: [] });
    });

    it("returns an error for a handshake message that is not a ClientHello", async () => {
      const hello = clientHello([X25519], [X25519]);
      hello[0] = 0x02;
      const { offers, errors } = await captureOffers(
        sending([records(hello, [])]),
      );
      expect({ offers, errors }).toEqual({
        offers: [],
        errors: ["Error: handshake type 2 is not a ClientHello"],
      });
    });

    it("returns the failure of a client that never connects", async () => {
      expect(
        await captureOffers(() => Promise.reject(new Error("refused"))),
      ).toEqual({ offers: [], errors: [], failure: "Error: refused" });
    });
  });

  describe("parseClientHello()", () => {
    it("returns the groups and key shares in the order listed", () => {
      // The offer Deno 2.9.8 sent.

      const hello = clientHello(
        [X25519, SECP256R1, SECP384R1, X25519MLKEM768],
        [X25519],
      );
      expect(parseClientHello(hello.subarray(4))).toEqual({
        groups: [X25519, SECP256R1, SECP384R1, X25519MLKEM768],
        keyShares: [X25519],
      });
    });
  });

  describe("groupName()", () => {
    it("returns the name of a known group and the number of another", () => {
      expect(groupName(X25519MLKEM768)).toBe("X25519MLKEM768");
      expect(groupName(0x0019)).toBe("0x0019");
    });
  });

  describe("main()", () => {
    it("returns 0 when every client offers X25519MLKEM768 first", async () => {
      expect(
        await main({ c: offering([X25519MLKEM768], [X25519MLKEM768]) }),
      ).toBe(0);
    });

    it("returns 1 when a client offers a classical group first", async () => {
      expect(await main({ c: offering([X25519], [X25519]) })).toBe(1);
    });

    it("reports the running Deno when run as the task runs it", async () => {
      // Runs the command `deno task check-deno-tls` names, with the
      // permissions it grants, which the calls to main() above do not.

      const config = await readDenoConfig(join(REPO_ROOT, "deno.jsonc"));
      const task = config.tasks["check-deno-tls"];
      if (typeof task !== "string") throw new Error("no check-deno-tls task");
      const [deno, run, ...rest] = task.split(" ");
      expect([deno, run]).toEqual(["deno", "run"]);
      const output = await runDenoCommandWithTemporaryLock({
        root: REPO_ROOT,
        args: (lock) => ["run", `--lock=${lock}`, ...rest],
      });
      expect(output.code).toBe(0);
      expect(new TextDecoder().decode(output.stdout)).toBe(
        `Deno ${Deno.version.deno} offers X25519MLKEM768 first.\n`,
      );
    });
  });
});
