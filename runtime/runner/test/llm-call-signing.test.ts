import { expect } from "@std/expect";

import type { BuiltInLLMMessage, JSONSchema } from "@commonfabric/api";
import { Identity } from "@commonfabric/identity";
import { type LLMCallOptions, setLLMResponder } from "@commonfabric/llm";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { createBuilder } from "../src/builder/factory.ts";
import { LLMMessageSchema } from "../src/builtins/llm-schemas.ts";
import { Runtime } from "../src/runtime.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { verifyFirstPartyHttpRequest } from "../src/toolshed-http-auth.ts";
import { waitForLlmMessages, waitForLlmSettled } from "./support/llm-result.ts";
import { createTrustedBuilder } from "./support/trusted-builder.ts";

const signer = await Identity.fromPassphrase("test llm call signing");
const space = signer.did();

/**
 * The key that `options` signs a request with, as the toolshed verifies it,
 * or a failure when the call carried no signer.
 */
async function signingDid(options: LLMCallOptions | undefined) {
  if (options?.sign === undefined) throw new Error("the call has no signer");
  const url = new URL("http://toolshed.test/api/ai/llm");
  const body = JSON.stringify({ messages: [] });
  const headers = await options.sign({
    url,
    method: "POST",
    headers: new Headers({ "Content-Type": "application/json" }),
    body,
  });
  const request = new Request(url, { method: "POST", headers, body });
  return (await verifyFirstPartyHttpRequest({ request })).userDid;
}

describe("the model calls of the LLM builtins", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let tx: IExtendedStorageTransaction;
  let commonfabric: ReturnType<typeof createBuilder>["commonfabric"];
  let calls: { kind: "text" | "object"; options?: LLMCallOptions }[];

  beforeEach(() => {
    calls = [];
    setLLMResponder({
      sendRequest(_request, _callback, _abortSignal, options) {
        calls.push({ kind: "text", options });
        return Promise.resolve({ role: "assistant", content: "hi", id: "r" });
      },
      generateObject(_request, _abortSignal, options) {
        calls.push({ kind: "object", options });
        return Promise.resolve({ object: { title: "t" } });
      },
    });
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({ apiUrl: new URL(import.meta.url), storageManager });
    tx = runtime.edit();
    ({ commonfabric } = createTrustedBuilder(runtime));
  });

  afterEach(async () => {
    setLLMResponder(undefined);
    await tx.commit().settled;
    await runtime.idle();
    await runtime.dispose();
    await storageManager.close();
  });

  it("are signed with the runtime's key by generateText", async () => {
    const { pattern, generateText } = commonfabric;
    const testPattern = pattern(() => generateText({ prompt: "hello" }));
    const result = runtime.run(
      tx,
      testPattern,
      {},
      runtime.getCell(space, "signed-text", testPattern.resultSchema, tx),
    );
    tx.commit();
    await waitForLlmSettled(runtime, result);

    expect(calls.map(({ kind }) => kind)).toEqual(["text"]);
    expect(await signingDid(calls[0].options)).toBe(signer.did());
  });

  it("are signed with the runtime's key by generateObject", async () => {
    const { pattern, generateObject } = commonfabric;
    const testPattern = pattern(() =>
      generateObject({
        prompt: "hello",
        schema: {
          type: "object",
          properties: { title: { type: "string" } },
          required: ["title"],
        },
      })
    );
    const result = runtime.run(
      tx,
      testPattern,
      {},
      runtime.getCell(space, "signed-object", testPattern.resultSchema, tx),
    );
    tx.commit();
    await waitForLlmSettled(runtime, result);

    expect(calls.map(({ kind }) => kind)).toEqual(["object"]);
    expect(await signingDid(calls[0].options)).toBe(signer.did());
  });

  it("are signed with the runtime's key by llmDialog", async () => {
    const { pattern, llmDialog, Cell } = commonfabric;
    const schema = {
      type: "object",
      properties: {
        addMessage: { ...LLMMessageSchema, asCell: ["stream"] },
        pending: { type: "boolean" },
        messages: {
          type: "array",
          items: { type: "object", additionalProperties: true },
        },
      },
      required: ["addMessage"],
    } as const satisfies JSONSchema;
    const testPattern = pattern(
      () => {
        const messages = Cell.of<BuiltInLLMMessage[]>([]);
        const dialog = llmDialog({ messages });
        return {
          addMessage: dialog.addMessage,
          pending: dialog.pending,
          messages,
        };
      },
      false,
      schema,
    );
    const result = runtime.run(
      tx,
      testPattern,
      {},
      runtime.getCell(space, "signed-dialog", schema, tx),
    );
    tx.commit();
    (await result.key("addMessage").pull()).send({
      role: "user",
      content: "hello",
    });
    await waitForLlmMessages(runtime, result, 2);

    expect(calls.map(({ kind }) => kind)).toEqual(["text"]);
    expect(await signingDid(calls[0].options)).toBe(signer.did());
  });

  it("refuses to name a key for a call without a signer", async () => {
    // The check the cases above rely on fails for a call that carries no
    // signer, rather than passing it.

    await expect(signingDid({ endpoint: "http://toolshed.test" })).rejects
      .toThrow("the call has no signer");
  });
});
