import { expect } from "@std/expect";
import { spy } from "@std/testing/mock";

import {
  FrameReader,
  MAX_FRAME_BYTES,
  readDelivery,
  relayAddress,
  type RelayTls,
} from "@commonfabric/github-webhooks/relay";
import { describe, it } from "@commonfabric/test-support/test";

const ENCODER = new TextEncoder();

// Public test data: an ECDSA P-384 certificate authority, and a certificate
// it issued for the stage relay's public name, each valid for a century, as
// the relay's certificate is P-384. A connection trusts them only by naming
// RELAY_AUTHORITY as an authority, so certificate checks stay on. They are
// made with OpenSSL 3 or later by:
//
//   openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -out ca.key
//   openssl req -x509 -key ca.key -days 36500 \
//     -subj "/CN=GitHub webhook relay test authority" \
//     -addext "basicConstraints=critical,CA:TRUE" \
//     -addext "keyUsage=critical,keyCertSign" -out ca.pem
//   openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 \
//     -out server.key
//   echo basicConstraints=critical,CA:FALSE > server.cnf
//   echo extendedKeyUsage=serverAuth >> server.cnf
//   echo subjectAltName=DNS:github-webhooks.stage.commonfabric.dev >> server.cnf
//   openssl req -new -key server.key \
//       -subj /CN=github-webhooks.stage.commonfabric.dev |
//     openssl x509 -req -CA ca.pem -CAkey ca.key -days 36500 \
//       -extfile server.cnf -out server.pem
//
// RELAY_AUTHORITY is ca.pem, and RELAY_IDENTITY holds server.pem and
// server.key. ca.key is not kept.

/** The name on the certificate a test relay presents. */
const RELAY_SERVER_NAME = "github-webhooks.stage.commonfabric.dev";

/** The authority that issued the certificate a test relay presents. */
const RELAY_AUTHORITY = `-----BEGIN CERTIFICATE-----
MIIB3jCCAWWgAwIBAgIUQRF/oK0Ix6XpU1b3ciNJ2ZSy6E4wCgYIKoZIzj0EAwIw
LjEsMCoGA1UEAwwjR2l0SHViIHdlYmhvb2sgcmVsYXkgdGVzdCBhdXRob3JpdHkw
IBcNMjYxMjE4MjIxNzIwWhgPMjEyNjExMjQyMjE3MjBaMC4xLDAqBgNVBAMMI0dp
dEh1YiB3ZWJob29rIHJlbGF5IHRlc3QgYXV0aG9yaXR5MHYwEAYHKoZIzj0CAQYF
K4EEACIDYgAEUWNjZBDsEGGx4VIlAI5eHH5MhpwbMg04/BVpKvzl4wbqxhl72W5U
tAXfSAYeLq+CuYuUFDlUlUOjBsEW4v+GYeDN3zAkWAU+bcd1kR+WwZLMyivfcL16
rrV7ITbTJReno0IwQDAdBgNVHQ4EFgQUNpGQgsd3KlpQtu6h99O6ZnwOH80wDwYD
VR0TAQH/BAUwAwEB/zAOBgNVHQ8BAf8EBAMCAgQwCgYIKoZIzj0EAwIDZwAwZAIw
XkbHpJE/BX8RpifM/cTyvEzfAAiaPBARCIVdOK8FuvmHTRzn568H0VjXyCXLiQEI
AjAC+u7Pv/Sj51xCuL/Bk6SRD2C5pq0sAwPL9pX0SMmNTDLBeamE2kWUYPWun0Wt
ODQ=
-----END CERTIFICATE-----
`;

