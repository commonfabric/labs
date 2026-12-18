/** @jsxRuntime classic */
/** @jsx React.createElement */
// @deno-types="npm:@types/react@19.2.18"
// deno-lint-ignore no-external-import
import React from "npm:react@19.2.8";
// @deno-types="npm:@types/react-dom@19.2.5/client.d.ts"
// deno-lint-ignore no-external-import
import { createRoot } from "npm:react-dom@19.2.8/client";
// @ts-types="npm:@xyflow/react@12.11.5"
import {
  applyNodeChanges,
  Background,
  Controls,
  type Edge,
  Handle,
  MarkerType,
  MiniMap,
  type Node,
  type NodeChange,
  type NodeProps,
  Position,
  ReactFlow,
} from "./flow.cjs";

import { connect } from "@commonfabric/pattern-language/guest";
import { commit, showFailure, startScene } from "../guest-actions.mts";
import type { Contract } from "./contract.ts";

import {
  DEFAULT_INPUT,
  DEFAULT_STATE,
  type GateOperator,
  type IframeOutputData,
  type IframeStateData,
  machineEdgeId,
  type MachineNode,
  type MachineNodeKind,
  type MachineParameters,
  type MachinePosition,
} from "./model-types.mts";
import {
  type CanvasReactRuntime,
  createMachineCanvas,
  type MachineCanvasProps,
} from "./machine-canvas.mts";
import * as model from "./model.mts";

