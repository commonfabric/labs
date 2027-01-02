/**
 * The trip that is there at the start. A starting row can hold only plain
 * values, so the points in time are written in milliseconds since 1970. The
 * comments give the times on the clocks of the two cities.
 */
export type SpringTrip = [
  // Leaves on March 11, 21:00, arrives on March 11, 09:10.
  {
    kind: "Flight";
    from: "Tokyo";
    leaves: 1804766400000;
    to: "Honolulu";
    lands: 1804792200000;
  },
  // Leaves on March 12, 13:00, arrives on March 12, 20:05.
  {
    kind: "Flight";
    from: "Honolulu";
    leaves: 1804892400000;
    to: "San Francisco";
    lands: 1804910700000;
  },
  // Leaves on March 13, 22:00, arrives on March 14, 15:40.
  {
    kind: "Train";
    from: "San Francisco";
    leaves: 1805004000000;
    to: "Portland";
    lands: 1805064000000;
  },
  // Leaves on March 17, 13:20, arrives on March 18, 16:00.
  {
    kind: "Flight";
    from: "Portland";
    leaves: 1805314800000;
    to: "Tokyo";
    lands: 1805353200000;
  },
];
