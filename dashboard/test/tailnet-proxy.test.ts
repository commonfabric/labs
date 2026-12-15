import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { optionsForProxy, proxyUrl } from "../tailnet-proxy.ts";

describe("tailnet-proxy", () => {
  describe("proxyUrl()", () => {
    it("accepts the address of a SOCKS5 or HTTP proxy", () => {
      for (const scheme of ["socks5", "socks5h", "http", "https"]) {
        expect(proxyUrl(`${scheme}://127.0.0.1:1055`).port).toBe("1055");
      }
    });

    for (
      const [what, value] of [
        ["no URL", "http://ada:secret@bad host:1"],
        ["a URL with credentials", "http://ada:secret@host:1"],
        ["a URL of another scheme", "ftp://host/secret"],
        ["credentials without a scheme", "ada:secret@host:1"],
      ]
    ) {
      it(`refuses ${what}, and does not quote it`, () => {
        let error: unknown;
        try {
          proxyUrl(value);
        } catch (thrown) {
          error = thrown;
        }
        expect(error).toBeInstanceOf(TypeError);
        expect(Deno.inspect(error, { depth: 10 }).replace(/\n +at .*/g, ""))
          .not.toMatch(/ada|secret/);
      });
    }
  });

  describe("optionsForProxy()", () => {
    it("names the SOCKS5 transport for a SOCKS5 proxy alone", () => {
      expect(optionsForProxy("socks5h://127.0.0.1:1055")).toEqual({
        proxy: { transport: "socks5", url: "socks5h://127.0.0.1:1055" },
      });
      expect(optionsForProxy("http://127.0.0.1:8080")).toEqual({
        proxy: { url: "http://127.0.0.1:8080" },
      });
    });
  });
});
