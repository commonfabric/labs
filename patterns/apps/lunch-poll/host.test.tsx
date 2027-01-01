/** Sends the host's actions without the controls that lead to them. */

import { test } from "@commonfabric/pattern-language/test";

import { HostActions } from "./host.fixture.tsx";

/** A former host's open editor gives no further right to rename. */
export const voter =
  test("refuses each host action to a voter and to a former host", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const poll = HostActions({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ben.sends(poll.join, { name: "Ben" }),
      ada.sends(poll.addOption, { detail: { value: "Miso" } }),
      ben.sends(
        poll.select,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ).refused("handler"),
      ben.sends(
        poll.log,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ).refused("handler"),
      ada.sends(
        poll.select,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ),
      ben.sends(poll.reset, undefined).refused("handler"),
      ben.sends(
        poll.removeOption,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ).refused("handler"),
      ben.sends(poll.claimHost, undefined),
      ada.sends(poll.reset, undefined).refused("handler"),
      ada.sends(
        poll.removeOption,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ).refused("handler"),
      ada.sends(poll.rename, { detail: { value: "Tea" } }).refused("handler"),
      ada.sees(poll.options, [{ title: "Miso" }]),
      ada.sees(poll.visits, []),
    ];
  });

/** The editor stays open, so the host can correct the title. */
export const duplicate =
  test("refuses to rename an option to a listed title", (t) => {
    const ada = t.owner("Ada");
    const poll = HostActions({});
    return [
      ada.sends(poll.join, { name: "Ada" }),
      ada.sends(poll.addOption, { detail: { value: "Miso" } }),
      ada.sends(poll.addOption, { detail: { value: "Tea" } }),
      ada.sends(
        poll.select,
        ({ read }) => ({ option: read(poll.options)[0] }),
      ),
      ada.sends(poll.rename, { detail: { value: " Tea " } }).refused(
        "handler",
      ),
      ada.sees(poll.options, [{ title: "Miso" }, { title: "Tea" }]),
      ada.sends(poll.rename, { detail: { value: " Udon " } }),
      ada.sees(poll.options, [{ title: "Udon" }, { title: "Tea" }]),
    ];
  });
