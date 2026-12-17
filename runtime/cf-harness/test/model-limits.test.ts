import { expect } from "@std/expect";
import type {
  HarnessModelAttemptDiagnostic,
  HarnessModelLimits,
  HarnessModelTurnRequest,
} from "../src/model/client.ts";
import { limitHarnessModelClient } from "../src/model/limits.ts";
import { OpenAICodexResponsesClient } from "../src/model/openai-codex-responses.ts";
import { OpenAICompatibleGatewayModelClient } from "../src/model/openai-compatible-gateway.ts";
import { OpenAICompatibleGatewayClient } from "../src/gateway/openai-client.ts";
import { describe, it } from "@commonfabric/test-support/test";

const request: HarnessModelTurnRequest = {
  model: "gpt-6.1-sol",
  transcript: [{ role: "user", content: "Hello" }],
  tools: [],
  nativeModelToolIds: [],
  runId: "bounded-call",
};
const credential = {
  type: "oauth",
  providerId: "openai-codex",
  accessToken: "fixture-access",
  refreshToken: "fixture-refresh",
  accountId: "fixture-owner",
  expiresAt: Date.now() + 60000,
} as const;
const completed = () =>
  new Response(
    'data: {"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"OK"}]}]}}\n\n',
    { headers: { "content-type": "text/event-stream" } },
  );

