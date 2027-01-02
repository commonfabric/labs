/** The words of the puzzle, in the order of their days. */

export interface Word {
  word: string;
  meaning: string;
}

/** A function gives the list, because a constant can hold only one value. */
function allWords(): Word[] {
  return [
    { word: "EMBER", meaning: "A piece of wood that still glows" },
    { word: "KAYAK", meaning: "A narrow boat with a double paddle" },
    { word: "THYME", meaning: "A small herb that grows in dry places" },
    { word: "GULLY", meaning: "A ditch that rain has cut into a slope" },
    { word: "PLAZA", meaning: "An open square in a town" },
    { word: "OTTER", meaning: "An animal that swims and eats fish" },
    { word: "MOSSY", meaning: "Covered with a soft green plant" },
    { word: "FJORD", meaning: "A long arm of the sea between cliffs" },
    { word: "LLAMA", meaning: "An animal of the Andes with long wool" },
    { word: "CRUMB", meaning: "What is left of the bread" },
    { word: "ATTIC", meaning: "The room under the roof" },
    { word: "WHARF", meaning: "Where ships are loaded" },
    { word: "CELLO", meaning: "An instrument that stands between the knees" },
    { word: "DUSKY", meaning: "Nearly dark" },
    { word: "EERIE", meaning: "Strange in a way that frightens" },
    { word: "RAVEN", meaning: "A large black bird" },
    { word: "IGLOO", meaning: "A house of snow" },
    { word: "QUILT", meaning: "A blanket that is sewn from pieces" },
    { word: "NANNY", meaning: "A person who looks after children" },
    { word: "BASIL", meaning: "An herb that goes well with tomatoes" },
    { word: "GEESE", meaning: "Birds that fly south in a V" },
    { word: "MAPLE", meaning: "A tree whose sap is made into syrup" },
    { word: "PUPPY", meaning: "A dog in its first year" },
    { word: "STOVE", meaning: "It heats a pot or a room" },
    { word: "BROOK", meaning: "A small stream" },
    { word: "CANAL", meaning: "A waterway that people have dug" },
    { word: "VIVID", meaning: "Bright and full of life" },
    { word: "HOUND", meaning: "A dog that is bred to hunt" },
    { word: "LEVEE", meaning: "A wall of earth along a river" },
    { word: "TULIP", meaning: "A spring flower that grows from a bulb" },
    { word: "RADAR", meaning: "It finds ships and planes in the dark" },
    { word: "CHALK", meaning: "A soft white rock that writes" },
    { word: "DADDY", meaning: "What a small child calls a father" },
    { word: "PEARL", meaning: "A round gem that grows in an oyster" },
    { word: "ONION", meaning: "It makes the cook cry" },
    { word: "FROST", meaning: "Ice on the grass in the morning" },
  ];
}

/** The word of a day, which is counted from January 1, 1970. */
export function wordOf(day: number): Word {
  const words = allWords();
  // After the last word, the first one comes again.
  return words[day % words.length] ?? { word: "EMBER", meaning: "" };
}
