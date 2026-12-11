export default function duplicate(values: number[]) {
  return values.flatMap((value) => [value, value]);
}
