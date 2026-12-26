/** The invented part of the house, for the example. */

/** How many of the 23 members do not exist. */
export const INVENTED = 18;

/** Their names. Their agreement is printed, never signed. */
export function invented(): string[] {
  return "Tove Lindqvist, Radek Nowak, Ilse Brandt, Omar Haddad, Greta Solberg, Paulo Reis, Hanna Vogel, Yusuf Demir, Edith Kranz, Jonas Weber, Mirela Popa, Sven Aalto, Klara Huber, Dario Conti, Agnes Fuchs, Lior Katz, Nadia Benali, Wim de Boer"
    .split(", ");
}

/** One of the sentences that the example starts with. */
interface Start {
  place: number;
  text: string;
  author: string;
  why: string;
  stands: boolean;
  /** Places in `invented()`, from 0, each between spaces. */
  names: string;
}

/** The sentences on the first day, with other words for some of them. */
export function firstDay(): Start[] {
  return [
    {
      place: 1,
      text:
        "Dogs are welcome in the courtyard between seven in the morning and nine in the evening.",
      author: "Greta Solberg",
      why: "",
      stands: true,
      names: " 1 2 4 5 6 7 8 9 10 11 13 14 15 16 17 ",
    },
    {
      place: 1,
      text:
        "Dogs are welcome in the courtyard between eight in the morning and nine in the evening.",
      author: "Tove Lindqvist",
      why: "I work nights, and my bedroom is above the gate.",
      stands: false,
      names: " 0 2 3 12 14 ",
    },
    {
      place: 2,
      text:
        "Whoever brings a dog picks up after it and uses the bin by the bicycle shed.",
      author: "Greta Solberg",
      why: "",
      stands: true,
      names: " 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 ",
    },
    {
      place: 3,
      text: "Dogs are on a lead at all times.",
      author: "Greta Solberg",
      why: "",
      stands: true,
      names: " 0 2 3 4 6 8 12 14 ",
    },
    {
      place: 3,
      text: "Dogs are on a lead when children are present.",
      author: "Nadia Benali",
      why: "At six in the morning there is nobody to protect.",
      stands: false,
      names: " 1 7 9 10 11 13 15 16 ",
    },
    {
      place: 3,
      text:
        "Dogs are on a lead unless everyone in the courtyard is happy to let them run.",
      author: "Paulo Reis",
      why: "Lupo is thirteen. The children come down and ask for him.",
      stands: false,
      names: " 5 13 15 17 ",
    },
    {
      place: 4,
      text: "Nobody has to explain why they want a dog to keep its distance.",
      author: "Edith Kranz",
      why: "",
      stands: true,
      names: " 0 1 2 3 4 5 6 7 8 9 10 12 13 14 15 16 ",
    },
  ];
}

/** The invented neighbors at these places. */
export function namesAt(places: string): string[] {
  return invented().filter((_, n) => places.includes(` ${n} `));
}
