/** Logs sets for two exercises and checks that each keeps its own record. */

import { button, test } from "@commonfabric/pattern-language/test";
import WorkoutLog from "./main.tsx";

export const logs = test("a heavier set becomes the record", (t) => {
  const ada = t.owner("Ada");
  const gym = WorkoutLog({});
  return [
    ada.sees(gym.best, 40),
    ada.presses(button("More weight")),
    ada.presses(button("Log set")),
    ada.sees(gym.sets, [{ kg: 42.5, reps: 5 }]),
    ada.sees(gym.best, 42.5),
    ada.presses(button("Less weight")),
    ada.presses(button("Fewer reps")),
    ada.presses(button("Log set")),
    ada.sees(gym.sets, [{ kg: 42.5, reps: 5 }, { kg: 40, reps: 4 }]),
    ada.sees(gym.best, 42.5),
  ];
});

export const links = test("a set belongs to one exercise", (t) => {
  const ada = t.owner("Ada");
  const gym = WorkoutLog({});
  return [
    ada.presses(button("More weight")),
    ada.presses(button("Log set")),
    ada.presses(button("Show Deadlift")),
    ada.sees(gym.sets, []),
    ada.sees(gym.best, 50),
    ada.presses(button("Show Squat")),
    ada.sees(gym.best, 42.5),
  ];
});

export const removes =
  test("removing the heaviest set lowers the record", (t) => {
    const ada = t.owner("Ada");
    const gym = WorkoutLog({});
    return [
      ada.presses(button("More weight")),
      ada.presses(button("Log set")),
      ada.presses(button("Remove")),
      ada.sees(gym.best, 40),
      ada.sends(gym.add, { name: "" }).refused("handler"),
    ];
  });
