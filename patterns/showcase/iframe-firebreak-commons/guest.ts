import { connect } from "@commonfabric/pattern-language/guest";
import { commit, showFailure } from "../guest-actions.mts";
import type { Contract } from "./contract.ts";

import {
  type CrewColor,
  type CrewTool,
  DEFAULT_INPUT,
  DEFAULT_OUTPUT,
  DEFAULT_STATE,
  type IframeInputData,
  type IframeOutputData,
  type IframeStateData,
  type SimulationAction,
} from "./model-types.mts";
import {
  actionDisposition,
  canonicalActions,
  describeTile,
  initializeRenderer,
  normalizedBoardDimensions,
  normalizedMaximumTurns,
  reduceSimulation,
  type SimulationSnapshot,
  type TileState,
} from "./simulation.mts";

type ViewMode = "response" | "terrain";

const TILE_SIZE = 64;
const TERRAIN_COLORS: Record<TileState["terrain"], number> = {
  water: 0x365e68,
  grass: 0x708f4f,
  forest: 0x315b3a,
  settlement: 0xb59b71,
};
const TERRAIN_VIEW_COLORS: Record<TileState["terrain"], number> = {
  water: 0x3f7180,
  grass: 0x83a960,
  forest: 0x3b7047,
  settlement: 0xc9ad7e,
};
const CREW_COLORS: Record<CrewColor, number> = {
  amber: 0xffd071,
  blue: 0x72b7ff,
  mint: 0x72dfb1,
  violet: 0xc79aff,
};

