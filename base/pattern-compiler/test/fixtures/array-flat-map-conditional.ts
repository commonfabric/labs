export default function select(values: number[]) {
  return values.flatMap((value, index) => value > 2 ? [index, value] : []);
}
