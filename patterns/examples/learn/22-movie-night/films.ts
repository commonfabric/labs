/** The films to choose from, and how the votes are counted. */

import type { Default, Principal } from "@commonfabric/pattern-language";

export interface Film {
  title: string;
  about: string;
  icon: string;

  /** Absent for a film that somebody suggested. */
  minutes?: number;
}

/** The one vote of a person. */
export interface Vote {
  by: Principal;
  film: Film;
}

/** The films that a new page starts with. */
export type FilmList = Default<Film[], [
  {
    title: "Paddington 2";
    about: "A bear goes to prison and improves the food";
    icon: "🐻";
    minutes: 103;
  },
  {
    title: "Spirited Away";
    about: "A girl takes a job in a bathhouse for spirits";
    icon: "🏮";
    minutes: 125;
  },
  {
    title: "The Princess Bride";
    about: "Fencing, revenge, giants, true love";
    icon: "🤺";
    minutes: 98;
  },
  {
    title: "Some Like It Hot";
    about: "Two musicians hide in the wrong band";
    icon: "🎷";
    minutes: 121;
  },
  {
    title: "Hidden Figures";
    about: "Three mathematicians send a man into orbit";
    icon: "🚀";
    minutes: 127;
  },
  {
    title: "My Neighbor Totoro";
    about: "Two sisters, a forest and a cat that is a bus";
    icon: "🌳";
    minutes: 86;
  },
]>;

/** The films with the most votes. There are several after a tie. */
export function leading(films: Film[], votes: Vote[]): Film[] {
  // A film needs at least one vote.
  let most = 1;
  let best: Film[] = [];
  for (const film of films) {
    const count = votes.filter((v) => v.film === film).length;
    if (count > most) {
      most = count;
      best = [film];
    } else if (count === most) {
      best.push(film);
    }
  }
  return best;
}

/** Says where the vote stands. */
export function standing(best: Film[]): string {
  return best.length === 0
    ? "What shall we watch?"
    : best.map((film) => film.title).join(" or ");
}
