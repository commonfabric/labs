/** What is stored for a crop, and the crops that a new page starts with. */

/** What a person has done for a crop. */
export type Step = "sown" | "planted" | "harvested";

/**
 * One crop. The weeks are those of the garden year, and not weeks before or
 * after the frost, because a starting row cannot hold a negative number. So
 * week 12 is eight weeks before the last frost. Each "End" is the first week
 * that is too late.
 */
export interface Crop {
  name: string;
  color: string;

  /** Starts in pots in the house, and moves to the garden in week `plant`. */
  plant?: number;
  sow: number;
  sowEnd: number;
  pick: number;
  pickEnd: number;

  /** Whether the garden has it this year. */
  growing: boolean;

  /** The last step, and the day of sowing or of planting out. */
  step?: Step;
  since?: Temporal.PlainDate;
}

export type StartingCrops = [
  {
    name: "Peppers";
    color: "#e8b71a";
    sow: 10;
    sowEnd: 13;
    plant: 23;
    pick: 33;
    pickEnd: 42;
    growing: true;
  },
  {
    name: "Tomatoes";
    color: "#dd4a30";
    sow: 12;
    sowEnd: 15;
    plant: 22;
    pick: 31;
    pickEnd: 41;
    growing: true;
  },
  {
    name: "Kale";
    color: "#7fa08c";
    sow: 13;
    sowEnd: 16;
    plant: 18;
    pick: 26;
    pickEnd: 52;
    growing: true;
  },
  {
    name: "Peas";
    color: "#a9d65f";
    sow: 14;
    sowEnd: 19;
    pick: 25;
    pickEnd: 31;
    growing: true;
  },
  {
    name: "Spinach";
    color: "#4fa866";
    sow: 14;
    sowEnd: 18;
    pick: 21;
    pickEnd: 26;
    growing: true;
  },
  {
    name: "Radishes";
    color: "#e4567e";
    sow: 16;
    sowEnd: 26;
    pick: 21;
    pickEnd: 31;
    growing: true;
  },
  {
    name: "Lettuce";
    color: "#c3de74";
    sow: 16;
    sowEnd: 24;
    pick: 24;
    pickEnd: 32;
    growing: true;
  },
  {
    name: "Beetroot";
    color: "#b8446f";
    sow: 16;
    sowEnd: 28;
    pick: 26;
    pickEnd: 40;
    growing: true;
  },
  {
    name: "Carrots";
    color: "#f08c2e";
    sow: 17;
    sowEnd: 29;
    pick: 29;
    pickEnd: 44;
    growing: true;
  },
  {
    name: "Pumpkins";
    color: "#f2a03d";
    sow: 17;
    sowEnd: 20;
    plant: 22;
    pick: 34;
    pickEnd: 39;
    growing: true;
  },
  {
    name: "Green beans";
    color: "#7cbf4a";
    sow: 21;
    sowEnd: 29;
    pick: 29;
    pickEnd: 38;
    growing: true;
  },
  {
    name: "Zucchini";
    color: "#9ab84a";
    sow: 22;
    sowEnd: 26;
    pick: 30;
    pickEnd: 40;
    growing: true;
  },
];
