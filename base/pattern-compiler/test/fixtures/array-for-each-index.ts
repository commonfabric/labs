export default function weightedSum(values: number[]) {
  let total = 0;
  values.forEach((value, index) => {
    total += value * index;
  });
  return total;
}