connect<Contract>().then((conn) => {
  const { inputs, verbs } = conn;

  function element<T extends Element>(selector: string): T {
    const match = document.querySelector<T>(selector);
    if (!match) throw new Error(`Firebreak Commons is missing ${selector}.`);
    return match;
  }

  const app = element<HTMLElement>("#firebreak-app");
  const title = element<HTMLElement>("#title");
  const briefing = element<HTMLElement>("#briefing");
  const syncStatus = element<HTMLElement>("#sync-status");
  const turnOutput = element<HTMLOutputElement>("#turn");
  const activeFireOutput = element<HTMLOutputElement>("#active-fire");
  const evacuatedOutput = element<HTMLOutputElement>("#evacuated");
  const lostOutput = element<HTMLOutputElement>("#lost");
  const outcomeOutput = element<HTMLOutputElement>("#outcome");
  const crewNameInput = element<HTMLInputElement>("#crew-name");
  const crewColorSelect = element<HTMLSelectElement>("#crew-color");
  const preferredToolSelect = element<HTMLSelectElement>("#preferred-tool");
  const saveProfileButton = element<HTMLButtonElement>("#save-profile");
  const deployButton = element<HTMLButtonElement>("#deploy");
  const advanceButton = element<HTMLButtonElement>("#advance");
  const selectedTileText = element<HTMLElement>("#selected-tile");
  const mirror = element<HTMLElement>("#board-mirror");
  const actionLog = element<HTMLOListElement>("#action-log");
  const gameElement = element<HTMLElement>("#game");
  const errorText = element<HTMLElement>("#error");
  const toolButtons = Array.from(
    document.querySelectorAll<HTMLButtonElement>("[data-tool]"),
  );
  const viewButtons = Array.from(
    document.querySelectorAll<HTMLButtonElement>("[data-view]"),
  );
  const controls = Array.from(
    document.querySelectorAll<
      HTMLButtonElement | HTMLInputElement | HTMLSelectElement
    >("button, input, select"),
  );

  const abort = new AbortController();
  const { signal } = abort;
  let hydrated = false;
  let disposed = false;
  let pendingActions = 0;
  let pendingDescription = "";
  let crewId = "";
  let crewDraftDirty = false;
  const inputValue: IframeInputData = DEFAULT_INPUT;
  let stateValue: IframeStateData = DEFAULT_STATE;
  let outputValue: IframeOutputData = DEFAULT_OUTPUT;
  let selectedTool: CrewTool = DEFAULT_OUTPUT.crew.preferredTool;
  let selectedTileId: string | null = null;
  let viewMode: ViewMode = "response";

  let snapshot: SimulationSnapshot = reduceSimulation(
    DEFAULT_INPUT,
    DEFAULT_STATE.actions,
  );
  let actionQueue: Promise<void> = Promise.resolve();

  const mirrorButtons = new Map<string, HTMLButtonElement>();

  function showError(cause: unknown): void {
    const error = cause instanceof Error ? cause : new Error(String(cause));
    errorText.textContent = error.message;
  }

  function clearError(): void {
    errorText.textContent = "";
  }

  function actionLabel(action: SimulationAction): string {
    const actor = action.actorId === crewId
      ? outputValue.crew.name
      : `Crew ${action.actorId.slice(-5)}`;
    if (action.type === "advance-turn") {
      return actionDisposition(snapshot, action.id) === "rejected"
        ? `Rejected · ${actor} tried to advance turn ${action.turn}.`
        : `${actor} advanced turn ${action.turn}.`;
    }
    const tile = snapshot.tiles.find((candidate) =>
      candidate.id === action.tileId
    );
    const position = tile
      ? `column ${tile.x + 1}, row ${tile.y + 1}`
      : action.tileId;
    const successVerb = action.type === "water"
      ? "sent water to"
      : action.type === "firebreak"
      ? "cut a firebreak at"
      : "evacuated";
    const attemptVerb = action.type === "water"
      ? "send water to"
      : action.type === "firebreak"
      ? "cut a firebreak at"
      : "evacuate";
    return actionDisposition(snapshot, action.id) === "rejected"
      ? `Rejected · ${actor} tried to ${attemptVerb} ${position}.`
      : `${actor} ${successVerb} ${position}.`;
  }

  function tileSymbol(tile: TileState): string {
    if (tile.fire > 0) return `F${tile.fire}`;
    if (tile.firebreak) return "BREAK";
    if (tile.terrain === "settlement") {
      const remaining = tile.residents - tile.evacuatedResidents -
        tile.lostResidents;
      return remaining > 0 ? `P${remaining}` : "CLEAR";
    }
    if (tile.wetUntilTurn >= snapshot.turn) return "WET";
    return tile.terrain === "water" ? "WATER" : "";
  }

  function projectionColor(tile: TileState): number {
    const base = viewMode === "terrain"
      ? TERRAIN_VIEW_COLORS[tile.terrain]
      : TERRAIN_COLORS[tile.terrain];
    if (viewMode === "response" && tile.wetUntilTurn >= snapshot.turn) {
      return 0x487f8f;
    }
    return base;
  }

  function selectTile(tileId: string): void {
    if (!hydrated || disposed) return;
    selectedTileId = tileId;
    clearError();
    renderSafely();
  }

  /** Paints one tile per simulation coordinate, matching the keyboard grid. */
  function renderBoard() {
    const { columns, rows } = normalizedBoardDimensions(inputValue);
    canvas.width = columns * TILE_SIZE;
    canvas.height = rows * TILE_SIZE;
    const ctx = canvas.getContext("2d")!;
    for (const tile of snapshot.tiles) {
      const x = tile.x * TILE_SIZE, y = tile.y * TILE_SIZE;
      ctx.fillStyle = "#" + projectionColor(tile).toString(16).padStart(6, "0");
      ctx.globalAlpha = tile.burned ? 0.58 : 1;
      ctx.fillRect(x + 2, y + 2, 60, 60);
      ctx.globalAlpha = 1;
      if (tile.fire > 0) {
        ctx.fillStyle = "rgba(255,91,50," + (0.22 + tile.fire * 0.18) + ")";
        ctx.fillRect(x + 6, y + 6, 52, 52);
      }
      ctx.fillStyle = tile.terrain === "settlement" && !tile.fire
        ? "#1e2119"
        : "#fff7dd";
      ctx.font = "bold 12px system-ui";
      ctx.textAlign = "center";
      ctx.fillText(tileSymbol(tile), x + 32, y + 34);
      ctx.font = "10px monospace";
      ctx.fillText((tile.x + 1) + "," + (tile.y + 1), x + 32, y + 53);
      if (tile.id === selectedTileId) {
        ctx.strokeStyle = "#" +
          CREW_COLORS[outputValue.crew.color].toString(16);
        ctx.lineWidth = 4;
        ctx.strokeRect(x + 3, y + 3, 58, 58);
      }
    }
    gameElement.setAttribute(
      "aria-label",
      `Wildfire map, turn ${snapshot.turn}, ${snapshot.activeFireCount} active fire tiles`,
    );
  }

  function syncMirror(): void {
    const dimensions = normalizedBoardDimensions(inputValue);
    mirror.style.gridTemplateColumns =
      `repeat(${dimensions.columns}, minmax(0, 1fr))`;
    const present = new Set(snapshot.tiles.map((tile) => tile.id));
    for (const [id, button] of mirrorButtons) {
      if (present.has(id)) continue;
      button.remove();
      mirrorButtons.delete(id);
    }
    for (const tile of snapshot.tiles) {
      let button = mirrorButtons.get(tile.id);
      if (!button) {
        button = document.createElement("button");
        button.type = "button";
        button.className = "mirror-tile";
        button.dataset.tileId = tile.id;
        button.addEventListener("click", () => selectTile(tile.id), { signal });
        mirrorButtons.set(tile.id, button);
      }
      button.disabled = !hydrated || pendingActions > 0;
      button.dataset.terrain = tile.terrain;
      button.dataset.fire = String(tile.fire > 0);
      button.dataset.fireLevel = String(tile.fire);
      button.dataset.residents = String(
        tile.residents - tile.evacuatedResidents - tile.lostResidents,
      );
      button.setAttribute(
        "aria-pressed",
        String(selectedTileId === tile.id),
      );
      button.setAttribute("aria-label", describeTile(tile, snapshot.turn));
      button.textContent = `${tile.x + 1},${tile.y + 1} ${tileSymbol(tile)}`
        .trim();
      mirror.append(button);
    }
  }

  function render(): void {
    if (disposed) return;
    snapshot = reduceSimulation(inputValue, stateValue.actions);
    if (
      selectedTileId &&
      !snapshot.tiles.some((tile) => tile.id === selectedTileId)
    ) selectedTileId = null;

    title.textContent = inputValue.title;
    briefing.textContent = inputValue.briefing;
    app.dataset.ready = String(hydrated);
    app.dataset.turn = String(snapshot.turn);
    app.dataset.status = snapshot.status;
    app.dataset.crewColor = outputValue.crew.color;
    syncStatus.textContent = !hydrated
      ? "Synchronizing commons"
      : pendingActions > 0
      ? pendingDescription
      : errorText.textContent
      ? "Action needs attention"
      : `Ready · ${outputValue.crew.name}`;
    turnOutput.textContent = `${snapshot.turn} / ${
      normalizedMaximumTurns(inputValue.maximumTurns)
    }`;
    activeFireOutput.textContent = String(snapshot.activeFireCount);
    evacuatedOutput.textContent = String(snapshot.evacuatedResidentCount);
    lostOutput.textContent = String(snapshot.lostResidentCount);
    outcomeOutput.textContent = snapshot.status === "active"
      ? "Responding"
      : snapshot.status === "contained"
      ? "Contained"
      : "Overrun";

    const baseDisabled = !hydrated || pendingActions > 0;
    controls.forEach((control) => control.disabled = baseDisabled);
    if (!crewDraftDirty) {
      crewNameInput.value = outputValue.crew.name;
      crewColorSelect.value = outputValue.crew.color;
      preferredToolSelect.value = outputValue.crew.preferredTool;
    }
    for (const button of toolButtons) {
      button.setAttribute(
        "aria-pressed",
        String(button.dataset.tool === selectedTool),
      );
    }
    for (const button of viewButtons) {
      button.setAttribute(
        "aria-pressed",
        String(button.dataset.view === viewMode),
      );
    }

    const selectedTile = snapshot.tiles.find((tile) =>
      tile.id === selectedTileId
    );
    selectedTileText.textContent = selectedTile
      ? describeTile(selectedTile, snapshot.turn)
      : "Select a map tile.";
    const acceptedActionIds = new Set(snapshot.acceptedActionIds);
    const hasActed = stateValue.actions.some((action) =>
      acceptedActionIds.has(action.id) && action.turn === snapshot.turn &&
      action.actorId === crewId && action.type !== "advance-turn"
    );
    deployButton.disabled = baseDisabled || !selectedTile || hasActed ||
      snapshot.status !== "active";
    deployButton.textContent = hasActed
      ? "Crew deployed this turn"
      : `Deploy ${selectedTool}`;
    advanceButton.disabled = baseDisabled || snapshot.status !== "active";

    const latestActions = canonicalActions(stateValue.actions).slice(-8)
      .reverse();
    actionLog.replaceChildren();
    if (latestActions.length === 0) {
      const item = document.createElement("li");
      item.textContent = "No deployments yet.";
      actionLog.append(item);
    } else {
      for (const action of latestActions) {
        const item = document.createElement("li");
        item.textContent = actionLabel(action);
        item.dataset.actionId = action.id;
        actionLog.append(item);
      }
    }

    syncMirror();
    renderBoard();
  }

  function renderSafely(): void {
    try {
      render();
    } catch (cause) {
      showError(cause);
    }
  }

  function enqueueMutation(
    description: string,
    operation: () => Promise<void>,
  ): void {
    pendingActions += 1;
    pendingDescription = description;
    clearError();
    renderSafely();
    actionQueue = actionQueue.then(operation).catch(showError).finally(() => {
      pendingActions -= 1;
      if (pendingActions === 0) pendingDescription = "";
      renderSafely();
    });
  }

  async function appendAction(action: SimulationAction): Promise<void> {
    await commit(
      verbs.act({
        id: action.id,
        type: action.type,
        turn: action.turn,
        tileId: action.type === "advance-turn" ? "" : action.tileId,
      }),
    );
    // The commit acknowledgement can arrive before its projection.
    if (!inputs.actions?.some((a) => a.id === action.id)) {
      await new Promise<void>((resolve) => {
        const unsubscribe = conn.onChange(() => {
          if (inputs.actions?.some((a) => a.id === action.id)) {
            unsubscribe();
            resolve();
          }
        });
      });
    }
    sync();
    const result = reduceSimulation(inputValue, stateValue.actions);
    const disposition = actionDisposition(result, action.id);
    if (disposition === "rejected") {
      throw new Error(
        action.type === "advance-turn"
          ? "Another crew advanced this turn first. Review the shared board and try again."
          : "That deployment is no longer valid on the shared board. Choose another action.",
      );
    }
    if (disposition !== "accepted") {
      throw new Error(
        "The shared simulation has not accepted that action yet.",
      );
    }
  }

  function deployCrew(): void {
    const tileId = selectedTileId;
    if (!tileId) return;
    const action: SimulationAction = {
      id: crypto.randomUUID(),
      actorId: crewId,
      turn: snapshot.turn,
      type: selectedTool,
      tileId,
    };
    enqueueMutation(
      `Committing ${selectedTool} deployment`,
      () => appendAction(action),
    );
  }

  function advanceTurn(): void {
    const action: SimulationAction = {
      id: crypto.randomUUID(),
      actorId: crewId,
      turn: snapshot.turn,
      type: "advance-turn",
    };
    enqueueMutation(
      "Advancing the shared wildfire",
      () => appendAction(action),
    );
  }

  function saveProfile(): void {
    const name = crewNameInput.value.trim();
    if (!name) {
      showError(new TypeError("Give your crew a name."));
      renderSafely();
      return;
    }
    const crew = {
      name,
      color: crewColorSelect.value as CrewColor,
      preferredTool: preferredToolSelect.value as CrewTool,
    };
    enqueueMutation("Saving crew profile", async () => {
      await commit(
        verbs.crew({
          name: crew.name,
          color: crew.color,
          tool: crew.preferredTool,
        }),
      );
      sync();
      crewDraftDirty = false;
    });
  }

  const canvas = initializeRenderer(() => {
    const board = document.createElement("canvas");
    if (!board.getContext("2d")) throw new Error("Canvas unavailable.");
    board.style.width = "100%";
    gameElement.append(board);
    return board;
  }, showError);
  canvas.addEventListener("click", (event) => {
    const box = canvas.getBoundingClientRect();
    const x = Math.floor(
      (event.clientX - box.left) * canvas.width / box.width / TILE_SIZE,
    );
    const y = Math.floor(
      (event.clientY - box.top) * canvas.height / box.height / TILE_SIZE,
    );
    const tile = snapshot.tiles.find((t) => t.x === x && t.y === y);
    if (tile) selectTile(tile.id);
  }, { signal });
  toolButtons.forEach((button) => {
    button.addEventListener("click", () => {
      selectedTool = button.dataset.tool as CrewTool;
      renderSafely();
    }, { signal });
  });
  viewButtons.forEach((button) => {
    button.addEventListener("click", () => {
      viewMode = button.dataset.view as ViewMode;
      renderSafely();
    }, { signal });
  });
  for (
    const control of [
      crewNameInput,
      crewColorSelect,
      preferredToolSelect,
    ]
  ) {
    control.addEventListener("input", () => {
      crewDraftDirty = true;
      clearError();
      renderSafely();
    }, { signal });
  }
  saveProfileButton.addEventListener("click", saveProfile, { signal });
  deployButton.addEventListener("click", deployCrew, { signal });
  advanceButton.addEventListener("click", advanceTurn, { signal });

  function sync() {
    stateValue = {
      actions: (inputs.actions ?? []).map((a) => ({
        ...a,
        type: a.type as SimulationAction["type"],
      })),
    };
    outputValue = {
      crew: {
        name: inputs.name ?? "Commons crew",
        color: inputs.color as CrewColor,
        preferredTool: inputs.tool as CrewTool,
      },
    };
  }
  function dispose() {
    disposed = true;
    abort.abort();
    conn.close();
  }
  globalThis.addEventListener("pagehide", dispose, { once: true });
  conn.onChange(() => {
    sync();
    renderSafely();
  });
  try {
    crewId = conn.self.id;
    sync();
    selectedTool = outputValue.crew.preferredTool;
    hydrated = true;
    renderSafely();
  } catch (cause) {
    showError(cause);
    dispose();
  }
}).catch(showFailure);
