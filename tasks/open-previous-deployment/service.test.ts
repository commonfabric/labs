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
    const requester = (...requests: string[]) => {
      const numbers = (first: number) => ({
        active: Object.fromEntries(
          requests.map((
            name,
            i,
          ) => [`entry#default/${name}`, first + i]),
        ),
      });
      const lock = JSON.stringify({
        lineage: "ab".repeat(32),
        relations: numbers(17),
        derivedSites: numbers(23),
      });
      return { space: "s", planHash: "p", lock, installer: "i" };
    };

    for (const name of ["request/0", "const:page/fetchText"]) {
      it(`names the request "${name}" by the numbers in its lock`, () => {
        const [sink] = sinks(requester(name), "http://127.0.0.1:1", "file");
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
    }

    it("refuses a pattern without one request", () => {
      for (const names of [["const:page/apply"], ["request/0", "request/1"]]) {
        expect(() => sinks(requester(...names), "http://127.0.0.1:1", "file"))
          .toThrow("Expected one request");
      }
    });
  });
});
