import { assert, assertEquals, assertThrows } from "@std/assert";
import { describe, it } from "@commonfabric/test-support/test";
import {
  hiddenNameSpellings,
  requireHiddenMountNames,
  spellsHiddenName,
} from "../src/sandbox/hidden-names.ts";

describe("hidden names", () => {
  it("are spelt every way a volume that folds case may read them, the name first", () => {
    const spellings = hiddenNameSpellings(".git");
    assertEquals(spellings[0], ".git");
    assertEquals(new Set(spellings).size, spellings.length);
    for (
      const spelling of [
        ".GIT",
        ".Git",
        ".gIT",
        ".gıt",
        ".GİT",
        ".gİt",
      ]
    ) {
      assert(spellings.includes(spelling), spelling);
    }
    // g and t two ways each; i as i, I, ı, İ, and İ decomposed.
    assertEquals(spellings.length, 20);
  });

  it("include the letters and ligatures APFS folds to ASCII", () => {
    const ssh = hiddenNameSpellings(".ssh");
    for (const spelling of [".ßh", ".ẞH", ".ſsh", ".sſH"]) {
      assert(ssh.includes(spelling), spelling);
    }
    assert(hiddenNameSpellings(".kit").includes(".Kit"));
    assert(hiddenNameSpellings("office").includes("oﬃce"));
    assert(hiddenNameSpellings("office").includes("oﬀice"));
  });

  it("are matched in any spelling, with ignorable characters dropped, and nothing else", () => {
    for (
      const name of [
        ".git",
        ".GIT",
        ".gıt",
        ".gİt",
        ".g‌it",
        ".git﻿",
      ]
    ) {
      assert(spellsHiddenName(".git", name), name);
    }
    for (const name of [".gitignore", ".gi", "git", ".git-old", ".g1t", ""]) {
      assert(!spellsHiddenName(".git", name), name);
    }
  });

  it("are refused unless ASCII, one name, given once in any case, and short enough to mask", () => {
    assertEquals(requireHiddenMountNames("m", [".git", ".hg"]), [
      ".git",
      ".hg",
    ]);
    for (
      const [names, message] of [
        [[".gït"], "may hide only a name in its root, not `.gït`"],
        [["a b"], "may hide only a name in its root, not `a b`"],
        [[".git", ".GIT"], "m hides `.GIT` twice"],
        [["abcdefghijk"], "may hide only a name with at most 256 spellings"],
      ] as const
    ) {
      assertThrows(() => requireHiddenMountNames("m", names), Error, message);
    }
  });
});
