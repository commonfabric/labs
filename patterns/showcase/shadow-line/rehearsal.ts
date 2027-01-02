/** The rehearsal: a simulated passage with thirty invented watchers. */

/** One invented watcher, with the seconds from the town's own times. */
interface Rehearsed {
  name: string;
  town: string;
  /** Seconds between the dark and the press, and between the light and the press. */
  late: number;
  slow: number;
  cloud: boolean;
  words: string;
}

export function rehearsed(): Rehearsed[] {
  return [
    {
      name: "Rocío",
      town: "Cádiz",
      late: 6,
      slow: 3,
      cloud: false,
      words: "The swallows stopped.",
    },
    {
      name: "Curro",
      town: "Cádiz",
      late: 7,
      slow: 11,
      cloud: false,
      words: "",
    },
    {
      name: "Hamza",
      town: "Tangier",
      late: 1,
      slow: 2,
      cloud: true,
      words: "Cloud. It went dark all at once, like a door.",
    },
    {
      name: "Priya",
      town: "Gibraltar",
      late: 9,
      slow: 2,
      cloud: false,
      words: "",
    },
    {
      name: "Leila",
      town: "Ceuta",
      late: 6,
      slow: 10,
      cloud: false,
      words: "Nobody on the ferry spoke.",
    },
    {
      name: "Tomás",
      town: "Málaga",
      late: 1,
      slow: 9,
      cloud: false,
      words: "My daughter asked who turned it off.",
    },
    {
      name: "Aicha",
      town: "Melilla",
      late: 4,
      slow: 1,
      cloud: false,
      words: "",
    },
    {
      name: "Nassim",
      town: "Oran",
      late: 2,
      slow: 7,
      cloud: false,
      words: "The streetlights came on in rows.",
    },
    { name: "Yamina", town: "Oran", late: 7, slow: 2, cloud: false, words: "" },
    { name: "Karim", town: "M’Sila", late: 4, slow: 2, cloud: true, words: "" },
    {
      name: "Rym",
      town: "Kasserine",
      late: 9,
      slow: 7,
      cloud: false,
      words: "The cold came first.",
    },
    { name: "Slim", town: "Gafsa", late: 1, slow: 10, cloud: false, words: "" },
    { name: "Mouna", town: "Gabès", late: 2, slow: 4, cloud: false, words: "" },
    {
      name: "Amel",
      town: "Sfax",
      late: 1,
      slow: 10,
      cloud: false,
      words: "The fishermen switched on their lamps.",
    },
    { name: "Walid", town: "Sfax", late: 7, slow: 1, cloud: false, words: "" },
    {
      name: "Dorra",
      town: "Houmt Souk",
      late: 4,
      slow: 1,
      cloud: false,
      words: "The flamingos all turned the same way.",
    },
    {
      name: "Salma",
      town: "Benghazi",
      late: 9,
      slow: 3,
      cloud: false,
      words: "Venus, right beside it.",
    },
    {
      name: "Idris",
      town: "Benghazi",
      late: 5,
      slow: 7,
      cloud: false,
      words: "",
    },
    {
      name: "Youssef",
      town: "Siwa",
      late: 3,
      slow: 9,
      cloud: false,
      words: "The donkeys lay down.",
    },
    { name: "Mina", town: "Minya", late: 2, slow: 10, cloud: false, words: "" },
    {
      name: "Mariam",
      town: "Asyut",
      late: 5,
      slow: 9,
      cloud: false,
      words: "",
    },
    {
      name: "Girgis",
      town: "Sohag",
      late: 3,
      slow: 2,
      cloud: false,
      words: "My father took off his hat.",
    },
    {
      name: "Hassan",
      town: "Luxor",
      late: 4,
      slow: 6,
      cloud: false,
      words: "Six minutes is long. I forgot the photo.",
    },
    {
      name: "Nadine",
      town: "Luxor",
      late: 2,
      slow: 9,
      cloud: false,
      words: "",
    },
    { name: "Hoda", town: "Edfu", late: 2, slow: 10, cloud: false, words: "" },
    {
      name: "Reem",
      town: "Jeddah",
      late: 1,
      slow: 10,
      cloud: false,
      words: "It was hot, and then it wasn’t.",
    },
    { name: "Omar", town: "Mecca", late: 4, slow: 8, cloud: false, words: "" },
    {
      name: "Badr",
      town: "Khamis Mushait",
      late: 9,
      slow: 7,
      cloud: true,
      words: "Thunder clouds. The dark was green.",
    },
    { name: "Arwa", town: "Sanaa", late: 6, slow: 8, cloud: true, words: "" },
    {
      name: "Hodan",
      town: "Bosaso",
      late: 8,
      slow: 6,
      cloud: false,
      words: "The sea went the color of slate.",
    },
  ];
}
