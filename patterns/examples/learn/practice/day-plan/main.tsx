/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The plan for one day, with the tasks of the morning, the afternoon and the
 * evening on one page. A task can move to another part of the day.
 *
 * Practice for level 2. Uses what 06, 07 and 08 show. 07 shows the rows of one
 * group at a time, and this page shows all groups at once. `tasks.ts` has the
 * tasks and their handlers, and `styles.ts` the look.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  boxStyle,
  choicesStyle,
  dayStyle,
  groundColor,
  headingStyle,
  lightColor,
  lightX,
  lightY,
  mutedStyle,
  nameStyle,
  skyColor,
  taskStyle,
  tickStyle,
} from "./styles.ts";
import {
  add,
  change,
  clearDone,
  move,
  type Part,
  remove,
  type State,
  tick,
} from "./tasks.ts";

export default pattern((s: PatternState<State>) => {
  const parts: Part[] = ["Morning", "Afternoon", "Evening"];
  const morning = s.tasks.filter((task) => task.part === "Morning");
  const afternoon = s.tasks.filter((task) => task.part === "Afternoon");
  const evening = s.tasks.filter((task) => task.part === "Evening");
  const done = s.tasks.filter((task) => task.done).length;
  const addTask = add(s);
  const tickTask = tick(s);
  const moveTask = move(s);
  const removeTask = remove(s);
  const changeTask = change(s);
  return {
    tasks: s.tasks,
    done,
    add: addTask,
    tick: tickTask,
    move: moveTask,
    remove: removeTask,
    [TITLE]: "Plan for the day",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a8481b", dark: "#f5ab7c" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.25rem;box-sizing:border-box;width:100%;max-width:66rem;margin:0 auto;padding:1.5rem 1rem">
          <header style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem;min-height:3.5rem">
            <div>
              <h1 style="margin:0;font-size:1.75rem">Plan for the day</h1>
              <p role="status" style={`margin:0.25rem 0 0;${mutedStyle}`}>
                {done} of {s.tasks.length} done
              </p>
            </div>
            {done > 0 && (
              <cf-button variant="outline" onClick={clearDone(s)}>
                Clear what is done
              </cf-button>
            )}
          </header>
          <div style={dayStyle}>
            {s.headings.map(({ part }) => {
              // The tasks are a list inside the list of headings. An inner list
              // cannot use `part`, not even in `filter((t) => t.part === part)`.
              // So the three lists are made above, and this chooses one. A
              // fourth heading needs a name in `Part`, a row in `headings`, a
              // list above and a choice here.
              //
              // The headings are stored, so the compiler takes what is under
              // them once. It would repeat it for each entry of a list that is
              // written in the source, such as `parts`. That is fine for a
              // button or two.
              const tasks = part === "Morning"
                ? morning
                : part === "Afternoon"
                ? afternoon
                : evening;
              return (
                <section aria-label={part}>
                  <svg
                    viewBox="0 0 300 84"
                    width="100%"
                    aria-hidden="true"
                  >
                    <rect width="300" height="84" fill={skyColor(part)} />
                    <circle
                      cx={lightX(part)}
                      cy={lightY(part)}
                      r="16"
                      fill={lightColor(part)}
                    />
                    <path
                      d="M0 66 Q75 54 150 66 T300 66 V84 H0 Z"
                      fill={groundColor(part)}
                    />
                  </svg>
                  <div style={headingStyle}>
                    <h2 style="margin:0;font-size:1.25rem">{part}</h2>
                    <span style={mutedStyle}>
                      {tasks.length === 0 ? "Free" : `${tasks.length} planned`}
                    </span>
                  </div>
                  {tasks.map((task) => (
                    <div style={taskStyle}>
                      <div style="display:flex;align-items:center;gap:0.25rem">
                        <button
                          type="button"
                          role="checkbox"
                          aria-checked={task.done}
                          aria-label={task.name}
                          style={tickStyle}
                          onClick={() => tickTask({ task, done: !task.done })}
                        >
                          <span aria-hidden="true" style={boxStyle(task.done)}>
                            {task.done && "✓"}
                          </span>
                        </button>
                        <span style={nameStyle(task.done)}>{task.name}</span>
                        <cf-button
                          variant="ghost"
                          color="neutral"
                          aria-label={`Change ${task.name}`}
                          onClick={() =>
                            changeTask({ task })}
                        >
                          Change
                        </cf-button>
                      </div>
                      {task === s.open && (
                        <div style={choicesStyle}>
                          {/* A fixed list inside a row can use the row. */}
                          {parts.map((other) =>
                            other !== task.part && (
                              <cf-button
                                variant="outline"
                                aria-label={`Move to ${other}: ${task.name}`}
                                onClick={() => moveTask({ task, part: other })}
                              >
                                Move to {other}
                              </cf-button>
                            )
                          )}
                          <cf-button
                            variant="ghost"
                            color="danger"
                            aria-label={`Remove ${task.name}`}
                            onClick={() => removeTask({ task })}
                          >
                            Remove
                          </cf-button>
                          <cf-button
                            variant="ghost"
                            color="neutral"
                            aria-label={`Close ${task.name}`}
                            onClick={() => changeTask({})}
                          >
                            Close
                          </cf-button>
                        </div>
                      )}
                    </div>
                  ))}
                  <div style="padding:0.75rem">
                    <cf-message-input
                      aria-label={`One more for: ${part}`}
                      placeholder="What else?"
                      buttonText="Add"
                      oncf-send={(e) => addTask({ name: e.message, part })}
                    />
                  </div>
                </section>
              );
            })}
          </div>
        </div>
      </cf-theme>
    ),
  };
});