describe("model-limits", () => {
  it("keeps inherited host bounds when a child requests a wider limit", async () => {
    const seen: HarnessModelTurnRequest[] = [];
    const limits: HarnessModelLimits = {
      maxInputBytes: 65536,
      maxOutputTokens: 8192,
    };
    const client = limitHarnessModelClient({
      providerId: "fixture",
      complete: (input) => {
        seen.push(input);
        return Promise.resolve({
          assistant: { role: "assistant", content: "OK" },
        });
      },
    }, limits);
    limits.maxOutputTokens = 999999;
    await client.complete({ ...request, maxOutputTokens: 9000 });
    await limitHarnessModelClient(client, { maxOutputTokens: 4096 }).complete(
      request,
    );
    expect(seen.map((row) => [row.maxInputBytes, row.maxOutputTokens])).toEqual(
      [
        [65536, 8192],
        [65536, 4096],
      ],
    );
    expect(() => limitHarnessModelClient(client, { maxOutputTokens: 0 }))
      .toThrow("maxOutputTokens");
  });

  it("bounds the final UTF-8 wire body and sends the output token ceiling", async () => {
    const bodies: string[] = [];
    const client = new OpenAICodexResponsesClient({
      credentialResolver: { resolve: () => Promise.resolve(credential) },
      fetchFn: (_url, init) => {
        bodies.push(String(init?.body));
        return Promise.resolve(completed());
      },
    });
    await client.complete({ ...request, maxOutputTokens: 64 });
    expect(JSON.parse(bodies[0]).max_output_tokens).toBe(64);
    const maximum = new TextEncoder().encode(bodies[0]).byteLength;
    await client.complete({
      ...request,
      maxOutputTokens: 64,
      maxInputBytes: maximum,
    });
    await expect(client.complete({
      ...request,
      maxOutputTokens: 64,
      maxInputBytes: maximum - 1,
    })).rejects.toThrow("maxInputBytes");
    for (
      const transcript of [
        [{ role: "system", content: "é".repeat(1000) }, ...request.transcript],
        [...request.transcript, {
          role: "assistant",
          content: "é".repeat(1000),
        }],
      ] satisfies HarnessModelTurnRequest["transcript"][]
    ) {
      await expect(client.complete({
        ...request,
        transcript,
        maxOutputTokens: 64,
        maxInputBytes: maximum,
      })).rejects.toThrow("maxInputBytes");
    }
    expect(bodies).toHaveLength(2);
  });

  it("makes one bounded provider attempt after an ambiguous failure", async () => {
    let dispatched = 0;
    const client = new OpenAICodexResponsesClient({
      credentialResolver: { resolve: () => Promise.resolve(credential) },
      fetchFn: () => {
        dispatched++;
        return Promise.resolve(new Response("unavailable", { status: 503 }));
      },
    });
    await expect(client.complete({
      ...request,
      maxOutputTokens: 64,
      onAttempt: (attempt) => {
        expect(attempt.maxTransportAttempts).toBe(1);
        expect(attempt.retry).toBeUndefined();
      },
    })).rejects.toThrow();
    expect(dispatched).toBe(1);
  });

  describe("Bar stream recovery", () => {
    it("rejects Bar retry without both ceilings before dispatch", async () => {
      let dispatched = 0;
      const client = new OpenAICodexResponsesClient({
        credentialResolver: { resolve: () => Promise.resolve(credential) },
        fetchFn: () => {
          dispatched++;
          return Promise.resolve(completed());
        },
      });
      for (
        const bounds of [{}, { maxInputBytes: 65536 }, { maxOutputTokens: 64 }]
      ) {
        const limits = { ...bounds, barStreamRetry: true } as const;
        expect(() => limitHarnessModelClient(client, limits)).toThrow(
          "barStreamRetry",
        );
        await expect(client.complete({ ...request, ...limits })).rejects
          .toThrow("barStreamRetry");
      }
      expect(dispatched).toBe(0);
    });

    // A complete tool item alone cannot authorize dispatch. The connection
    // drops before the event that would have committed the turn.
    const interrupted = (status = 200) => {
      let sent = false;
      return new Response(
        new ReadableStream<Uint8Array>({
          pull(controller) {
            if (sent) {
              controller.error(new Error("reset"));
              return;
            }
            sent = true;
            controller.enqueue(new TextEncoder().encode(
              'data: {"type":"response.output_item.done","item":{"type":"function_call","name":"discard","call_id":"first","arguments":"{}"}}\n\n',
            ));
          },
        }, { highWaterMark: 0 }),
        { status },
      );
    };

    const exercise = (
      respond: (attempt: number) => Response,
      options: {
        optOut?: boolean;
        abort?: AbortController;
        native?: boolean;
        outputOnly?: boolean;
      } = {},
    ) => {
      const attempts: HarnessModelAttemptDiagnostic[] = [];
      const bodies: string[] = [];
      const delays: number[] = [];
      const client = limitHarnessModelClient(
        new OpenAICodexResponsesClient({
          credentialResolver: { resolve: () => Promise.resolve(credential) },
          fetchFn: (_url, init) => {
            bodies.push(String(init?.body));
            return Promise.resolve(respond(bodies.length));
          },
          transportRetryDelay: (ms, signal) => {
            delays.push(ms);
            options.abort?.abort();
            signal?.throwIfAborted();
            return Promise.resolve();
          },
        }),
        {
          maxOutputTokens: 64,
          ...(options.outputOnly ? {} : { maxInputBytes: 65536 }),
          ...(options.optOut ? {} : { barStreamRetry: true }),
        },
      );
      const result = client.complete({
        ...request,
        nativeModelToolIds: options.native ? ["openai_web_search"] : [],
        signal: options.abort?.signal,
        onAttempt(attempt) {
          attempts.push(attempt);
        },
      });
      return { result, attempts, bodies, delays };
    };

    it("discards the interrupted tool item and repeats the bounded body once", async () => {
      const { result, attempts, bodies, delays } = exercise((n) =>
        n === 1 ? interrupted() : completed()
      );
      const { assistant } = await result;
      expect(assistant.content).toBe("OK");
      expect(assistant.toolCalls ?? []).toEqual([]);
      expect(bodies).toEqual([bodies[0], bodies[0]]);
      expect(JSON.parse(bodies[0]).max_output_tokens).toBe(64);
      expect(delays).toEqual([1000]);
      expect(attempts[0]).toMatchObject({
        httpStatus: 200,
        attempt: 1,
        maxTransportAttempts: 2,
        usageUnknown: true,
        errorDetail: "Codex Responses stream read failed",
        retry: { kind: "transport_error", delayMs: 1000 },
      });
      expect(attempts[1].retry).toBeUndefined();
      expect(attempts[1].usageUnknown).toBeUndefined();
    });

    it("fails after two resets without a third attempt", async () => {
      const { result, attempts, delays } = exercise(() => interrupted());
      await expect(result).rejects.toThrow("stream read failed");
      expect(delays).toEqual([1000]);
      expect(attempts).toHaveLength(2);
      expect(attempts.map((a) => a.usageUnknown)).toEqual([true, true]);
      expect(attempts[1].retry).toBeUndefined();
    });

    it("honors cancellation during the wait", async () => {
      const abort = new AbortController();
      const { result, bodies, delays } = exercise(() => interrupted(), {
        abort,
      });
      await expect(result).rejects.toMatchObject({ name: "AbortError" });
      expect(delays).toEqual([1000]);
      expect(bodies).toHaveLength(1);
    });

    for (
      const [name, respond] of [
        ["a different success status", () => interrupted(201)],
        ["a server error", () => new Response("unavailable", { status: 503 })],
        ["a malformed event", () => new Response("data: {bad}\n\n")],
        ["a clean early end", () => new Response("")],
        ["a partial event", () => new Response("data: {")],
        ["an incomplete terminal event", () =>
          new Response(
            'data: {"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}\n\n',
          )],
        ["a terminal failure", () =>
          new Response(
            'data: {"type":"response.failed","response":{"status":"failed","error":{"code":"server_error"}}}\n\n',
          )],
        ["a transport error before headers", () => {
          throw new Error("unreachable");
        }],
        ["an ordinary bounded profile", () => interrupted()],
        ["a native tool", () => interrupted()],
        ["a single ceiling", () => interrupted()],
      ] as const
    ) {
      it(`keeps one attempt for ${name}`, async () => {
        const { result, attempts, delays } = exercise(respond, {
          optOut: name === "an ordinary bounded profile" ||
            name === "a single ceiling",
          native: name === "a native tool",
          outputOnly: name === "a single ceiling",
        });
        await expect(result).rejects.toThrow();
        expect(attempts).toHaveLength(1);
        expect(attempts[0].retry).toBeUndefined();
        expect(delays).toEqual([]);
      });
    }
  });

  it("refuses unverified gateway bounds before provider dispatch", async () => {
    let dispatched = 0;
    const client = new OpenAICompatibleGatewayModelClient(
      new OpenAICompatibleGatewayClient({
        baseUrl: "https://example.test",
        authMode: "none",
        fetchFn: () => {
          dispatched++;
          throw new Error("unexpected dispatch");
        },
      }),
    );
    await expect(client.complete({ ...request, maxOutputTokens: 64 })).rejects
      .toThrow("limit enforcement is unavailable");
    expect(dispatched).toBe(0);
  });

  it("refuses to bound a gateway client as it is built", () => {
    const client = new OpenAICompatibleGatewayModelClient(
      new OpenAICompatibleGatewayClient({
        baseUrl: "https://example.test",
        authMode: "none",
        fetchFn: () => {
          throw new Error("unexpected dispatch");
        },
      }),
    );
    expect(() => limitHarnessModelClient(client, { maxOutputTokens: 64 }))
      .toThrow("require the openai-codex provider");
    expect(limitHarnessModelClient(client, {})).toBe(client);
  });
});
