/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A mail page over generated messages, for a measurement. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  searchText,
  UI,
} from "@commonfabric/pattern-language";

interface Message {
  key: string;
  sender: string;
  subject: string;
  body: string;
  sentAt: number;
  read: Default<boolean, false>;
}

interface State {
  messages: Default<Message[], []>;
  count: Default<number, 0>;
  selected: PerUser<Default<string, "">>;
  query: PerUser<Default<string, "">>;
  presses: PerUser<Default<number, 0>>;
}

const fill = handler<void, State>((_, s) => {
  const from = s.count;
  for (let i = 1; i <= 500; i += 1) {
    const n = from + i;
    s.messages.push({
      key: `m${n}`,
      sender: `person${n % 700}@example.com`,
      subject: `Message ${n}`,
      body: `Hello, this is generated text number ${n} about word${n % 1000}.`,
      sentAt: n,
    });
  }
  s.count = from + 500;
});

const open = handler<{ message: Message }, State>(({ message }, s) => {
  s.selected = message.key;
});
const close = handler<void, State>((_, s) => {
  s.selected = "";
});
const mark = handler<{ message: Message }, State>(({ message }) => {
  message.read = !message.read;
});
const search = handler<{ text: string }, State>(({ text }, s) => {
  s.query = text;
});
const press = handler<void, State>((_, s) => {
  s.presses += 1;
});

export default pattern((s: PatternState<State>) => {
  const openMessage = open(s);
  const markMessage = mark(s);
  const setQuery = search(s);
  return {
    name: "Mail",
    fill: fill(s),
    [UI]: (
      <main style="display:grid;gap:1rem;padding:1rem">
        <h2>Mail</h2>
        <button type="button" aria-label="Count for me" onClick={press(s)}>
          Pressed {s.presses} times
        </button>
        <button
          type="button"
          aria-label="Search"
          onClick={() => setQuery({ text: "word7" })}
        >
          Search
        </button>
        <button
          type="button"
          aria-label="Clear"
          onClick={() => setQuery({ text: "" })}
        >
          Clear
        </button>
        <ol>
          {searchText(s.messages, s.query, {
            fields: (m) => [m.subject, m.body],
          }).slice(0, 20).map((hit) => <li>{hit.row.subject}</li>)}
        </ol>
        <button type="button" aria-label="Close" onClick={close(s)}>x</button>
        <section>
          {s.messages.filter((m) => m.key === s.selected).map((m) => (
            <article>
              <h3>{m.subject}</h3>
              <p>{m.body}</p>
            </article>
          ))}
        </section>
        <ul>
          {s.messages.toSorted((a, b) => b.sentAt - a.sentAt).slice(0, 50)
            .map((message) => (
              <li>
                <button
                  type="button"
                  aria-label={`Open ${message.subject}`}
                  onClick={() => openMessage({ message })}
                >
                  {message.subject}
                </button>
                <button
                  type="button"
                  aria-label={`Mark ${message.subject}`}
                  onClick={() => markMessage({ message })}
                >
                  {message.read ? "read" : "new"}
                </button>
                <span>{message.sender}</span>
              </li>
            ))}
        </ul>
      </main>
    ),
  };
});
