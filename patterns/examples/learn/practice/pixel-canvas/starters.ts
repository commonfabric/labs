/** The two pictures that a new page starts with. */

import type { Default } from "@commonfabric/pattern-language";

/** A sheet of paper. */
export interface Sheet {
  /**
   * 256 letters, line by line, each one the color of a square. However often
   * people paint, the text keeps its size and a new line costs the same. With a
   * row for each line, every page draws all lines again after each new one. In a
   * trial, the server stopped showing such a page after about 300 lines.
   */
  pixels: string;
}

/** A boat with room for more, and a cat for the wall. */
export type Starters = Default<Sheet[], [
  {
    pixels:
      "..............yy.......k.....yyy.......kr....yyy......ykrr....yy.....yykrrr.........yyykrrrr.......yyyykrrrrr..........k..........nnnnnnnnnnnn.....nnnnnnnnnn...ssssnnnnnnnnssssbbsssssbbbsssssbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
  },
  {
    pixels:
      "..................k..........k....kk........kk....knkkkkkkkknk....knnnnnnnnnnk....knynnnnnnynk...knnnnnnnnnnnnk..knnkknnnnkknnk..knnkknnnnkknnk..knnnnnrrnnnnnk..knnnknnnnknnnk..kynnnkkkknnnyk...knnnnnnnnnnk.....kkkkkkkkkk...ssssssssssssssssssssssssssssssss";
  },
]>;
