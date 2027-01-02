export type Status = "To read" | "Reading" | "Finished";

export interface Book {
  title: string;
  author: string;
  pages: number;
  status: Status;
  cover: string;
}

/** The books that a new shelf starts with. */
export type StartingBooks = [
  {
    title: "The Left Hand of Darkness";
    author: "Ursula K. Le Guin";
    pages: 304;
    status: "Reading";
    cover: "#2f4a6d";
  },
  {
    title: "Middlemarch";
    author: "George Eliot";
    pages: 880;
    status: "To read";
    cover: "#6a3f63";
  },
  {
    title: "Kindred";
    author: "Octavia E. Butler";
    pages: 264;
    status: "Finished";
    cover: "#8c3b2e";
  },
  {
    title: "Invisible Cities";
    author: "Italo Calvino";
    pages: 165;
    status: "Finished";
    cover: "#2d6a6a";
  },
  {
    title: "Braiding Sweetgrass";
    author: "Robin Wall Kimmerer";
    pages: 390;
    status: "Reading";
    cover: "#4b6043";
  },
  {
    title: "The Remains of the Day";
    author: "Kazuo Ishiguro";
    pages: 258;
    status: "Finished";
    cover: "#7d5a1e";
  },
  {
    title: "Pachinko";
    author: "Min Jin Lee";
    pages: 490;
    status: "To read";
    cover: "#2d6a6a";
  },
  {
    title: "Piranesi";
    author: "Susanna Clarke";
    pages: 272;
    status: "To read";
    cover: "#2f4a6d";
  },
  {
    title: "Cosmos";
    author: "Carl Sagan";
    pages: 396;
    status: "Finished";
    cover: "#564a86";
  },
];
