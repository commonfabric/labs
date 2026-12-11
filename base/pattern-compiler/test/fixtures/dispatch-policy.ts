type Units = number;

function hasCapacity(units: Units, minimum: Units): boolean {
  return units >= minimum;
}

export function mayDispatch(enabled: boolean, units: Units): boolean {
  if (enabled === false) return false;
  return hasCapacity(units, 2);
}

export const remainingAfterDispatch = (units: Units): Units => units - 2;
