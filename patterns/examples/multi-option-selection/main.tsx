/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Three synchronized pickers alongside number, category and tab controls. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** Selections exposed by the demo. */
type Choices = {
  /** Choice shared by the menu, autocomplete and radio group. */
  selected: Default<string, "opt_1">;

  /** Numeric value of the selected item. */
  numericChoice: Default<number, 1>;

  /** Independent category filter. */
  category: Default<string, "Other">;

  /** Tab controlling the visible panel. */
  activeTab: Default<string, "tab1">;

  /** Incomplete search local to the active tab of the browser. */
  search: PerSession<Default<string, "">>;
};

/** Value of a menu, tab, or option. */
type Choice = {
  /** Menus return strings even for numeric options. */
  value: string;
};

const select = handler<Choice, Choices>((e, s) => {
  if (
    e.value !== "opt_1" && e.value !== "opt_2" && e.value !== "opt_3" &&
    e.value !== ""
  ) throw new Error("Unknown option.");
  s.selected = e.value;
  s.search = "";
});

const pickNumber = handler<Choice, Choices>((e, s) => {
  if (e.value !== "1" && e.value !== "2" && e.value !== "3") {
    throw new Error("Unknown number.");
  }
  s.numericChoice = Number(e.value);
});

const pickCategory = handler<Choice, Choices>((e, s) => {
  if (
    e.value !== "Produce" && e.value !== "Dairy" && e.value !== "Meat" &&
    e.value !== "Bakery" && e.value !== "Other"
  ) throw new Error("Unknown category.");
  s.category = e.value;
});

const showTab = handler<Choice, Choices>((e, s) => {
  if (e.value !== "tab1" && e.value !== "tab2" && e.value !== "tab3") {
    throw new Error("Unknown tab.");
  }
  s.activeTab = e.value;
});

/** The browser sends its input event type and the editor's current text. */
const search = handler<{ type?: string; value?: string }, Choices>((e, s) => {
  s.search = e.value ?? "";
});

/** Matches each word to a prefix of the option's label or value. */
function match(query: string, digit: string): boolean {
  return query.toLowerCase().replace(/[\s\-_,./]+/g, " ").split(" ").every((
    word,
  ) => "option".startsWith(word) || digit.startsWith(word));
}

