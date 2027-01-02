/** The rooms, the things that a new page starts with, and the floor plan. */

export type Room =
  | "Kitchen"
  | "Living room"
  | "Bathroom"
  | "Hall"
  | "Study"
  | "Bedroom"
  | "Cellar";

export interface Thing {
  name: string;
  room: Room;

  /** What a new one would cost, in whole dollars. */
  worth: number;

  /** Where the receipt is. Empty if nobody has found it yet. */
  receipt: string;
}

export type StartingThings = [
  {
    name: "Espresso machine";
    room: "Kitchen";
    worth: 480;
    receipt: "Blue folder, under K";
  },
  {
    name: "Cast iron pots, set of 3";
    room: "Kitchen";
    worth: 260;
    receipt: "";
  },
  {
    name: "Television, 55 inch";
    room: "Living room";
    worth: 890;
    receipt: "Mail from the shop, March 2025";
  },
  {
    name: "Gray sofa";
    room: "Living room";
    worth: 1450;
    receipt: "Blue folder, under L";
  },
  {
    name: "Grandma’s piano";
    room: "Living room";
    worth: 2800;
    receipt: "None. Letter from the tuner in the piano stool";
  },
  { name: "Washing machine"; room: "Bathroom"; worth: 640; receipt: "" },
  {
    name: "Laptop";
    room: "Study";
    worth: 1700;
    receipt: "Mail from the shop, August 2026";
  },
  { name: "Sewing machine"; room: "Study"; worth: 350; receipt: "" },
  {
    name: "Box spring bed";
    room: "Bedroom";
    worth: 1200;
    receipt: "Blue folder, under B";
  },
  {
    name: "Two bicycles";
    room: "Cellar";
    worth: 1900;
    receipt: "Taped inside the cellar door";
  },
];

/** The plan is 12 columns wide, and each of its three rows is full. */
function roomWidth(room: Room): number {
  switch (room) {
    case "Kitchen":
    case "Study":
    case "Cellar":
      return 5;
    case "Living room":
    case "Bedroom":
      return 7;
    case "Bathroom":
      return 4;
    case "Hall":
      return 3;
  }
}

export const planStyle =
  "display:grid;grid-template-columns:repeat(12, minmax(0, 1fr));grid-template-rows:7rem 5.5rem 7rem;border:5px solid var(--cf-theme-color-text);background-color:var(--cf-theme-color-surface)";

/** Every room draws its own walls. The open one has a colored floor. */
export function roomStyle(room: Room, open: boolean): string {
  const floor = open ? "primary-soft" : "surface";
  return `grid-column:span ${
    roomWidth(room)
  };position:relative;display:flex;flex-direction:column;align-items:flex-start;min-width:0;padding:0.5rem;border:1.5px solid var(--cf-theme-color-text);border-radius:0;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-${floor});font-family:inherit;font-size:0.8125rem;text-align:left;cursor:pointer`;
}

/** A gap in the upper wall. The rooms of the first row share one between them. */
export function doorStyle(room: Room): string {
  const gap =
    "background-color:var(--cf-theme-color-surface);position:absolute";
  switch (room) {
    case "Kitchen":
      return "display:none";
    case "Living room":
      return `${gap};left:-4px;bottom:0.75rem;width:6px;height:1.75rem`;
    default:
      return `${gap};top:-4px;right:0.75rem;width:1.75rem;height:6px`;
  }
}

/** Such as "$1,450". */
export function dollars(amount: number): string {
  const digits = String(amount);
  if (amount < 1000) return `$${digits}`;
  const end = `${digits.slice(-6, -3)},${digits.slice(-3)}`;
  return amount < 1000000 ? `$${end}` : `$${digits.slice(0, -6)},${end}`;
}

export const rowStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr) auto;gap:0 1rem;width:100%;padding:0.75rem 0;border:0;border-bottom:1px solid var(--cf-theme-color-border);border-radius:0;background:transparent;color:inherit;font-family:inherit;font-size:1rem;text-align:left;overflow-wrap:anywhere;cursor:pointer";

export const editStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem;padding:1rem;border-left:5px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-subtle)";

export const labelStyle = "display:grid;gap:0.25rem;font-size:0.875rem";

export const inputStyle =
  "box-sizing:border-box;width:100%;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:4px;background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text);font-size:1rem";

/** A missing receipt stands out. */
export function receiptStyle(receipt: string): string {
  const color = receipt === "" ? "primary" : "text-muted";
  return `grid-column:span 2;font-size:0.875rem;color:var(--cf-theme-color-${color})`;
}
