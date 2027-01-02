/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The parts of the page that only show something: nobody can press them. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { type Kind, kindName, sampleOf, starterAt } from "./questions.ts";
import { explain, LOOK_BACK, nameOf, type Round, type Talk } from "./rounds.ts";
import {
  answerStyle,
  feedbackStyle,
  mutedStyle,
  noteStyle,
  questionStyle,
  roundStyle,
  sentStyle,
  sidesStyle,
} from "./styles.ts";

interface HeadingInput {
  /** The practice, or nothing before the first one. */
  talk?: Talk;

  /** Whether the other side is thinking. Otherwise it has asked something. */
  thinking: boolean;
}

/** The name of the practice beside two chairs at a table. */
export const Heading = pattern((s: PatternState<HeadingInput>) => ({
  [UI]: (
    <header style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1.5rem">
      <div style="flex:1 1 16rem;min-width:0">
        <span style={mutedStyle}>
          {s.talk === undefined ? "Interview practice" : kindName(s.talk.kind)}
        </span>
        <h1 style="margin:0;font-size:1.625rem;line-height:1.25;overflow-wrap:anywhere">
          {s.talk === undefined
            ? "Say it once before it counts"
            : nameOf(s.talk)}
        </h1>
      </div>
      <div
        aria-hidden="true"
        style="flex:1 1 12rem;max-width:22rem;color:var(--cf-theme-color-primary)"
      >
        <svg viewBox="0 0 320 130" width="100%">
          <path
            d="M8 126H312"
            stroke="currentColor"
            stroke-width="2"
            opacity="0.4"
          />
          <path
            d="M52 40V126M52 88H92V126M268 40V126M268 88H228V126"
            fill="none"
            stroke="currentColor"
            stroke-width="6"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
          <path
            d="M108 74H212M160 74V126M140 126H180"
            fill="none"
            stroke="currentColor"
            stroke-width="5"
            stroke-linecap="round"
          />
          <path
            d="M182 54H194L192 72H184Z"
            fill="currentColor"
            opacity="0.35"
          />
          <path
            d="M78 8H142Q150 8 150 16V40Q150 48 142 48H96L80 60V48H78Q70 48 70 40V16Q70 8 78 8Z"
            fill="currentColor"
            opacity="0.16"
          />
          {s.thinking
            ? (
              <g fill="currentColor">
                <circle cx="94" cy="28" r="4" />
                <circle cx="110" cy="28" r="4" />
                <circle cx="126" cy="28" r="4" />
              </g>
            )
            : (
              <path
                d="M103 23Q103 16 110 16T117 23Q117 27 110 30M110 38V38.5"
                fill="none"
                stroke="currentColor"
                stroke-width="4"
                stroke-linecap="round"
              />
            )}
        </svg>
      </div>
    </header>
  ),
}));

interface NoteInput {
  round: Round;

  /** Whether the model is reading this answer now. */
  waiting: boolean;
}

/** What the model wrote about an answer, or why there is nothing. */
export const Note = pattern((s: PatternState<NoteInput>) => ({
  [UI]: (
    <div style={noteStyle}>
      {s.round.feedback !== "" && (
        <p style={feedbackStyle}>{s.round.feedback}</p>
      )}
      {s.round.feedback !== "" && (
        <small style={mutedStyle}>Written by the model. It can be wrong.</small>
      )}
      {s.waiting && (
        <p role="status" style={mutedStyle}>
          The model is reading your answer…
        </p>
      )}
      {s.round.problem !== "" && (
        <p role="status" style={mutedStyle}>{explain(s.round.problem)}</p>
      )}
      {s.round.sent === "" && (
        <p style={mutedStyle}>The model did not get this answer.</p>
      )}
      {s.round.sent !== "" && (
        <details>
          <summary style={mutedStyle}>What the model got</summary>
          <p style={sentStyle}>{s.round.sent}</p>
        </details>
      )}
    </div>
  ),
}));

/** Shows what a round looks like, before there is one. */
export const Example = pattern((s: PatternState<{ kind: Kind }>) => {
  const sample = sampleOf(s.kind);
  return {
    [UI]: (
      <section aria-label="Example" style={roundStyle}>
        <span style={mutedStyle}>
          An example of a round. Both texts were written for this page, and it
          goes away when you start.
        </span>
        <h2 style={questionStyle(false)}>{sample.question}</h2>
        <div style={sidesStyle}>
          <p style={answerStyle}>{sample.answer}</p>
          <div style={noteStyle}>
            <p style={feedbackStyle}>{sample.feedback}</p>
          </div>
        </div>
      </section>
    ),
  };
});

/** Says what leaves the page, and what the model is told. */
export const WhatIsSent = pattern((
  s: PatternState<{ instructions: string }>,
) => ({
  [UI]: (
    <div style="display:grid;gap:0.5rem">
      <p style={mutedStyle}>
        When you ask the model, the model of this server gets what you practice
        for, this question, your answer to it, and at most {LOOK_BACK}{" "}
        earlier questions. It does not get your earlier answers. “Only keep my
        answer” sends nothing. The model replies with text, and nothing here
        does what that text says.
      </p>
      <details>
        <summary style={mutedStyle}>What the model is told</summary>
        <p style={sentStyle}>{s.instructions}</p>
      </details>
    </div>
  ),
}));

/** What a new practice of this kind begins with. */
export const FirstQuestions = pattern((s: PatternState<{ kind: Kind }>) => ({
  [UI]: (
    <div>
      <p style={mutedStyle}>It begins with these questions:</p>
      <ul style="margin:0.5rem 0 0;padding:0">
        {[0, 1, 2].map((place) => (
          <li style="display:block;padding:0.25rem 0;font-family:Georgia, serif">
            “{starterAt(s.kind, place)}”
          </li>
        ))}
      </ul>
    </div>
  ),
}));