/** The certificate a test relay presents, for `RELAY_SERVER_NAME`, and its key. */
const RELAY_IDENTITY = {
  cert: `-----BEGIN CERTIFICATE-----
MIIB9zCCAX6gAwIBAgIUcYyll53L7hRtHuv4odccRkTrANQwCgYIKoZIzj0EAwIw
LjEsMCoGA1UEAwwjR2l0SHViIHdlYmhvb2sgcmVsYXkgdGVzdCBhdXRob3JpdHkw
IBcNMjYxMjE4MjIxNzIwWhgPMjEyNjExMjQyMjE3MjBaMDExLzAtBgNVBAMMJmdp
dGh1Yi13ZWJob29rcy5zdGFnZS5jb21tb25mYWJyaWMuZGV2MHYwEAYHKoZIzj0C
AQYFK4EEACIDYgAEm7z+bokbCdUrd0gBA/PTKSqMzbosuwlJ6DHegxT0/9u/xvt5
NAjwhfh7hig2n4903BX9q/dJS65QQv+J1LC+UPJCLPaM9rqbTLMuN4WUobZPmKnk
yE8s08KkQM2XsKtvo1gwVjAMBgNVHRMBAf8EAjAAMBMGA1UdJQQMMAoGCCsGAQUF
BwMBMDEGA1UdEQQqMCiCJmdpdGh1Yi13ZWJob29rcy5zdGFnZS5jb21tb25mYWJy
aWMuZGV2MAoGCCqGSM49BAMCA2cAMGQCMAjZceQvfuTsa1jzpPj/y7nfxon6/CvB
xj0GR4WSnHHA207hqxlwy5GPrjZbdnfqCwIwD2hmeQVizjERPKsteqTglmNIFh97
chcugxzm35HcSl+CiTqo+QwsJqfq0HwLaLAi
-----END CERTIFICATE-----
`,
  key: `-----BEGIN PRIVATE KEY-----
MIG2AgEAMBAGByqGSM49AgEGBSuBBAAiBIGeMIGbAgEBBDDzTMvbaMb8yR3ohwSQ
OPR5ajLzRW7PzBMqrpWfeiZ9EVDvBXUNnl9qzaph6uh4xWahZANiAASbvP5uiRsJ
1St3SAED89MpKozNuiy7CUnoMd6DFPT/27/G+3k0CPCF+HuGKDafj3TcFf2r90lL
rlBC/4nUsL5Q8kIs9oz2uptMsy43hZShtk+YqeTITyzTwqRAzZewq28=
-----END PRIVATE KEY-----
`,
};

/** The TLS code point of the X25519MLKEM768 key exchange group. */
const X25519MLKEM768 = 0x11ec;

/** The TLS code point of the secp384r1 key exchange group. */
const SECP384R1 = 0x0018;

/**
 * The random a ServerHello carries to make it a HelloRetryRequest, by which
 * a TLS 1.3 server asks the client for a key share in the group it names (RFC
 * 8446, section 4.1.3).
 */
const HELLO_RETRY_REQUEST_RANDOM = Uint8Array.from(
  "cf21ad74e59a6111be1d8c021e65b891c2a211167abb8c5e079e09e2c8a8339c"
    .match(/../g) ?? [],
  (byte) => parseInt(byte, 16),
);

/** The parts of a TLS ClientHello a test reads. */
interface ClientHello {
  readonly sessionId: Uint8Array;
  readonly extensions: Map<number, Uint8Array>;
}

/**
 * Reads the next ClientHello from `records`, the TLS records a client sends,
 * skipping the change_cipher_spec record a TLS 1.3 client may send first.
 */
async function readClientHello(records: FrameReader): Promise<ClientHello> {
  while (true) {
    const header = await records.read(5);
    if (header === undefined) throw new Error("the client sent no hello");
    const headerView = new DataView(header.buffer, header.byteOffset);
    const record = await records.read(headerView.getUint16(3));
    if (record === undefined) throw new Error("the client's record ended");
    if (headerView.getUint8(0) !== 22) continue;
    const view = new DataView(record.buffer, record.byteOffset);
    if (view.getUint8(0) !== 1) throw new Error("the client sent no hello");
    let at = 4 + 2 + 32;
    const sessionId = record.slice(at + 1, at + 1 + view.getUint8(at));
    at += 1 + sessionId.length;
    at += 2 + view.getUint16(at);
    at += 1 + view.getUint8(at);
    const end = at + 2 + view.getUint16(at);
    const extensions = new Map<number, Uint8Array>();
    for (at += 2; at < end; at += 4 + view.getUint16(at + 2)) {
      extensions.set(
        view.getUint16(at),
        record.subarray(at + 4, at + 4 + view.getUint16(at + 2)),
      );
    }
    return { sessionId, extensions };
  }
}

