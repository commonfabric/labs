// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A single submitted question drives the answer shared by the readers. */

import {
  type Default,
  generateText,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** A draft stays local until its writer asks the question. */
type Chat = {
  /** Name and heading of the chat. */
  title: Default<string, "LLM Test">;

  /** Unsubmitted text in this tab. */
  draft: PerSession<Default<string, "">>;

  /** Last nonblank submission. */
  question: Default<string, "">;
};

const edit = handler<{ value: string }, Chat>((e, s) => {
  s.draft = e.value;
});

const ask = handler<{ detail: { message: string } }, Chat>((e, s) => {
  const question = e.detail.message.trim();
  if (question !== "") s.question = question;
  s.draft = "";
});

/** Shows only the answer belonging to the current question. */
export default pattern((s: PatternState<Chat>) => {
  const system =
    "You are a helpful assistant. Answer questions clearly and concisely.";
  const reply = generateText({
    system,
    prompt: s.question,
  });
  const send = ask(s);
  const answer = reply.result ?? "";
  return {
    ask: send,
    name: s.title,
    system,
    question: s.question,
    response: reply.result,
    pending: reply.pending,
    error: reply.error,
    [UI]: (
      <div>
        <h2 role="heading">{s.title}</h2>
        <form
          role="form"
          aria-label="Ask"
          onSubmit={() => send({ detail: { message: s.draft } })}
        >
          <input
            aria-label="Question"
            placeholder="Ask the LLM a question..."
            style="border-radius:1rem;padding:0.5rem 1rem"
            value={s.draft}
            onChange={edit(s)}
          />
          <button type="submit">Ask</button>
        </form>
        {s.question !== "" && (
          <div>
            <h3 role="heading">Your Question:</h3>
            <blockquote role="blockquote">{s.question}</blockquote>
          </div>
        )}
        {reply.pending
          ? (
            <div role="status">
              <progress /> Thinking...
            </div>
          )
          : answer !== "" && (
            <div>
              <h3 role="heading">LLM Response:</h3>
              <pre role="note">{answer}</pre>
            </div>
          )}
      </div>
    ),
  };
});
