import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { FrameWriter, readCoreReply } from "../../src/protocol/binary.ts";

describe("binary", () => {
  describe("readCoreReply()", () => {
    /** Returns the error that a failed reply becomes. */
    function failure(code: string, detail: string): Error {
      const writer = new FrameWriter();
      writer.u8(1);
      writer.blob(new TextEncoder().encode(code));
      writer.blob(new TextEncoder().encode(detail));
      try {
        readCoreReply(writer.finish());
      } catch (error) {
        return error as Error;
      }
      throw new Error("The reply did not fail");
    }

    it("names the number of patterns that a page can hold", () => {
      const error = failure("limit_exceeded", "plans 256");

      expect(error.message).toBe(
        "This page loaded more than 256 compiled patterns, the most that one page can hold.",
      );
      expect(error.cause).toBe("limit_exceeded");
    });

    it("names the computation that a page can use", () => {
      expect(failure("limit_exceeded", "fuel 1048576").message).toBe(
        "The browser could not show this page, because it reached the limit “fuel” (1048576).",
      );
    });

    it("leaves any other detail out of the message", () => {
      for (
        const detail of [
          "",
          "Ada's draft",
          "plans many",
          "fuel 1 Ada",
          "apartment 12",
        ]
      ) {
        const error = failure("limit_exceeded", detail);

        expect(error.message).toBe("Core ABI call failed");
        expect(error.cause).toBe("limit_exceeded");
      }
      expect(failure("unknown_handle", "fuel 1048576").message).toBe(
        "Core ABI call failed",
      );
    });
  });
});
