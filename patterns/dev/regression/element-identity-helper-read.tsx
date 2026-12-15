// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Checks row identity before a helper reads the admitted panels. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Panel {
  name: string;
}

interface Admission {
  panel: Panel;
  viaFallback: boolean;
}

type State = { candidates: Panel[]; admitted: Default<Admission[], []> };

function holdsName(list: readonly Admission[], name: string): boolean {
  return list.some((row) => row.panel.name === name);
}

const admit = handler<{ panel: Panel }, State>(({ panel }, s) => {
  const list = s.admitted.filter((row) => !row.viaFallback);
  if (list.some((row) => row.panel === panel)) return;
  if (holdsName(list, panel.name)) return;
  s.admitted.push({ panel, viaFallback: false });
});

const admitViaFallback = handler<{ panel: Panel }, State>(({ panel }, s) => {
  const list = s.admitted.filter((row) => row.viaFallback);
  if (list.some((row) => row.panel === panel)) return;
  if (holdsName(list ?? [], panel.name)) return;
  s.admitted.push({ panel, viaFallback: true });
});

export default pattern((s: PatternState<State>) => {
  const direct = admit(s);
  const via = admitViaFallback(s);
  return {
    panels: s.admitted.filter((r) => !r.viaFallback).length,
    fallback: s.admitted.filter((r) => r.viaFallback).length,
    [UI]: (
      <section>
        {s.candidates.map((panel) => (
          <div>
            <button
              type="button"
              onClick={() => direct({ panel })}
            >
              {`Admit ${s.candidates.indexOf(panel)}`}
            </button>
            <button type="button" onClick={() => via({ panel })}>
              {`Fallback ${s.candidates.indexOf(panel)}`}
            </button>
          </div>
        ))}
      </section>
    ),
  };
});
