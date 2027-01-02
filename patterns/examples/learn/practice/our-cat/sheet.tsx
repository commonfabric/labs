/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A sheet of paper for the neighbor who looks after the cat. */

import {
  myRole,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import type { Person } from "../../people.ts";
import { mealsText } from "./clock.ts";
import type { Line, Part } from "./rows.ts";
import {
  GROW,
  LIST,
  MORE,
  OPEN,
  PAPER,
  PART,
  PARTS,
  REMOVE,
  ROW,
  TAPE,
} from "./styles.ts";

interface SheetInput {
  cat: string;
  meals: number;
  lines: Line[];
  people: Person[];

  /** The line that shows the button to remove it. */
  opened?: Line;
  open: Verb<{ line: Line }>;
  add: Verb<{ part: Part; text: string }>;
  remove: Verb<{ line: Line }>;
  removeAny: Verb<{ line: Line }>;
}

/** What a line of the sheet can say, until somebody writes the first one. */
function exampleOf(part: string): string {
  if (part === "Food") return "Half a can in the morning, half in the evening";
  return part === "Where things are"
    ? "Cans in the left cupboard, litter under the sink"
    : "The vet, Dr. Amsel, 555 0142";
}

export const Sheet = pattern((s: PatternState<SheetInput>, { viewer }) => {
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  const joined = canWrite && s.people.some((p) => p.principal === viewer);
  const food = s.lines.filter((line) => line.part === "food");
  const places = s.lines.filter((line) => line.part === "places");
  const calls = s.lines.filter((line) => line.part === "calls");
  return {
    [UI]: (
      <cf-theme theme={{ colorScheme: "light" }}>
        <section aria-label="For the neighbor" style={PAPER}>
          <div style={TAPE} />
          <h2 style="margin:0;font-size:1.5rem">
            Looking after {s.cat}
          </h2>
          <p style="margin:0">{mealsText(s.meals)}</p>
          <div style={PARTS}>
            {["Food", "Where things are", "Whom to call"].map((part) => (
              <div style={PART}>
                <h3 style="margin:0;font-size:1rem">{part}</h3>
                {(part === "Food"
                      ? food
                      : part === "Where things are"
                      ? places
                      : calls).length === 0 && (
                  <p style="margin:0;font-style:italic">
                    For example: {exampleOf(part)}
                  </p>
                )}
                <ul style={LIST}>
                  {(part === "Food"
                    ? food
                    : part === "Where things are"
                    ? places
                    : calls).map((line) => (
                      <li style={ROW}>
                        <span style={GROW}>{line.text}</span>
                        {canWrite && (isOwner || line.by === viewer) && (
                          <div style={MORE}>
                            <button
                              type="button"
                              style={OPEN}
                              aria-label={`More: ${line.text}`}
                              aria-expanded={s.opened === line}
                              onClick={() =>
                                s.open({ line })}
                            >
                              More
                            </button>
                            {s.opened === line && (
                              <button
                                type="button"
                                style={REMOVE}
                                aria-label={`Remove: ${line.text}`}
                                onClick={isOwner
                                  ? () => s.removeAny({ line })
                                  : () => s.remove({ line })}
                              >
                                Remove
                              </button>
                            )}
                          </div>
                        )}
                      </li>
                    ))}
                </ul>
                {joined && (
                  <cf-message-input
                    aria-label={`Add to: ${part}`}
                    placeholder="Another line"
                    buttonText="Add"
                    oncf-send={(e) =>
                      s.add({
                        part: part === "Food"
                          ? "food"
                          : part === "Where things are"
                          ? "places"
                          : "calls",
                        text: e.message,
                      })}
                  />
                )}
              </div>
            ))}
          </div>
        </section>
      </cf-theme>
    ),
  };
});
