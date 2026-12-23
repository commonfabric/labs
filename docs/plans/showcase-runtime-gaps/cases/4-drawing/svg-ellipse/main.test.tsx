import { test } from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";

export const works = test("works", (t) => {
  const ann = t.owner("Ann");
  const page = Page({});
  return [ann.sees(page.ok, true)];
});
