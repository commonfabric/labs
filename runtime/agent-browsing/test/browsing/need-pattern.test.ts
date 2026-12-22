import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { parseNeedPattern } from "../../src/browsing/need-pattern.ts";

/** Whether `text` holds a match of `source`, which these tests take to parse. */
const matches = (source: string, text: string): boolean => {
  const parsed = parseNeedPattern(source);
  if (parsed.error !== undefined) throw new Error(parsed.error);
  return parsed.pattern.test(text);
};

describe("parseNeedPattern()", () => {
  it("agrees with a regular expression on every pattern of its form", () => {
    const patterns = [
      "^\\d{5}$",
      "^[A-Z]{2}\\d{6}$",
      "^[0-9]{4}-[0-9]{2}$",
      "^\\w+@\\w+\\.\\w{2,}$",
      "^a*a*a*b?$",
      "^.{0,3}$",
      "\\d\\d",
      "^[^\\]x]+\\$$",
      "^\\p{L}+ \\p{L}+$",
      "ab+c",
      "^$",
      "",
      "x{2,}$",
    ];
    const texts = [
      "",
      "94110",
      "9411",
      "941100",
      "AB123456",
      "2027-01",
      "2027-01-31",
      "me@example.org",
      "aaaa",
      "aaab",
      "abc",
      "abbbc",
      "ac",
      "q]$",
      "y$",
      "Ada Lovelace",
      "Zoë Ünal",
      "xx",
      "axxx",
      "x",
      "😀😀😀",
      "😀😀😀😀",
    ];
    for (const source of patterns) {
      const expected = new RegExp(source, "u");
      for (const text of texts) {
        expect(`${source} on ${text}: ${matches(source, text)}`).toBe(
          `${source} on ${text}: ${expected.test(text)}`,
        );
      }
    }
  });

  it("refuses a group, an alternative, a reference, an assertion, and what is no pattern", () => {
    for (
      const source of [
        "^(a+)+$",
        "a|b",
        "(?=a)a",
        "\\bword",
        "(a)\\1",
        "a^",
        "$a",
        "*a",
        "a{2,1}",
        "a{x}",
        "a**",
        "a+?",
        "[a-z",
        "[z-a]",
        "a}",
        "\\p{Nonsense}",
        "\\pL",
        "\\",
        "\\x41",
      ]
    ) {
      expect(`${source}: ${parseNeedPattern(source).error !== undefined}`)
        .toBe(`${source}: true`);
    }
  });

  it("checks a long string against a pattern of many counts in time linear in both", () => {
    // A backtracking engine takes time exponential in the length here.
    const pattern = parseNeedPattern(`^${"a*".repeat(40)}b$`).pattern;
    const started = performance.now();

    expect(pattern?.test("a".repeat(5000))).toBe(false);
    expect(pattern?.test(`${"a".repeat(5000)}b`)).toBe(true);
    expect(performance.now() - started).toBeLessThan(5000);
  });
});
