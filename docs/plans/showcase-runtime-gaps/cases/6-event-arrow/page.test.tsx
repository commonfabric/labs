import { test } from "@commonfabric/pattern-language/test";

import Page from "./page.tsx";

export const opens = test("event-with-context: page", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sees(page.ok, true)];
});
