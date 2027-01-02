/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Phrases for a trip, by situation. A search finds them by what they mean, how
 * they are written or how they sound, and a press shows one in large letters,
 * for somebody across the counter to read.
 *
 * Practice for level 4. Uses what 04, 07, 08, 13 and 17 show. `phrases.ts` has
 * the first phrases, and `styles.ts` the look of the page.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  searchText,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  codeOf,
  type FirstPhrases,
  type Language,
  type Phrase,
  type Situation,
  soundRule,
} from "./phrases.ts";
import {
  bubbleStyle,
  inputStyle,
  mutedStyle,
  phraseStyle,
  signStyle,
} from "./styles.ts";

/** What a phrase says, without being a row of the book. */
type Entry = {
  language: Language;
  situation: Situation;
  meaning: string;
  text: string;
  sound: string;
};

interface State {
  phrases: Default<Phrase[], FirstPhrases>;

  // What this tab shows.
  language: PerSession<Default<Language, "Japanese">>;
  situation: PerSession<Default<Situation, "Hello">>;
  query: PerSession<Default<string, "">>;

  /** The phrase in large letters. It is undefined once somebody removes it. */
  shown: PerSession<Phrase | undefined>;

  // What this tab has typed about a new phrase.
  meaning: PerSession<Default<string, "">>;
  text: PerSession<Default<string, "">>;
  sound: PerSession<Default<string, "">>;

  /** What the phrase said that was removed last. */
  removed: PerSession<Entry | undefined>;
}

const setLanguage = handler<{ language: Language }, State>((e, s) => {
  s.language = e.language;
});

const setSituation = handler<{ situation: Situation }, State>((e, s) => {
  s.situation = e.situation;
  s.query = "";
});

const search = handler<{ query: string }, State>(({ query }, s) => {
  s.query = query;
});

const show = handler<{ phrase: Phrase }, State>(({ phrase }, s) => {
  s.shown = phrase;
});

const close = handler<void, State>((_, s) => {
  s.shown = undefined;
});

const typeMeaning = handler<{ value: string }, State>((e, s) => {
  s.meaning = e.value;
});

const typeText = handler<{ value: string }, State>((e, s) => {
  s.text = e.value;
});

const typeSound = handler<{ value: string }, State>((e, s) => {
  s.sound = e.value;
});

/**
 * Adds a phrase. The form sends only what was chosen, and the handler takes the
 * typed fields from `s`. What the page shows can lack the last letter if
 * somebody presses right after typing it.
 */
const add = handler<
  {
    language: Language;
    situation: Situation;
    meaning?: string;
    text?: string;
    sound?: string;
  },
  State
>((entry, s) => {
  const meaning = (entry.meaning ?? s.meaning).trim();
  const text = (entry.text ?? s.text).trim();
  if (meaning === "" || text === "") {
    throw new Error("Write the phrase and what it means.");
  }
  s.phrases.push({
    language: entry.language,
    situation: entry.situation,
    meaning,
    text,
    sound: (entry.sound ?? s.sound).trim(),
  });
  // A search could hide the new phrase.
  s.query = "";
});

/**
 * Empties the form after a press on its button. `add` runs on the server, so its
 * answer would come so late that it meets what the person types next. This
 * handler only changes what belongs to the tab, and runs in the browser at once.
 */
const clearForm = handler<void, State>((_, s) => {
  // `add` refuses these, and then the fields stay as they are.
  if (s.meaning.trim() === "" || s.text.trim() === "") return;
  s.meaning = "";
  s.text = "";
  s.sound = "";
});

const remove = handler<{ phrase: Phrase }, State>(({ phrase }, s) => {
  s.removed = {
    language: phrase.language,
    situation: phrase.situation,
    meaning: phrase.meaning,
    text: phrase.text,
    sound: phrase.sound,
  };
  // This also makes `s.shown` undefined, so the page returns to the book.
  s.phrases.remove(phrase);
});

const putBack = handler<void, State>((_, s) => {
  const removed = s.removed;
  if (removed === undefined) return;
  s.phrases.push({
    language: removed.language,
    situation: removed.situation,
    meaning: removed.meaning,
    text: removed.text,
    sound: removed.sound,
  });
  s.removed = undefined;
});