/** The 16-bit big-endian values `bytes` holds, after a 16-bit length. */
function uint16List(bytes: Uint8Array): number[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return Array.from(
    { length: (bytes.length - 2) / 2 },
    (_, i) => view.getUint16(2 + 2 * i),
  );
}

/**
 * The group and length of each key share in the key_share extension of a
 * ClientHello.
 */
function keyShares(bytes: Uint8Array): Array<[number, number]> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const shares: Array<[number, number]> = [];
  for (let at = 2; at < bytes.length; at += 4 + view.getUint16(at + 2)) {
    shares.push([view.getUint16(at), view.getUint16(at + 2)]);
  }
  return shares;
}

/**
 * The TLS record of a HelloRetryRequest answering a ClientHello that carried
 * `sessionId`, choosing TLS 1.3, TLS_AES_256_GCM_SHA384, and `group`.
 */
function helloRetryRequest(sessionId: Uint8Array, group: number): Uint8Array {
  const body = [
    0x03,
    0x03,
    ...HELLO_RETRY_REQUEST_RANDOM,
    sessionId.length,
    ...sessionId,
    0x13,
    0x02,
    0x00,
    0x00,
    12,
    0x00,
    0x2b,
    0x00,
    2,
    0x03,
    0x04,
    0x00,
    0x33,
    0x00,
    2,
    group >> 8,
    group & 0xff,
  ];
  const length = body.length + 4;
  return Uint8Array.from([
    22,
    0x03,
    0x03,
    length >> 8,
    length & 0xff,
    2,
    0,
    body.length >> 8,
    body.length & 0xff,
    ...body,
  ]);
}

/**
 * The request a webhook delivery of `event` carrying `body` arrives as, with
 * `id` as its delivery ID when given.
 */
function request(
  event: string,
  body: string,
  type = "application/json",
  id?: string,
) {
  const delivery = id === undefined ? "" : `X-GitHub-Delivery: ${id}\r\n`;
  return ENCODER.encode(
    "POST /webhook HTTP/1.1\r\n" +
      `x-GitHub-Event: ${event}\r\n${delivery}Content-Type: ${type}\r\n\r\n${body}`,
  );
}

/** `request` as the relay frames it. */
function frameOf(request: Uint8Array): Uint8Array {
  const frame = new Uint8Array(4 + request.length);
  new DataView(frame.buffer).setUint32(0, request.length);
  frame.set(request, 4);
  return frame;
}

/** A reader of a stream that carries `chunks` and then ends. */
function readerOf(...chunks: Uint8Array[]): FrameReader {
  return new FrameReader(ReadableStream.from(chunks));
}

/** The bytes of `frames`, one after another, in pieces of `piece` bytes. */
function pieces(frames: Uint8Array[], piece: number): Uint8Array[] {
  const all = new Uint8Array(frames.flatMap((frame) => [...frame]));
  const out: Uint8Array[] = [];
  for (let at = 0; at < all.length; at += piece) {
    out.push(all.slice(at, at + piece));
  }
  return out;
}

