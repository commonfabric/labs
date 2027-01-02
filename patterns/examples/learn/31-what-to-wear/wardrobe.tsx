/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The part of the page that adds clothes to the wardrobe and gives them away. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";
import {
  type Feel,
  type Garment,
  type Kind,
  outline,
  rangeOf,
} from "./clothes.ts";

interface State {
  clothes: Garment[];
  newKind: PerSession<Default<Kind, "T-shirt">>;
  newFeel: PerSession<Default<Feel, "mild">>;
}

/**
 * Only marks the garment. If it left the list, the next one would move up, and a
 * second quick press would give that one away too.
 */
const giveAway = handler<{ garment: Garment; gone: boolean }, State>(
  ({ garment, gone }) => {
    garment.gone = gone;
  },
);

const chooseKind = handler<{ kind: Kind }, State>(({ kind }, s) => {
  s.newKind = kind;
});

const chooseFeel = handler<{ feel: Feel }, State>(({ feel }, s) => {
  s.newFeel = feel;
});

const hang = handler<{ name: string; kind: Kind; feel: Feel }, State>(
  ({ name, kind, feel }, s) => {
    if (name.trim() === "") throw new Error("Give the garment a name.");
    const range = rangeOf(feel);
    s.clothes.push({
      name: name.trim(),
      kind,
      color: "#8fa3b0",
      from: range.from,
      to: range.to,
    });
  },
);

function nameStyle(gone: boolean): string {
  return gone
    ? "flex:1;text-decoration:line-through;color:var(--cf-theme-color-text-muted)"
    : "flex:1";
}

export const Wardrobe = pattern((s: PatternState<State>) => {
  const feels: Feel[] = ["freezing", "cold", "mild", "warm", "hot"];
  const kinds: Kind[] = [
    "T-shirt",
    "shirt",
    "coat",
    "trousers",
    "shorts",
    "shoes",
    "boots",
    "sandals",
    "hat",
    "sun hat",
    "scarf",
    "umbrella",
  ];
  return {
    clothes: s.clothes,
    hang: hang(s),
    [UI]: (
      <cf-collapsible>
        <span slot="trigger">Change the wardrobe</span>
        <section style="display:grid;gap:1rem;padding:1rem 0">
          <div style="display:flex;flex-wrap:wrap;gap:0.25rem">
            {kinds.map((kind) => (
              <cf-button
                variant={s.newKind === kind ? "solid" : "ghost"}
                aria-label={kind}
                aria-pressed={s.newKind === kind}
                onClick={() => chooseKind(s)({ kind })}
              >
                <svg
                  viewBox="0 0 64 64"
                  width="28"
                  height="28"
                  aria-hidden="true"
                >
                  <path d={outline(kind)} fill="currentColor" />
                </svg>
              </cf-button>
            ))}
          </div>
          <div style="display:flex;flex-wrap:wrap;gap:0.25rem">
            {feels.map((feel) => (
              <cf-button
                variant={s.newFeel === feel ? "solid" : "ghost"}
                aria-label={`For ${feel} days`}
                aria-pressed={s.newFeel === feel}
                onClick={() => chooseFeel(s)({ feel })}
              >
                {feel}
              </cf-button>
            ))}
          </div>
          <cf-message-input
            aria-label="Name of the garment"
            placeholder={`A ${s.newKind} for ${s.newFeel} days`}
            buttonText="Hang it up"
            oncf-send={(e) =>
              hang(s)({
                name: e.message,
                kind: s.newKind,
                feel: s.newFeel,
              })}
          />
          <ul style="display:grid;grid-template-columns:repeat(auto-fill, minmax(15rem, 1fr));gap:0 2rem;margin:0;padding:0">
            {s.clothes.map((garment) => (
              <li style="display:flex;align-items:center;gap:0.5rem">
                <svg
                  viewBox="0 0 64 64"
                  width="28"
                  height="28"
                  aria-hidden="true"
                >
                  <path
                    d={outline(garment.kind)}
                    fill={garment.color}
                    stroke="currentColor"
                    strokeWidth="2"
                  />
                </svg>
                <span style={nameStyle(garment.gone === true)}>
                  {garment.name}
                </span>
                <cf-button
                  variant="ghost"
                  size="sm"
                  aria-label={garment.gone
                    ? `Take back ${garment.name}`
                    : `Give away ${garment.name}`}
                  onClick={() => giveAway(s)({ garment, gone: !garment.gone })}
                >
                  {garment.gone ? "Take back" : "Give away"}
                </cf-button>
              </li>
            ))}
          </ul>
        </section>
      </cf-collapsible>
    ),
  };
});
