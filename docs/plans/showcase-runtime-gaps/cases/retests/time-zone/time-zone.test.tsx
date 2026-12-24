import { test, wait } from "@commonfabric/pattern-language/test";
import Page from "./time-zone.tsx";

export const zone = test("hour-in-view: time-zone", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sees(page.hour, 17), wait(3600000), ada.sees(page.hour, 18)];
});
