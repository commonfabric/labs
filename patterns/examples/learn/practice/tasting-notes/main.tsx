/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps notes on cheeses. Five tastes from 0 to 5 give each cheese a shape, and
 * the page finds the cheeses with the nearest shape and lays one over another.
 *
 * Practice for level 3. Uses what 03, 08, 11, 12, 13 and 15 show. `cheese.ts`
 * has the starting cheeses and the calculations, `actions.ts` the handlers, and
 * `styles.ts` the look.
 *
 * "Near" means only that the five numbers are alike. Two near cheeses can still
 * taste different. The page is for one person: everybody who may write on it can
 * change and remove every cheese. Whoever may only read it can compare cheeses,
 * and the server refuses to save for them. A reload empties an open form.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  cancel,
  choose,
  layOver,
  look,
  remove,
  removeExamples,
  save,
  setAgain,
  setTaste,
  showAgain,
  showMore,
  startChange,
  startNew,
  type State,
  typeName,
  typeShop,
  typeWords,
  undo,
} from "./actions.ts";
import {
  corners,
  differences,
  distance,
  even,
  inWords,
  levelOf,
  matches,
  nearness,
  shapeOf,
  type Taste,
} from "./cheese.ts";
import {
  barStyle,
  blue,
  boardStyle,
  cardStyle,
  chartStyle,
  columnsStyle,
  columnStyle,
  fieldStyle,
  formStyle,
  headStyle,
  mutedStyle,
  pageStyle,
  slateBarStyle,
  slateButtonStyle,
  slateStyle,
  sliderStyle,
  submitStyle,
  tasteStyle,
  textStyle,
  tileStyle,
  tileWidth,
  yellow,
} from "./styles.ts";

