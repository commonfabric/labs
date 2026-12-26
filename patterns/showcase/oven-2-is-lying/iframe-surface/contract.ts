/** What a clear sheet over the picture feels, and all that it is told. */
export interface TouchContract {
  /** Its name for a screen reader. Every event carries the labels of these
   * inputs, so where the picture stands cannot be one of them. */
  inputs: { label: string };

  verbs: {
    /** The sheet has loaded. It feels nothing before that. */
    ready: void;

    /** A press, as fractions of the picture's width and height. */
    press: { x: number; y: number };

    /** How much further along a dragging finger wants the picture. */
    drag: { x: number; y: number };

    /** One step closer (1) or further away (-1), from two fingers. */
    step: { by: number };
  };
}
