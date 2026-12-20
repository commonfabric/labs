/** A suggestion dialog can ask for clarification before choosing a result. */

import {
  handler,
  llmDialog,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** A free-form question has no suggested answers. */
type Question = {
  /** Text shown to the person making the request. */
  question: string;

  /** Choices in the order offered by the model. */
  options: string[];
};

/** The most recent question replaces the previous choices as a unit. */
type State = {
  /** Instructions supplied by the suggestion surface. */
  system: string;

  /** Unanswered clarification, if any. */
  pendingQuestion?: Question;
};

/** Offers an open question when the model omits the choices. */
export const setQuestion = handler<
  { question: string; options?: string[] },
  State
>((e, s) => {
  const empty: string[] = [];
  s.pendingQuestion = { question: e.question, options: e.options ?? empty };
});

/** Exposes the clarification tool to the dialog and its caller. */
export const Clarification = pattern((s: PatternState<State>) => {
  const askUserQuestion = setQuestion(s);
  const dialog = llmDialog({
    system: s.system,
    tools: { askUserQuestion },
  });
  return {
    askUserQuestion,
    pendingQuestion: s.pendingQuestion,
    messages: dialog.messages,
    pending: dialog.pending,
    addMessage: dialog.addMessage,
  };
});