export default pattern((s: PatternState<State>) => {
  const languages: Language[] = ["Japanese", "Spanish"];
  const situations = [
    { name: "Hello" as Situation, sign: "👋" },
    { name: "Eating" as Situation, sign: "🍜" },
    { name: "Travel" as Situation, sign: "🚉" },
    { name: "Help" as Situation, sign: "🛟" },
  ];
  const ofLanguage = s.phrases.filter((one) => one.language === s.language);
  // A search goes through all situations. With `prefix`, "stat" finds "station".
  const hits = searchText(ofLanguage, s.query, {
    fields: (one) => [one.meaning, one.text, one.sound],
    prefix: true,
  });
  const searching = s.query.trim() !== "";
  const phrases = searching
    ? hits.map((hit) => hit.row)
    : ofLanguage.filter((one) => one.situation === s.situation);
  const shown = s.shown;
  return {
    phrases: phrases.map((one) => ({
      meaning: one.meaning,
      text: one.text,
      sound: one.sound,
    })),
    shown: shown?.text,
    add: add(s),
    [TITLE]: "Phrase book",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#0b6a75", dark: "#7fd3dc" } }}>
        <div style="box-sizing:border-box;width:100%;max-width:38rem;margin:0 auto;padding:1.25rem 1rem 3rem">
          {shown !== undefined
            ? (
              <section
                aria-label="Phrase to show"
                style="display:grid;gap:1.5rem"
              >
                <div style="display:grid;place-items:center;min-height:22rem;box-sizing:border-box;padding:1.5rem;border-radius:1.5rem 1.5rem 1.5rem 0;text-align:center;color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)">
                  <span
                    lang={codeOf(shown.language)}
                    style="min-width:0;max-width:100%;font-size:calc(1.75rem + 2.5vw);line-height:1.3;font-weight:700;overflow-wrap:anywhere"
                  >
                    {shown.text}
                  </span>
                </div>
                <div>
                  <p style="margin:0;font-size:1.25rem;overflow-wrap:anywhere">
                    {shown.sound}
                  </p>
                  <p style={`margin:0.25rem 0 0;${mutedStyle}`}>
                    {shown.meaning}
                  </p>
                </div>
                <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                  <cf-button
                    color="primary"
                    variant="solid"
                    size="lg"
                    onClick={close(s)}
                  >
                    Back to the book
                  </cf-button>
                  <cf-button
                    variant="ghost"
                    size="lg"
                    onClick={() => remove(s)({ phrase: shown })}
                  >
                    Remove this phrase
                  </cf-button>
                </div>
              </section>
            )
            : (
              <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.25rem">
                <div
                  role="group"
                  aria-label="Language"
                  style="display:grid;grid-template-columns:repeat(2, minmax(0, 1fr));gap:0.5rem"
                >
                  {languages.map((language) => (
                    <button
                      type="button"
                      aria-pressed={language === s.language}
                      style={signStyle(language === s.language)}
                      onClick={() => setLanguage(s)({ language })}
                    >
                      {language}
                    </button>
                  ))}
                </div>
                <input
                  type="search"
                  aria-label="Search the phrases"
                  placeholder="Search all situations"
                  style={inputStyle}
                  value={s.query}
                  onInput={(e) =>
                    search(s)({ query: e.value })}
                />
                <div
                  role="group"
                  aria-label="Situation"
                  style="display:grid;grid-template-columns:repeat(4, minmax(0, 1fr));gap:0.5rem"
                >
                  {situations.map(({ name, sign }) => (
                    <button
                      type="button"
                      aria-label={name}
                      aria-pressed={!searching && name === s.situation}
                      style={signStyle(!searching && name === s.situation)}
                      onClick={() => setSituation(s)({ situation: name })}
                    >
                      <span aria-hidden="true" style="font-size:1.75rem">
                        {sign}
                      </span>
                      <span>{name}</span>
                    </button>
                  ))}
                </div>
                {s.removed !== undefined && (
                  <div
                    role="status"
                    style="display:flex;align-items:center;gap:0.5rem"
                  >
                    <span style="flex:1;min-width:0;overflow-wrap:anywhere">
                      Removed: {s.removed.meaning}
                    </span>
                    <cf-button variant="outline" onClick={putBack(s)}>
                      Put it back
                    </cf-button>
                  </div>
                )}
                <p
                  role="status"
                  style={`margin:0;font-size:0.875rem;${mutedStyle}`}
                >
                  {phrases.length > 0
                    ? soundRule(s.language)
                    : searching
                    ? `No ${s.language} phrase has these words.`
                    : "There is no phrase here yet. Add one below."}
                </p>
                <section
                  aria-label="Phrases"
                  style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem"
                >
                  {phrases.map((phrase) => (
                    <button
                      type="button"
                      aria-label={`Show: ${phrase.meaning}`}
                      style={bubbleStyle}
                      onClick={() => show(s)({ phrase })}
                    >
                      <span style="font-size:0.9375rem;overflow-wrap:anywhere">
                        {phrase.meaning}
                      </span>
                      <span lang={codeOf(phrase.language)} style={phraseStyle}>
                        {phrase.text}
                      </span>
                      <span style="color:var(--cf-theme-color-primary);overflow-wrap:anywhere">
                        {phrase.sound}
                      </span>
                    </button>
                  ))}
                </section>
                <details>
                  <summary style="cursor:pointer">
                    Add a phrase in {s.language} to {s.situation}
                  </summary>
                  <form
                    role="form"
                    aria-label="New phrase"
                    onSubmit={clearForm(s)}
                    style="display:grid;gap:0.75rem;margin:1rem 0 0"
                  >
                    <input
                      aria-label="What it means"
                      placeholder="What it means"
                      style={inputStyle}
                      value={s.meaning}
                      onInput={typeMeaning(s)}
                    />
                    <input
                      aria-label="The phrase"
                      placeholder="The phrase"
                      style={inputStyle}
                      value={s.text}
                      onInput={typeText(s)}
                    />
                    <input
                      aria-label="How to say it"
                      placeholder="How to say it"
                      style={inputStyle}
                      value={s.sound}
                      onInput={typeSound(s)}
                    />
                    {/* A press, or Enter in a field, also submits the form. */}
                    <button
                      type="submit"
                      onClick={() =>
                        add(s)({
                          language: s.language,
                          situation: s.situation,
                        })}
                    >
                      Add the phrase
                    </button>
                  </form>
                </details>
              </div>
            )}
        </div>
      </cf-theme>
    ),
  };
});
