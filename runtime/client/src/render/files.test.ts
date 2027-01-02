import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import {
  element,
  fixture,
  insert,
  key,
  listNode,
  mount,
  setHole,
  template,
} from "../../test/fixtures.ts";
import { FrameWriter } from "../protocol/binary.ts";
import type { UploadedFile } from "../protocol/blob.ts";
import { bindPicker, type FileLocation, fileSession } from "./files.ts";

const file = {
  kind: "blob",
  hash: "11".repeat(32),
  space: "22".repeat(32),
  mediaType: "image/png",
  size: 10n,
};
const { space, hash, mediaType } = file;
const name = { space, hash, mediaType };

describe("file sources", () => {
  it("refuses navigable destinations and bare hashes", () => {
    const { renderer } = fixture();
    renderer.registerTemplate(
      key(1),
      template(
        element("div", [
          element("a", [], [["href", { kind: "Hole", hole: 0 }]]),
          element("img", [], [["src", { kind: "Hole", hole: 1 }]]),
        ]),
        [{ kind: "BlobSource" }, { kind: "BlobSource" }],
      ),
    );
    expect(
      renderer.apply([
        mount(1, 1),
        setHole(1, 0, file),
        setHole(1, 1, file.hash),
      ]).map((issue) => issue.kind),
    ).toEqual(["sink-violation", "sink-violation"]);
    renderer.dispose();
  });

  it("reads a file in an applied pattern from the enclosing list row", async () => {
    const read = Promise.withResolvers<
      { subId: number; location: FileLocation }
    >();
    const { renderer } = fixture({
      files: (subId) => ({
        upload: () => {
          throw new Error("Unexpected upload");
        },
        add: () => {
          throw new Error("Unexpected address");
        },
        read(location) {
          read.resolve({ subId, location });
          return Promise.resolve(
            new Blob([new Uint8Array(10)], {
              type: file.mediaType,
            }),
          );
        },
      }),
    });
    renderer.registerTemplate(key(1), template(listNode));
    renderer.registerTemplate(
      key(2),
      template({ kind: "Application", sub_plan: 1, bindings: new Map() }),
    );
    renderer.registerTemplate(
      key(3),
      template(element("img", [], [["src", { kind: "Hole", hole: 0 }]]), [{
        kind: "BlobSource",
      }]),
    );
    const row = "33".repeat(32);
    const [stage, place] = insert({ instance: 1, list: 0 }, 2, row);
    expect(renderer.apply([
      mount(1, 1, { kind: "root", subId: 7 }),
      stage,
      mount(3, 3, {
        kind: "slot",
        instance: 2,
        slot: 0,
        step: { template: 2, row, slot: 0 },
      }),
      setHole(3, 0, file),
      place,
    ])).toEqual([]);
    expect(await read.promise).toEqual({
      subId: 7,
      location: { view: 1, row, column: 0, file: name },
    });
    renderer.dispose();
  });

  it("reads by view, list row and column, and cancels a retired source", async () => {
    const started = Promise.withResolvers<
      { location: FileLocation; signal: AbortSignal }
    >();
    const result = Promise.withResolvers<Blob>();
    const { renderer, root } = fixture({
      files: {
        upload: () => {
          throw new Error("Unexpected upload");
        },
        add: () => {
          throw new Error("Unexpected address");
        },
        read(location, signal) {
          started.resolve({ location, signal });
          return result.promise;
        },
      },
    });
    renderer.registerTemplate(key(1), template(listNode));
    renderer.registerTemplate(
      key(2),
      template(element("img", [], [["src", { kind: "Hole", hole: 0 }]]), [{
        kind: "BlobSource",
      }]),
    );
    const row = "33".repeat(32);
    const [stage, place] = insert({ instance: 1, list: 0 }, 2, row);
    expect(renderer.apply([mount(1, 1), stage, setHole(2, 0, file), place]))
      .toEqual([]);
    const { location, signal } = await started.promise;
    expect(location).toEqual({ view: 1, row, column: 0, file: name });
    expect(signal.aborted).toBe(false);
    renderer.apply([setHole(2, 0, undefined)]);
    expect(signal.aborted).toBe(true);
    result.resolve(new Blob([new Uint8Array(10)], { type: file.mediaType }));
    await result.promise;
    expect(root.elements("img")[0].getAttribute("src")).toBeNull();
    renderer.dispose();
  });
});

/** What the server answers for a picture that it stored. */
const stored = {
  hash: file.hash,
  mediaType: "image/png",
  size: 10,
  receipt: "0908",
};
const ADDRESS = "https://pictures.example/loaf.png?size=2";

