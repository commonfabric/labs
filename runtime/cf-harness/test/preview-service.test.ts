import { assertEquals, assertRejects } from "@std/assert";
import { expect } from "@std/expect";

import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { describe, it, test } from "@commonfabric/test-support/test";

import { webFetchCaveatLabel } from "../src/cfc-web-fetch.ts";
import {
  PreviewService,
  publicServiceObservation,
} from "../src/sandbox/preview-service.ts";

test("pattern preview requires a public lifetime observation for exactly its guest", () => {
  const publicLabel = { string: "{conf: ⊤, integ: ∅}", xattrJSON: {} };
  const sample = (
    tracked: boolean,
    isPublic: boolean,
    label: unknown,
    id = "job",
  ) =>
    publicServiceObservation(
      JSON.stringify({
        sandboxId: id,
        observation: { tracked, public: isPublic, label },
      }),
      "job",
    );
  assertEquals(sample(true, true, publicLabel), true);
  assertEquals(sample(true, true, publicLabel, "other"), false);
  assertEquals(sample(false, true, publicLabel), false);
  assertEquals(sample(true, false, publicLabel), false);
  assertEquals(
    sample(true, true, { xattrJSON: { confidentiality: ["fixture"] } }),
    false,
  );
  // A label the harness reads is public only where nothing in it is
  // confidential; integrity claims do not make it less so.
  const fixture = { type: CFC_ATOM_TYPE.Resource, class: "Fixture" };
  assertEquals(
    sample(true, true, { xattrJSON: { confidentiality: [fixture] } }),
    false,
  );
  assertEquals(
    sample(true, true, { xattrJSON: { integrity: [fixture] } }),
    true,
  );
  assertEquals(sample(true, true, {}), false);
  assertEquals(publicServiceObservation("partial", "job"), false);
});

test("pattern preview serializes fragmented replies and withholds every reply after a private observation", async () => {
  let output!: ReadableStreamDefaultController<Uint8Array>;
  const stdout = new ReadableStream<Uint8Array>({
    start(c) {
      output = c;
    },
  });
  const utf8 = new TextEncoder();
  const write = (s: string) => output.enqueue(utf8.encode(s));
  let publicReply = true;
  const seen: string[] = [];
  const stdin = new WritableStream<Uint8Array>({
    write(data) {
      const request = new TextDecoder().decode(data).trim();
      seen.push(request);
      if (request === "fixture") publicReply = false;
      write("reply-");
      write(request + "\n");
    },
  });
  const service = new PreviewService(
    stdin,
    stdout,
    () => Promise.resolve(publicReply),
    () => {
      output.close();
      return Promise.resolve();
    },
  );
  write('{"ready":true}\n');
  const request = (s: string) =>
    service.run(async (send) => (await send({ text: s })).text);
  assertEquals(await Promise.all([request("one"), request("two")]), [
    "reply-one",
    "reply-two",
  ]);
  await assertRejects(() => request("fixture"), Error, "preview unavailable");
  await assertRejects(() => request("later"), Error, "preview unavailable");
  assertEquals(seen, ["one", "two", "fixture"]);
  await service.close();
});

test("closing during preview startup wakes the first caller and releases the worker once", async () => {
  let output!: ReadableStreamDefaultController<Uint8Array>;
  const stdout = new ReadableStream<Uint8Array>({
    start(c) {
      output = c;
    },
  });
  let stops = 0;
  const waiting = Promise.withResolvers<void>();
  const service = new PreviewService(
    new WritableStream(),
    stdout,
    () => Promise.resolve(true),
    () => {
      stops++;
      output.close();
      return Promise.resolve();
    },
  );
  const call = service.run((send) => {
    waiting.resolve();
    return send({ text: "first" });
  });
  await waiting.promise;
  const denied = assertRejects(() => call, Error, "preview unavailable");
  await Promise.all([service.close(), service.close(), denied]);
  assertEquals(stops, 1);
});

test("a rejected preview handshake leaves the worker unavailable", async () => {
  const service = new PreviewService(
    new WritableStream(),
    ReadableStream.from([new TextEncoder().encode('{"ready":false}\n')]),
    () => Promise.resolve(true),
    () => Promise.resolve(),
  );
  assertEquals(await service.ready, false);
  await assertRejects(
    () => service.run((send) => send({ text: "fixture" })),
    Error,
    "preview unavailable",
  );
  await service.close();
});

describe("preview-service", () => {
  const frameLimit = 64 * 1024 * 1024;
  const utf8 = new TextEncoder();

  it("retains the caveats of earlier requests only within the worker that received them", async () => {
    const worker = () =>
      new PreviewService(
        new WritableStream(),
        ReadableStream.from([utf8.encode('{"ready":true}\none\ntwo\n')]),
        () => Promise.resolve(true),
        () => Promise.resolve(),
      );
    const first = worker();
    const other = worker();
    const label = webFetchCaveatLabel(["https://example.org/"]);
    try {
      await first.run((send) => send({ text: "deploy", label }));
      const read = (service: PreviewService) =>
        service.run((send) => send({ text: "owner page" }));
      expect((await read(first)).label).toEqual(label);
      expect((await read(other)).label).toBeUndefined();
    } finally {
      await Promise.all([first.close(), other.close()]);
    }
  });

  it("reports ready for a handshake frame at the size limit, and unavailable for one a byte over", async () => {
    const handshake = '{"ready":true}';
    for (
      const [padding, ready] of [
        [frameLimit - handshake.length, true],
        [frameLimit - handshake.length + 1, false],
      ] as const
    ) {
      const service = new PreviewService(
        new WritableStream(),
        ReadableStream.from([
          utf8.encode(handshake),
          utf8.encode(" ".repeat(padding) + "\n"),
        ]),
        () => Promise.resolve(true),
        () => Promise.resolve(),
      );
      expect(await service.ready).toBe(ready);
      await service.close();
    }
  });

  it("rejects a request holding a newline without sending it, and still answers the next request", async () => {
    let output!: ReadableStreamDefaultController<Uint8Array>;
    const stdout = new ReadableStream<Uint8Array>({
      start(c) {
        output = c;
      },
    });
    const seen: string[] = [];
    const stdin = new WritableStream<Uint8Array>({
      write(data) {
        const request = new TextDecoder().decode(data).trim();
        seen.push(request);
        output.enqueue(utf8.encode(`reply-${request}\n`));
      },
    });
    const service = new PreviewService(
      stdin,
      stdout,
      () => Promise.resolve(true),
      () => {
        output.close();
        return Promise.resolve();
      },
    );
    output.enqueue(utf8.encode('{"ready":true}\n'));
    const request = (s: string) =>
      service.run(async (send) => (await send({ text: s })).text);
    await expect(request("one\ntwo")).rejects.toThrow(
      "invalid preview request",
    );
    expect(await request("one")).toBe("reply-one");
    expect(seen).toEqual(["one"]);
    await service.close();
  });
});
