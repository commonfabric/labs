/** Presents the trusted submit control and its event contract. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./cf-submit-input-story.tsx";

/** The story exposes its example and companion instructions. */
export const story = test("builds the submit example and its controls", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sees(subject.name, "cf-submit-input Story"),
    owner.fills(control("group", "Create profile"), ""),
    owner.sees(
      subject.controls,
      "No interactive controls. The submit button's trusted click carries the typed text in event.target.value. Use it when submitting must authorize an owner-protected write.",
    ),
    owner.fills(
      control(
        "note",
        "No interactive controls. The submit button's trusted click carries the typed text in event.target.value. Use it when submitting must authorize an owner-protected write.",
      ),
      "",
    ),
  ];
});
