/** @jsxImportSource @commonfabric/native-ui */
import { bundle, select } from "@commonfabric/native-ui/jsx-runtime";
interface View {
  stars: { number: number; count: number; title: string }[];
  selected: number;
}

export const constellation = (view: View) => (
  <gpu-surface
    key="constellation"
    style={bundle("design.json")}
    size={342}
    text="Explore discussions"
  >
    {view.stars.map((item) => (
      <gpu-point
        action={select}
        value={item.number}
        size={item.count}
        style={item.number === view.selected ? "active" : "normal"}
        text={item.title}
        key={"top/" + String(item.number) + " · " +
          (item.count === 1 ? "1 reply" : String(item.count) + " replies")}
      />
    ))}
  </gpu-surface>
);