describe("relay", () => {
  describe("readDelivery()", () => {
    it("returns each delivery's event and parsed payload, then undefined at the end", async () => {
      const frames = readerOf(
        frameOf(request("push", '{"ref":"refs/heads/main"}')),
      );

      expect(await readDelivery(frames)).toEqual({
        delivery: { event: "push", payload: { ref: "refs/heads/main" } },
      });
      expect(await readDelivery(frames)).toBeUndefined();
    });

    it("returns deliveries whose frames arrive a byte at a time or several together", async () => {
      const frames = [1, 2, 3].map((n) =>
        frameOf(request("issues", `{"n":${n}}`))
      );

      for (const piece of [1, 7, 1000]) {
        const reader = readerOf(...pieces(frames, piece));
        const read = [];
        for (let i = 0; i < 3; i++) read.push(await readDelivery(reader));
        expect(read).toEqual([1, 2, 3].map((n) => ({
          delivery: { event: "issues", payload: { n } },
        })));
        expect(await readDelivery(reader)).toBeUndefined();
      }
    });

    it("returns the payload of a form-encoded body", async () => {
      const body = new URLSearchParams({ payload: '{"ref":"y"}' }).toString();

      expect(
        await readDelivery(readerOf(frameOf(
          request("issues", body, "application/x-www-form-urlencoded"),
        ))),
      ).toEqual({ delivery: { event: "issues", payload: { ref: "y" } } });
    });

    it("returns when GitHub made a delivery whose ID is a time-based UUID, and no time for another ID", async () => {
      const read = async (id?: string) =>
        (await readDelivery(
          readerOf(frameOf(request("ping", "{}", undefined, id))),
        ))?.delivery;

      expect(await read("C8238122-ee4c-11f1-8a3f-0242ac120002")).toEqual({
        event: "ping",
        payload: {},
        made: Date.parse("2026-12-02T12:34:56.789Z"),
      });
      for (
        const id of [
          undefined,
          "c8238122-ee4c-41f1-8a3f-0242ac120002",
          "c8238122-ee4c-11f1-ca3f-0242ac120002",
          "not a uuid",
        ]
      ) {
        expect(await read(id)).toEqual({ event: "ping", payload: {} });
      }
    });

    it("says why a frame carries no delivery", async () => {
      const unreadable: Array<[Uint8Array, string]> = [
        [
          ENCODER.encode("POST /webhook HTTP/1.1\r\n\r\n{}"),
          "a request named no event",
        ],
        [ENCODER.encode("no head end"), "a request had no end to its head"],
        [
          request("issues", "not json"),
          "a issues delivery could not be read: Unexpected token",
        ],
        [
          request("issues", "other=1", "application/x-www-form-urlencoded"),
          "a issues delivery could not be read: the form carries no payload",
        ],
      ];

      for (const [bytes, reason] of unreadable) {
        const frame = await readDelivery(readerOf(frameOf(bytes)));
        expect(frame?.delivery).toBeUndefined();
        expect(frame?.unreadable).toContain(reason);
      }
    });

    it("throws for a frame longer than the relay sends, and reads one as long", async () => {
      const prefix = (length: number) => {
        const bytes = new Uint8Array(4);
        new DataView(bytes.buffer).setUint32(0, length);
        return bytes;
      };

      await expect(readDelivery(readerOf(prefix(MAX_FRAME_BYTES + 1))))
        .rejects.toThrow(
          `a frame of ${MAX_FRAME_BYTES + 1} bytes is longer than the relay`,
        );
      expect(await readDelivery(readerOf(prefix(MAX_FRAME_BYTES))))
        .toBeUndefined();
    });

    it("returns undefined for a stream that ends partway through a frame", async () => {
      const frame = frameOf(request("ping", "{}"));

      expect(await readDelivery(readerOf(frame.slice(0, 2)))).toBeUndefined();
      expect(await readDelivery(readerOf(frame.slice(0, 10))))
        .toBeUndefined();
    });
  });

  describe("FrameReader", () => {
    it("returns undefined from a read under way once it is cancelled", async () => {
      const reader = new FrameReader(new ReadableStream<Uint8Array>());
      const read = reader.read(4);

      reader.cancel();

      expect(await read).toBeUndefined();
      reader.release();
    });
  });

  describe("relayAddress()", () => {
    it("returns undefined for an empty address", () => {
      expect(relayAddress("")).toBeUndefined();
    });

    it("returns a connect that fails for an address with no port", async () => {
      await expect(relayAddress("relay.example")?.()).rejects.toThrow(
        "names no port",
      );
    });

    it("returns a connect that opens a connection to the host and port", async () => {
      using listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
      const accepted = listener.accept();

      const connect = relayAddress(`127.0.0.1:${listener.addr.port}`);
      if (connect === undefined) throw new Error("the address was refused");

      const connection = await connect();
      using server = await accepted;
      await server.write(frameOf(request("ping", "{}")));

      expect(await readDelivery(new FrameReader(connection.readable)))
        .toEqual({ delivery: { event: "ping", payload: {} } });
      connection.close();
    });

    it("returns a connect that turns TCP keepalive on, with and without TLS", async () => {
      using listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
      const address = `127.0.0.1:${listener.addr.port}`;
      // Deno exposes the class of a TCP connection only through an instance.
      const probe = await Deno.connect({
        hostname: "127.0.0.1",
        port: listener.addr.port,
      });
      using _probed = await listener.accept();
      const setKeepAlive = spy(Object.getPrototypeOf(probe), "setKeepAlive");
      probe.close();
      try {
        (await relayAddress(address)?.())?.close();
        using _plain = await listener.accept();
        (await relayAddress(address, { serverName: RELAY_SERVER_NAME })?.())
          ?.close();
        using _secured = await listener.accept();

        expect(setKeepAlive.calls.map((call) => call.args)).toEqual([
          [true],
          [true],
        ]);
      } finally {
        setKeepAlive.restore();
      }
    });

    describe("with TLS", () => {
      it("returns a connect that reads the relay at an address other than the name its certificate carries", async () => {
        using listener = Deno.listenTls({
          hostname: "127.0.0.1",
          port: 0,
          ...RELAY_IDENTITY,
        });
        const accepted = listener.accept();

        const connect = relayAddress(`127.0.0.1:${listener.addr.port}`, {
          serverName: RELAY_SERVER_NAME,
          caCerts: [RELAY_AUTHORITY],
        });
        if (connect === undefined) throw new Error("the address was refused");

        const connection = await connect();
        using server = await accepted;
        await server.write(frameOf(request("ping", "{}")));

        expect(await readDelivery(new FrameReader(connection.readable)))
          .toEqual({ delivery: { event: "ping", payload: {} } });
        connection.close();
      });

      it("returns a connect whose first read fails for a certificate that does not carry the server name, or that no trusted authority issued", async () => {
        using listener = Deno.listenTls({
          hostname: "127.0.0.1",
          port: 0,
          ...RELAY_IDENTITY,
        });
        const address = `127.0.0.1:${listener.addr.port}`;
        const accepting = (async () => {
          for await (const connection of listener) {
            connection.handshake().catch(() => {}).finally(() =>
              connection.close()
            );
          }
        })();

        const failures: Array<[RelayTls, string]> = [
          [
            { serverName: "relay.example", caCerts: [RELAY_AUTHORITY] },
            "certificate not valid for name",
          ],
          [{ serverName: RELAY_SERVER_NAME }, "UnknownIssuer"],
        ];

        for (const [tls, failure] of failures) {
          const connection = await relayAddress(address, tls)?.();
          await expect(connection?.readable.getReader().read()).rejects
            .toThrow(failure);
        }
        listener.close();
        await accepting;
      });

      it("returns a connect that answers a relay asking for X25519MLKEM768 with a key share in it", async () => {
        // A relay that prefers X25519MLKEM768, given a ClientHello carrying
        // no share in it, asks for one with a HelloRetryRequest.

        using listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
        const connection = await relayAddress(
          `127.0.0.1:${listener.addr.port}`,
          { serverName: RELAY_SERVER_NAME, caCerts: [RELAY_AUTHORITY] },
        )?.();
        const reading = connection?.readable.getReader().read();
        const server = await listener.accept();
        const records = new FrameReader(server.readable);

        const first = await readClientHello(records);
        await server.write(helloRetryRequest(first.sessionId, X25519MLKEM768));
        const second = await readClientHello(records);
        records.release();
        server.close();

        expect(uint16List(first.extensions.get(0x000a) ?? new Uint8Array()))
          .toEqual(expect.arrayContaining([X25519MLKEM768, SECP384R1]));
        // An X25519MLKEM768 share is an ML-KEM-768 encapsulation key of 1184
        // bytes and an X25519 public key of 32 bytes.
        expect(keyShares(second.extensions.get(0x0033) ?? new Uint8Array()))
          .toEqual([[X25519MLKEM768, 1184 + 32]]);
        await expect(reading).rejects.toThrow();
      });
    });
  });
});
