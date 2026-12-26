/**
 * The path of the total solar eclipse of 2 August 2027, from Cádiz to the
 * Horn of Africa. Times are seconds since midnight UTC.
 *
 * The times of the towns are the local ones in Wikipedia's article about the
 * eclipse, turned into UTC. The distances run along the central line of
 * NASA's path table and count from Cádiz.
 */

/** 2 August 2027, counted in days from 1 January 1970. */
export const ECLIPSE_DAY = 21032;
/** 08:40 UTC, before the shadow reaches Cádiz. */
export const FIRST = 31200;
/** 11:05 UTC, after it has left Bosaso. */
export const LAST = 39900;

export interface Town {
  name: string;
  /** Kilometers along the path. */
  km: number;
  /** When the sun disappears, and when it comes back. */
  dark: number;
  light: number;
  /** Hours that the clocks there are ahead of UTC. */
  ahead: number;
}

export function towns(): Town[] {
  return [
    { name: "Cádiz", km: 0, dark: 31529, light: 31705, ahead: 2 },
    { name: "Tangier", km: 41, dark: 31487, light: 31778, ahead: 1 },
    { name: "Gibraltar", km: 83, dark: 31539, light: 31807, ahead: 2 },
    { name: "Ceuta", km: 83, dark: 31526, light: 31815, ahead: 2 },
    { name: "Marbella", km: 124, dark: 31613, light: 31814, ahead: 2 },
    { name: "Málaga", km: 173, dark: 31692, light: 31809, ahead: 2 },
    { name: "Melilla", km: 295, dark: 31699, light: 31973, ahead: 2 },
    { name: "Oran", km: 503, dark: 31870, light: 32178, ahead: 1 },
    { name: "M’Sila", km: 968, dark: 32289, light: 32612, ahead: 1 },
    { name: "Kasserine", km: 1363, dark: 32734, light: 33062, ahead: 1 },
    { name: "Gafsa", km: 1368, dark: 32749, light: 33058, ahead: 1 },
    { name: "Gabès", km: 1507, dark: 32927, light: 33175, ahead: 1 },
    { name: "Sfax", km: 1542, dark: 32934, light: 33275, ahead: 1 },
    { name: "Houmt Souk", km: 1577, dark: 32992, light: 33275, ahead: 1 },
    { name: "Benghazi", km: 2453, dark: 34078, light: 34449, ahead: 2 },
    { name: "Siwa", km: 3067, dark: 34962, light: 35295, ahead: 3 },
    { name: "Minya", km: 3568, dark: 35736, light: 35991, ahead: 3 },
    { name: "Asyut", km: 3657, dark: 35823, light: 36190, ahead: 3 },
    { name: "Sohag", km: 3737, dark: 35926, light: 36309, ahead: 3 },
    { name: "Qena", km: 3845, dark: 36094, light: 36466, ahead: 3 },
    { name: "Luxor", km: 3869, dark: 36134, light: 36516, ahead: 3 },
    { name: "Edfu", km: 3938, dark: 36248, light: 36581, ahead: 3 },
    { name: "Jeddah", km: 4683, dark: 37341, light: 37694, ahead: 3 },
    { name: "Mecca", km: 4745, dark: 37446, light: 37756, ahead: 3 },
    { name: "Khamis Mushait", km: 5197, dark: 38081, light: 38441, ahead: 3 },
    { name: "Sanaa", km: 5533, dark: 38655, light: 38814, ahead: 3 },
    { name: "Bosaso", km: 6232, dark: 39498, light: 39746, ahead: 3 },
  ];
}

function two(value: number): string {
  return value < 10 ? `0${value}` : `${value}`;
}

/** Such as "10:45". */
export function clockWords(second: number): string {
  const minutes = Math.floor(second / 60);
  return `${two(Math.floor(minutes / 60) % 24)}:${two(minutes % 60)}`;
}

/** Such as "10:45:29". */
export function exactWords(second: number): string {
  return `${clockWords(second)}:${two(Math.floor(second) % 60)}`;
}

/** Such as "34 minutes" or "20 seconds". */
export function spanWords(seconds: number): string {
  if (seconds < 120) return `${Math.max(0, Math.round(seconds))} seconds`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return `${minutes} minutes`;
  return `${Math.floor(minutes / 60)} hours and ${minutes % 60} minutes`;
}