connect<Contract>().then(async (conn) => {
  const { inputs, verbs } = conn;
  if (inputs.started === false) await startScene(verbs.start);

  function machine(): IframeStateData {
    if (!inputs.started) return DEFAULT_STATE;
    return {
      nodes: (inputs.nodes ?? []).map((
        { id, kind, label, x, y, operator, ...parameters },
      ) => ({
        id,
        label,
        kind: kind as MachineNodeKind,
        position: { x, y },
        parameters: { ...parameters, operator: operator as GateOperator },
      })),
      edges: [...inputs.edges ?? []],
      disabledEdges: {},
    };
  }
  function preferences(): IframeOutputData {
    return {
      selectedNodeId: inputs.selected || null,
      simulationTick: inputs.tick ?? 3,
      showSignals: inputs.signals ?? true,
    };
  }
  function part(id: string) {
    const node = inputs.nodes?.find((n) => n.id === id);
    if (!node) throw new Error("Module unavailable.");
    return conn.rowId(node);
  }
  const KIND_LABELS: Record<MachineNodeKind, string> = {
    sensor: "Sensor",
    gate: "Gate",
    delay: "Delay",
    transformer: "Transformer",
    actuator: "Actuator",
  };

  const KIND_ICONS: Record<MachineNodeKind, string> = {
    sensor: "◉",
    gate: "◇",
    delay: "◷",
    transformer: "⌁",
    actuator: "✦",
  };

  const KIND_COLORS: Record<MachineNodeKind, string> = {
    sensor: "#55d6be",
    gate: "#a78bfa",
    delay: "#f4bf63",
    transformer: "#5ea8ff",
    actuator: "#ff6b8a",
  };

  type NodeViewData = {
    node: MachineNode;
    signal: model.SignalPresentation;
    disabled: boolean;
    updateParameter<K extends keyof MachineParameters>(
      nodeId: string,
      key: K,
      value: MachineParameters[K],
    ): Promise<boolean>;
  };

  type MachineFlowNode = Node<NodeViewData, MachineNodeKind>;

  function defaultParameters(kind: MachineNodeKind): MachineParameters {
    return {
      active: kind === "sensor",
      strength: 1,
      operator: "and",
      delaySteps: 1,
      gain: 1,
      offset: 0,
      threshold: 0.6,
    };
  }

  function NumberParameter({
    data: { node, disabled, updateParameter },
    name,
    label,
    min,
    max,
    step,
  }: {
    data: NodeViewData;
    name: "strength" | "delaySteps" | "gain" | "offset" | "threshold";
    label: string;
    min: number;
    max: number;
    step: number;
  }) {
    const value = node.parameters[name];
    const [draft, setDraft] = React.useState(String(value));
    const editing = React.useRef(false);

    React.useEffect(() => {
      if (!editing.current) setDraft(String(value));
    }, [value]);

    const commit = () => {
      editing.current = false;
      const parsed = Number(draft);
      const next = Number.isFinite(parsed)
        ? Math.min(max, Math.max(min, parsed))
        : value;
      setDraft(String(next));
      if (next !== value) void updateParameter(node.id, name, next);
    };

    return (
      <label className="parameter-row">
        <span>{label}</span>
        <input
          className="nodrag nopan"
          data-param={name}
          type="number"
          value={draft}
          min={min}
          max={max}
          step={step}
          disabled={disabled}
          onFocus={() => editing.current = true}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
          }}
        />
      </label>
    );
  }

  function NodeFrame({
    id,
    data,
    children,
    hasInput = true,
    hasOutput = true,
  }: NodeProps<MachineFlowNode> & {
    children: React.ReactNode;
    hasInput?: boolean;
    hasOutput?: boolean;
  }) {
    const active = data.signal.highlighted;
    return (
      <article
        className={`machine-node machine-node--${data.node.kind} ${
          active ? "is-active" : ""
        }`}
        data-node-id={id}
        data-node-kind={data.node.kind}
        data-signal={data.signal.semantic.toFixed(2)}
      >
        {hasInput && (
          <Handle
            id="input"
            type="target"
            position={Position.Left}
            isConnectable={!data.disabled}
          />
        )}
        <header>
          <span className="node-icon" aria-hidden="true">
            {KIND_ICONS[data.node.kind]}
          </span>
          <span>
            <small>{KIND_LABELS[data.node.kind]}</small>
            <strong>{data.node.label}</strong>
          </span>
          <output aria-label={`${data.node.label} signal`}>
            {data.signal.label}
          </output>
        </header>
        <div {...model.nodeControlBoundaryProps()}>{children}</div>
        {hasOutput && (
          <Handle
            id="output"
            type="source"
            position={Position.Right}
            isConnectable={!data.disabled}
          />
        )}
      </article>
    );
  }

  function SensorNode(props: NodeProps<MachineFlowNode>) {
    const { node, disabled, updateParameter } = props.data;
    return (
      <NodeFrame {...props} hasInput={false}>
        <button
          className="sensor-toggle nodrag nopan"
          type="button"
          data-param="active"
          aria-pressed={node.parameters.active}
          disabled={disabled}
          onClick={() =>
            void updateParameter(
              node.id,
              "active",
              !node.parameters.active,
            )}
        >
          {node.parameters.active ? "Emitting" : "Dormant"}
        </button>
        <NumberParameter
          data={props.data}
          name="strength"
          label="Strength"
          min={0}
          max={1}
          step={0.05}
        />
      </NodeFrame>
    );
  }

  function GateNode(props: NodeProps<MachineFlowNode>) {
    const { node, disabled, updateParameter } = props.data;
    return (
      <NodeFrame {...props}>
        <label className="parameter-row">
          <span>Logic</span>
          <select
            className="nodrag nopan"
            data-param="operator"
            value={node.parameters.operator}
            disabled={disabled}
            onChange={(event) =>
              void updateParameter(
                node.id,
                "operator",
                event.currentTarget.value as GateOperator,
              )}
          >
            <option value="and">AND</option>
            <option value="or">OR</option>
            <option value="xor">XOR</option>
          </select>
        </label>
      </NodeFrame>
    );
  }

  function DelayNode(props: NodeProps<MachineFlowNode>) {
    return (
      <NodeFrame {...props}>
        <NumberParameter
          data={props.data}
          name="delaySteps"
          label="Ticks"
          min={1}
          max={8}
          step={1}
        />
      </NodeFrame>
    );
  }

  function TransformerNode(props: NodeProps<MachineFlowNode>) {
    return (
      <NodeFrame {...props}>
        <NumberParameter
          data={props.data}
          name="gain"
          label="Gain"
          min={-2}
          max={3}
          step={0.1}
        />
        <NumberParameter
          data={props.data}
          name="offset"
          label="Offset"
          min={-1}
          max={1}
          step={0.05}
        />
      </NodeFrame>
    );
  }

  function ActuatorNode(props: NodeProps<MachineFlowNode>) {
    const { node } = props.data;
    return (
      <NodeFrame {...props} hasOutput={false}>
        <NumberParameter
          data={props.data}
          name="threshold"
          label="Trigger"
          min={0}
          max={1}
          step={0.05}
        />
        <p className="actuator-state">
          {model.isActuatorFiring(node, props.data.signal.semantic)
            ? "Launched!"
            : "Standing by"}
        </p>
      </NodeFrame>
    );
  }

  const NODE_TYPES = {
    sensor: SensorNode,
    gate: GateNode,
    delay: DelayNode,
    transformer: TransformerNode,
    actuator: ActuatorNode,
  };

  const MachineCanvas = createMachineCanvas<MachineFlowNode>(
    React as unknown as CanvasReactRuntime,
    {
      ReactFlow,
      Background,
      Controls,
      MiniMap,
      applyNodeChanges: (changes, nodes) =>
        applyNodeChanges(
          changes as NodeChange<MachineFlowNode>[],
          nodes,
        ),
    },
    NODE_TYPES,
    KIND_COLORS,
  ) as React.ComponentType<
    MachineCanvasProps<MachineFlowNode>
  >;

  function App() {
    const inputValue = DEFAULT_INPUT;
    const stateValue = machine();
    const outputValue = preferences();
    const [actionError, setActionError] = React.useState<Error>();
    const [pending, setPending] = React.useState(false);
    const [busyNodeCounts, setBusyNodeCounts] = React.useState<
      Readonly<Record<string, number>>
    >({});
    const [connectSource, setConnectSource] = React.useState("");
    const [connectTarget, setConnectTarget] = React.useState("");
    const actionRunner = React.useRef(model.createActionRunner({
      setGlobalPending: setPending,
      setActionError,
      setBusyNodeCounts,
    })).current;
    const selectionRequestTracker = React.useRef(
      model.createSelectionRequestTracker(null),
    );

    const runAction = actionRunner.run;
    const runNodeAction = actionRunner.runNode;
    const runQuietAction = actionRunner.runQuiet;

    const updateParameter = React.useCallback(
      <K extends keyof MachineParameters>(
        nodeId: string,
        key: K,
        value: MachineParameters[K],
      ) =>
        runNodeAction(nodeId, async () => {
          await commit(
            verbs.parameter({
              part: part(nodeId),
              key,
              active: value === true,
              operator: typeof value === "string" ? value : "and",
              amount: typeof value === "number" ? value : 0,
            }),
          );
        }),
      [runNodeAction],
    );

    const persistPosition = React.useCallback(
      async (nodeId: string, position: MachinePosition) => {
        const succeeded = await runQuietAction(async () => {
          await commit(verbs.move({ part: part(nodeId), ...position }));
        });
        if (!succeeded) return undefined;
        return machine().nodes.find((node) => node.id === nodeId)
          ?.position ?? position;
      },
      [runQuietAction],
    );

    const appendNode = React.useCallback(
      (kind: MachineNodeKind) =>
        runAction(async () => {
          const id = crypto.randomUUID();
          const presentation = model.machineNodePresentation(id);
          const node: MachineNode = {
            id,
            kind,
            label: `${KIND_LABELS[kind]} · ${presentation.code}`,
            position: presentation.position,
            parameters: defaultParameters(kind),
          };
          await commit(
            verbs.append({
              newId: id,
              kind,
              label: node.label,
              ...node.position,
              ...node.parameters,
            }),
          );
        }),
      [runAction],
    );

    const appendEdge = React.useCallback(
      (connection: { source: string | null; target: string | null }) =>
        runAction(async () => {
          const source = connection.source;
          const target = connection.target;
          if (!source || !target || source === target) {
            throw new Error("Choose two different modules to connect.");
          }
          const latest = machine();
          const edges = latest.edges;
          const edgeId = machineEdgeId(source, target);
          if (
            edges.some((edge) =>
              edge.source === source && edge.target === target
            )
          ) {
            throw new Error("Those modules are already connected.");
          }
          if (
            model.createsFeedbackCycle(
              model.canonicalizeMachineEdges(edges, latest.disabledEdges ?? {})
                .edges,
              source,
              target,
            )
          ) {
            throw new Error(
              "Feedback loops are not supported. Choose a downstream module.",
            );
          }
          await commit(verbs.wire({
            newId: edgeId,
            source,
            target,
          }));
        }),
      [runAction],
    );

    const disableEdge = React.useCallback(
      (edgeId: string) =>
        runAction(async () => {
          const wire = inputs.edges?.find((w) =>
            machineEdgeId(w.source, w.target) === edgeId
          );
          if (wire) await commit(verbs.disconnect({ wire: conn.rowId(wire) }));
        }),
      [runAction],
    );

    const updatePreference = React.useCallback(
      <K extends keyof IframeOutputData>(
        key: K,
        update: (current: IframeOutputData[K]) => IframeOutputData[K],
      ) =>
        runAction(async () => {
          const next = update(preferences()[key]);
          if (key === "simulationTick") {
            await commit(verbs.step({ tick: Number(next) }));
          } else if (key === "showSignals") {
            await commit(verbs.show({ signals: Boolean(next) }));
          } else await commit(verbs.select({ id: String(next ?? "") }));
        }),
      [runAction],
    );

    const tracker = selectionRequestTracker.current;
    const selectedId = outputValue?.selectedNodeId ?? null;
    React.useEffect(() => tracker.reconcile(selectedId), [selectedId, tracker]);
    const canonicalEdges = model.canonicalizeMachineEdges(
      stateValue.edges,
      stateValue.disabledEdges,
    );
    const machineState: IframeStateData = {
      ...stateValue,
      edges: canonicalEdges.edges,
    };
    const signals = model.evaluateSignals(
      machineState,
      outputValue.simulationTick,
    );
    const flowNodes: MachineFlowNode[] = stateValue.nodes.map((node) => ({
      id: node.id,
      type: node.kind,
      position: node.position,
      selected: outputValue.selectedNodeId === node.id,
      data: {
        node,
        signal: model.presentSignal(
          signals.get(node.id) ?? 0,
          outputValue.showSignals,
        ),
        disabled: (busyNodeCounts[node.id] ?? 0) > 0,
        updateParameter,
      },
      draggable: true,
      connectable: true,
      deletable: false,
      ariaLabel: `${KIND_LABELS[node.kind]}: ${node.label}`,
    }));
    const flowEdges: Edge[] = machineState.edges.map((edge) => {
      const signal = model.presentSignal(
        signals.get(edge.source) ?? 0,
        outputValue.showSignals,
      );
      const active = signal.highlighted;
      return {
        ...edge,
        type: "smoothstep",
        animated: active,
        markerEnd: {
          type: MarkerType.ArrowClosed,
          color: active ? "#b7ffea" : "#546279",
        },
        style: {
          stroke: active ? "#b7ffea" : "#546279",
          strokeWidth: active ? 3 : 1.5,
        },
        label: outputValue.showSignals ? signal.label : undefined,
        labelStyle: { fill: "#c7d3e6", fontWeight: 700, fontSize: 10 },
        labelBgStyle: { fill: "#111827", fillOpacity: 0.88 },
        labelBgPadding: [4, 2] as [number, number],
        labelBgBorderRadius: 4,
        selectable: false,
        deletable: false,
      };
    }).concat(canonicalEdges.suppressed.map((edge) => ({
      ...edge,
      type: "smoothstep",
      animated: false,
      markerEnd: {
        type: MarkerType.ArrowClosed,
        color: "#ff8f9f",
      },
      style: {
        stroke: "#ff8f9f",
        strokeDasharray: "7 5",
        strokeWidth: 2,
      },
      label: "Feedback conflict",
      labelStyle: { fill: "#ffd3da", fontWeight: 700, fontSize: 10 },
      labelBgStyle: { fill: "#37151d", fillOpacity: 0.92 },
      labelBgPadding: [4, 2] as [number, number],
      labelBgBorderRadius: 4,
      selectable: false,
      deletable: false,
    })));

    const selected = stateValue.nodes.find(
      (node) => node.id === outputValue.selectedNodeId,
    );
    const activeActuators = stateValue.nodes.filter((node) =>
      model.isActuatorFiring(node, signals.get(node.id) ?? 0)
    ).length;

    return (
      <main className="machine-app" data-testid="impossible-machine">
        <header className="app-header">
          <div>
            <p className="eyebrow">Shared workshop · Fabric is authoritative</p>
            <h1>{inputValue.title}</h1>
            <p>{inputValue.subtitle}</p>
          </div>
          <div className="telemetry" aria-live="polite">
            <span>{stateValue.nodes.length} modules</span>
            <span>{machineState.edges.length} wires</span>
            <strong>{activeActuators} firing</strong>
          </div>
        </header>

        <section className="toolbar" aria-label="Machine controls">
          <div className="add-controls">
            <span>Add</span>
            {(Object.keys(KIND_LABELS) as MachineNodeKind[]).map((kind) => (
              <button
                type="button"
                key={kind}
                data-add-kind={kind}
                disabled={pending}
                onClick={() =>
                  void appendNode(kind)}
              >
                <span aria-hidden="true">{KIND_ICONS[kind]}</span>
                {KIND_LABELS[kind]}
              </button>
            ))}
          </div>
          <div className="simulation-controls">
            <button
              type="button"
              data-action="previous-tick"
              aria-label="Previous simulation tick"
              disabled={pending || outputValue.simulationTick === 0}
              onClick={() =>
                void updatePreference(
                  "simulationTick",
                  (current) => Math.max(0, current - 1),
                )}
            >
              −
            </button>
            <output data-testid="simulation-tick">
              Tick {outputValue.simulationTick}
            </output>
            <button
              type="button"
              data-action="next-tick"
              aria-label="Next simulation tick"
              disabled={pending}
              onClick={() =>
                void updatePreference(
                  "simulationTick",
                  (current) => current + 1,
                )}
            >
              +
            </button>
            <button
              className={outputValue.showSignals ? "is-on" : ""}
              type="button"
              data-action="toggle-signals"
              aria-pressed={outputValue.showSignals}
              disabled={pending}
              onClick={() =>
                void updatePreference("showSignals", (current) => !current)}
            >
              Signal glow
            </button>
          </div>
        </section>

        <section className="workspace">
          <div className="flow-shell" aria-label="Collaborative machine canvas">
            <MachineCanvas
              authoritativeNodes={flowNodes}
              authoritativeSelection={outputValue.selectedNodeId}
              edges={flowEdges}
              onNodeSelection={(nodeId) =>
                tracker.request(
                  nodeId,
                  (selectedNodeId) =>
                    updatePreference(
                      "selectedNodeId",
                      () => selectedNodeId,
                    ),
                )}
              onPositionCommit={persistPosition}
              onConnect={(connection) => void appendEdge(connection)}
            />
          </div>

          <aside className="inspector">
            <div>
              <p className="eyebrow">Personal view</p>
              <h2>{selected?.label ?? "Select a module"}</h2>
              <p>
                {selected
                  ? `${KIND_LABELS[selected.kind]} · ${
                    model.presentSignal(
                      signals.get(selected.id) ?? 0,
                      outputValue.showSignals,
                    ).label
                  } signal`
                  : "Selection, tick, and signal glow follow your user identity."}
              </p>
            </div>

            <div className="wire-builder">
              <h3>Accessible wire builder</h3>
              <label>
                From
                <select
                  className="nodrag"
                  data-wire="source"
                  value={connectSource}
                  disabled={pending}
                  onChange={(event) =>
                    setConnectSource(event.currentTarget.value)}
                >
                  <option value="">Choose module</option>
                  {stateValue.nodes.filter((node) => node.kind !== "actuator")
                    .map((node) => (
                      <option key={node.id} value={node.id}>
                        {node.label}
                      </option>
                    ))}
                </select>
              </label>
              <label>
                To
                <select
                  className="nodrag"
                  data-wire="target"
                  value={connectTarget}
                  disabled={pending}
                  onChange={(event) =>
                    setConnectTarget(event.currentTarget.value)}
                >
                  <option value="">Choose module</option>
                  {stateValue.nodes.filter((node) => node.kind !== "sensor")
                    .map((node) => (
                      <option key={node.id} value={node.id}>
                        {node.label}
                      </option>
                    ))}
                </select>
              </label>
              <button
                type="button"
                data-action="connect-modules"
                disabled={pending || !connectSource || !connectTarget}
                onClick={() =>
                  void appendEdge({
                    source: connectSource,
                    target: connectTarget,
                  })}
              >
                Connect modules
              </button>
            </div>

            {canonicalEdges.suppressed.length > 0 && (
              <div className="wire-conflicts">
                <h3>Feedback conflicts</h3>
                <p>
                  These dashed wires arrived concurrently with an established
                  route. Remove one to clear the shared conflict.
                </p>
                {canonicalEdges.suppressed.map((edge) => (
                  <button
                    type="button"
                    key={edge.id}
                    data-remove-wire={edge.id}
                    disabled={pending}
                    onClick={() => void disableEdge(edge.id)}
                  >
                    Remove {edge.source} → {edge.target}
                  </button>
                ))}
              </div>
            )}

            <div className="legend">
              <h3>Signal legend</h3>
              <p>
                <i className="pulse pulse--high" /> High ≥ 50%
              </p>
              <p>
                <i className="pulse" /> Low &lt; 50%
              </p>
              <p>Delay modules read an earlier tick.</p>
              <p>
                Feedback loops are rejected. Established wires retain priority,
                and concurrent conflicts remain visible until removed.
              </p>
            </div>
          </aside>
        </section>

        <footer>
          <span id="machine-status">
            {pending ? "Committing to Fabric…" : "All controls are live"}
          </span>
          {canonicalEdges.suppressed.length > 0 && (
            <span className="action-error" role="status">
              {canonicalEdges.suppressed.length} concurrent feedback{" "}
              {canonicalEdges
                  .suppressed.length === 1
                ? "wire is"
                : "wires are"} awaiting conflict resolution
            </span>
          )}
          {actionError && (
            <span className="action-error" role="alert">
              {actionError.message}
            </span>
          )}
        </footer>
      </main>
    );
  }

  const rootElement = document.querySelector<HTMLDivElement>("#root");
  if (!rootElement) {
    throw new Error("Impossible Machine root element is missing.");
  }
  const root = createRoot(rootElement);
  const render = () => root.render(<App />);
  render();
  conn.onChange(render);

  globalThis.addEventListener("pagehide", () => {
    root.unmount();
    conn.close();
  }, { once: true });
}).catch(showFailure);
