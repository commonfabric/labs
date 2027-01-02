/** Cooks for other numbers of people and writes a recipe. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import RecipeBox from "./main.tsx";

export const opens = test("shows the amounts as they are written", (t) => {
  const ada = t.owner("Ada");
  const box = RecipeBox({});
  return [
    ada.presses(button("Sunday pancakes")),
    ada.sees(
      box.ingredients,
      "- **250 g** flour\n- **2 tsp** baking powder\n- **2 tbsp** sugar\n" +
        "- **½ tsp** salt\n- **2** eggs\n- **350 ml** milk\n" +
        "- **50 g** butter, melted",
    ),
  ];
});

export const scales = test("changes the amounts with the people", (t) => {
  const ada = t.owner("Ada");
  const box = RecipeBox({
    recipes: [{
      text:
        "# Porridge\nServes 2\n\n## Ingredients\n- 100 g oats\n- 1/2 tsp cinnamon\n" +
        "- 3 dates, chopped\n- salt\n\n## Method\n1. Simmer the oats in water.",
    }],
  });
  return [
    ada.presses(button("Porridge")),
    ada.presses(button("One person fewer")),
    ada.sees(
      box.ingredients,
      "- **50 g** oats\n- **¼ tsp** cinnamon\n- **1½** dates, chopped\n- salt",
    ),

    // The number of people belongs to one look at a recipe.
    ada.presses(button("← All recipes")),
    ada.presses(button("Porridge")),
    ada.sees(
      box.ingredients,
      "- **100 g** oats\n- **½ tsp** cinnamon\n- **3** dates, chopped\n- salt",
    ),
  ];
});

export const writes = test("keeps a recipe once it is complete", (t) => {
  const ada = t.owner("Ada");
  const box = RecipeBox({ recipes: [] });
  return [
    ada.presses(button("Write a recipe")),
    ada.fills(field("Recipe"), "# Porridge"),
    ada.sends(box.save, { text: "# Porridge" }).refused("handler"),
    ada.fills(
      field("Recipe"),
      "# Porridge\nServes 2\n\n## Ingredients\n- 100 g oats\n- 1/2 tsp cinnamon\n" +
        "- 3 dates, chopped\n- salt\n\n## Method\n1. Simmer the oats in water.",
    ),
    ada.presses(button("Keep this recipe")),
    ada.sees(box.titles, ["Porridge"]),
    ada.presses(button("Change the recipe")),
    ada.presses(button("Throw it away")),
    ada.sees(box.titles, []),
  ];
});
