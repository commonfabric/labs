import { test } from "@commonfabric/pattern-language/test";

import Page from "./mapped-shapes.tsx";

export const opens = test("changing drawing: mapped-shapes", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sees(page.ok, true)];
});
