import { test } from "@commonfabric/pattern-language/test";

import Page from "./fill.tsx";

export const opens = test("changing drawing: fill", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sees(page.ok, true)];
});
