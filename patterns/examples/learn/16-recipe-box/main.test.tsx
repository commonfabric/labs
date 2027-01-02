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

export const reads = test("reads the ways to write an amount", (t) => {
  const ada = t.owner("Ada");
  const box = RecipeBox({
    recipes: [{
      text:
        "# Test\nServes 2\n\n## Ingredients\n- 1 1/2 cups flour\n- 2-3 eggs\n" +
        "- 1/4 tsp salt\n- 1½ kg potatoes\n- 200g sugar\n- 1,5 l water\n" +
        "- a pinch of saffron\n- 1,000 g ice\n- 1/0 nothing\n- 1 to 2 figs\n### On top\n- 11/2 tsp oil" +
        "\n\n## Method\n1. Mix.",
    }],
  });
  return [
    ada.presses(button("Test")),
    ada.presses(button("One person fewer")),
    ada.sees(
      box.ingredients,
      "- **¾** cups flour\n- **1–1½** eggs\n- **⅛ tsp** salt\n" +
        "- **0.75 kg** potatoes\n- **100 g** sugar\n- **0.75 l** water\n" +
        "- a pinch of saffron\n- 1,000 g ice\n- 1/0 nothing\n- 1 to 2 figs\n### On top\n- **2¾ tsp** oil",
    ),
  ];
});

export const counts = test("counts each press for one more person", (t) => {
  const ada = t.owner("Ada");
  const box = RecipeBox({});
  return [
    ada.presses(button("Sunday pancakes")),
    // The page can send several changes before it shows the first one.
    ada.sends(box.addPeople, { by: 1 }),
    ada.sends(box.addPeople, { by: 1 }),
    ada.sends(box.addPeople, { by: 1 }),
    ada.sees(box.people, 7),
    ada.sends(box.addPeople, { by: -7 }),
    ada.sees(box.people, 7),
  ];
});

export const keepsOnce = test("two quick presses keep one recipe", (t) => {
  const ada = t.owner("Ada");
  const box = RecipeBox({ recipes: [] });
  return [
    ada.sends(box.save, {
      text:
        "# Oats\nServes 1\n\n## Ingredients\n- 50 g oats\n\n## Method\n1. Soak.",
    }),
    ada.sends(box.save, {
      text:
        "# Oats\nServes 1\n\n## Ingredients\n- 50 g oats\n\n## Method\n1. Soak.",
    }),
    ada.sees(box.titles, ["Oats"]),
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
    // A change replaces the open recipe and adds no second one.
    ada.presses(button("Change the recipe")),
    ada.fills(
      field("Recipe"),
      "# Rice pudding\nServes 2\n\n## Ingredients\n- 100 g rice\n\n## Method\n1. Simmer.",
    ),
    ada.presses(button("Keep this recipe")),
    ada.sees(box.titles, ["Rice pudding"]),
    ada.presses(button("Change the recipe")),
    ada.presses(button("Throw it away")),
    ada.sees(box.titles, []),
    ada.presses(button("Undo")),
    ada.sees(box.titles, ["Rice pudding"]),
    ada.lacks(button("Undo")),
  ];
});
