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
        ".g\u0131t",
        ".G\u0130T",
        ".gI\u0307t",
      ]
    ) {
      assert(spellings.includes(spelling), spelling);
    }
    // g and t two ways each; i five: i, I, the dotless i, the dotted capital I,
    // and that decomposed.
    assertEquals(spellings.length, 20);
  });

  it("include the letters and ligatures APFS folds to ASCII", () => {
    const ssh = hiddenNameSpellings(".ssh");
    for (const spelling of [".\u00DFh", ".\u1E9EH", ".\u017Fsh", ".s\u017FH"]) {
      assert(ssh.includes(spelling), spelling);
    }
    assert(hiddenNameSpellings(".kit").includes(".\u212Ait"));
    assert(hiddenNameSpellings("office").includes("o\uFB03ce"));
    assert(hiddenNameSpellings("office").includes("o\uFB00ice"));
  });

  it("are matched in any spelling, with ignorable characters dropped, and nothing else", () => {
    for (
      const name of [
        ".git",
        ".GIT",
        ".g\u0131t",
        ".gI\u0307t",
        ".g\u200Cit",
        ".git\uFEFF",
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
        [[".g\u00EFt"], "may hide only a name in its root, not `.g\u00EFt`"],
        [["a b"], "may hide only a name in its root, not `a b`"],
        // One spelling, but longer than any directory entry.
        [["0".repeat(256)], "one made of at most 255 ASCII letters"],
        [[".git", ".GIT"], "m hides `.GIT` twice"],
        [["abcdefghijk"], "may hide only a name with at most 256 spellings"],
      ] as const
    ) {
      assertThrows(() => requireHiddenMountNames("m", names), Error, message);
    }
  });
});
