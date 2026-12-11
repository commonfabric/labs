export default function sum(values: number[]) {
  let total = 0;
  values.forEach((value) => {
    total += value;
  });
  return total;
}
