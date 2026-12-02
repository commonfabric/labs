/**
 * A counter and a row of people, for a client of `protocol.md` to draw:
 * stacks, text, a button whose handler writes, and one tag a native client
 * draws in its own way.
 */
import {
  action,
  Default,
  pattern,
  UI,
  type VNode,
  Writable,
} from "commonfabric";

export default pattern<
  { count?: Writable<number | Default<0>> },
  { [UI]: VNode; count: number }
>(({ count }) => {
  const press = action(() => count.increment(1));
  return {
    [UI]: (
      <cf-vstack gap="2">
        <cf-heading level={4}>Presses</cf-heading>
        <div>{count}</div>
        <cf-button onClick={press}>Press</cf-button>
        {/* @ts-expect-error: the JSX types hold no weaver-* tag. */}
        <weaver-people names={["Ada", "Grace", "Hedy", "Radia"]} />
      </cf-vstack>
    ),
    count,
  };
});
