/** The note translation tool accepts a language and the text to translate. */

import {
  generateText,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** Translates the supplied note text, reporting a failure only after settlement. */
export const translatePattern = pattern(
  (s: PatternState<{ language: string; content: string }>) => {
    const system = `Translate the content to ${s.language}.`;
    const prompt = `<to_translate>${s.content}</to_translate>`;
    const response = generateText({ system, prompt });
    return {
      system,
      prompt,
      pending: response.pending,
      result: response.pending
        ? undefined
        : response.result ?? "Error occurred",
    };
  },
);
