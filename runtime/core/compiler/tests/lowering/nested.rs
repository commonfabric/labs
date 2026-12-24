use super::flow;
use commonfabric_core_ir::plan::{
    ExecutablePlan, FunctionId, InstructionSite, LabelExpr, LabelTarget,
};

pub const HANDLER: &str = r#"import {handler, pattern, type PatternState} from '@commonfabric/pattern-language';
type State = { flag: boolean; out: boolean };
const run = handler<void, State>((_, s) => {
  let b: boolean = true;
  for (const i of [1, 2]) {
    let x: boolean = false;
    for (const j of [1, 2]) {
      s.out = x;
      if (b) {
        b = s.flag;
      }
      x = true;
    }
  }
});
export default pattern((s: PatternState<State>) => ({ run: run(s) }));"#;

pub fn check_write<'a>(flows: &[flow::Verdict], plan: &'a ExecutablePlan) -> &'a LabelExpr {
    let write = flows.iter().find(|f| f.sink == "write to out").unwrap();
    let site = InstructionSite {
        function: FunctionId(write.function),
        block_path: write.block_path.clone(),
        instruction: write.instruction,
    };
    // The second pass writes after the first one tested `b`.
    for trace in [&write.value, &write.branch] {
        let reads = trace.iter().map(|i| (i.read.as_str(), i.dynamic));
        assert_eq!(reads.collect::<Vec<_>>(), [("flag", false)]);
    }
    assert_eq!(write.decision, flow::Decision::Allowed);
    &plan.labels[&LabelTarget::SinkValue { site }]
}
