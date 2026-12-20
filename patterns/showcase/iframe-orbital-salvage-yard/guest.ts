import { connect } from "@commonfabric/pattern-language/guest";
import { commit, showFailure, startScene } from "../guest-actions.mts";
import type { Contract } from "./contract.ts";
import {
  DEFAULT_INPUT,
  DEFAULT_OUTPUT,
  DEFAULT_STATE,
  type IframeInputData,
  type IframeOutputData,
  type IframeStateData,
  moduleConnectors,
  type ModuleKind,
  type ModuleSnapClaim,
  type StationModule,
  type Vector3Tuple,
  type YardTool,
} from "./model-types.mts";
import {
  findBestSnap,
  findConnections,
  normalizeQuarterTurns,
  rotateVectorY,
  worldConnectors,
} from "./geometry.mts";
import {
  activeSnapClaims,
  applyModuleTransforms,
  canBeginDrag,
  createSalvageModule,
  dragDisposition,
  isBookmarked,
  markPointerCancelled,
  ownsDrag,
  resolveSnapClaims,
} from "./model.mts";

type DragState = {
  moduleId: string;
  pointerId: number;
  position: Vector3Tuple;
  moved: boolean;
};

connect<Contract>().then(async (conn) => {
  const { inputs, verbs } = conn;
  if (inputs.started === false) await startScene(verbs.start);

  function part(id: string) {
    const row = inputs.modules?.find((m) => m.id === id);
    if (!row) throw new Error("Module unavailable.");
    return conn.rowId(row);
  }
  function sync() {
    const rows = inputs.modules ?? [];
    stateValue = inputs.started
      ? {
        ...DEFAULT_STATE,
        modules: rows.map((m) => ({
          id: m.id,
          label: m.label,
          kind: m.kind as ModuleKind,
          color: [m.red, m.green, m.blue],
          transform: {
            position: [m.x, m.y, m.z],
            rotationQuarterTurns: m.turns,
          },
          connectors: moduleConnectors(m.kind as ModuleKind),
        })),
        snapClaims: Object.fromEntries(
          rows.filter((m) => m.claim).map(
            (m) => [m.id, {
              id: m.claim,
              movingConnectorId: m.connector,
              targetModuleId: m.target,
              targetConnectorId: m.lock,
              rotationQuarterTurns: m.turns,
            }],
          ),
        ),
      }
      : DEFAULT_STATE;
    outputValue = {
      preferredTool: inputs.tool as YardTool,
      accentColor: inputs.accent ?? DEFAULT_OUTPUT.accentColor,
      bookmarks: Object.fromEntries(
        (inputs.bookmarks ?? []).map((b) => [b.moduleId, true]),
      ),
    };
  }
  const canvas = required<HTMLCanvasElement>("#scene");
  const heading = required<HTMLHeadingElement>("h1");
  const subtitle = required<HTMLParagraphElement>(".subtitle");
  const moduleCount = required<HTMLElement>("#module-count");
  const jointCount = required<HTMLElement>("#joint-count");
  const cameraReadout = required<HTMLElement>("#camera-readout");
  const toolSelect = required<HTMLSelectElement>("#tool");
  const accentInput = required<HTMLInputElement>("#accent");
  const resetCameraButton = required<HTMLButtonElement>("#reset-camera");
  const selectedLabel = required<HTMLElement>("#selected-label");
  const selectedTransform = required<HTMLOutputElement>("#selected-transform");
  const rotateLeftButton = required<HTMLButtonElement>("#rotate-left");
  const rotateRightButton = required<HTMLButtonElement>("#rotate-right");
  const snapButton = required<HTMLButtonElement>("#snap");
  const bookmarkButton = required<HTMLButtonElement>("#bookmark");
  const moduleMirror = required<HTMLUListElement>("#module-mirror");
  const connectionMirror = required<HTMLUListElement>("#connection-mirror");
  const status = required<HTMLElement>("#yard-status");
  const alert = required<HTMLElement>("[role=alert]");

  const context = canvas.getContext("2d");
  if (!context) throw new Error("Canvas unavailable.");
  const ctx = context;
  let angle = 0.55;
  let zoom = 1;
  let scale = 1;
  let orbit: number | undefined;
  let starSeed = 17;
  const targets: { id: string; path: Path2D }[] = [];
  const inputValue: Readonly<IframeInputData> = DEFAULT_INPUT;
  let stateValue: Readonly<IframeStateData> = DEFAULT_STATE;
  let outputValue: Readonly<IframeOutputData> = DEFAULT_OUTPUT;
  let hydrated = false;
  let pendingAction: string | undefined;
  let selectedModuleId: string | null = null;
  let selectionAwaitingModuleId: string | undefined;
  let drag: DragState | undefined;
  const cancelledPointers = new Set<number>();
  let actionTail = Promise.resolve();
  const abort = new AbortController();
  const { signal } = abort;

  function required<T extends Element>(selector: string): T {
    const element = document.querySelector<T>(selector);
    if (!element) throw new Error(`Missing required element ${selector}.`);
    return element;
  }

  function randomUnit(): number {
    starSeed = (Math.imul(starSeed, 1_664_525) + 1_013_904_223) >>> 0;
    return starSeed / 0x1_0000_0000;
  }

  function showError(cause: unknown): void {
    const error = cause instanceof Error ? cause : new Error(String(cause));
    alert.textContent = error.message;
  }

  function clearError(): void {
    alert.textContent = "";
  }

  function selectedModule(): StationModule | undefined {
    if (!selectedModuleId) return undefined;
    return effectiveModules().find((module) => module.id === selectedModuleId);
  }

  /** Returns the module `moduleId` of `modules`, or throws when it is gone. */
  function availableModule(
    modules: readonly StationModule[],
    moduleId: string,
  ): StationModule {
    const module = modules.find(({ id }) => id === moduleId);
    if (!module) throw new Error("That salvage module is no longer available.");
    return module;
  }

  function effectiveModules(
    value: Readonly<IframeStateData> = stateValue,
  ): StationModule[] {
    return resolveSnapClaims(
      applyModuleTransforms(
        value.modules,
        value.moduleTransforms,
        value.moduleTransformIds,
        value.snapClaims ?? {},
        value.releasedSnapClaims ?? {},
      ),
      activeSnapClaims(
        value.snapClaims ?? {},
        value.releasedSnapClaims ?? {},
      ),
    );
  }

  function updateControlState(): void {
    const blocked = !hydrated || Boolean(pendingAction);
    for (
      const control of document.querySelectorAll<
        HTMLButtonElement | HTMLInputElement | HTMLSelectElement
      >(".requires-ready")
    ) {
      control.disabled = blocked;
    }
    const selectionBlocked = blocked || !selectedModule();
    for (
      const control of document.querySelectorAll<HTMLButtonElement>(
        ".selection-action",
      )
    ) {
      control.disabled = selectionBlocked;
    }
    if (pendingAction) {
      status.textContent = `Committing ${pendingAction}…`;
      status.dataset.ready = "false";
    } else if (hydrated) {
      status.textContent = "Ready · Station synchronized.";
      status.dataset.ready = "true";
    }
  }

  /** Puts the camera back where it started, stopping any glide it is in. */

  function resetCamera() {
    angle = 0.55;
    zoom = 1;
    draw();
  }

  /** Projects from station coordinates into the tilted orbit plane. */
  function project([x, y, z]: Vector3Tuple): [number, number] {
    return [
      canvas.width / 2 + scale * (x * Math.cos(angle) - z * Math.sin(angle)),
      canvas.height / 2 +
      scale * (0.7 * (x * Math.sin(angle) + z * Math.cos(angle)) - 0.714 * y),
    ];
  }

  /** Draws the visible faces in depth order and retains their picking paths. */
  function draw() {
    const ratio = devicePixelRatio;
    canvas.width = canvas.clientWidth * ratio;
    canvas.height = canvas.clientHeight * ratio;
    scale = Math.min(canvas.width, canvas.height) * zoom / 21;
    cameraReadout.textContent = "Orbit " + Math.round(angle * 180 / Math.PI) +
      "° · " + zoom.toFixed(1) + "×";
    starSeed = 17;
    ctx.fillStyle = "#b9ddf5";
    for (let i = 0; i < 180; i++) {
      ctx.fillRect(
        randomUnit() * canvas.width,
        randomUnit() * canvas.height,
        ratio,
        ratio,
      );
    }
    ctx.strokeStyle = "#183443";
    for (let i = -16; i <= 16; i += 2) {
      ctx.beginPath();
      ctx.moveTo(...project([i, 0, -16]));
      ctx.lineTo(...project([i, 0, 16]));
      ctx.moveTo(...project([-16, 0, i]));
      ctx.lineTo(...project([16, 0, i]));
      ctx.stroke();
    }
    targets.length = 0;
    const modules = effectiveModules();
    const faces: { id: string; path: Path2D; depth: number; fill: string }[] =
      [];
    for (const m of modules) {
      const [x, y, z] = drag?.moduleId === m.id
        ? drag.position
        : m.transform.position;
      const body = (
        w: number,
        h: number,
        d: number,
        dx = 0,
        dy = 0,
        dz = 0,
        light = 1,
      ) => {
        const vertices = Array.from({ length: 8 }, (_, i): Vector3Tuple => {
          const [u, v, t] = rotateVectorY([
            dx + (i & 1 ? w : -w) / 2,
            dy + (i & 2 ? h : -h) / 2,
            dz + (i & 4 ? d : -d) / 2,
          ], m.transform.rotationQuarterTurns);
          return [x + u, y + v, z + t];
        });
        for (
          const [indices, shade] of [
            [[0, 1, 3, 2], 0.56],
            [[4, 5, 7, 6], 0.76],
            [[0, 4, 6, 2], 0.6],
            [[1, 5, 7, 3], 0.84],
            [[2, 3, 7, 6], 1.18],
          ] as const
        ) {
          const path = new Path2D();
          let depth = 0;
          for (const i of indices) {
            const vertex = vertices[i];
            path.lineTo(...project(vertex));
            depth += vertex[0] * Math.sin(angle) + vertex[2] * Math.cos(angle) +
              vertex[1];
          }
          path.closePath();
          faces.push({
            id: m.id,
            path,
            depth,
            fill: "rgb(" + m.color.map((c) =>
              Math.round(c * 255 * shade * light)
            ).join(",") + ")",
          });
        }
      };
      if (m.kind === "solar") {
        body(4.35, 0.38, 0.42);
        for (const side of [-1, 1]) {
          for (let i = -2; i <= 2; i++) {
            body(0.7, 0.12, 1.95, i * 0.73, 0, side * 1.25);
          }
        }
      } else if (m.kind === "cargo") {
        body(4.4, 1.6, 1.85);
        for (const i of [-1.45, 0, 1.45]) body(0.12, 1.82, 2.05, i, 0, 0, 1.35);
      } else if (m.kind === "habitat") {
        body(2.35, 2.35, 4.3);
        for (const i of [-1.45, 0, 1.45]) body(2.5, 2.5, 0.14, 0, 0, i, 1.35);
      } else if (m.kind === "hub") {
        body(3.95, 1.65, 3.95);
        body(2.2, 0.45, 2.2, 0, 1, 0, 1.5);
      } else {
        body(0.65, 0.65, 3.2);
        body(2.25, 2.25, 0.6, 0, 0, 1.25, 1.3);
      }
    }
    for (const face of faces.sort((a, b) => a.depth - b.depth)) {
      ctx.fillStyle = face.fill;
      ctx.fill(face.path);
      ctx.strokeStyle = face.id === selectedModuleId
        ? accentInput.value
        : "#162531";
      ctx.lineWidth = ratio;
      ctx.stroke(face.path);
      targets.push(face);
    }
    function dot(p: Vector3Tuple, r: number, color: string) {
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.arc(...project(p), r * scale, 0, 2 * Math.PI);
      ctx.fill();
    }
    for (const m of modules) {
      for (const c of worldConnectors(m)) dot(c.position, 0.22, "#edbc78");
    }
    for (const c of findConnections(modules)) {
      dot(c.first.position, 0.34, "#74f8c0");
    }
  }

  function reconcileConnections() {
    const modules = effectiveModules();
    const connections = findConnections(modules);
    jointCount.textContent = String(connections.length);
    connectionMirror.replaceChildren(
      ...(connections.length
        ? connections.map((connection) => {
          const item = document.createElement("li");
          const first = modules.find((module) =>
            module.id === connection.first.moduleId
          );
          const second = modules.find((module) =>
            module.id === connection.second.moduleId
          );
          item.textContent = `${first?.label ?? connection.first.moduleId} ↔ ${
            second?.label ?? connection.second.moduleId
          }`;
          return item;
        })
        : [Object.assign(document.createElement("li"), {
          textContent: "No interfaces locked.",
        })]),
    );
  }

  function renderManifest(): void {
    moduleMirror.replaceChildren(
      ...effectiveModules().map((module) => {
        const item = document.createElement("li");
        const button = document.createElement("button");
        const label = document.createElement("strong");
        const kind = document.createElement("span");
        button.type = "button";
        button.dataset.moduleId = module.id;
        button.ariaPressed = String(module.id === selectedModuleId);
        button.disabled = !hydrated || Boolean(pendingAction);
        label.textContent = `${
          isBookmarked(outputValue.bookmarks, module.id) ? "★ " : ""
        }${module.label}`;
        kind.className = "module-kind";
        kind.textContent = module.kind;
        button.append(label, kind);
        item.append(button);
        return item;
      }),
    );
  }

  function renderSelection(): void {
    const module = selectedModule();
    if (!module) {
      selectedLabel.textContent = "No module selected";
      selectedTransform.textContent = "Pick a module in the scene or manifest.";
      bookmarkButton.textContent = "Bookmark";
    } else {
      const [x, y, z] = module.transform.position;
      selectedLabel.textContent = module.label;
      selectedTransform.textContent = `${module.kind} · position ${
        x.toFixed(1)
      }, ${y.toFixed(1)}, ${z.toFixed(1)} · rotation ${
        normalizeQuarterTurns(module.transform.rotationQuarterTurns) * 90
      }° · ${module.connectors.length} connector${
        module.connectors.length === 1 ? "" : "s"
      }`;
      bookmarkButton.textContent =
        isBookmarked(outputValue.bookmarks, module.id)
          ? "Remove bookmark"
          : "Bookmark";
    }
    updateControlState();
  }

  function renderAuthoritativeState(): void {
    if (!hydrated) return;
    if (
      selectionAwaitingModuleId &&
      stateValue.modules.some((module) =>
        module.id === selectionAwaitingModuleId
      )
    ) {
      selectedModuleId = selectionAwaitingModuleId;
      selectionAwaitingModuleId = undefined;
    }
    if (
      selectedModuleId &&
      !stateValue.modules.some((module) => module.id === selectedModuleId)
    ) selectedModuleId = null;
    heading.textContent = inputValue.title;
    subtitle.textContent = inputValue.subtitle;
    toolSelect.value = outputValue.preferredTool;
    accentInput.value = /^#[0-9a-f]{6}$/i.test(outputValue.accentColor)
      ? outputValue.accentColor
      : DEFAULT_OUTPUT.accentColor;
    moduleCount.textContent = String(stateValue.modules.length);
    draw();
    reconcileConnections();
    renderManifest();
    renderSelection();
  }

  function renderSafely(): void {
    try {
      renderAuthoritativeState();
    } catch (cause) {
      showError(cause);
    }
  }

  function selectModule(moduleId: string | null): void {
    selectedModuleId = moduleId;
    renderAuthoritativeState();
  }

  function runAction(
    label: string,
    action: () => Promise<void>,
  ): Promise<void> {
    const next = actionTail.then(async () => {
      pendingAction = label;
      clearError();
      updateControlState();
      renderManifest();
      try {
        await action();
      } catch (cause) {
        showError(cause);
      } finally {
        pendingAction = undefined;
        updateControlState();
        renderAuthoritativeState();
      }
    });
    actionTail = next.then(() => {}, () => {});
    return next;
  }

  async function writeTransformField<
    Key extends keyof StationModule["transform"],
  >(
    module: StationModule,
    key: Key,
    value: StationModule["transform"][Key],
  ): Promise<void> {
    const [x, y, z] = key === "position"
      ? value as Vector3Tuple
      : module.transform.position;
    const turns = key === "rotationQuarterTurns"
      ? Number(value)
      : module.transform.rotationQuarterTurns;
    await commit(
      verbs.transform({
        part: part(module.id),
        x,
        y,
        z,
        turns,
        rotate: key === "rotationQuarterTurns",
      }),
    );
  }

  async function moveSelected(delta: Vector3Tuple): Promise<void> {
    const moduleId = selectedModuleId;
    if (!moduleId) return;

    const latestState = stateValue;
    const module = availableModule(effectiveModules(latestState), moduleId);
    const [x, y, z] = module.transform.position;
    const position: Vector3Tuple = [
      roundHalf(x + delta[0]),
      Math.max(0.6, roundHalf(y + delta[1])),
      roundHalf(z + delta[2]),
    ];
    await writeTransformField(module, "position", position);
  }

  async function rotateSelected(delta: number): Promise<void> {
    const moduleId = selectedModuleId;
    if (!moduleId) return;

    const latestState = stateValue;
    const module = availableModule(effectiveModules(latestState), moduleId);
    const rotationQuarterTurns = normalizeQuarterTurns(
      module.transform.rotationQuarterTurns + delta,
    );
    await writeTransformField(
      module,
      "rotationQuarterTurns",
      rotationQuarterTurns,
    );
  }

  async function snapSelected(): Promise<void> {
    const moduleId = selectedModuleId;
    if (!moduleId) return;

    const latestState = stateValue;
    const modules = effectiveModules(latestState);
    const moving = availableModule(modules, moduleId);
    const result = findBestSnap(
      moving,
      modules.filter((module) => module.id !== moduleId),
      4.5,
    );
    if (!result) {
      throw new Error(
        "Move this module within 4.5 meters of a compatible lock.",
      );
    }
    const claim: ModuleSnapClaim = {
      id: crypto.randomUUID(),
      movingConnectorId: result.movingConnectorId,
      targetModuleId: result.targetModuleId,
      targetConnectorId: result.targetConnectorId,
      rotationQuarterTurns: result.transform.rotationQuarterTurns,
    };
    await commit(
      verbs.snap({
        part: part(moduleId),
        claim: claim.id,
        connector: claim.movingConnectorId,
        target: claim.targetModuleId,
        lock: claim.targetConnectorId,
        turns: claim.rotationQuarterTurns,
      }),
    );
  }

  async function addModule(kind: ModuleKind): Promise<void> {
    const module = createSalvageModule(kind, crypto.randomUUID());
    selectionAwaitingModuleId = module.id;
    try {
      const [red, green, blue] = module.color;
      const [x, y, z] = module.transform.position;
      await commit(
        verbs.add({
          newId: module.id,
          label: module.label,
          kind,
          red,
          green,
          blue,
          x,
          y,
          z,
          turns: 0,
          claim: "",
          connector: "",
          target: "",
          lock: "",
        }),
      );
    } catch (cause) {
      selectionAwaitingModuleId = undefined;
      throw cause;
    }
  }

  async function toggleBookmark(): Promise<void> {
    const moduleId = selectedModuleId;
    if (!moduleId) return;
    await commit(
      verbs.bookmark({
        moduleId,
        enabled: !isBookmarked(outputValue.bookmarks, moduleId),
      }),
    );
  }

  function roundHalf(value: number): number {
    return Math.round(value * 2) / 2;
  }

  function beginDrag(moduleId: string, pointerId: number): void {
    if (
      !hydrated || pendingAction || outputValue.preferredTool !== "move" ||
      !canBeginDrag(drag)
    ) {
      return;
    }
    const module = availableModule(effectiveModules(), moduleId);
    selectModule(moduleId);

    canvas.setPointerCapture(pointerId);
    canvas.style.cursor = "grabbing";
    cancelledPointers.delete(pointerId);
    drag = {
      moduleId,
      pointerId,
      position: [...module.transform.position],
      moved: false,
    };
  }

  function updateDrag(event: PointerEvent) {
    if (!ownsDrag(drag, event.pointerId)) return;
    const u = (event.offsetX * devicePixelRatio - canvas.width / 2) / scale;
    const v = ((event.offsetY * devicePixelRatio - canvas.height / 2) / scale +
      0.714 * drag.position[1]) / 0.7;
    drag.position = [
      roundHalf(u * Math.cos(angle) + v * Math.sin(angle)),
      drag.position[1],
      roundHalf(v * Math.cos(angle) - u * Math.sin(angle)),
    ];
    drag.moved = true;
    draw();
    selectedTransform.textContent = `Dragging preview · position ${
      drag.position.map((value) => value.toFixed(1)).join(", ")
    } · release to commit once`;
  }

  function endDrag(pointerId: number, cancelled: boolean): void {
    const completed = drag;
    if (!ownsDrag(completed, pointerId)) return;
    const disposition = dragDisposition(completed, cancelled);
    drag = undefined;
    if (canvas.hasPointerCapture(completed.pointerId)) {
      canvas.releasePointerCapture(completed.pointerId);
    }
    canvas.style.cursor = "grab";

    if (disposition === "restore") {
      renderAuthoritativeState();
      return;
    }
    void runAction("drag position", async () => {
      const latestState = stateValue;
      const module = availableModule(
        effectiveModules(latestState),
        completed.moduleId,
      );
      await writeTransformField(
        module,
        "position",
        completed.position,
      );
    });
  }

  canvas.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || drag) return;
    const hit = targets.findLast((t) =>
      ctx.isPointInPath(
        t.path,
        event.offsetX * devicePixelRatio,
        event.offsetY * devicePixelRatio,
      )
    );
    if (hit) {
      selectModule(hit.id);
      beginDrag(hit.id, event.pointerId);
    } else {
      orbit = event.pointerId;
      canvas.setPointerCapture(orbit);
    }
  }, { signal });
  canvas.addEventListener("pointermove", (event) => {
    if (event.pointerId === orbit) {
      angle += event.movementX / 100;
      draw();
    } else updateDrag(event);
  }, { signal });
  canvas.addEventListener("lostpointercapture", () => {
    orbit = undefined;
  }, { signal });
  canvas.addEventListener("wheel", (event) => {
    event.preventDefault();
    zoom = Math.max(0.4, Math.min(3, zoom * Math.exp(-event.deltaY / 600)));
    draw();
  }, { signal, passive: false });

  for (
    const button of document.querySelectorAll<HTMLButtonElement>(
      "[data-move]",
    )
  ) {
    button.addEventListener("click", () => {
      const [x, y, z] = String(button.dataset.move).split(",").map(Number);
      void runAction("module position", () => moveSelected([x, y, z]));
    }, { signal });
  }

  for (
    const button of document.querySelectorAll<HTMLButtonElement>(
      "[data-add-kind]",
    )
  ) {
    button.addEventListener("click", () => {
      const kind = button.dataset.addKind as ModuleKind;
      void runAction("new salvage", () => addModule(kind));
    }, { signal });
  }

  moduleMirror.addEventListener("click", (event) => {
    const target = event.target as Element;
    const button = target.closest<HTMLButtonElement>("button[data-module-id]");
    if (button) selectModule(button.dataset.moduleId ?? null);
  }, { signal });
  rotateLeftButton.addEventListener("click", () => {
    void runAction("module rotation", () => rotateSelected(-1));
  }, { signal });
  rotateRightButton.addEventListener("click", () => {
    void runAction("module rotation", () => rotateSelected(1));
  }, { signal });
  snapButton.addEventListener("click", () => {
    void runAction("connector snap", snapSelected);
  }, { signal });
  bookmarkButton.addEventListener("click", () => {
    void runAction("personal bookmark", toggleBookmark);
  }, { signal });
  toolSelect.addEventListener("change", () => {
    const tool = toolSelect.value as YardTool;
    void runAction(
      "preferred tool",
      () => commit(verbs.setTool({ tool })),
    );
  }, { signal });
  accentInput.addEventListener("change", () => {
    const value = accentInput.value;
    void runAction(
      "selection accent",
      () => commit(verbs.setAccent({ accent: value })),
    );
  }, { signal });
  resetCameraButton.addEventListener("click", resetCamera, { signal });
  globalThis.addEventListener("pointercancel", (event) => {
    markPointerCancelled(cancelledPointers, event.pointerId);
  }, { capture: true, signal });
  globalThis.addEventListener("pointerup", (event) => {
    endDrag(event.pointerId, false);
  }, { signal });
  globalThis.addEventListener("pointercancel", (event) => {
    endDrag(event.pointerId, true);
    cancelledPointers.delete(event.pointerId);
  }, { signal });
  const resize = new ResizeObserver(draw);
  resize.observe(canvas);
  conn.onChange(() => {
    sync();
    renderSafely();
  });
  function dispose() {
    resize.disconnect();
    abort.abort();
    conn.close();
  }
  globalThis.addEventListener("pagehide", dispose, { once: true });
  try {
    sync();
    hydrated = true;
    renderAuthoritativeState();
  } catch (cause) {
    showError(cause);
    status.textContent = "The salvage yard could not connect to Fabric.";
    status.dataset.ready = "false";
    dispose();
  }
}).catch(showFailure);
