/** Logs sets for two exercises and checks that each keeps its own record. */

import { button, field, test } from "@commonfabric/pattern-language/test";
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
    // The weight for the next set is that of the deadlift now.
    ada.presses(button("Log set")),
    ada.sees(gym.sets, [{ kg: 50, reps: 5 }]),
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
      ada.presses(button("Less weight")),
      ada.presses(button("Log set")),
      ada.lacks(button("Remove 42.5 kg × 5")),
      ada.presses(button("Remove something")),
      ada.presses(button("Remove 42.5 kg × 5")),
      // The buttons are gone, so a second quick press removes nothing.
      ada.lacks(button("Remove 40 kg × 5")),
      ada.sees(gym.sets, [{ kg: 40, reps: 5 }]),
      ada.sees(gym.best, 40),
      ada.sends(gym.add, { name: "" }).refused("handler"),
    ];
  });

export const quickPresses = test("two quick presses count twice", (t) => {
  const ada = t.owner("Ada");
  const gym = WorkoutLog({});
  return [
    // Both presses were made while the page still showed 40.
    ada.sends(gym.changeKg, ({ read }) => ({
      exercise: read(gym.exercises)[0],
      shown: 40,
      by: 2.5,
    })),
    ada.sends(gym.changeKg, ({ read }) => ({
      exercise: read(gym.exercises)[0],
      shown: 40,
      by: 2.5,
    })),
    ada.presses(button("Log set")),
    ada.sees(gym.sets, [{ kg: 45, reps: 5 }]),
    ada.sends(gym.changeKg, ({ read }) => ({
      exercise: read(gym.exercises)[0],
      shown: 45,
      by: -100,
    })),
    ada.presses(button("Log set")),
    ada.sees(gym.sets, [{ kg: 45, reps: 5 }, { kg: 0, reps: 5 }]),
  ];
});

export const together = test("forgets a weight with its exercise", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const gym = WorkoutLog({});
  return [
    ben.presses(button("Show Deadlift")),
    ben.presses(button("More weight")),
    ben.presses(button("More reps")),
    ada.presses(button("Show Deadlift")),
    ada.presses(button("Remove something")),
    ada.presses(button("Remove this exercise")),
    // Ben's page now shows the first exercise, with its own numbers.
    ben.presses(button("Log set")),
    ben.sees(gym.sets, [{ kg: 40, reps: 5 }]),
    ben.presses(button("More weight")),
    ben.presses(button("Log set")),
    ben.sees(gym.sets, [{ kg: 40, reps: 5 }, { kg: 42.5, reps: 5 }]),
  ];
});

export const exercises = test("renames and removes an exercise", (t) => {
  const ada = t.owner("Ada");
  const gym = WorkoutLog({});
  return [
    ada.presses(button("Log set")),
    ada.presses(button("Remove something")),
    ada.presses(button("Remove this exercise")).refused("handler"),
    ada.fills(field("Name of this exercise"), "Front squat"),
    ada.presses(button("Show Front squat")),
    ada.sees(gym.sets, [{ kg: 40, reps: 5 }]),
    ada.presses(button("Remove something")),
    ada.presses(button("Remove 40 kg × 5")),
    ada.presses(button("Remove something")),
    ada.presses(button("Remove this exercise")),
    ada.lacks(button("Remove this exercise")),
    ada.lacks(button("Show Front squat")),
    ada.sees(gym.best, 30),
  ];
});
