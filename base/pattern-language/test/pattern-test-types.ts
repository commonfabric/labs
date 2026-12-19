/** Compile-time checks of the pattern test package entry point. */

import type { Pattern, Verb } from "@commonfabric/pattern-language";
import {
  button,
  control,
  field,
  including,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

interface Tally {
  name: string;
  votes: number;
}

declare const Tasting: Pattern<{ title: string }, {
  vote: Verb<{ flavor: string }>;
  flavors: string[];
  tally: Tally[];
  byName: (p: { name: string }) => Tally[];
}>;

export const sample = test("count votes", (t) => {
  const ada = t.owner("ada");
  const p = Tasting({ title: "Autumn" });
  // @ts-expect-error A number is required for votes.
  ada.sees(p.tally, [{ votes: "two" }]);
  // @ts-expect-error A verb is not a query.
  ada.sees(p.vote, undefined).given({ flavor: "a" });
  // @ts-expect-error Rendered text is a string.
  ada.sees(control("status", "Tally").textContent, 2);
  // @ts-expect-error Count applies to the selector itself.
  ada.sees(button("Add").all.count, [1]);
  // @ts-expect-error A group of matches needs a rendered property.
  ada.sees(button("Add").all, {});
  // @ts-expect-error A predicate cannot observe a count on all matches.
  ada.sees(button("Add").all.count, () => true);
  ada.sees(p.flavors, ({ read }) => {
    // @ts-expect-error A selector is not an instance export.
    read(button("Add"));
    // @ts-expect-error A group of matches is not an instance export.
    read(button("Add").all);
    // @ts-expect-error A rendered count is not an instance export.
    read(button("Add").count);
    // @ts-expect-error A repeated property is not an instance export.
    read(button("Add").all.textContent);
    // @ts-expect-error Only instance exports are available to read().
    read(button("Add").textContent);
    return [];
  });
  return [
    ada.sees(control("status", "Tally").textContent, "Two"),
    ada.sees(button("Add").style.backgroundColor, "blue"),
    ada.sees(button("Add").all.style.color, ["white"]),
    ada.sees(field("New flavor").count, 1),
    ada.sees(control("p", "").all.textContent, ["Tea"]),
    ada.fills(field("New flavor"), "plum"),
    ada.presses(button("Add", p)),
    t.stranger("eve").lacks(control("button", "Add")),
    t.writer("ben").sends(
      p.vote,
      ({ read }) => ({ flavor: read(p.flavors)[0] }),
    ).returns(undefined),
    t.sender("cam").sends(p.vote, { flavor: "fig" }).refused("policy"),
    t.reader("dan").sees(p.tally, including([{ votes: 1 }])),
    ada.sees(p.tally, [{ name: "plum" }]),
    ada.sees(p.tally, (rows) => rows.length === 1),
    ada.sees(p.flavors, ({ read }) => read(p.flavors)),
    ada.sees(p.byName, []).given({ name: "plum" }),
    wait({ hours: 25 }),
    // @ts-expect-error Verbs must exist on the instance.
    ada.sends(p.vtoe, { flavor: "fig" }),
    // @ts-expect-error The event type comes from the verb.
    ada.sends(p.vote, { flavor: 1 }),
    // @ts-expect-error A computed event must also have a string flavor.
    ada.sends(p.vote, ({ read }) => ({ flavor: read(p.tally)[0].votes })),
    // @ts-expect-error The query requires a name.
    ada.sees(p.byName, []).given({ name: 2 }),
  ];
});