describe("pictures from an address", () => {
  const { fetch } = globalThis;
  afterEach(() => {
    globalThis.fetch = fetch;
  });

  /** A session whose server answers every request with `reply`. */
  function answering(reply: () => Response | Promise<Response>) {
    const requests: { url: string; init: RequestInit }[] = [];
    globalThis.fetch = (url, init) => {
      requests.push({ url: String(url), init: init! });
      return Promise.resolve(reply());
    };
    const base = new URL("https://rows.example/spaces/");
    return {
      requests,
      session: fileSession(
        base,
        () => "token",
        file.space,
        "44".repeat(32),
        () => true,
      ),
    };
  }

  /** A picker in the state in which a view mounts it. */
  function picker(session: ReturnType<typeof answering>["session"]) {
    const sent: UploadedFile[][] = [];
    const heard: Event[] = [];
    const element = new EventTarget() as EventTarget & {
      addPicture?: (address: string) => Promise<boolean>;
      transfer?: { progress: string; errors: string[] };
    };
    element.addEventListener("cf-files", (event) => heard.push(event));
    const close = bindPicker(element, session, (files) => sent.push(files));
    return { element, sent, heard, close };
  }

  it("asks the server for the picture and sends one ordinary file gesture", async () => {
    const { requests, session } = answering(() => Response.json(stored));
    const { element, sent, heard } = picker(session);
    expect(await element.addPicture!(ADDRESS)).toBe(true);
    expect(requests).toHaveLength(1);
    const [{ url, init }] = requests;
    expect(url).toBe("https://rows.example/api/upload/address");
    expect(init.body).toBe(JSON.stringify({ address: ADDRESS }));
    expect(new Headers(init.headers).get("X-CF-Space")).toBe(file.space);
    expect(init.credentials).toBe("omit");
    expect(sent.map((files) => files.length)).toEqual([1]);
    expect(heard).toEqual([]);
    expect(element.transfer).toEqual({ progress: "", errors: [] });
  });

  it("gives the pattern a name that says only the type", async () => {
    const { session } = answering(() => Response.json(stored));
    const added = await session.add(ADDRESS, new AbortController().signal);
    const writer = new FrameWriter("payload");
    (added as UploadedFile).write(writer);
    const text = new TextDecoder("utf-16le").decode(writer.finish().slice(-22));
    // The name ends the record, two bytes for each character.
    expect(text).toBe("Picture.png");
  });

  it("sends an address in the form that the server takes", async () => {
    const { requests, session } = answering(() => Response.json(stored));
    const { signal } = new AbortController();
    await session.add("https://bücher.example/süß.png#top", signal);
    expect(requests[0].init.body).toBe(JSON.stringify({
      address: "https://xn--bcher-kva.example/s%C3%BC%C3%9F.png",
    }));
    for (const address of ["loaf.png", "file:///loaf.png", "data:,loaf"]) {
      expect(await session.add(address, signal)).toMatch(/https:/);
    }
    expect(requests).toHaveLength(1);
  });

  it("shows a refusal and sends nothing", async () => {
    for (
      const [status, message] of [
        [403, /not permitted/],
        [413, /too large/],
        [415, /not a PNG, JPEG, GIF or WebP/],
        [422, /could not be loaded/],
        [429, /Try again later/],
        [503, /refused \(503\)/],
      ] as const
    ) {
      const { session } = answering(() => new Response(null, { status }));
      const { element, sent } = picker(session);
      expect(await element.addPicture!(ADDRESS)).toBe(false);
      expect(element.transfer!.errors).toHaveLength(1);
      expect(element.transfer!.errors[0]).toMatch(message);
      expect(sent).toEqual([]);
    }
  });

  it("refuses a receipt for something that is not a picture", async () => {
    for (
      const change of [
        { mediaType: "text/html" },
        { mediaType: "image/svg+xml" },
        { size: 0 },
        { size: "10" },
        { hash: "loaf" },
        { receipt: "" },
      ]
    ) {
      const { session } = answering(() =>
        Response.json({ ...stored, ...change })
      );
      const { element, sent } = picker(session);
      expect(await element.addPicture!(ADDRESS)).toBe(false);
      expect(element.transfer!.errors).toEqual(["Picture — Upload failed."]);
      expect(sent).toEqual([]);
    }
  });

  it("runs one transfer at a time and none after the picker is retired", async () => {
    const reply = Promise.withResolvers<Response>();
    const { requests, session } = answering(() => reply.promise);
    const { element, sent, close } = picker(session);
    const { addPicture } = element;
    const first = addPicture!(ADDRESS);
    expect(await addPicture!(ADDRESS)).toBe(false);
    expect(requests).toHaveLength(1);
    close();
    expect(requests[0].init.signal!.aborted).toBe(true);
    expect(element.addPicture).toBeUndefined();
    reply.resolve(Response.json(stored));
    expect(await first).toBe(false);
    expect(await addPicture!(ADDRESS)).toBe(false);
    expect(requests).toHaveLength(1);
    expect(sent).toEqual([]);
  });

  it("offers no address field without a session", () => {
    const element = new EventTarget();
    bindPicker(element, undefined, () => {});
    expect("addPicture" in element).toBe(false);
  });
});
