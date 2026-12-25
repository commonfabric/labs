import {
  type CurrentPrincipal,
  type InstanceRef,
  pattern,
  type PatternState,
  type Principal,
  type RequiresIntegrity,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

interface Taster {
  principal: Principal;
  name: string;
}
type Mine = RequiresIntegrity<
  Taster,
  readonly [{ kind: "represents-principal"; subject: CurrentPrincipal }]
>;
interface Chooser {
  label: string;
}
interface Input {
  taster?: Wish<Mine, "home", "taster">;
  chooser: Wish<InstanceRef<Chooser>, "home", "tasterChooser">;
}

export default pattern((state: PatternState<Input>) => ({
  [UI]: state.taster === undefined
    ? <section>{state.chooser}</section>
    : <p>Tasting as {state.taster.name}</p>,
}));
