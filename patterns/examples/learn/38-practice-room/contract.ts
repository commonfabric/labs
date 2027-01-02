/** What the page and the metronome's frame tell each other, and nothing else. */
export interface MetronomeContract {
  /** Values that the page gives to the frame, again after each change. */
  inputs: {
    /** Beats in a minute. */
    tempo: number;

    /** Beats in a bar. The first one sounds higher. */
    beats: number;
  };

  /** Events that the frame can send to the page. */
  verbs: {
    /** The metronome was stopped after this time. */
    stopped: { seconds: number };
  };
}