export default pattern((s: PatternState<State>) => {
  const tastes: Taste[] = ["Salty", "Creamy", "Sharp", "Nutty", "Funky"];
  const editing = s.form !== "closed";

  // The cheese on the slate. While the form is open, the slate shows what the
  // sliders say.
  const cheese = s.selected ?? s.cheeses.at(-1);
  const shape = editing
    ? s.shape ?? even(2)
    : cheese === undefined
    ? even(0)
    : shapeOf(cheese);
  const typed = s.name.trim();
  const title = editing
    ? (typed === "" ? "A new cheese" : typed)
    : cheese?.name ?? "No cheese yet";
  const over = s.over;

  // A new cheese is not in the list, so nothing has to be left out for it.
  const self = s.form === "new" ? undefined : cheese;
  const near = s.cheeses
    .filter((row) => row !== self && (!s.onlyAgain || row.again))
    .map((row) => ({ cheese: row, apart: distance(shape, row) }))
    .toSorted((a, b) => a.apart - b.apart)
    .slice(0, 5);

  const found = s.cheeses.filter((row) => matches(row, s.find)).toReversed();
  const examples = s.cheeses.filter((row) => row.example === true).length;
  return {
    cheeses: s.cheeses,
    title,
    shape,
    points: corners(shape),
    near: near.map((row) => row.cheese.name),
    how: near.map((row) => nearness(row.apart)),
    found: found.map((row) => row.name),
    over: over?.name,
    difference: over === undefined ? "" : differences(shape, over),
    save: save(s),
    setTaste: setTaste(s),
    remove: remove(s),
    [TITLE]: "Tasting notes",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a5200", dark: "#f6c744" } }}>
        <div style={pageStyle}>
          <header style={barStyle}>
            <h1 style={headStyle}>Tasting notes: cheese</h1>
            {!editing && (
              <cf-button size="lg" onClick={startNew(s)}>
                Taste a new one
              </cf-button>
            )}
          </header>

          <div style={columnsStyle}>
            <section aria-label="On the slate" style={columnStyle}>
              <div style={slateStyle}>
                <div style={slateBarStyle}>
                  <h2 style={`${headStyle};flex:1;min-width:0`}>{title}</h2>
                  {!editing && cheese !== undefined && (
                    <button
                      type="button"
                      aria-label={`Change ${cheese.name}`}
                      style={slateButtonStyle}
                      onClick={() => startChange(s)({ cheese })}
                    >
                      Change
                    </button>
                  )}
                </div>
                <div style={chartStyle}>
                  <svg
                    viewBox="0 0 260 240"
                    role="img"
                    aria-label={inWords(title, shape)}
                  >
                    {[0, 1, 2, 3, 4, 5].map((level) => (
                      <polygon
                        points={corners(even(level))}
                        fill="none"
                        stroke="#62757e"
                        stroke-width={level === 5 ? 2 : 1}
                      />
                    ))}
                    <polygon
                      points={corners(shape)}
                      fill="#f6c744"
                      fill-opacity="0.85"
                      stroke="#ffe7a3"
                      stroke-width="5"
                      stroke-linejoin="round"
                    />
                    {over !== undefined && (
                      <polygon
                        points={corners(over)}
                        fill="#3f9fe0"
                        fill-opacity="0.35"
                        stroke="#9ad4ff"
                        stroke-width="4"
                        stroke-linejoin="round"
                      />
                    )}
                  </svg>
                  {tastes.map((taste) => (
                    <span style={tasteStyle(taste)}>
                      {taste}{" "}
                      <span style={yellow}>{levelOf(shape, taste)}</span>
                      {over !== undefined && (
                        <span style={blue}>{levelOf(over, taste)}</span>
                      )}
                    </span>
                  ))}
                </div>
                {over !== undefined && (
                  <div style={slateBarStyle}>
                    <span style="flex:1;min-width:0">
                      <span style={blue}>{over.name}</span>{" "}
                      {differences(shape, over) || "has the same shape"}
                    </span>
                    <button
                      type="button"
                      style={slateButtonStyle}
                      onClick={() => layOver(s)({ cheese: undefined })}
                    >
                      Take it off
                    </button>
                  </div>
                )}
              </div>
              {!editing && cheese !== undefined && (
                <div style={textStyle}>
                  <span style="font-size:1.125rem">{cheese.words}</span>
                  <span style={mutedStyle}>
                    {cheese.again ? "I would buy it again" : "Not again"}
                    {cheese.shop !== "" && ` · ${cheese.shop}`}
                  </span>
                </div>
              )}
            </section>

            {editing && (
              <form
                role="form"
                aria-label="Cheese"
                onSubmit={save(s)}
                style={`${columnStyle};${formStyle}`}
              >
                <div role="group" aria-label="Tastes">
                  {tastes.map((taste) => (
                    <div style={sliderStyle}>
                      <span>{taste}</span>
                      <cf-input
                        type="range"
                        aria-label={taste}
                        min="0"
                        max="5"
                        step="1"
                        value={`${levelOf(shape, taste)}`}
                        oncf-input={(e) =>
                          setTaste(s)({ taste, value: e.value })}
                      />
                      <strong>{levelOf(shape, taste)}</strong>
                    </div>
                  ))}
                </div>
                <input
                  aria-label="Name"
                  placeholder="Name of the cheese"
                  value={s.name}
                  onInput={typeName(s)}
                  style={fieldStyle}
                />
                <input
                  aria-label="A word or two"
                  placeholder="A word or two"
                  value={s.words}
                  onInput={typeWords(s)}
                  style={fieldStyle}
                />
                <input
                  aria-label="Where you bought it"
                  placeholder="Where you bought it"
                  value={s.shop}
                  onInput={typeShop(s)}
                  style={fieldStyle}
                />
                <div role="group" aria-label="Buy it again?" style={barStyle}>
                  <span>Buy it again?</span>
                  <div style="display:flex;gap:0.5rem">
                    {[true, false].map((again) => (
                      <cf-button
                        size="lg"
                        variant={s.again === again ? "solid" : "outline"}
                        color={s.again === again ? "primary" : "neutral"}
                        aria-pressed={s.again === again}
                        onClick={() => setAgain(s)({ again })}
                      >
                        {again ? "Yes" : "No"}
                      </cf-button>
                    ))}
                  </div>
                </div>
                <div style={barStyle}>
                  <button type="submit" style={submitStyle}>
                    Save
                  </button>
                  <div style="display:flex;gap:0.5rem">
                    {s.form === "change" && (
                      <cf-button
                        variant="ghost"
                        color="neutral"
                        onClick={remove(s)}
                      >
                        Remove
                      </cf-button>
                    )}
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      onClick={cancel(s)}
                    >
                      Cancel
                    </cf-button>
                  </div>
                </div>
              </form>
            )}

            <section aria-label="Something like this one" style={columnStyle}>
              <div style={barStyle}>
                <h2 style={headStyle}>Something like this one</h2>
                <cf-button
                  variant={s.onlyAgain ? "solid" : "outline"}
                  aria-pressed={s.onlyAgain}
                  onClick={() => showAgain(s)({ only: !s.onlyAgain })}
                >
                  Only those to buy again
                </cf-button>
              </div>
              <p style={mutedStyle}>
                {near.length === 0
                  ? "There is no other cheese to compare."
                  : "The nearest shape comes first. Press one to lay it over."}
              </p>
              <div style={boardStyle}>
                {near.map((row) => (
                  <button
                    type="button"
                    aria-label={`Lay ${row.cheese.name} over it`}
                    aria-pressed={row.cheese === over}
                    style={cardStyle(row.cheese === over)}
                    onClick={() => layOver(s)({ cheese: row.cheese })}
                  >
                    <span style={tileStyle}>
                      <svg
                        viewBox="0 0 260 240"
                        width={tileWidth(row.cheese === over)}
                        aria-hidden="true"
                      >
                        <polygon points={corners(shape)} fill="#f6c744" />
                        <polygon
                          points={corners(row.cheese)}
                          fill="#3f9fe0"
                          fill-opacity="0.35"
                          stroke="#9ad4ff"
                          stroke-width="10"
                          stroke-linejoin="round"
                        />
                      </svg>
                    </span>
                    <span style={textStyle}>
                      <strong>{row.cheese.name}</strong>
                      <span style="font-size:0.875rem">
                        {nearness(row.apart)}
                      </span>
                      <span style={mutedStyle}>
                        {differences(shape, row.cheese)}
                      </span>
                    </span>
                  </button>
                ))}
              </div>
            </section>
          </div>

          {s.removed !== undefined && !editing && (
            <div role="status" style={barStyle}>
              <span>{s.removed.name} is removed.</span>
              <cf-button variant="outline" onClick={undo(s)}>Undo</cf-button>
            </div>
          )}

          {!editing && (
            <section aria-label="All cheeses" style={columnStyle}>
              <div style={barStyle}>
                <h2 style={headStyle}>
                  {s.cheeses.length === 1
                    ? "One cheese"
                    : `${s.cheeses.length} cheeses`}
                </h2>
                <input
                  aria-label="Find a cheese"
                  placeholder="Find by name, word or shop"
                  value={s.find}
                  onInput={look(s)}
                  style={`${fieldStyle};flex:1 1 12rem;max-width:20rem`}
                />
              </div>
              {examples > 0 && (
                <div style={barStyle}>
                  <p style={mutedStyle}>
                    The examples are here so that there is something to compare.
                  </p>
                  <cf-button
                    size="sm"
                    variant="outline"
                    color="neutral"
                    onClick={removeExamples(s)}
                  >
                    Remove the examples
                  </cf-button>
                </div>
              )}
              <div style={boardStyle}>
                {found.slice(0, s.places).map((row) => (
                  <button
                    type="button"
                    aria-label={`Show ${row.name}`}
                    aria-pressed={row === cheese}
                    style={cardStyle(row === cheese)}
                    onClick={() => choose(s)({ cheese: row })}
                  >
                    <span style={tileStyle}>
                      <svg
                        viewBox="0 0 260 240"
                        width={tileWidth(false)}
                        aria-hidden="true"
                      >
                        <polygon points={corners(even(5))} fill="#3a4a53" />
                        <polygon points={corners(row)} fill="#f6c744" />
                      </svg>
                    </span>
                    <span style={textStyle}>
                      <strong>{row.name}</strong>
                      <span style={mutedStyle}>{row.words}</span>
                      <span style={mutedStyle}>
                        {row.again ? "Buy again" : "Not again"}
                        {row.example === true && " · Example"}
                      </span>
                      {/* On a phone the slate is out of sight here. */}
                      {row === cheese && <span>On the slate above</span>}
                    </span>
                  </button>
                ))}
              </div>
              {found.length === 0 && <p style={mutedStyle}>Nothing found.</p>}
              {found.length > s.places && (
                <div>
                  <cf-button variant="outline" onClick={showMore(s)}>
                    Show more
                  </cf-button>
                </div>
              )}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
