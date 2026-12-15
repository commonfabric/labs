import { expect } from "@std/expect";

import { AcpDriver, type AcpTransport } from "../../src/drivers/acp.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("AcpDriver", () => {
  describe("instance members", () => {
    describe("readUsage()", () => {
      it("is absent from the driver", () => {
        const transport = {
          setSessionUpdateSink: () => {},
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          { id: "acp:test", driver: "acp", enabled: true },
          transport,
        );
        expect("readUsage" in driver).toBe(false);
        expect(driver.source.capabilities.usage).toBe(undefined);
      });
    });
  });
});
