/** An invented family. Nell is in the middle when the page opens. */

export type StartingPeople = [
  { id: 1; name: "Nell Adair"; born: 2014; parentA: 3; parentB: 4 },
  { id: 2; name: "Milo Adair"; born: 2017; parentA: 3; parentB: 4 },
  { id: 3; name: "Tomas Adair"; born: 1980; parentA: 5; parentB: 6 },
  { id: 4; name: "Ines Marrow"; born: 1983; parentA: 7; parentB: 0 },
  { id: 5; name: "Bruno Adair"; born: 1949; parentA: 8; parentB: 0 },
  { id: 6; name: "Odile Weiss"; born: 1952; parentA: 9; parentB: 10 },
  { id: 7; name: "Greta Marrow"; born: 1955; parentA: 11; parentB: 12 },
  { id: 8; name: "Agnes Adair"; born: 1920; parentA: 0; parentB: 0 },
  { id: 9; name: "Emil Weiss"; born: 1921; parentA: 0; parentB: 0 },
  { id: 10; name: "Pauline Weiss"; born: 1926; parentA: 0; parentB: 0 },
  { id: 11; name: "Karl Lund"; born: 1925; parentA: 0; parentB: 0 },
  { id: 12; name: "Hanne Lund"; born: 1929; parentA: 0; parentB: 0 },
  { id: 13; name: "Rosalind Pike"; born: 1979; parentA: 0; parentB: 0 },
  { id: 14; name: "Jonas Adair"; born: 2006; parentA: 3; parentB: 13 },
  { id: 15; name: "Sunniva Marrow"; born: 1986; parentA: 7; parentB: 0 },
];

/** Tomas was with Rosalind before he met Ines. */
export type StartingCouples = [
  { a: 3; b: 13 },
  { a: 3; b: 4 },
  { a: 5; b: 6 },
  { a: 9; b: 10 },
  { a: 11; b: 12 },
];
