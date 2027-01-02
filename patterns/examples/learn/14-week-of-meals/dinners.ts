/** The dinners, and the handlers that plan them. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";

export type Evening =
  | "Monday"
  | "Tuesday"
  | "Wednesday"
  | "Thursday"
  | "Friday"
  | "Saturday"
  | "Sunday";

export interface Dinner {
  name: string;
  picture: string;

  /** The evening it is planned for, if any. */
  evening?: Evening;
}

export interface State {
  dinners: Default<Dinner[], [
    { name: "Lentil soup"; picture: "🍲"; evening: "Monday" },
    { name: "Fish tacos"; picture: "🌮"; evening: "Wednesday" },
    { name: "Homemade pizza"; picture: "🍕"; evening: "Friday" },
    { name: "Mushroom risotto"; picture: "🍚" },
    { name: "Green curry"; picture: "🍛" },
    { name: "Spaghetti with tomatoes"; picture: "🍝" },
    { name: "Omelette and salad"; picture: "🍳" },
    { name: "Roast chicken"; picture: "🍗" },
    { name: "Ramen with an egg"; picture: "🍜" },
  ]>;

  /** The dinner whose Move button was pressed in this tab. */
  moving?: PerSession<Dinner>;
}

/**
 * A drop and the buttons both end here, so they follow the same rules. Without
 * an evening, the dinner leaves the week.
 */
export const plan = handler<{ dinner: Dinner; evening?: Evening }, State>(
  ({ dinner, evening }, s) => {
    if (evening !== undefined) {
      // The dinner that was there goes where the new one came from.
      const other = s.dinners.find((row) => row.evening === evening);
      if (other !== undefined) other.evening = dinner.evening;
    }
    dinner.evening = evening;
    s.moving = undefined;
  },
);

/** The Move button sends its dinner, and Cancel sends none. */
export const choose = handler<{ dinner?: Dinner }, State>(({ dinner }, s) => {
  s.moving = dinner;
});

export const add = handler<{ message: string }, State>(({ message }, s) => {
  const name = message.trim();
  if (name === "") throw new Error("Write the name of a dinner first.");
  s.dinners.push({ name, picture: "🍽️" });
});

export const remove = handler<{ dinner: Dinner }, State>(({ dinner }, s) => {
  s.dinners.remove(dinner);
  s.moving = undefined;
});

export const clearWeek = handler<void, State>((_, s) => {
  for (const dinner of s.dinners) dinner.evening = undefined;
  s.moving = undefined;
});
