/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What the household can change about its cat. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import type { Fur } from "./fur.ts";
import { FIELD, FORM, LABEL } from "./styles.ts";

interface AboutInput {
  cat: string;
  fur: Fur;
  meals: number;

  /** The name of the time zone in which the cat lives. */
  zone: string;
  change: Verb<{ name?: string; fur?: string; meals?: string }>;
  move: Verb<{ zone: string }>;
}

export const About = pattern((s: PatternState<AboutInput>) => ({
  [UI]: (
    <details>
      <summary>About the cat and where it lives</summary>
      <div style={`${FORM};padding-top:0.75rem`}>
        <label style={LABEL}>
          Name
          <input
            aria-label="Name of the cat"
            style={FIELD}
            value={s.cat}
            onChange={(e) => s.change({ name: e.value })}
          />
        </label>
        <label style={LABEL}>
          Fur
          <select
            aria-label="Fur"
            style={FIELD}
            value={s.fur}
            onChange={(e) => s.change({ fur: e.value })}
          >
            <option value="ginger">Ginger</option>
            <option value="gray">Gray</option>
            <option value="black">Black</option>
            <option value="white">White</option>
          </select>
        </label>
        <label style={LABEL}>
          Meals a day
          <select
            aria-label="Meals a day"
            style={FIELD}
            value={String(s.meals)}
            onChange={(e) => s.change({ meals: e.value })}
          >
            <option value="1">1</option>
            <option value="2">2</option>
            <option value="3">3</option>
          </select>
        </label>
        <label style={LABEL}>
          Lives in
          <select
            aria-label="Where the cat lives"
            style={FIELD}
            value={s.zone}
            onChange={(e) => s.move({ zone: e.value })}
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
            <option value="Asia/Kolkata">Delhi</option>
            <option value="Asia/Singapore">Singapore</option>
            <option value="Asia/Tokyo">Tokyo</option>
            <option value="Australia/Sydney">Sydney</option>
            <option value="Pacific/Auckland">Auckland</option>
          </select>
        </label>
      </div>
    </details>
  ),
}));
