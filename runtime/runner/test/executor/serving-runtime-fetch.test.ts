import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type { MemorySpace } from "@commonfabric/memory/interface";
import { describe, it } from "@commonfabric/test-support/test";
import { servingRuntimeFactory } from "../../src/executor/serving-runtime.ts";
import type { RuntimeFetch } from "../../src/runtime.ts";
import { newLoopbackServer } from "../../src/storage/v2-emulate.ts";

describe("servingRuntimeFactory fetch", () => {
  it("gives each serving runtime the fetch it was handed, and the platform fetch otherwise", async () => {
    // Toolshed hands the factory a fetch that sends requests addressed to
    // its public origin to its own listener (API_INTERNAL_URL). Every source
    // load and network builtin of a serving runtime goes through
    // `runtime.fetch`, so this is the one seam that decides where they are
    // sent; `apiUrl` is left as the public origin it records and compares.
    const service = await Identity.fromPassphrase("serving-runtime-fetch");
    const space = (await Identity.fromPassphrase("space")).did() as MemorySpace;
    const server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    const apiUrl = new URL("https://public.example/");
    const fetch: RuntimeFetch = () => Promise.resolve(new Response("own"));
    try {
      const handed = await servingRuntimeFactory({
        server,
        identity: service,
        apiUrl,
        fetch,
      })(space, {});
      try {
        expect(handed.runtime.fetch).toBe(fetch);
        expect(handed.runtime.apiUrl.href).toBe(apiUrl.href);
      } finally {
        await handed.dispose();
      }
      const platform = await servingRuntimeFactory({
        server,
        identity: service,
        apiUrl,
      })(space, {});
      try {
        expect(platform.runtime.fetch).not.toBe(fetch);
        expect(platform.runtime.apiUrl.href).toBe(apiUrl.href);
      } finally {
        await platform.dispose();
      }
    } finally {
      await server.close();
    }
  });
});

describe("servingRuntimeFactory spaceHostMap", () => {
  it("refuses a space host the launch setting would refuse, and takes one it would take", async () => {
    // The runtime signs its sessions at such a host with its own key, so a
    // caller that hands the factory a map directly is held to the same rules
    // as `SERVER_EXECUTION_SPACE_HOSTS`.
    const service = await Identity.fromPassphrase("serving-runtime-hosts");
    const space = (await Identity.fromPassphrase("held elsewhere")).did();
    const server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    const apiUrl = new URL("https://public.example/");
    const make = (spaceHostMap: Record<string, string>) =>
      servingRuntimeFactory({
        server,
        identity: service,
        apiUrl,
        spaceHostMap,
      });
    try {
      expect(() => make({ [space]: "http://far.example" })).toThrow(
        "an HTTP host must be on this machine",
      );
      expect(() => make({ "not a did": "https://far.example" })).toThrow(
        "not a space's DID",
      );
      expect(() => make({ [space]: "https://far.example" })).not.toThrow();
      expect(() => make({})).not.toThrow();
    } finally {
      await server.close();
    }
  });
});
