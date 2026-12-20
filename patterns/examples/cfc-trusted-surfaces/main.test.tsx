/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** The index names the library and explains where to import it. */

import { control, test } from "@commonfabric/pattern-language/test";

import TrustedSurfaces from "./main.tsx";

export const index = test("readers can locate the trusted surfaces", (t) => {
  const reader = t.owner("Reader");
  const page = TrustedSurfaces({});
  return [
    reader.sees(page.name, "CFC Trusted Surfaces"),
    reader.sees(control("h2", "").textContent, "Reusable trusted sub-UIs"),
    reader.sees(
      control("span", "").textContent,
      "Import the named exports from patterns/system/cfc to embed reviewed trusted surfaces inside broader host patterns.",
    ),
  ];
});
