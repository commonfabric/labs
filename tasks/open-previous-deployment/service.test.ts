import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { Service, sinks } from "./service.ts";

describe("service", () => {
  describe("Service", () => {
    it("answers and counts a request", async () => {
      await using service = new Service();
      const response = await fetch(`${service.origin}/answered`);
      expect(await response.text()).toBe(Service.answer);
      expect(service.asked("/answered")).toBe(1);
      expect(service.asked("/held")).toBe(0);
    });

    it("leaves `/held` without an answer while `holding` is on", async () => {
      await using service = new Service();
      const stop = new AbortController();
      const held = fetch(`${service.origin}/held`, { signal: stop.signal });
      const failure = held.then(() => "answered", () => "stopped");
      await service.arrival("/held");
      stop.abort();
      expect(await failure).toBe("stopped");

      service.holding = false;
      const response = await fetch(`${service.origin}/held`);
      expect(await response.text()).toBe(Service.answer);
    });
  });

  describe("sinks()", () => {
    it("names the request of the pattern by the numbers in its lock", () => {
      const lock = JSON.stringify({
        lineage: "ab".repeat(32),
        relations: { active: { "entry#default/request/0": 17 } },
        derivedSites: { active: { "entry#default/request/0": 23 } },
      });
      const requester = { space: "s", planHash: "p", lock, installer: "i" };
      const [sink] = sinks(requester, "http://127.0.0.1:1", "file");
      const site = `["CRPL site v1","${"ab".repeat(32)}",23]`;
      expect(sink).toMatchObject({
        space: "s",
        url: "http://127.0.0.1:1/",
        credential_file: "file",
        bindings: [{
          plan_hash: "p",
          effect: 17,
          site: sha256(new TextEncoder().encode(site)).toHex(),
          demand_installer: "i",
        }],
      });
    });
  });
});
