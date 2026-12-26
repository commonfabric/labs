/** What the page tells the small player. The player sends nothing back. */
export interface Contract {
  inputs: {
    /** The first and the last bar to play. */
    from: number;
    to: number;

    /** The voice to bring out, 1 to 5 from the sopranos down, or zero. */
    voice: number;

    /** What each voice sings, as `notes.ts` in the pattern has it. */
    notes: string;
  };
  // deno-lint-ignore ban-types -- a player without a word to say
  verbs: {};
}
