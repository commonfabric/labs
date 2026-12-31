/**
 * Carmen's year, which a first visit shows. She, her year and everyone in it
 * are invented.
 */

import type { Default } from "@commonfabric/pattern-language";

import type { Line, Stop } from "./state.ts";

export type Lines = Default<Line[], [
  {
    number: 1;
    name: "Amparo";
    color: "red";
    level: 11;
    earlier: true;
    ended: false;
  },
  {
    number: 2;
    name: "Climbing";
    color: "blue";
    level: 19;
    earlier: true;
    ended: false;
  },
  {
    number: 3;
    name: "The Clio";
    color: "yellow";
    level: 33;
    earlier: true;
    ended: true;
  },
  {
    number: 4;
    name: "Bruno";
    color: "orange";
    level: 26;
    earlier: true;
    ended: false;
  },
  {
    number: 5;
    name: "Floor of 1912";
    color: "teal";
    level: 40;
    earlier: true;
    ended: false;
  },
  {
    number: 6;
    name: "Trombone";
    color: "purple";
    level: 5;
    earlier: false;
    ended: false;
  },
  {
    number: 7;
    name: "Only mine";
    color: "slate";
    level: 47;
    earlier: false;
    ended: true;
  },
]>;

export type Stops = Default<Stop[], [
  {
    line: 1;
    date: "2026-01-06";
    name: "Kings' cake: she gets the bean";
    note: "Third year in a row. She cuts the cake herself.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-02-07";
    name: "Learns voice messages";
    note: "First one: her breathing, and the television.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-03-19";
    name: "Cries at the Fallas bonfire";
    note: "Every year she says it is the smoke.";
    level: 6;
    side: "none";
    meets: "above";
    shared: 6;
  },
  {
    line: 1;
    date: "2026-04-05";
    name: "Easter paella for eleven";
    note: "Eleven people, four opinions about the rice.";
    level: 6;
    side: "below left";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-05-03";
    name: "Mother's Day: she picks the gift";
    note: "A drill. She said I would need one.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-05-30";
    name: "New lens. Says I look tired";
    note:
      "I told her everything in the taxi. She held the eye drops and my hand.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-07-15";
    name: "Wins at dominoes";
    note: "Against the priest. She counts his tiles aloud.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-08-15";
    name: "Village party in Ademuz";
    note: "She danced two songs and told everyone it was five.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-09-05";
    name: "A 14-minute voice message";
    note: "Minutes 3 to 11 are a recipe. The rest is a pigeon.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-10-04";
    name: "Turns 74";
    note: "She asked for no presents and checked behind the sofa.";
    level: 6;
    side: "none";
    meets: "above";
    shared: 6;
  },
  {
    line: 1;
    date: "2026-11-01";
    name: "Flowers for Dad";
    note: "She tells him the news. This year I had some too.";
    level: 11;
    side: "below left";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-11-22";
    name: "Refuses the stairlift";
    note: "'It is for old people.'";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2026-12-25";
    name: "Broth for thirteen";
    note: "We set a place for whoever is late. It was me.";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 1;
    date: "2027-01-06";
    name: "Kings' cake: my turn";
    note: "";
    level: 11;
    side: "below";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-01-17";
    name: "Montanejos";
    note:
      "My first lead. Bruno read a novel at the bottom and called it belaying.";
    level: 25;
    side: "above left";
    meets: "below";
    shared: 4;
  },
  {
    line: 2;
    date: "2026-02-21";
    name: "First 6a";
    note: "Nobody was looking. I told the vending machine.";
    level: 19;
    side: "above";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-03-21";
    name: "Fell. Twice.";
    note: "";
    level: 19;
    side: "below";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-04-11";
    name: "Shoes resoled";
    note: "The cobbler asked who I was running from.";
    level: 19;
    side: "below";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-05-02";
    name: "Siurana in the rain";
    note: "We held the rope for two days and never tied in.";
    level: 19;
    side: "above";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-06-06";
    name: "Albarracín";
    note: "";
    level: 25;
    side: "above right";
    meets: "below";
    shared: 4;
  },
  {
    line: 2;
    date: "2026-07-11";
    name: "Penyal d'Ifac";
    note: "A gull took the second sandwich at the belay.";
    level: 25;
    side: "above left";
    meets: "below";
    shared: 4;
  },
  {
    line: 2;
    date: "2026-08-18";
    name: "Too hot: on the wall by six";
    note: "";
    level: 19;
    side: "above";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-09-13";
    name: "Finger taped, again";
    note: "Doctor's orders: one of the easier ones.";
    level: 19;
    side: "above";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-10-10";
    name: "First 6b";
    note: "Bruno filmed his own shoes the whole time.";
    level: 19;
    side: "above";
    meets: "none";
  },
  {
    line: 2;
    date: "2026-11-14";
    name: "Chulilla";
    note: "";
    level: 25;
    side: "above right";
    meets: "below";
    shared: 4;
  },
  {
    line: 2;
    date: "2026-12-05";
    name: "A birthday party on my route";
    note: "Nine children, one cake, no apology.";
    level: 25;
    side: "high";
    meets: "none";
  },
  {
    line: 2;
    date: "2027-02-13";
    name: "Albarracín, booked";
    note: "Two beds. He snores, I have been warned by him.";
    level: 19;
    side: "above";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-01-20";
    name: "Passes inspection, somehow";
    note: "The inspector patted the roof. I think it was goodbye.";
    level: 33;
    side: "below";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-03-08";
    name: "The window stays down";
    note: "";
    level: 33;
    side: "above";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-04-18";
    name: "400 tiles to Manises";
    note: "The floor's whole left corner in the back seat, belted in.";
    level: 33;
    side: "above";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-05-09";
    name: "The window stays up";
    note: "";
    level: 33;
    side: "below";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-06-27";
    name: "Fan belt made of tights";
    note: "Mine. It held for 60 kilometers.";
    level: 33;
    side: "below left";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-07-19";
    name: "Picnic on the hood";
    note: "The hood kept the tortilla warm.";
    level: 33;
    side: "below";
    meets: "none";
  },
  {
    line: 3;
    date: "2026-08-21";
    name: "Terminus: 287,412 km";
    note:
      "It stopped on the hill above Teruel and did not want to be pushed. We took the plate and the mix tape.";
    level: 27;
    side: "below right";
    meets: "above";
    shared: 4;
    picture: "clio";
  },
  {
    line: 4;
    date: "2026-01-03";
    name: "Ice rink, both on the floor";
    note: "We let go of the rail at the same time. That was the plan.";
    level: 26;
    side: "below right";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-01-17";
    name: "Montanejos";
    note: "You held the rope and a novel.";
    level: 26;
    side: "none";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-01-25";
    name: "Eleven days of soup";
    note: "You left it on the mat and rang. I never got to the door in time.";
    level: 26;
    side: "below right";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-02-02";
    name: "Borrows my drill";
    note: "For one shelf.";
    level: 26;
    side: "above right";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-05-18";
    name: "The drill comes home";
    note: "You put it on the table and we both looked at it.";
    level: 26;
    side: "below left";
    meets: "none";
    closed: "";
  },
  {
    line: 4;
    date: "2026-05-23";
    name: "Horchata, two straws";
    note: "In Alboraia. Neither of us said it. We ordered again.";
    level: 26;
    side: "low";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-06-06";
    name: "Albarracín";
    note: "Your tent, my pegs.";
    level: 26;
    side: "none";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-06-14";
    name: "His sofa, third floor";
    note: "It is still on the second.";
    level: 26;
    side: "below left";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-06-23";
    name: "San Juan, five in the morning";
    note: "We each threw something in the fire and did not say what.";
    level: 26;
    side: "low";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-07-04";
    name: "Paella, burnt on purpose";
    note: "You explained the crust for an hour.";
    level: 26;
    side: "below";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-07-11";
    name: "Penyal d'Ifac";
    note: "You said the gull looked like my boss.";
    level: 26;
    side: "none";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-07-18";
    name: "Midnight swim";
    note: "Your keys are still in there.";
    level: 26;
    side: "low";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-07-26";
    name: "Lost in the furniture shop";
    note: "Three hours. We bought a lamp and a plant that was not for sale.";
    level: 26;
    side: "below";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-08-08";
    name: "Cádiz by night bus";
    note: "You slept on my shoulder from Linares to Jerez.";
    level: 26;
    side: "above";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-08-21";
    name: "The Clio gives up";
    note:
      "You carried the spare wheel for 4 km. There was nothing to put it on.";
    level: 26;
    side: "high";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-09-05";
    name: "Karaoke, same song twice";
    note: "";
    level: 26;
    side: "above";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-09-21";
    name: "Drove me to the dentist";
    note: "You waited with the engine running and a bag of churros.";
    level: 26;
    side: "high";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-10-05";
    name: "Dentist again";
    note: "You never asked why a dentist has four floors.";
    level: 26;
    side: "above";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-10-25";
    name: "Clocks go back";
    note: "We stayed for the extra hour.";
    level: 26;
    side: "below right";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-11-14";
    name: "Chulilla";
    note: "You led the last pitch. I read the novel.";
    level: 26;
    side: "none";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-11-28";
    name: "His mother's croquettes";
    note: "She gave me the recipe. You have been asking for it since 2009.";
    level: 26;
    side: "below";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-12-12";
    name: "A tree on the metro";
    note: "Line 5, rush hour. It got a seat.";
    level: 26;
    side: "low";
    meets: "none";
  },
  {
    line: 4;
    date: "2026-12-22";
    name: "Lottery: 5 euros back";
    note: "We spent 40 on tickets and dinner on the 5.";
    level: 26;
    side: "below";
    meets: "none";
  },
  {
    line: 4;
    date: "2027-01-16";
    name: "Give back his casserole";
    note: "";
    level: 26;
    side: "below";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-01-12";
    name: "A floor in 61 crates";
    note:
      "Hydraulic tiles from a pharmacy, 1912. Somebody numbered them in pencil, and then somebody mopped.";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-02-09";
    name: "Piece 1 of 412";
    note: "";
    level: 40;
    side: "below";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-03-02";
    name: "Piece 97 is missing";
    note: "We counted twice, then we counted the counters.";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-03-12";
    name: "Suspect: the courier";
    note: "";
    level: 40;
    side: "below";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-04-18";
    name: "Test tiles to Manises";
    note: "";
    level: 34;
    side: "none";
    meets: "above";
    shared: 3;
  },
  {
    line: 5;
    date: "2026-05-26";
    name: "Paco saw nothing";
    note: "He said it before I asked.";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-06-17";
    name: "We fake piece 97";
    note: "It is good. That is the sad part.";
    level: 40;
    side: "below";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-07-17";
    name: "Closed for August";
    note: "";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-09-01";
    name: "Kiln two explodes";
    note: "No one hurt. One eyebrow.";
    level: 40;
    side: "below";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-10-22";
    name: "Piece 97, in Paco's coat";
    note: "It was his winter coat. In March it was still cold.";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-11-19";
    name: "The floor is whole";
    note: "Real 97 in, false 97 on my desk.";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2026-12-18";
    name: "Opening night: all look up";
    note: "Three hundred people admired the ceiling.";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 5;
    date: "2027-01-11";
    name: "Floor number two";
    note: "";
    level: 40;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-02-21";
    name: "I buy a trombone";
    note: "I went out for a lamp.";
    level: 5;
    side: "low";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-03-01";
    name: "The neighbor knocks";
    note: "";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-03-19";
    name: "Fallas, back row";
    note: "I know four notes. The march has five.";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-04-24";
    name: "The neighbor knocks again";
    note: "With his shoe, by the sound of it.";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-06-04";
    name: "One whole song";
    note: "";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-07-08";
    name: "The neighbor makes a request";
    note: "'Anything else.'";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-09-24";
    name: "The neighbor owns a clarinet";
    note: "He had been waiting for me to be worth it.";
    level: 5;
    side: "high";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-10-04";
    name: "Happy Birthday in B flat";
    note: "For my mother. She conducted with a fork.";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-11-12";
    name: "Now the floor below knocks";
    note: "We play louder.";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2026-12-17";
    name: "First concert, nine people";
    note: "Eight of them live in the building.";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 6;
    date: "2027-03-19";
    name: "Fallas, front row";
    note: "";
    level: 5;
    side: "above";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-01-29";
    name: "A number I don't like";
    note: "";
    level: 47;
    side: "high";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-02-12";
    name: "More blood";
    note: "";
    level: 47;
    side: "below";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-03-11";
    name: "Have told nobody";
    note: "I stopped picking up. It was easier than lying to him.";
    level: 47;
    side: "above";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-04-21";
    name: "The plant is plastic";
    note: "Waiting room 4. I checked it with a fingernail.";
    level: 47;
    side: "above";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-05-15";
    name: "Told someone";
    note: "Myself, aloud, in the car. Then I went to buy horchata.";
    level: 47;
    side: "above";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-06-10";
    name: "One blue pill";
    note: "";
    level: 47;
    side: "above";
    meets: "none";
  },
  {
    line: 7;
    date: "2026-09-21";
    name: "First scan";
    note: "He thinks it is the dentist.";
    level: 27;
    side: "below right";
    meets: "above";
    shared: 4;
  },
  {
    line: 7;
    date: "2026-10-05";
    name: "Second scan";
    note: "";
    level: 27;
    side: "none";
    meets: "above";
    shared: 4;
  },
  {
    line: 7;
    date: "2026-11-03";
    name: "It is nothing";
    note: "She said it twice, because I asked her to.";
    level: 32;
    side: "right";
    meets: "none";
  },
]>;
