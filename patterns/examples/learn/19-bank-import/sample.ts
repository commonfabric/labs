/** An invented statement. It repeats two saved payments and has two bad lines. */
export function sampleStatement(): string {
  return `Date,Payee,Reference,Amount
2026-11-28,Halden Market,Card 4471,-61.35
2026-11-30,Blue Door Cafe,Card 4471,-9.80
2026-12-01,Alder Street Rent,December,"-1,150.00"
2026-12-02,Halden Market,Card 4471,-48.10
2026-12-03,"Ferro, Pizza & Wine",Table 6,-37.50
2026-12-05,City Bus,Ten rides,-24.00
2026-12-05,Blue Door Cafe,Card 4471,-4.20
2026-12-05,Blue Door Cafe,Card 4471,-4.20
2026-12-08,Northlight Power,Invoice 20817,-72.90
2026-12-09,"The ""Little"" Book Shop",Two gifts,-41.00
2026-12-11,Halden Market,Card 4471,-83.25
2026-12-32,Halden Market,Card 4471,-12.00
2026-12-14,Linden Pharmacy,Card 4471,-18.60
2026-12-15,Rooftop Cinema,2 tickets,-28.00
2026-12-18,Quill & Partners,Salary,"2,840.00"
2026-12-19,Halden Market,Card 4471,see receipt
2026-12-22,Halden Market,Card 4471,-112.40
2026-12-23,Coast Rail,Home for the holidays,-64.00
`;
}

/** The invented payments that are saved at the start. */
export type November = [
  {
    day: "2026-11-01";
    payee: "Alder Street Rent";
    spent: 115000;
    category: "Home";
  },
  {
    day: "2026-11-03";
    payee: "Halden Market";
    spent: 5420;
    category: "Groceries";
  },
  { day: "2026-11-06"; payee: "City Bus"; spent: 2400; category: "Transport" },
  {
    day: "2026-11-10";
    payee: "Northlight Power";
    spent: 6815;
    category: "Home";
  },
  {
    day: "2026-11-12";
    payee: "Halden Market";
    spent: 7790;
    category: "Groceries";
  },
  {
    day: "2026-11-14";
    payee: "Noodle Corner";
    spent: 2650;
    category: "Eating out";
  },
  {
    day: "2026-11-21";
    payee: "Linden Dentist";
    spent: 9500;
    category: "Health";
  },
  {
    day: "2026-11-28";
    payee: "Halden Market";
    spent: 6135;
    category: "Groceries";
  },
  {
    day: "2026-11-30";
    payee: "Blue Door Cafe";
    spent: 980;
    category: "Eating out";
  },
];
