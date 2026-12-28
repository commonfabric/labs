/** What the drawing paper receives from the shop and sends back to it. */

/** The crayon in the hand, and the drawing as the shop last stored it. */
export interface PaperContract {
  inputs: {
    /** A CSS color of the form `#rgb`. */
    ink: string;

    /** How much wider than four units the line is on each side. */
    spread: number;

    /** Grows by one each time the last stroke is to be taken back. */
    undone: number;

    /** The stored drawing, in the form of `writePicture()`. */
    picture: string;
  };

  verbs: {
    /** The whole drawing after a stroke. */
    drew: { picture: string };
  };
}
