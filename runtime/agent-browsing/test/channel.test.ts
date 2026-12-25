import { expect } from "@std/expect";

import {
  CFC_ATOM_TYPE,
  CFC_LOOM_VERIFIED_EXTERNAL_IDENTITY_ATOM,
} from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { describe, it } from "@commonfabric/test-support/test";

import { serve } from "../main.ts";
import { browsingResultConfidentiality } from "../src/cfc-browsing.ts";
import { parseIfcLabel } from "../src/labels.ts";
import { Channel } from "../src/channel.ts";

function object(value: unknown) {
  if (!isObjectNotArray(value)) throw new Error("Expected an object");
  return value;
}

/** Receive one response or callback at a time, including nested requests. */
function pipes() {
  const frames: unknown[] = [];
  let waiting = Promise.withResolvers<void>();
  const channel = new Channel((frame) => {
    frames.push(frame);
    waiting.resolve();
  });
  return {
    channel,
    async next() {
      if (!frames.length) await waiting.promise;
      waiting = Promise.withResolvers<void>();
      return object(frames.shift());
    },
  };
}

const person = "did:key:owner";
const verified = { labelAssumed: false, label: { confidentiality: [] } };
const page = { url: "https://bakery.example/shop", title: "Today" };

describe("Browsing on private pipes", () => {
  it("bounds an asynchronous reply and cancels a blocked read", async () => {
    let canceled = false;
    const input = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(
          new TextEncoder().encode(
            JSON.stringify({
              id: "one",
              method: "openConsole",
              params: { person },
            }) + "\n",
          ),
        );
      },
      cancel() {
        canceled = true;
      },
    });
    let wrote = false;
    await expect(serve(input, (bytes) => {
      wrote = true;
      return bytes.length;
    }, 256)).rejects.toThrow();
    expect(wrote).toBe(false);
    expect(canceled).toBe(true);
  });

  it("stops writing when EOF withdraws a pending browser callback", async () => {
    const frames = [
      { id: "open", method: "openConsole", params: { person } },
      {
        id: "pending",
        method: "browser",
        params: { ...verified, input: { action: "open", url: page.url } },
      },
    ];
    const input = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const frame of frames) {
          controller.enqueue(
            new TextEncoder().encode(JSON.stringify(frame) + "\n"),
          );
        }
        controller.close();
      },
    });
    const output: string[] = [];
    await serve(input, (bytes) => {
      output.push(new TextDecoder().decode(bytes));
      return bytes.length;
    });
    // Let the rejected callback and its reply run through the microtask queue.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(output.join("")).toContain('"method":"browser"');
    expect(output.join("")).not.toContain('"id":"pending"');
  });

  it("decodes a split multibyte frame and handles short writes", async () => {
    const id = "🍞";
    const data = new TextEncoder().encode(
      JSON.stringify({ id, method: "openConsole", params: { person } }) + "\n",
    );
    const input = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const byte of data) controller.enqueue(new Uint8Array([byte]));
        controller.close();
      },
    });
    const output: number[] = [];
    await serve(input, (bytes) => {
      const slice = bytes.subarray(0, 11);
      for (const byte of slice) output.push(byte);
      return slice.length;
    });
    expect(JSON.parse(new TextDecoder().decode(new Uint8Array(output))).id)
      .toBe(id);
  });

  it("withdraws a pending model and rejects its subsequent calls", async () => {
    const { channel, next } = pipes();
    channel.receive({
      id: "one",
      method: "open",
      params: {
        person,
        job: "a",
        taskRole: "direct-command",
        task: "Check hours",
        browsingScope: "shop",
        browserHost: { sessions: true },
        givenMore: false,
        authorizedBy: "intent-1",
      },
    });
    expect((await next()).id).toBe("one");
    channel.receive({
      id: "two",
      method: "start",
      params: {
        ...verified,
        call: "first",
        observedOutput: false,
        input: { request: true },
      },
    });
    const receipt = await next();
    expect(receipt.method).toBe("receipt");
    channel.receive({ id: receipt.id, result: true });
    const model = await next();
    expect(model.method).toBe("run");
    channel.receive({
      id: "three",
      method: "message",
      params: { words: "Stop", authorizedBy: "intent-2" },
    });
    expect(await next()).toEqual({ withdraw: model.id });
    expect(await next()).toEqual({ id: "three", result: "Stop" });
    expect(JSON.stringify((await next()).result)).toContain("interrupted");
    channel.receive({
      id: model.id,
      result: { status: "completed", labelAssumed: false, answer: "late" },
    });
    channel.receive({
      id: "four",
      method: "tool",
      params: {
        run: object(model.params).run,
        tool: "browser_sessions",
        input: { action: "list" },
        labelAssumed: false,
      },
    });
    expect(await next()).toEqual({ id: "four", error: "refused" });
    channel.close();
  });

  it("withdraws the specified start without closing the channel", async () => {
    const { channel, next } = pipes();
    channel.receive({
      id: "open",
      method: "open",
      params: {
        person,
        job: "j",
        taskRole: "direct-command",
        task: "Check hours",
        browsingScope: "shop",
        browserHost: { sessions: true },
        givenMore: false,
        authorizedBy: "intent-1",
      },
    });
    await next();
    channel.receive({
      id: "begin",
      method: "start",
      params: {
        ...verified,
        call: "first",
        observedOutput: false,
        input: { request: true },
      },
    });
    const receipt = await next();
    channel.receive({ id: receipt.id, result: true });
    const model = await next();
    expect(model.method).toBe("run");
    channel.receive({ withdraw: "unrelated" });
    channel.receive({ withdraw: "begin" });
    expect(await next()).toEqual({ withdraw: model.id });
    channel.receive({
      id: "again",
      method: "message",
      params: { words: "Stop", authorizedBy: "intent-2" },
    });
    expect(await next()).toEqual({ id: "again", result: "Stop" });
    channel.close();
  });

  it("accepts a system integrity atom only as integrity", () => {
    const atom = CFC_LOOM_VERIFIED_EXTERNAL_IDENTITY_ATOM;
    expect(parseIfcLabel({ integrity: [atom] })).toEqual({ integrity: [atom] });
    for (const clause of [atom, { anyOf: [atom] }]) {
      expect(() => parseIfcLabel({ confidentiality: [clause] })).toThrow();
    }
  });

  it("keeps observed caveats together but refuses a principal as an alternative", () => {
    const caveats = browsingResultConfidentiality(
      ["https://source.example"],
      [],
    );
    const user = { type: CFC_ATOM_TYPE.User, subject: person };
    const label = { confidentiality: [{ anyOf: caveats }] };
    expect(parseIfcLabel(label)).toEqual(label);
    for (const anyOf of [[user, ...caveats], [...caveats, user]]) {
      expect(() => parseIfcLabel({ confidentiality: [{ anyOf }] }))
        .toThrow("separate clause");
    }
  });

  it("requires an expiration to stand alone on the wire", () => {
    const atom = { type: CFC_ATOM_TYPE.Expires, at: 1 };
    expect(parseIfcLabel({ confidentiality: [atom] }).confidentiality)
      .toEqual([atom]);
    expect(() => parseIfcLabel({ confidentiality: [{ anyOf: [atom] }] }))
      .toThrow("separate clause");
  });

  it("labels a refused destination with the handle used to decide it", async () => {
    const { channel, next } = pipes();
    channel.receive({ id: "one", method: "openConsole", params: { person } });
    await next();
    const handle = "held:address";
    const label = {
      confidentiality: browsingResultConfidentiality(
        ["https://source.example"],
        [],
      ),
    };
    channel.receive({
      id: "refused",
      method: "browser",
      params: {
        ...verified,
        input: { action: "open", urlHandle: handle },
        referent: { ...verified, handle, text: "about:blank", label },
      },
    });
    const refused = (await next()).result;
    expect(refused).toMatchObject({ label });
    expect(JSON.stringify(object(refused).outcome)).toContain("error");
    channel.close();
  });

  it("retains the sites of a failed console navigation on later calls", async () => {
    const { channel, next } = pipes();
    channel.receive({ id: "one", method: "openConsole", params: { person } });
    await next();
    const sites = ["https://bakery.example", "https://frame.example"];
    const label = { confidentiality: browsingResultConfidentiality(sites, []) };
    channel.receive({
      id: "open",
      method: "browser",
      params: { ...verified, input: { action: "open", url: page.url } },
    });
    const open = await next();
    expect(open.method).toBe("browser");
    channel.receive({
      id: open.id,
      result: {
        status: "failed",
        message: "Navigation failed",
        page: { ...page, site: sites[0], sites },
      },
    });
    expect((await next()).result).toMatchObject({ label });
    channel.receive({
      id: "again",
      method: "browser",
      params: { ...verified, input: { action: "snapshot" } },
    });
    const snapshot = await next();
    channel.receive({ id: snapshot.id, result: { status: "ok", page } });
    expect((await next()).result).toMatchObject({ label });
    channel.close();
  });

  it("allows only public handles on an unnamed page and stops reading at handoff", async () => {
    const { channel, next } = pipes();
    channel.receive({ id: "one", method: "openConsole", params: { person } });
    expect((await next()).result).toMatchObject({
      tools: [{
        name: "browser",
        references: [{ pointer: "/urlHandle", kind: "held-value" }, {
          pointer: "/valueHandle",
          kind: "held-value",
        }],
      }],
    });
    const handle = "held:address";
    const input = { action: "open", urlHandle: " " + handle + " " };
    const referent = { ...verified, handle, text: page.url };
    channel.receive({
      id: "private",
      method: "browser",
      params: {
        ...verified,
        input,
        referent: {
          ...referent,
          label: {
            confidentiality: [{ type: CFC_ATOM_TYPE.User, subject: person }],
          },
        },
      },
    });
    expect(await next()).toEqual({ id: "private", error: "refused" });
    channel.receive({
      id: "public",
      method: "browser",
      params: { ...verified, input, referent },
    });
    const open = await next();
    expect(open.params).toMatchObject({
      operation: {
        action: "open",
        url: { kind: "handle-value", text: page.url },
      },
    });
    expect(open.params).not.toHaveProperty("session");
    const sites = ["https://bakery.example", "https://frame.example"];
    channel.receive({
      id: open.id,
      result: { status: "ok", page: { ...page, site: sites[0], sites } },
    });
    const opened = (await next()).result;
    expect(JSON.stringify(opened)).toContain("Today");
    expect(opened).toMatchObject({
      label: { confidentiality: browsingResultConfidentiality(sites, []) },
    });
    channel.receive({
      id: "handoff",
      method: "browser",
      params: {
        ...verified,
        input: { action: "handoff", reason: "challenge" },
      },
    });
    const handoff = await next();
    expect(handoff.method).toBe("browser");
    channel.receive({
      id: handoff.id,
      result: {
        status: "ok",
        page: { ...page, title: "Private title" },
        handoff: "done",
      },
    });
    const reply = await next();
    expect(JSON.stringify(reply.result)).not.toContain("Private title");
    channel.receive({
      id: "snapshot",
      method: "browser",
      params: { ...verified, input: { action: "snapshot" } },
    });
    expect(JSON.stringify((await next()).result)).toContain("owner has taken");
    channel.close();
  });

  for (
    const [status, readable] of [
      ["failed", false],
      ["session-ended", false],
      ["no answer", false],
      ["invalid", true],
    ] as const
  ) {
    it(`${readable ? "reads" : "does not read"} the page after a hand-off that ended as "${status}"`, async () => {
      const { channel, next } = pipes();
      const browse = (id: string, input: Record<string, unknown>) =>
        channel.receive({
          id,
          method: "browser",
          params: { ...verified, input },
        });
      channel.receive({ id: "one", method: "openConsole", params: { person } });
      await next();
      browse("handoff", { action: "handoff", reason: "challenge" });
      channel.receive({
        id: (await next()).id,
        ...status === "no answer"
          ? { error: { message: status } }
          : { result: { status, message: "ended" } },
      });
      expect(JSON.stringify(await next())).toContain(
        status === "no answer" ? "refused" : status,
      );

      browse("snapshot", { action: "snapshot" });

      const reply = await next();
      expect(reply.method === "browser").toBe(readable);
      if (!readable) {
        expect(JSON.stringify(reply.result)).toContain("owner has taken");
      }
      channel.close();
    });
  }
});
