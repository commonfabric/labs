import { expect } from "@std/expect";

import { resolveHarnessFabricSessionConfig } from "../src/fabric-session-options.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("fabric-session-options", () => {
  describe("resolveHarnessFabricSessionConfig()", () => {
    it("throws for a session flag given only whitespace", () => {
      expect(() =>
        resolveHarnessFabricSessionConfig({ "fabric-space": "  " }, {}, "/")
      ).toThrow("--fabric-space requires a non-empty value");
    });

    it("returns no session when the matching environment variable is only whitespace", () => {
      // A blank environment default reads as unset rather than as an empty
      // value, so it neither configures a session nor throws.
      expect(
        resolveHarnessFabricSessionConfig(
          {},
          { CF_HARNESS_FABRIC_SPACE: "  " },
          "/",
        ),
      ).toBeUndefined();
    });

    const SESSION = {
      "fabric-api-url": "https://toolshed.example",
      "fabric-identity": "agent.key",
      "fabric-space": "my-space",
    };
    const CEILING = JSON.stringify(["https://cfc.test/atom/owner"]);
    const UNSCREENED =
      "https://commonfabric.org/cfc/concepts/prompt-injection-risk-unscreened";

    it("reads the caveat kinds the session's observation policy admits beside its ceiling", () => {
      expect(
        resolveHarnessFabricSessionConfig(
          {
            ...SESSION,
            "max-confidentiality": CEILING,
            "admit-caveat-kinds": JSON.stringify([UNSCREENED]),
          },
          {},
          "/work",
        ),
      ).toMatchObject({
        cfcReadMaxConfidentiality: ["https://cfc.test/atom/owner"],
        cfcReadCaveatKinds: [UNSCREENED],
      });
      expect(
        resolveHarnessFabricSessionConfig(
          { ...SESSION, "max-confidentiality": CEILING },
          {},
          "/work",
        ),
      ).not.toHaveProperty("cfcReadCaveatKinds");
    });

    it("throws for caveat kinds with no read ceiling, or that are not a list of kinds", () => {
      expect(() =>
        resolveHarnessFabricSessionConfig(
          { ...SESSION, "admit-caveat-kinds": JSON.stringify([UNSCREENED]) },
          {},
          "/work",
        )
      ).toThrow("--admit-caveat-kinds needs --max-confidentiality");
      for (const kinds of ["{", JSON.stringify(UNSCREENED), "[7]", '[""]']) {
        expect(() =>
          resolveHarnessFabricSessionConfig(
            {
              ...SESSION,
              "max-confidentiality": CEILING,
              "admit-caveat-kinds": kinds,
            },
            {},
            "/work",
          )
        ).toThrow("--admit-caveat-kinds");
      }
    });
  });
});
