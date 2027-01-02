/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What a family sets up once: the times of the lessons and the place. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { type Change, isUnused, type Period } from "./plan.ts";
import {
  COLUMNS,
  FIELD,
  HEADING,
  LABEL,
  MUTED,
  PART,
  TIMES,
} from "./styles.ts";

interface SettingsInput {
  title: string;
  zone: string;

  /** The time there, in words. */
  now: string;
  today: number;
  changes: Change[];
  removing: boolean;
  periods: Period[];
  rename: Verb<{ value: string }>;
  move: Verb<{ zone: string }>;
  setTime: Verb<{ period: Period; from?: string; to?: string }>;
  addPeriod: Verb<void>;
  ask: Verb<{ removing: boolean }>;
  removePeriod: Verb<{ period: Period }>;
  tidySubjects: Verb<void>;
}

export const Settings = pattern((p: PatternState<SettingsInput>) => ({
  [UI]: (
    <details style="border-top:1px solid var(--cf-theme-color-border)">
      <summary style="padding:0.75rem 0;cursor:pointer">
        Times, name and place
      </summary>
      <div style={COLUMNS}>
        <section aria-label="Times" style={`flex:1 1 17rem;${PART}`}>
          <h2 style={HEADING}>Times of the lessons</h2>
          {p.periods.map((line) => (
            <div style={TIMES}>
              <input
                type="time"
                aria-label={`Lesson ${p.periods.indexOf(line) + 1} begins`}
                style={FIELD}
                value={line.from}
                onChange={(e) => p.setTime({ period: line, from: e.value })}
              />
              to
              <input
                type="time"
                aria-label={`Lesson ${p.periods.indexOf(line) + 1} ends`}
                style={FIELD}
                value={line.to}
                onChange={(e) => p.setTime({ period: line, to: e.value })}
              />
              {p.removing && isUnused(line, p.changes, p.today) && (
                <cf-button
                  variant="ghost"
                  aria-label={`Remove lesson ${p.periods.indexOf(line) + 1}`}
                  onClick={() => p.removePeriod({ period: line })}
                >
                  Remove
                </cf-button>
              )}
            </div>
          ))}
          <div>
            <cf-button variant="outline" onClick={p.addPeriod}>
              One more lesson a day
            </cf-button>
            {p.periods.some((line) => isUnused(line, p.changes, p.today)) && (
              <cf-button
                variant="ghost"
                onClick={() => p.ask({ removing: !p.removing })}
              >
                {p.removing ? "Keep all lines" : "Remove an empty line"}
              </cf-button>
            )}
            <cf-button variant="ghost" onClick={p.tidySubjects}>
              Remove subjects that nothing uses
            </cf-button>
          </div>
        </section>
        <section aria-label="Place" style={`flex:1 1 17rem;${PART}`}>
          <h2 style={HEADING}>Name and place</h2>
          <label style={LABEL}>
            Name of this page
            <input
              aria-label="Name of this page"
              placeholder="School week"
              style={FIELD}
              value={p.title}
              onChange={(e) => p.rename({ value: e.value })}
            />
          </label>
          <label style={LABEL}>
            The school is in the time zone of
            <select
              aria-label="Time zone"
              style={FIELD}
              value={p.zone}
              onChange={(e) => p.move({ zone: e.value })}
            >
              <option value="Pacific/Honolulu">Honolulu</option>
              <option value="America/Los_Angeles">Los Angeles</option>
              <option value="America/Denver">Denver</option>
              <option value="America/Chicago">Chicago</option>
              <option value="America/New_York">New York</option>
              <option value="America/Sao_Paulo">São Paulo</option>
              <option value="Europe/London">London</option>
              <option value="Africa/Lagos">Lagos</option>
              <option value="Europe/Berlin">Berlin</option>
              <option value="Africa/Nairobi">Nairobi</option>
              <option value="Asia/Dubai">Dubai</option>
              <option value="Asia/Kolkata">Delhi and Kolkata</option>
              <option value="Asia/Singapore">Singapore</option>
              <option value="Asia/Tokyo">Tokyo</option>
              <option value="Australia/Sydney">Sydney</option>
              <option value="Pacific/Auckland">Auckland</option>
            </select>
          </label>
          <span style={MUTED}>{p.now}.</span>
        </section>
      </div>
    </details>
  ),
}));
