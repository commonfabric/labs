/** Checks note addresses against the shared reference grammar. */

import { test } from "@commonfabric/pattern-language/test";

import Address from "./reference-address.ts";

/** Each path component survives escaping, including the empty one. */
export const complete = test("renders a fully qualified user path", (t) => {
  const ada = t.owner("Ada");
  const result = Address({
    id: "of:fid1:donut",
    space: "did:key:bakery",
    scope: "user",
    path: ["..", "", "a#argument", "a/b", "~"],
  });
  return [
    ada.sees(
      result.address,
      "//did:key:bakery/of:fid1:donut@user/..//a#argument/a~1b/~0",
    ),
  ];
});

/** A single empty component leaves a trailing slash. */
export const local = test("omits a matching space", (t) => {
  const ada = t.owner("Ada");
  const result = Address({
    id: "of:fid1:donut",
    space: "did:key:bakery",
    path: [""],
    contextSpace: "did:key:bakery",
  });
  return [ada.sees(result.address, "/of:fid1:donut/")];
});

/** A cross-space path keeps its destination. */
export const crossSpace = test("keeps another space explicit", (t) => {
  const ada = t.owner("Ada");
  const result = Address({
    id: "of:fid1:donut",
    space: "did:key:bakery",
    path: [".."],
    contextSpace: "did:key:other",
  });
  return [ada.sees(result.address, "//did:key:bakery/of:fid1:donut/..")];
});

/** Missing destinations stay absent. */
export const incomplete = test("leaves an unresolved link undefined", (t) => {
  const ada = t.owner("Ada");
  const result = Address({});
  return [ada.sees(result.address, undefined)];
});

/** The identifier carries its scheme even in a relative reference. */
export const computed =
  test("preserves the scheme and inherited space", (t) => {
    const ada = t.owner("Ada");
    const result = Address({
      id: "computed:fid1:donut",
      contextSpace: "did:key:bakery",
      path: ["a~/b~", "c//d"],
    });
    return [ada.sees(result.address, "/computed:fid1:donut/a~0~1b~0/c~1~1d")];
  });

/** The scope is explicit when the reader has no context. */
export const unscoped =
  test("qualifies the default scope without a context", (t) => {
    const ada = t.owner("Ada");
    const result = Address({ id: "of:fid1:donut", space: "did:key:bakery" });
    return [ada.sees(result.address, "//did:key:bakery/of:fid1:donut@space")];
  });
