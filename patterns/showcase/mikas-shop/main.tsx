/** @jsxImportSource @commonfabric/pattern-language */

/**
 * A shop kept by a six-year-old who draws the goods. His side has no visible
 * words. Relatives read, buy, complain and keep shelves of their own.
 */

import {
  guest,
  isUnavailable,
  pattern,
  type PatternState,
  type Principal,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { BellContract } from "./iframe-bell/contract.ts";
import { Desk } from "./desk.tsx";
import {
  Coins,
  crayon,
  Drawing,
  Jar,
  Portrait,
  Poster,
  square,
} from "./drawing.tsx";
import {
  CLOSED,
  CRUMPLE,
  HEART,
  OPEN,
  PENCIL,
  SHELF,
  SHOP,
  STRANGER,
  TRAY,
  UNDO,
  WAVE,
} from "./icons.ts";
import {
  arrange,
  buy,
  collect,
  comeIn,
  complain,
  describe,
  drew,
  dropAfter,
  explain,
  finish,
  giveBack,
  hold,
  keepIt,
  keepShop,
  letGo,
  lift,
  mend,
  moveToEnd,
  pick,
  place,
  portray,
  putDown,
  setPrice,
  sitDown,
  standUp,
  takeCrayon,
  takeWidth,
  tell,
  turnSign,
  undo,
  wave,
} from "./handlers.ts";
import {
  BIG,
  BOX,
  CARD,
  coinText,
  COLUMNS,
  H2,
  HOLE,
  LEFT,
  NOTE,
  PAGE,
  PRESS,
  problemInk,
  problemText,
  QUIET,
  RIGHT,
  SHEET,
  SHELVES,
  TAPE,
  thingText,
  TOOLS_FIRST,
} from "./look.ts";
import type { PaperContract } from "./iframe-paper/contract.ts";
import type { Shop } from "./schemas.ts";
import {
  Awning,
  Belonging,
  Bought,
  Claim,
  ShutDoor,
  StreetAwning,
  Visitor,
} from "./front.tsx";

const Paper = guest<PaperContract>({
  document: "./iframe-paper/index.html",
  script: "./iframe-paper/guest.js",
});

const Bell = guest<BellContract>({
  document: "./iframe-bell/index.html",
  script: "./iframe-bell/guest.js",
  grants: ["autoplay"],
});

/** Resolves the verified display name from the bound Profile space. */
function profileName(profile: Shop["profile"], principal: Principal): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === principal
    ? record.displayName
    : "";
}