/** Shows one selection across three different kinds of picker. */
export const MultiOptionSelection = pattern((s: PatternState<Choices>) => {
  const choose = select(s);
  const find = search(s);
  const number = pickNumber(s);
  const category = pickCategory(s);
  const tab = showTab(s);
  const label = s.selected === "opt_1"
    ? "Option 1"
    : s.selected === "opt_2"
    ? "Option 2"
    : s.selected === "opt_3"
    ? "Option 3"
    : "";
  const first = match(s.search, "1");
  const second = match(s.search, "2");
  const third = match(s.search, "3");
  const panel = s.activeTab === "tab1"
    ? "Content for the first tab panel."
    : s.activeTab === "tab2"
    ? "Content for the second tab panel."
    : s.activeTab === "tab3"
    ? "Content for the third tab panel."
    : "";
  return {
    name: "cf-select demo",
    selected: s.selected,
    numericChoice: s.numericChoice,
    category: s.category,
    activeTab: s.activeTab,
    label,
    panel,
    search: s.search,
    select: choose,
    pickNumber: number,
    pickCategory: category,
    showTab: tab,
    filter: find,
    [UI]: (
      <section style="display:grid;gap:1rem;padding:1rem">
        <h3>Single selection demo</h3>
        <label>
          String Values
          <select
            aria-label="String Values"
            value={s.selected}
            onChange={choose}
          >
            <option value="">Choose an option</option>
            <option value="opt_1">Option 1</option>
            <option value="opt_2">Option 2</option>
            <option value="opt_3">Option 3</option>
          </select>
        </label>
        <p>Selected: {s.selected}</p>
        <section>
          <label>
            Autocomplete
            <textarea
              rows={1}
              aria-label="Find an option"
              placeholder={label || "Type to search"}
              value={s.search}
              onInput={find}
            />
          </label>
          <div role="listbox" aria-label="Suggestions">
            {first && (
              <button
                type="button"
                role="option"
                onClick={() => choose({ value: "opt_1" })}
              >
                Option 1
              </button>
            )}
            {second && (
              <button
                type="button"
                role="option"
                onClick={() => choose({ value: "opt_2" })}
              >
                Option 2
              </button>
            )}
            {third && (
              <button
                type="button"
                role="option"
                onClick={() => choose({ value: "opt_3" })}
              >
                Option 3
              </button>
            )}
            {!first && !second && !third && <p>No matching options</p>}
          </div>
          {s.selected !== "" && (
            <button
              type="button"
              onClick={() => choose({ value: "" })}
            >
              Clear selection
            </button>
          )}
        </section>
        <div
          role="radiogroup"
          aria-label="Options"
          style="display:flex;gap:1rem"
        >
          <button
            type="button"
            role="radio"
            aria-label={s.selected === "opt_1"
              ? "Option 1, selected"
              : "Option 1"}
            onClick={() => choose({ value: "opt_1" })}
          >
            {s.selected === "opt_1" ? "◉" : "○"} Option 1
          </button>
          <button
            type="button"
            role="radio"
            aria-label={s.selected === "opt_2"
              ? "Option 2, selected"
              : "Option 2"}
            onClick={() => choose({ value: "opt_2" })}
          >
            {s.selected === "opt_2" ? "◉" : "○"} Option 2
          </button>
          <button
            type="button"
            role="radio"
            aria-label={s.selected === "opt_3"
              ? "Option 3, selected"
              : "Option 3"}
            onClick={() => choose({ value: "opt_3" })}
          >
            {s.selected === "opt_3" ? "◉" : "○"} Option 3
          </button>
        </div>
        <label>
          Numeric Values
          <select
            aria-label="Numeric Values"
            value={String(s.numericChoice)}
            onChange={number}
          >
            <option value="1">First Item</option>
            <option value="2">Second Item</option>
            <option value="3">Third Item</option>
          </select>
        </label>
        <p>Selected number: {s.numericChoice}</p>
        <label>
          Common Categories
          <select aria-label="Category" value={s.category} onChange={category}>
            <option value="Produce">Produce</option>
            <option value="Dairy">Dairy</option>
            <option value="Meat">Meat</option>
            <option value="Bakery">Bakery</option>
            <option value="Other">Other</option>
          </select>
        </label>
        <p>Selected category: {s.category}</p>
        <div role="tablist" aria-label="Tabs">
          <button
            type="button"
            role="tab"
            style={{
              borderBottom: s.activeTab === "tab1"
                ? "3px solid #2563eb"
                : "3px solid transparent",
            }}
            aria-label={s.activeTab === "tab1"
              ? "First Tab, selected"
              : "First Tab"}
            onClick={() => tab({ value: "tab1" })}
          >
            First Tab
          </button>
          <button
            type="button"
            role="tab"
            style={{
              borderBottom: s.activeTab === "tab2"
                ? "3px solid #2563eb"
                : "3px solid transparent",
            }}
            aria-label={s.activeTab === "tab2"
              ? "Second Tab, selected"
              : "Second Tab"}
            onClick={() => tab({ value: "tab2" })}
          >
            Second Tab
          </button>
          <button
            type="button"
            role="tab"
            style={{
              borderBottom: s.activeTab === "tab3"
                ? "3px solid #2563eb"
                : "3px solid transparent",
            }}
            aria-label={s.activeTab === "tab3"
              ? "Third Tab, selected"
              : "Third Tab"}
            onClick={() => tab({ value: "tab3" })}
          >
            Third Tab
          </button>
        </div>
        <p role="tabpanel">{panel}</p>
        <p>Active tab: {s.activeTab}</p>
      </section>
    ),
  };
});

export default MultiOptionSelection;
