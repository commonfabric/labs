/** The tasks of a day, and the handlers that change them. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";

export type Part = "Morning" | "Afternoon" | "Evening";

export interface Task {
  name: string;

  /** The heading that it stands under. */
  part: Part;

  done: boolean;
}

export interface Heading {
  part: Part;
}

export interface State {
  /** The headings of the page. No handler changes them. */
  headings: Default<Heading[], [
    { part: "Morning" },
    { part: "Afternoon" },
    { part: "Evening" },
  ]>;

  tasks: Default<Task[], [
    { name: "Water the tomatoes"; part: "Morning"; done: true },
    { name: "Call the dentist"; part: "Morning"; done: false },
    { name: "Pick up the bread order"; part: "Morning"; done: false },
    { name: "Return the library books"; part: "Afternoon"; done: false },
    { name: "Mend the back wheel"; part: "Afternoon"; done: false },
    { name: "Cook the lentil soup"; part: "Evening"; done: false },
  ]>;

  /** The task whose Change button was pressed in this tab. */
  open: PerSession<Task | undefined>;
}

export const add = handler<{ name: string; part: Part }, State>((e, s) => {
  const name = e.name.trim();
  if (name === "") throw new Error("Write what to do.");
  if (name.length > 200) throw new Error("Use at most 200 characters.");
  s.tasks.push({ name, part: e.part, done: false });
});

export const tick = handler<{ task: Task; done: boolean }, State>((e) => {
  e.task.done = e.done;
});

/** The event says where the task goes, so two quick presses move it once. */
export const move = handler<{ task: Task; part: Part }, State>((e, s) => {
  e.task.part = e.part;
  s.open = undefined;
});

export const remove = handler<{ task: Task }, State>(({ task }, s) => {
  s.tasks.remove(task);
  s.open = undefined;
});

/** Without a task, nothing is open any more. */
export const change = handler<{ task?: Task }, State>(({ task }, s) => {
  s.open = task;
});

/** What is not done yet stays for the next day. */
export const clearDone = handler<void, State>((_, s) => {
  for (const task of s.tasks.filter((task) => task.done)) s.tasks.remove(task);
});
