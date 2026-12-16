import { expect } from "@std/expect";

import { GUEST_BASE_SHEET } from "./guest-base-sheet.ts";
import {
  guestPresentation,
  guestThemeCss,
  safeThemeValue,
  themeVariableNames,
} from "./guest-presentation.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("guest-presentation", () => {
  describe("themeVariableNames()", () => {
    it("returns only `--cf-theme-*` names, the text color among them", () => {
      const names = themeVariableNames();
      expect(names).toContain("--cf-theme-color-text");
      expect(names.every((name) => name.startsWith("--cf-theme-"))).toBe(true);
    });
  });

  describe("safeThemeValue()", () => {
    it("rejects non-strings, resource references and ASCII controls", () => {
      const name = "--cf-theme-color-text";
      for (
        const value of [
          null,
          undefined,
          42,
          {},
          "src('asset')",
          "SrC  ('asset')",
          "red\u007f",
        ]
      ) {
        expect(safeThemeValue(name, value)).toBe(false);
      }
      for (let code = 0; code < 32; code++) {
        expect(safeThemeValue(name, "red" + String.fromCharCode(code))).toBe(
          false,
        );
      }
      expect(safeThemeValue(name, "rgb(1, 2, 3)")).toBe(true);
    });
  });

  describe("guestThemeCss()", () => {
    it("returns a `:root` block of the values followed by the base sheet", () => {
      expect(guestThemeCss([
        ["--cf-theme-color-text", "rgb(1, 2, 3)"],
        ["--cf-theme-font-family", "Georgia, serif"],
      ])).toBe(
        ":root {\n" +
          "  --cf-theme-color-text: rgb(1, 2, 3);\n" +
          "  --cf-theme-font-family: Georgia, serif;\n" +
          "}\n" + GUEST_BASE_SHEET,
      );
    });

    it("returns the base sheet alone when there are no values", () => {
      expect(guestThemeCss([])).toBe(GUEST_BASE_SHEET);
    });

    it("throws for a name outside the `--cf-theme-` namespace", () => {
      expect(() => guestThemeCss([["--other", "red"]])).toThrow(
        "--cf-theme-",
      );
    });

    it("rejects foreign tokens, declaration breaks and external resources", () => {
      expect(() => guestThemeCss([["--cf-theme-unpublished", "red"]]))
        .toThrow();
      for (
        const value of [
          "red; color: blue",
          "url(https://example.org)",
          "</style>",
          "red} body {",
        ]
      ) {
        expect(() => guestThemeCss([["--cf-theme-color-text", value]]))
          .toThrow();
      }
    });
    it("throws for an empty value", () => {
      expect(() => guestThemeCss([["--cf-theme-color-text", ""]])).toThrow(
        "empty",
      );
    });
  });

  describe("guestPresentation()", () => {
    it("returns the theme CSS, the resolved scheme as a root attribute, and no stylesheets", () => {
      const values = [["--cf-theme-color-text", "rgb(1, 2, 3)"]] as const;
      expect(guestPresentation(values, "dark")).toEqual({
        css: guestThemeCss(values),
        theme: {
          "--cf-theme-color-text": "rgb(1, 2, 3)",
          colorScheme: "dark",
          density: "comfortable",
        },
        attributes: {
          "data-color-scheme": "dark",
          "data-density": "comfortable",
        },
        stylesheets: [],
      });
    });
  });
});
