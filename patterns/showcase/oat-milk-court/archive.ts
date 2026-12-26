/**
 * The law book as it is on the first day. The Fourth Floor and everybody in it
 * are invented, and the page says so.
 */

/** Ten decided cases, in the form of starting rows. */
export type Archive = [
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2019";
    title: "Kitchen v. Dunmore";
    charge: "Put the oat milk back with eleven drops in it.";
    guilty: true;
    tally: "3 to 0";
    holding:
      "A carton that cannot whiten one coffee is empty, whatever it weighs.";
    by: "";
    outcome: "Bought two cartons. One was for the court.";
    cites: "";
    followed: 6;
    doubted: 1;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2020";
    title: "Halloran v. Pruitt";
    charge: "Said “quick question” and stayed for fifty minutes.";
    guilty: true;
    tally: "3 to 0";
    holding:
      "A question is quick only if the person who was asked says so afterward.";
    by: "";
    outcome: "Announced the length of every question in advance, for a week.";
    cites: "";
    followed: 4;
    doubted: 0;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2020";
    title: "Pruitt v. Halloran";
    charge: "Answered a question, asked out loud, with “per my last email.”";
    guilty: true;
    tally: "2 to 1";
    holding:
      "Nobody may quote an email to a person who is standing in front of them.";
    by: "";
    outcome: "Read the email aloud, with feeling.";
    cites: "Halloran v. Pruitt";
    followed: 3;
    doubted: 0;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2020";
    title: "In re the Blue Mug";
    charge: "Drank from a mug with another person’s name on it.";
    guilty: true;
    tally: "2 to 1";
    holding: "A mug belongs to whoever would notice that it is gone.";
    by: "";
    outcome: "Washed every mug on the floor, including the one with the pens.";
    cites: "";
    followed: 5;
    doubted: 2;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2021";
    title: "Kitchen v. Persons Unknown";
    charge: "Took the last cookie and left the box.";
    guilty: true;
    tally: "3 to 0";
    holding: "The empty box is worse than the theft. The box gives hope.";
    by: "";
    outcome: "Still owed.";
    cites: "Kitchen v. Dunmore";
    followed: 2;
    doubted: 0;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2022";
    title: "Lindqvist v. Abara";
    charge: "Booked the room for twelve to call her mother.";
    guilty: false;
    tally: "3 to 0";
    holding:
      "The court will not come between a person and their mother. It recommends the small room.";
    by: "";
    outcome: "Lindqvist lost, and called his own mother.";
    cites: "";
    followed: 1;
    doubted: 0;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2023";
    title: "In re the Thermostat";
    charge: "Set it to 80 degrees “for one minute,” in March.";
    guilty: true;
    tally: "2 to 1";
    holding: "There is no such thing as one minute.";
    by: "";
    outcome: "Wore the loaner cardigan through a client meeting.";
    cites: "Halloran v. Pruitt";
    followed: 3;
    doubted: 1;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2023";
    title: "Okafor v. Lindqvist";
    charge: "Opened the window. Closed it. Opened it.";
    guilty: false;
    tally: "2 to 1";
    holding:
      "Two people who disagree about a window disagree about something else.";
    by: "";
    outcome: "Okafor lost, and they had lunch about it.";
    cites: "In re the Thermostat";
    followed: 1;
    doubted: 0;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2024";
    title: "Abara v. Pruitt";
    charge: "Replied “Thanks!” to 340 people.";
    guilty: true;
    tally: "3 to 0";
    holding: "Gratitude to everybody is gratitude to nobody.";
    by: "";
    outcome: "Thanked all 340 one at a time. Finished in May.";
    cites: "Pruitt v. Halloran";
    followed: 2;
    doubted: 0;
  },
  {
    from: "the Fourth Floor";
    number: 0;
    year: "2025";
    title: "Dunmore v. Dunmore";
    charge: "Reported himself for finishing the oat milk.";
    guilty: false;
    tally: "3 to 0";
    holding:
      "Whoever reports their own carton has already bought the next one.";
    by: "";
    outcome: "He had.";
    cites: "Kitchen v. Dunmore";
    followed: 0;
    doubted: 0;
  },
];
