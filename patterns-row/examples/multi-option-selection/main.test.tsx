/** Exercises the selection controls as independent users. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Demo from "./main.tsx";

/** All three pickers update the displayed label. */
export const synchronized =
  test("shares the selected value and keeps autocomplete searches private", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Bert");
    const app = Demo({});
    return [
      owner.sees(app.name, "cf-select demo"),
      owner.sees(app.selected, "opt_1"),
      owner.fills(control("combobox", "String Values"), "opt_2"),
      writer.sees(app.label, "Option 2"),
      writer.fills(field("Find an option"), "OPT_3"),
      writer.sees(app.search, "OPT_3"),
      owner.sees(app.search, ""),
      writer.lacks(control("option", "Option 1")),
      writer.lacks(control("option", "Option 2")),
      writer.presses(control("option", "Option 3")),
      owner.sees(app.selected, "opt_3"),
      writer.sees(app.search, ""),
      owner.presses(control("radio", "Option 1")),
      writer.sees(app.selected, "opt_1"),
      writer.lacks(control("radio", "Option 1")),
      owner.presses(button("Clear selection")),
      writer.sees(app.selected, ""),
      owner.lacks(button("Clear selection")),
      owner.fills(field("Find an option"), "No match"),
      owner.lacks(control("option", "Option 1")),
      owner.lacks(control("option", "Option 2")),
      owner.lacks(control("option", "Option 3")),
      owner.fills(field("Find an option"), "Opt-2"),
      owner.presses(control("option", "Option 2")),
      writer.sees(app.label, "Option 2"),
      writer.fills(control("combobox", "String Values"), ""),
      owner.sees(app.label, ""),
    ];
  });

/** Menu values keep their declared types through a switch of panels. */
export const menus =
  test("keeps numbers, categories and active tabs independent", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Bert");
    const reader = t.reader("Cam");
    const app = Demo({});
    return [
      owner.sees(app.numericChoice, 1),
      owner.sees(app.category, "Other"),
      owner.sees(app.activeTab, "tab1"),
      owner.sees(app.panel, "Content for the first tab panel."),
      owner.fills(control("combobox", "Numeric Values"), "3"),
      writer.fills(control("combobox", "Category"), "Dairy"),
      writer.presses(control("tab", "Second Tab")),
      reader.sees(app.panel, "Content for the second tab panel."),
      reader.sees(app.activeTab, "tab2"),
      reader.sees(app.numericChoice, 3),
      reader.sees(app.category, "Dairy"),
      reader.sees(app.selected, "opt_1"),
      owner.presses(control("tab", "Third Tab")),
      reader.sees(app.panel, "Content for the third tab panel."),
      writer.presses(control("tab", "First Tab")),
      reader.sees(app.activeTab, "tab1"),
    ];
  });

/** Direct sends cover supplied defaults, validation and access to shared values. */
export const verbs =
  test("admits only listed choices and refuses reader updates", (t) => {
    const owner = t.owner("Ada");
    const reader = t.reader("Cam");
    const app = Demo({
      numericChoice: 3,
      category: "Meat",
      selected: "opt_3",
      activeTab: "tab3",
    });
    return [
      owner.sees(app.numericChoice, 3),
      owner.sees(app.category, "Meat"),
      owner.sees(app.label, "Option 3"),
      owner.sees(app.activeTab, "tab3"),
      owner.sends(app.filter, { value: " OpTion / 2 " }),
      owner.lacks(control("option", "Option 1")),
      owner.lacks(control("option", "Option 3")),
      owner.sends(app.select, { value: "opt_2" }),
      owner.sends(app.pickNumber, { value: "2" }),
      owner.sends(app.pickCategory, { value: "Bakery" }),
      owner.sends(app.showTab, { value: "tab2" }),
      owner.sends(app.select, { value: "other" }).refused("handler"),
      owner.sends(app.pickNumber, { value: "0" }).refused("handler"),
      owner.sends(app.pickCategory, { value: "Tools" }).refused("handler"),
      owner.sends(app.showTab, { value: "tab4" }).refused("handler"),
      reader.sends(app.select, { value: "opt_1" }).refused("policy"),
      reader.sends(app.pickNumber, { value: "1" }).refused("policy"),
      reader.sends(app.pickCategory, { value: "Other" }).refused("policy"),
      reader.sends(app.showTab, { value: "tab1" }).refused("policy"),
      owner.sees(app.label, "Option 2"),
      owner.sees(app.numericChoice, 2),
      owner.sees(app.category, "Bakery"),
      owner.sees(app.activeTab, "tab2"),
    ];
  });
