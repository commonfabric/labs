/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One day of a trip, with its plans in the order of the clock.
 *
 * This is a whole pattern like any other: it stores its plans, and its handlers
 * change them. It knows nothing of the binder that made it, and it can be
 * installed without one.
 */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Plan {
  /** Such as "09:30", or "" for a plan at any time. */
  time: string;
  text: string;
  done: Default<boolean, false>;
}

interface DayState {
  place: string;
  plans: Default<Plan[], []>;
}

/** Takes the time off the front of a line such as "9:30 Tram 28". */
function readPlan(line: string): { time: string; text: string } {
  const text = line.trim();
  const found = text.match(/^(\d\d?):(\d\d)\s+(.+)$/);
  if (found === null) return { time: "", text };
  return { time: `${found[1].padStart(2, "0")}:${found[2]}`, text: found[3] };
}

const add = handler<{ line: string }, DayState>(({ line }, s) => {
  const { time, text } = readPlan(line);
  if (text === "") throw new Error("Write down what you plan to do.");
  s.plans.push({ time, text });
});

const check = handler<{ plan: Plan }, DayState>(({ plan }, s) => {
  if (s.plans.includes(plan)) plan.done = !plan.done;
});

const drop = handler<{ plan: Plan }, DayState>(({ plan }, s) => {
  s.plans.remove(plan);
});

function planStyle(done: boolean): string {
  return done
    ? "flex:1;min-width:0;text-decoration:line-through;color:var(--cf-theme-color-text-muted)"
    : "flex:1;min-width:0";
}

export const DayPage = pattern((s: PatternState<DayState>) => {
  const role = myRole();
  const canEdit = role === "owner" || role === "writer";
  const addPlan = add(s);
  const checkPlan = check(s);
  const dropPlan = drop(s);
  const inOrder = s.plans.toSorted((a, b) =>
    a.time < b.time ? -1 : a.time > b.time ? 1 : 0
  );
  return {
    // The binder reads these two for its tabs.
    place: s.place,
    left: s.plans.filter((plan) => !plan.done).length,
    plans: s.plans,
    add: addPlan,
    check: checkPlan,
    [TITLE]: s.place,
    [UI]: (
      <article style="display:grid;gap:1rem">
        <h2 style="margin:0;font-size:1.5rem">{s.place}</h2>
        {s.plans.length === 0 && (
          <p style="margin:0;color:var(--cf-theme-color-text-muted)">
            Nothing planned. That can be the best day of a trip.
          </p>
        )}
        <div style="display:grid">
          {inOrder.map((plan) => (
            <div style="display:flex;align-items:center;gap:0.75rem;min-height:2.75rem;border-bottom:1px solid var(--cf-theme-color-border)">
              <cf-checkbox
                aria-label={`Done: ${plan.text}`}
                checked={plan.done}
                disabled={!canEdit}
                oncf-change={() => checkPlan({ plan })}
              />
              {plan.time !== "" && (
                <span style="color:var(--cf-theme-color-text-muted)">
                  {plan.time}
                </span>
              )}
              <span style={planStyle(plan.done)}>{plan.text}</span>
              {canEdit && (
                <cf-button
                  variant="ghost"
                  size="sm"
                  aria-label={`Remove ${plan.text}`}
                  onClick={() => dropPlan({ plan })}
                >
                  ✕
                </cf-button>
              )}
            </div>
          ))}
        </div>
        {canEdit && (
          <cf-message-input
            aria-label="New plan"
            placeholder="14:30 Lunch by the river"
            buttonText="Add"
            oncf-send={(e) => addPlan({ line: e.message })}
          />
        )}
      </article>
    ),
  };
});