export const MikasShop = pattern(
  (s: PatternState<Shop>, { viewer, utcDay }) => {
    const { things, sales, customers, returns, held } = s;
    // A view maps only a literal list that it declares itself.
    const kept = s.keepers.length > 0;
    const isKeeper = s.keepers.some((k) => k.principal === viewer);
    const me = customers.find((c) => c.principal === viewer);
    const name = profileName(s.profile, viewer);
    const unsold = things.filter((thing) =>
      !sales.some((sale) => sale.thing === thing)
    );
    const onShelf = unsold.filter((thing) =>
      thing.place > 0 && (s.open || isKeeper)
    );
    const sold = things.filter((thing) =>
      sales.some((sale) => sale.thing === thing)
    );
    // The compiler tells components apart by the name of the mapped list.
    const goods = onShelf.toSorted((a, b) => a.place - b.place);
    const tray = unsold.filter((thing) => isKeeper && thing.place === 0);
    // Mika serves one customer at a time, in the order in which they came.
    const queue = sales.filter((sale) => !sale.thanked)
      .toSorted((a, b) => a.arrived - b.arrived).slice(0, 1);
    const waiting = queue.at(0);
    // With nobody at the counter, the bell reads what is wrong with a thing.
    const unheard = returns.filter((r) => isKeeper && !r.mended).reduce(
      (last, r) => r.words === "" ? last : r.words,
      "",
    );
    const earned = sales.filter((sale) => sale.thanked).reduce(
      (sum, sale) => sum + sale.thing.price,
      0,
    );
    const mine = sales.filter((sale) => sale.buyer.principal === viewer);
    const unexplained = returns.findLast((r) =>
      r.by.principal === viewer && !r.mended && r.words === ""
    );
    const theirs = sales.filter((sale) => sale.buyer.principal !== viewer);
    const { complaint } = s;
    // An event from a child pattern does not see the state of this tab, so these
    // six buttons stay here.
    const problems = [1, 2, 3, 4, 5, 6];

    const holdIt = hold(s);
    const pickIt = pick(s);
    const placeIt = place(s);
    const putHere = putDown(s);
    const liftIt = lift(s);
    const dropHere = dropAfter(s);
    const sit = sitDown(s);
    const mendIt = mend(s);
    const drawCustomer = portray(s);
    const waveTo = wave(s);
    const buyIt = buy(s);
    const tellMika = tell(s);
    const describeIt = describe(s);
    const complainAbout = complain(s);
    const giveItBack = giveBack(s);
    const arrangeMine = arrange(s);
    const toEnd = moveToEnd(s);
    const crayonBox = takeCrayon(s);
    const thickness = takeWidth(s);
    const ask = setPrice(s);
    const explainIt = explain(s);
    const enter = comeIn(s);
    const keep = keepShop(s);
    const undoLast = undo(s);
    const drawn = drew(s);
    const leave = standUp(s);
    const done = finish(s);

    const shopTheme = {
      borderRadius: "18px",
      fontFamily: "Avenir Next, Avenir, Nunito, sans-serif",
      colors: {
        primary: "#2f7d4a",
        primaryForeground: "#ffffff",
        surface: "#ffffff",
        border: "#cdb38f",
        text: "#3d2a1c",
        textMuted: "#7a6350",
      },
    };

    const sheet = s.mending === undefined && s.sitter === undefined
      ? s.paper
      : s.sheet;

    return {
      [TITLE]: "Mika's Shop",
      open: s.open,
      things: onShelf,
      tray,
      sold,
      customers,
      sales,
      returns,
      paper: s.paper,
      keepShop: keep,
      turnSign: turnSign(s),
      complain: complainAbout,
      explain: explainIt,
      sitDown: sit,
      mend: mendIt,
      portray: drawCustomer,
      standUp: leave,
      drew: drawn,
      undo: undoLast,
      setPrice: ask,
      finish: done,
      place: placeIt,
      wave: waveTo,
      comeIn: enter,
      collect: collect(s),
      buy: buyIt,
      tell: tellMika,
      describe: describeIt,
      giveBack: giveItBack,
      arrange: arrangeMine,
      [UI]: (
        <cf-screen>
          <main style={PAGE}>
            <cf-theme theme={shopTheme}>
              {isKeeper && s.drawing && (
                <div style={COLUMNS}>
                  <div style="flex:1 1 520px;min-width:0;max-width:calc(100vh - 60px)">
                    <div style="width:100%;aspect-ratio:1 / 1;background:#fffdf6;box-shadow:0 3px 10px rgba(61,42,28,0.35)">
                      <Paper
                        ink={s.ink}
                        spread={s.spread}
                        undone={s.undone}
                        picture={sheet}
                        onDrew={drawn}
                      />
                    </div>
                  </div>
                  <div style="flex:1 1 320px;min-width:0;max-width:440px;display:grid;gap:22px">
                    <Desk
                      ink={s.ink}
                      spread={s.spread}
                      price={s.price}
                      portrait={s.sitter !== undefined}
                      takeCrayon={crayonBox}
                      takeWidth={thickness}
                      setPrice={ask}
                    />
                    <div style="display:flex;gap:10px;justify-content:space-between;align-items:flex-end">
                      <button
                        type="button"
                        aria-label="Back to the shop. The paper stays here."
                        onClick={leave}
                        style={BIG}
                      >
                        <span style={square(56)}>
                          <i style={crayon(SHOP)} />
                        </span>
                      </button>
                      <button
                        type="button"
                        aria-label="Take back the last stroke"
                        onClick={undoLast}
                        style={BIG}
                      >
                        <span style={square(56)}>
                          <i style={crayon(UNDO)} />
                        </span>
                      </button>
                      <button
                        type="button"
                        aria-label="Throw the paper away"
                        onClick={() => drawn({ picture: "" })}
                        style={BIG}
                      >
                        <span style={square(56)}>
                          <i style={crayon(CRUMPLE)} />
                        </span>
                      </button>
                      <button
                        type="button"
                        aria-label={s.sitter === undefined
                          ? "Finished. Put it into the tray."
                          : "Finished. Hand over the portrait."}
                        disabled={sheet === ""}
                        onClick={done}
                        style={`${BIG};background:#b9e4a8;opacity:${
                          sheet === "" ? "0.35" : "1"
                        }`}
                      >
                        <span style={square(96)}>
                          <i
                            style={crayon(
                              s.sitter === undefined ? SHELF : HEART,
                            )}
                          />
                        </span>
                      </button>
                    </div>
                  </div>
                </div>
              )}
            </cf-theme>
            <div
              style={`font-family:${shopTheme.fontFamily};--cf-theme-font-family:${shopTheme.fontFamily};--cf-theme-border-radius:${shopTheme.borderRadius};--cf-theme-color-primary:${shopTheme.colors.primary};--cf-theme-color-primary-foreground:${shopTheme.colors.primaryForeground};--cf-theme-color-surface:${shopTheme.colors.surface};--cf-theme-color-border:${shopTheme.colors.border};--cf-theme-color-text:${shopTheme.colors.text};--cf-theme-color-text-muted:${shopTheme.colors.textMuted}`}
            >
              {isKeeper && !s.drawing && (
                <div style={TOOLS_FIRST}>
                  <div style={LEFT}>
                    <Awning />
                    <div style={BOX}>
                      <div style={SHELVES}>
                        {s.compartments.map((hole) => {
                          const thing = onShelf.find((t) =>
                            t.place === hole.place
                          );
                          return (
                            <cf-drop-zone
                              accept="✋"
                              oncf-drop={() => putHere({ place: hole.place })}
                            >
                              <div style={HOLE}>
                                {thing !== undefined && (
                                  <div style="display:grid;justify-items:center">
                                    <cf-drag-source
                                      $cell={thing}
                                      type="✋"
                                      oncf-drag-start={() => holdIt({ thing })}
                                    >
                                      <button
                                        type="button"
                                        aria-label={`Take from the shelf: ${
                                          thingText(thing.called, thing.price)
                                        }`}
                                        aria-pressed={held === thing}
                                        onClick={() => pickIt({ thing })}
                                        style={`${SHEET};display:block;margin:0;padding:0;cursor:grab;border:6px solid ${
                                          held === thing ? "#3fa34d" : "#fffdf6"
                                        }`}
                                      >
                                        <Drawing
                                          picture={thing.picture}
                                          size={128}
                                        />
                                      </button>
                                    </cf-drag-source>
                                    <div style={TAPE}>
                                      <Coins count={thing.price} size={17} />
                                    </div>
                                  </div>
                                )}
                                {held !== undefined && thing === undefined && (
                                  <button
                                    type="button"
                                    aria-label={`Put it into compartment ${hole.place}`}
                                    onClick={() =>
                                      putHere({ place: hole.place })}
                                    style={`${BIG};background:#b9e4a8;margin-bottom:24px`}
                                  >
                                    <span style={square(104)}>
                                      <i style={crayon(SHELF)} />
                                    </span>
                                  </button>
                                )}
                              </div>
                            </cf-drop-zone>
                          );
                        })}
                      </div>
                    </div>
                  </div>

                  <div style={RIGHT}>
                    <div style="display:flex;gap:10px;align-items:flex-end;justify-content:space-between">
                      <button
                        type="button"
                        aria-label="Draw something new"
                        onClick={sit}
                        style={`${BIG};background:#ffe9a3`}
                      >
                        <span style={square(104)}>
                          <i style={crayon(PENCIL)} />
                        </span>
                      </button>
                      <div style="position:relative">
                        <button
                          type="button"
                          aria-label={s.open
                            ? "The shop is open. Close it."
                            : "The shop is closed. Open it."}
                          data-pending-group="shop-sign"
                          data-pending-text={s.open ? "→ 🔒" : "→ 🔓"}
                          onClick={turnSign(s)}
                          style={BIG}
                        >
                          <span style={square(84)}>
                            <i style={crayon(s.open ? OPEN : CLOSED)} />
                          </span>
                        </button>
                        <span
                          data-pending-output="shop-sign"
                          style="position:absolute;right:0;bottom:0;font-size:24px;background:#fffdf6;border-radius:12px"
                        />
                      </div>
                      <div
                        role="img"
                        aria-label={`${coinText(earned)} in the jar`}
                      >
                        <Jar count={earned} size={112} />
                      </div>
                    </div>

                    <div style="background:#e8c79a;border-radius:18px;padding:14px;box-shadow:0 8px 0 #b07f49;display:flex;gap:12px;align-items:center;flex-wrap:wrap">
                      <div style="width:76px;height:76px">
                        <Bell
                          text={waiting === undefined ? unheard : waiting.said}
                          customers={sales.length}
                        />
                      </div>
                      {queue.map((sale) => (
                        <div style="display:flex;gap:12px;align-items:center">
                          <button
                            type="button"
                            aria-label={`Draw ${sale.buyer.name}, who is buying ${
                              thingText(sale.thing.called, sale.thing.price)
                            }`}
                            onClick={() =>
                              drawCustomer({ customer: sale.buyer })}
                            style={`${BIG};padding:4px`}
                          >
                            {sale.buyer.picture === ""
                              ? (
                                <span style={square(100)}>
                                  <i style={crayon(STRANGER)} />
                                </span>
                              )
                              : (
                                <Portrait
                                  picture={sale.buyer.picture}
                                  size={100}
                                />
                              )}
                          </button>
                          <Bought
                            picture={sale.thing.picture}
                            price={sale.thing.price}
                          />
                          <button
                            type="button"
                            aria-label={`Wave to ${sale.buyer.name}`}
                            onClick={() => waveTo({ sale })}
                            style={`${BIG};background:#b9e4a8`}
                          >
                            <span style={square(78)}>
                              <i style={crayon(WAVE)} />
                            </span>
                          </button>
                        </div>
                      ))}
                    </div>

                    <div style="display:flex;flex-wrap:wrap;gap:12px">
                      {customers.map((customer) => (
                        <button
                          type="button"
                          aria-label={`Draw ${customer.name}`}
                          onClick={() => drawCustomer({ customer })}
                          style={`${BIG};padding:4px`}
                        >
                          {customer.picture === ""
                            ? (
                              <span style={square(72)}>
                                <i style={crayon(STRANGER)} />
                              </span>
                            )
                            : <Portrait picture={customer.picture} size={72} />}
                        </button>
                      ))}
                    </div>

                    <cf-drop-zone
                      accept="✋"
                      oncf-drop={() => putHere({ place: 0 })}
                    >
                      <div style="background:#b5cfc6;border-radius:18px;padding:14px;min-height:150px;box-shadow:inset 0 4px 10px rgba(61,42,28,0.3);display:flex;flex-wrap:wrap;gap:16px;align-items:flex-start">
                        {tray.map((thing) => {
                          const back = returns.findLast((r) =>
                            r.thing === thing && !r.mended
                          );
                          return (
                            <div style="display:grid;gap:8px;justify-items:center">
                              <cf-drag-source
                                $cell={thing}
                                type="✋"
                                oncf-drag-start={() => holdIt({ thing })}
                              >
                                <div
                                  style={`${SHEET};border:6px solid ${
                                    held === thing ? "#3fa34d" : "#fffdf6"
                                  }`}
                                >
                                  <Drawing picture={thing.picture} size={116} />
                                </div>
                              </cf-drag-source>
                              <div style="display:flex;gap:8px;align-items:center">
                                <button
                                  type="button"
                                  aria-label={`Put on the shelf: ${
                                    thingText(thing.called, thing.price)
                                  }`}
                                  aria-pressed={held === thing}
                                  onClick={() => pickIt({ thing })}
                                  style={`${BIG};padding:4px;background:#b9e4a8`}
                                >
                                  <span style={square(54)}>
                                    <i style={crayon(SHELF)} />
                                  </span>
                                </button>
                                <button
                                  type="button"
                                  aria-label={`Draw more on ${
                                    thingText(thing.called, thing.price)
                                  }`}
                                  onClick={() => mendIt({ thing })}
                                  style={`${BIG};padding:4px;background:#ffe9a3`}
                                >
                                  <span style={square(54)}>
                                    <i style={crayon(PENCIL)} />
                                  </span>
                                </button>
                              </div>
                              {back !== undefined && (
                                <div style="display:flex;gap:8px;align-items:center">
                                  <div
                                    role="img"
                                    aria-label={`${back.by.name} says: ${
                                      problemText(back.problem)
                                    }`}
                                    style="background:#ffd9cf;border-radius:14px;padding:4px"
                                  >
                                    <span style={square(60)}>
                                      <i
                                        style={crayon(problemInk(back.problem))}
                                      />
                                    </span>
                                  </div>
                                  {back.by.picture !== "" && (
                                    <Portrait
                                      picture={back.by.picture}
                                      size={60}
                                    />
                                  )}
                                </div>
                              )}
                            </div>
                          );
                        })}
                        {held !== undefined && held.place > 0 && (
                          <button
                            type="button"
                            aria-label="Put it back into the tray"
                            onClick={() => putHere({ place: 0 })}
                            style={`${BIG};background:#b9e4a8`}
                          >
                            <span style={square(104)}>
                              <i style={crayon(TRAY)} />
                            </span>
                          </button>
                        )}
                      </div>
                    </cf-drop-zone>
                  </div>
                </div>
              )}
            </div>
            <cf-theme theme={shopTheme}>
              {!isKeeper && (
                <div style={COLUMNS}>
                  <div style={LEFT}>
                    <div style="display:flex;flex-wrap:wrap;gap:6px 18px;align-items:baseline;justify-content:space-between;margin-bottom:14px">
                      <h1 style="margin:0;font-size:38px;line-height:1.1;font-weight:800">
                        Mika's Shop
                      </h1>
                      <p style={NOTE}>
                        {me === undefined
                          ? "Mika is six. He draws everything himself."
                          : `You have ${coinText(me.coins)}.`}
                      </p>
                    </div>
                    {!kept && <Claim keep={keep} />}

                    {kept && me === undefined && (
                      <section style={`${CARD};margin-bottom:20px`}>
                        <h2 style={H2}>Come in</h2>
                        <p style="margin:8px 0 14px">
                          You get ten coins now and ten more every week. They
                          are only worth something here.
                        </p>
                        {name === ""
                          ? (
                            <cf-message-input
                              aria-label="Your name"
                              placeholder="What does Mika call you?"
                              buttonText="Come in"
                              oncf-send={(e) => enter({ message: e.message })}
                            />
                          )
                          : (
                            <button
                              type="button"
                              onClick={() => enter({ message: name })}
                              style={PRESS}
                            >
                              Come in as {name}
                            </button>
                          )}
                      </section>
                    )}
                    <StreetAwning />
                    <div style={BOX}>
                      {s.open
                        ? (
                          <div style={SHELVES}>
                            {goods.map((thing) => {
                              const back = returns.findLast((r) =>
                                r.thing === thing
                              );
                              return (
                                <div
                                  style={`grid-column:${
                                    held === thing ? "span 2" : "auto"
                                  };grid-row:${
                                    held === thing ? "span 2" : "auto"
                                  }`}
                                >
                                  {held === thing
                                    ? (
                                      <div style="background:#fffdf6;border-radius:6px;padding:16px;display:flex;flex-wrap:wrap;gap:18px;align-items:flex-start">
                                        <Poster
                                          picture={thing.picture}
                                          size={220}
                                        />
                                        <div style="flex:1 1 230px;min-width:0;display:grid;gap:12px">
                                          {thing.called === ""
                                            ? (
                                              <p style={H2}>
                                                Nobody has asked him what this
                                                is.
                                              </p>
                                            )
                                            : <p style={H2}>{thing.called}</p>}
                                          <p style={NOTE}>
                                            {thing.calledBy === ""
                                              ? "Mika can't write yet. If you ask him about it, write down what he says."
                                              : `${thing.calledBy} asked him and wrote it down.`}
                                          </p>
                                          {back !== undefined && (
                                            <p style={NOTE}>
                                              {back.by.name} brought it back:
                                              {" "}
                                              {problemText(back.problem)}. Mika
                                              has mended it.
                                            </p>
                                          )}
                                          {me !== undefined && (
                                            <cf-message-input
                                              aria-label="What Mika says it is"
                                              placeholder="Mika says it is…"
                                              buttonText="Write down"
                                              oncf-send={(e) =>
                                                describeIt({
                                                  message: e.message,
                                                })}
                                            />
                                          )}
                                          <div style="display:flex;flex-wrap:wrap;gap:10px;align-items:center">
                                            {me !== undefined && (
                                              <button
                                                type="button"
                                                disabled={me.coins <
                                                  thing.price}
                                                onClick={() => buyIt({ thing })}
                                                style={PRESS}
                                              >
                                                Buy for {coinText(thing.price)}
                                              </button>
                                            )}
                                            <button
                                              type="button"
                                              onClick={letGo(s)}
                                              style={QUIET}
                                            >
                                              Put it back
                                            </button>
                                          </div>
                                        </div>
                                      </div>
                                    )
                                    : (
                                      <button
                                        type="button"
                                        aria-label={thingText(
                                          thing.called,
                                          thing.price,
                                        )}
                                        onClick={() => holdIt({ thing })}
                                        style={`${HOLE};width:100%;border-top:0 solid #dcae76;border-left:0 solid #dcae76;border-right:0 solid #dcae76;cursor:pointer`}
                                      >
                                        <span
                                          style={`${SHEET};display:block`}
                                        >
                                          <Drawing
                                            picture={thing.picture}
                                            size={142}
                                          />
                                        </span>
                                        <span style={TAPE}>
                                          <Coins
                                            count={thing.price}
                                            size={17}
                                          />
                                        </span>
                                      </button>
                                    )}
                                </div>
                              );
                            })}
                          </div>
                        )
                        : <ShutDoor />}
                    </div>
                  </div>

                  <div style={RIGHT}>
                    {me !== undefined && (
                      <section style={CARD}>
                        <Visitor name={me.name} picture={me.picture} />
                        {utcDay - me.collected >= 7 && (
                          <button
                            type="button"
                            onClick={collect(s)}
                            style={`${PRESS};margin-top:12px`}
                          >
                            Collect this week's ten coins
                          </button>
                        )}
                      </section>
                    )}

                    {me !== undefined && (
                      <section style={CARD}>
                        <h2 style={H2}>Your shelf</h2>
                        {mine.length === 0 && (
                          <p style={NOTE}>
                            What you buy from Mika is yours and stands here.
                          </p>
                        )}
                        <div style="display:flex;flex-wrap:wrap;gap:14px;margin-top:12px">
                          {mine.map((sale) => (
                            <cf-drop-zone
                              accept="🤏"
                              oncf-drop={() => dropHere({ sale })}
                            >
                              <div style="width:130px;display:grid;gap:8px">
                                <cf-drag-source
                                  $cell={sale}
                                  type="🤏"
                                  oncf-drag-start={() => liftIt({ sale })}
                                >
                                  <div
                                    style={`${SHEET};border-bottom:9px solid #dcae76`}
                                  >
                                    <Drawing
                                      picture={sale.thing.picture}
                                      size={130}
                                    />
                                  </div>
                                </cf-drag-source>
                                <span style="font-size:15px;line-height:1.3">
                                  {sale.thing.called === ""
                                    ? "Ask Mika what it is."
                                    : sale.thing.called}
                                </span>
                                <span style="font-size:15px;line-height:1.3;color:#6a5442">
                                  {sale.thanked
                                    ? "Mika waved to you."
                                    : "Mika has not seen you yet."}
                                </span>
                                {sale !== mine.at(-1) && (
                                  <button
                                    type="button"
                                    aria-label={`Move to the end: ${
                                      thingText(
                                        sale.thing.called,
                                        sale.thing.price,
                                      )
                                    }`}
                                    onClick={() => toEnd({ sale })}
                                    style={QUIET}
                                  >
                                    Move to the end
                                  </button>
                                )}
                                <button
                                  type="button"
                                  aria-label={`Take it back: ${
                                    thingText(
                                      sale.thing.called,
                                      sale.thing.price,
                                    )
                                  }`}
                                  onClick={() => complainAbout({ sale })}
                                  style={QUIET}
                                >
                                  Take it back
                                </button>
                              </div>
                            </cf-drop-zone>
                          ))}
                        </div>
                        {mine.some((sale) =>
                          !sale.thanked && sale.said === ""
                        ) &&
                          (
                            <div style="display:grid;gap:8px;margin-top:16px">
                              <p style="margin:0">
                                Say something to Mika while you pay. His bell
                                reads it to him. The other customers can read it
                                too.
                              </p>
                              <cf-message-input
                                aria-label="What you say to Mika"
                                placeholder="Is it safe near cats?"
                                buttonText="Say"
                                oncf-send={(e) =>
                                  tellMika({ message: e.message })}
                              />
                            </div>
                          )}
                      </section>
                    )}

                    {complaint !== undefined && (
                      <section style={`${CARD};background:#ffe6de`}>
                        <h2 style={H2}>What is wrong with it?</h2>
                        <p style={NOTE}>
                          One press gives it back for{" "}
                          {coinText(complaint.thing.price)}.
                        </p>
                        <div style="display:grid;grid-template-columns:repeat(3, 1fr);gap:10px;margin:12px 0">
                          {problems.map((n) => (
                            <button
                              type="button"
                              onClick={() => giveItBack({ problem: n })}
                              style="display:grid;justify-items:center;gap:4px;padding:8px 4px;border:4px solid #fffdf6;border-radius:14px;background:#fffdf6;color:#3d2a1c;font-family:inherit;font-size:14px;line-height:1.2;cursor:pointer"
                            >
                              <span style={square(72)}>
                                <i style={crayon(problemInk(n))} />
                              </span>
                              {problemText(n)}
                            </button>
                          ))}
                        </div>
                        <button
                          type="button"
                          onClick={keepIt(s)}
                          style={QUIET}
                        >
                          Keep it
                        </button>
                      </section>
                    )}

                    {unexplained !== undefined && (
                      <section style={CARD}>
                        <h2 style={H2}>Mika has it back</h2>
                        <p style="margin:8px 0 12px">
                          He sees a picture of what is wrong:{" "}
                          {problemText(unexplained.problem)}. Do you want to say
                          more? His bell reads it to him.
                        </p>
                        <cf-message-input
                          aria-label="Say more about what is wrong"
                          placeholder="It was fine until the lamp went on"
                          buttonText="Tell him"
                          oncf-send={(e) => explainIt({ message: e.message })}
                        />
                      </section>
                    )}
                    {theirs.length > 0 && (
                      <section style={CARD}>
                        <h2 style={H2}>What the others have</h2>
                        <div style="display:flex;flex-wrap:wrap;gap:14px;margin-top:12px">
                          {theirs.map((sale) => (
                            <Belonging
                              picture={sale.thing.picture}
                              label={thingText(
                                sale.thing.called,
                                sale.thing.price,
                              )}
                              owner={sale.buyer.name}
                            />
                          ))}
                        </div>
                      </section>
                    )}
                  </div>
                </div>
              )}
            </cf-theme>
          </main>
        </cf-screen>
      ),
    };
  },
);

export default MikasShop;
