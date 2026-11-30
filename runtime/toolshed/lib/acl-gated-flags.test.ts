import { expect } from "@std/expect";

import type { RuntimeOptions } from "@commonfabric/runner";
import { describe, it } from "@commonfabric/test-support/test";

import { withAclGatedFlags } from "@/lib/acl-gated-flags.ts";
import { toolshedRuntimeOptions } from "@/runtime-options.ts";

const urls = {
  MEMORY_URL: "http://localhost:8000",
  API_URL: "http://localhost:8000",
  API_INTERNAL_URL: undefined,
};

const storageManager = {} as unknown as RuntimeOptions["storageManager"];

const reclassifying = (name: string) =>
  name === "EXPERIMENTAL_CFC_PATTERN_RECLASSIFICATION" ? "true" : undefined;

describe("acl-gated-flags", () => {
  describe("withAclGatedFlags()", () => {
    it("returns the flags unchanged under enforce", () => {
      const experimental = {
        cfcPatternReclassification: true,
        pieceCreatorRecord: true,
      };

      expect(withAclGatedFlags(experimental, "enforce")).toBe(experimental);
    });

    for (const mode of ["observe", "off", undefined] as const) {
      it(
        `turns cfcPatternReclassification off and keeps the rest under ${
          mode ?? "an unset mode"
        }`,
        () => {
          expect(
            withAclGatedFlags(
              { cfcPatternReclassification: true, pieceCreatorRecord: true },
              mode,
            ),
          ).toEqual({
            cfcPatternReclassification: false,
            pieceCreatorRecord: true,
          });
        },
      );
    }

    it("sets cfcPatternReclassification off where the flags leave it unset, so a default of on does not apply", () => {
      expect(withAclGatedFlags({}, "observe")).toEqual({
        cfcPatternReclassification: false,
      });
    });
  });

  describe("toolshedRuntimeOptions()", () => {
    it("keeps an environment's cfcPatternReclassification under enforce", () => {
      const options = toolshedRuntimeOptions(
        { ...urls, MEMORY_ACL_MODE: "enforce" },
        storageManager,
        reclassifying,
      );

      expect(options.experimental?.cfcPatternReclassification).toBe(true);
    });

    it("turns an environment's cfcPatternReclassification off under observe", () => {
      const options = toolshedRuntimeOptions(
        { ...urls, MEMORY_ACL_MODE: "observe" },
        storageManager,
        reclassifying,
      );

      expect(options.experimental?.cfcPatternReclassification).toBe(false);
    });
  });
});
