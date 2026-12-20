/** Checks the Markdown projection independently of reference resolution. */

import { test } from "@commonfabric/pattern-language/test";

import Block from "./reference-block.ts";

/** A separator consumes exactly one blank line. */
export const ordered =
  test("preserves trailing prose blanks and definition order", (t) => {
    const owner = t.owner("Owner");
    const block = Block({
      body:
        "Tea\n\n\n[abcdef]: /first\n[a012345678]: /second\n[abcdef]: /third\n \n",
    });
    return [
      owner.sees(block.content, "Tea\n"),
      owner.sees(block.definitions, [{ key: "abcdef", address: "/first" }, {
        key: "a012345678",
        address: "/second",
      }, { key: "abcdef", address: "/third" }]),
      owner.sees(block.malformed, []),
      owner.sees(
        block.rendered,
        "Tea\n\n\n[abcdef]: /first\n[a012345678]: /second\n[abcdef]: /third",
      ),
    ];
  });

/** A mixed paragraph stays intact, including whitespace around it. */
export const mixed =
  test("retains malformed prose and reports every bad line", (t) => {
    const owner = t.owner("Owner");
    const block = Block({
      body:
        "Body\n\n[abcdef]: /good\n[short]: /bad\n[ABCDEF]: /bad\n[12345678901]: /bad\n[abc123]:two\n[abc123]: a b\n \n",
    });
    return [
      owner.sees(
        block.content,
        "Body\n\n[abcdef]: /good\n[short]: /bad\n[ABCDEF]: /bad\n[12345678901]: /bad\n[abc123]:two\n[abc123]: a b\n \n",
      ),
      owner.sees(block.definitions, []),
      owner.sees(block.malformed, [
        "[short]: /bad",
        "[ABCDEF]: /bad",
        "[12345678901]: /bad",
        "[abc123]:two",
        "[abc123]: a b",
      ]),
      owner.sees(
        block.rendered,
        "Body\n\n[abcdef]: /good\n[short]: /bad\n[ABCDEF]: /bad\n[12345678901]: /bad\n[abc123]:two\n[abc123]: a b\n \n",
      ),
    ];
  });

/** A definition can be the entire file. */
export const standalone =
  test("canonicalizes separator whitespace only in definitions", (t) => {
    const owner = t.owner("Owner");
    const block = Block({
      body: "[abcdef]:\t //did:key:other/of:one@user/~0 \r\n",
    });
    return [
      owner.sees(block.content, ""),
      owner.sees(block.definitions, [{
        key: "abcdef",
        address: "//did:key:other/of:one@user/~0",
      }]),
      owner.sees(block.rendered, "[abcdef]: //did:key:other/of:one@user/~0"),
    ];
  });

/** A paragraph boundary is required below prose. */
export const adjacent = test("retains definitions adjacent to prose", (t) => {
  const owner = t.owner("Owner");
  const block = Block({ body: "Body\n[abcdef]: /good\n" });
  return [
    owner.sees(block.content, "Body\n[abcdef]: /good\n"),
    owner.sees(block.malformed, ["Body"]),
    owner.sees(block.definitions, []),
  ];
});

/** Empty projections have no separator to remove. */
export const empty = test("leaves empty and blank bodies untouched", (t) => {
  const owner = t.owner("Owner");
  const blank = Block({ body: " \n\t\n" });
  const empty = Block({ body: "" });
  return [
    owner.sees(blank.rendered, " \n\t\n"),
    owner.sees(blank.malformed, []),
    owner.sees(blank.definitions, []),
    owner.sees(empty.rendered, ""),
    owner.sees(empty.definitions, []),
    owner.sees(empty.malformed, []),
  ];
});
