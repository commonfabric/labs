/** The colors and shapes of the page around the picture. */

/** A point in the picture, as fractions of its width and height. */
type Place = { x: number; y: number };

/** The page. Its margins reach past the shell's column to the window's edges. */
export const PAGE =
  'margin:-24px calc(50% - 50vw) -48px;min-height:calc(100dvh - 58px);box-sizing:border-box;overflow:hidden;background-color:#f6e9d2;color:#2b2623;font-family:"Avenir Next",Avenir,"Trebuchet MS",sans-serif;font-size:17px;line-height:1.45';

/** The strip that says where and who. */
export const TOP =
  "display:flex;flex-wrap:wrap;align-items:baseline;justify-content:space-between;gap:0 16px;padding:9px 16px;background-color:#23504c;color:#fff6e4";

/** The picture and the card, next to each other when there is room. */
export const BODY = "display:flex;flex-wrap:wrap;align-items:stretch";

/** The column with the picture. */
export const SCENE = "flex:1 1 600px;min-width:0";

/** The column with the card. */
export const SIDE =
  "position:relative;flex:1 1 340px;min-width:0;box-sizing:border-box;padding:24px 16px 28px;background-color:#fffaf0";

/** The initials beside what someone said. */
export const INITIALS =
  "display:inline-block;min-width:24px;box-sizing:border-box;padding:0 4px;margin-right:2px;border-radius:12px;font-size:11px;line-height:24px;font-weight:700;text-align:center;vertical-align:middle;color:#fffaf0;background-color:#23504c";

/** The initials of the person who looks, in the dark header. Written out, since
 * a list callback cannot use a constant that is made from another one. */
export const OWN_INITIALS =
  "display:inline-block;min-width:24px;box-sizing:border-box;padding:0 4px;margin-right:2px;border-radius:12px;font-size:11px;line-height:24px;font-weight:700;text-align:center;vertical-align:middle;color:#23504c;background-color:#fffaf0";

/** What a press just started, above the card until the page shows the result. */
export const SAYING =
  "position:absolute;left:16px;top:3px;font-size:14px;line-height:18px;font-weight:600;color:#23504c";

/** The place of the picture. */
export const STAGE = "position:relative;width:100%;height:calc(310px + 22vw)";

/** The opening through which the room is seen. The browser scrolls it when a pin
 * outside it gets the focus. */
export const OPENING =
  "position:absolute;left:0;top:0;width:100%;height:100%;overflow:hidden";

const GLIDE = "left .45s ease,top .45s ease,height .45s ease";

/** Places the picture by how far along it is. See `camera.ts`. The picture is 2.2
 * times as wide as it is high, and `STAGE` says how high the opening is. So the
 * picture is 682px and 48.4vw wide at zoom 1. The labels of the pins are as
 * large as its text, so they vanish while the whole room is in view. Then the
 * picture is lower than the opening, and two shadows continue the ceiling and
 * the floor. */
export function picture(
  x: number,
  y: number,
  zoom: number,
  glides: boolean,
): string {
  const move = glides ? `;transition:${GLIDE}` : "";
  return zoom === 0
    ? "font-size:0px;position:absolute;left:0;top:50%;width:100%;margin-top:-22.727%;aspect-ratio:2.2;box-shadow:0 -140px #d9bf95,0 140px #bd6a45"
    : `font-size:12.5px;position:absolute;left:calc(${x * 100}% - ${
      x * zoom * 682
    }px - ${x * zoom * 48.4}vw);top:${y * (1 - zoom) * 100}%;height:${
      zoom * 100
    }%;aspect-ratio:2.2${move}`;
}

/** One sheet of the drawing. */
export const SHEET = "position:absolute;left:0;top:0;width:100%;height:100%";

/** The sheet that feels presses. The shell gives a frame its own least height
 * unless the element around it states a ratio. */
export const TOUCH_SHEET =
  "position:absolute;left:0;top:0;width:100%;aspect-ratio:2.2";

/** The clear button that takes the presses until the sheet has loaded. */
export const EARLY =
  "position:absolute;left:0;top:0;width:100%;height:100%;padding:0;border:0;background-color:transparent;cursor:crosshair";

/** The whiteboard in the picture. Its text grows with the picture. */
export function boardText(zoom: number): string {
  const share = zoom * 0.0335;
  const size = zoom === 0
    ? "calc(1px + 0.62vw)"
    : `calc(310px * ${share} + 22vw * ${share})`;
  return `position:absolute;left:60.7%;top:12.2%;width:17.6%;height:28.4%;box-sizing:border-box;margin:0;padding:.4em .5em;border:0;overflow:hidden;background-color:transparent;color:#23407a;text-align:left;font-family:"Bradley Hand","Segoe Print","Comic Sans MS",cursive;font-weight:700;font-size:${size};line-height:1.22;cursor:pointer`;
}

/** The button of one pin. Its head sits exactly on the pin's place. */
export function pinButton(at: Place): string {
  return `position:absolute;left:${at.x * 100}%;top:${
    at.y * 100
  }%;width:44px;height:44px;margin:-22px 0 0 -22px;padding:0;border:0;background-color:transparent;display:flex;align-items:center;justify-content:center;font-size:inherit;cursor:pointer;overflow:visible`;
}

/** The round head of a pin. */
export function pinHead(state: string, isNew: boolean): string {
  const paint = state === "fixed"
    ? "background-color:#3d8a5a;color:#ffffff;border:3px solid #ffffff"
    : state === "unsure"
    ? "background-color:#fffaf0;color:#8a3b1c;border:3px dashed #8a3b1c"
    : "background-color:#c4321f;color:#ffffff;border:3px solid #ffffff";
  const halo = isNew ? "0 0 0 5px #ffd23f" : "0 2px 6px rgba(30,20,10,.55)";
  return `position:relative;z-index:3;box-sizing:border-box;flex:none;width:32px;height:32px;border-radius:50%;display:flex;align-items:center;justify-content:center;font-size:17px;line-height:1;font-weight:800;${paint};box-shadow:${halo}`;
}

/** The ring around the pin that is on the card. */
export function openRing(at: Place): string {
  return `position:absolute;left:${at.x * 100}%;top:${
    at.y * 100
  }%;width:44px;height:44px;margin:-22px 0 0 -22px;border-radius:50%;background-color:#2b2623`;
}

/** The mark on the place that was just pressed. */
export function draftMark(x: number, y: number): string {
  return `position:absolute;left:${x * 100}%;top:${
    y * 100
  }%;z-index:3;width:36px;height:36px;margin:-18px 0 0 -18px;box-sizing:border-box;border:4px solid #2b2623;border-radius:50%;background-color:rgba(255,210,63,.75);box-shadow:0 0 0 4px #fffaf0`;
}

/** The dot in the middle of that mark. */
export const DRAFT_DOT =
  "position:absolute;left:11px;top:11px;width:6px;height:6px;border-radius:50%;background-color:#2b2623";

/** The controls in the corner of the picture. */
export const VIEW_CONTROLS =
  "position:absolute;right:10px;bottom:10px;z-index:5;display:flex;gap:6px";

/** A round control on the picture. */
export const VIEW_BUTTON =
  "width:46px;height:46px;padding:0;border:0;border-radius:50%;background-color:#23504c;color:#fff6e4;box-shadow:0 2px 6px rgba(30,20,10,.5);font-family:inherit;font-size:25px;line-height:1;font-weight:600;cursor:pointer";

/** The first line of a card. */
export const KICKER =
  "margin:0 0 6px;font-size:14.5px;line-height:1.3;font-weight:600;color:#5d5146";

/** The words of a pin. */
export const PIN_TEXT =
  "margin:0 0 10px;font-size:26px;line-height:1.2;font-weight:700";

/** A heading for the other cards. */
export const HEADING =
  "margin:0 0 10px;font-size:23px;line-height:1.25;font-weight:700";

/** Ordinary text. */
export const TEXT = "margin:0 0 12px";

/** Text below the lines of the whiteboard. */
export const TEXT_BELOW = "margin:18px 0 12px";

/** Why a pin may no longer be true. */
export const WARNING =
  "margin:0 0 12px;padding:10px 12px;border-left:5px solid #c4321f;background-color:#fbe3d3";

/** What someone can do about their own name. */
export const HINT =
  "margin:0 0 14px;padding:10px 12px;border-radius:4px;background-color:#dcebe4";

/** A row of large controls. */
export const ACTIONS = "display:flex;flex-wrap:wrap;gap:10px;margin:0 0 16px";

/** The main control, large enough for floury hands. */
export const PRIMARY =
  "flex:1 1 150px;min-height:56px;padding:6px 18px;border:0;border-radius:14px;background-color:#23504c;color:#ffffff;font-family:inherit;font-size:18px;line-height:1.2;font-weight:700;cursor:pointer";

/** The main control on a line of its own. */
export const PRIMARY_WIDE =
  "display:block;width:100%;min-height:56px;margin:12px 0;padding:6px 18px;border:0;border-radius:14px;background-color:#23504c;color:#ffffff;font-family:inherit;font-size:18px;line-height:1.2;font-weight:700;cursor:pointer";

/** Another control of the same size. */
export const SECONDARY =
  "flex:1 1 130px;min-height:56px;padding:6px 14px;border:2px solid #23504c;border-radius:14px;background-color:#fffaf0;color:#23504c;font-family:inherit;font-size:17px;line-height:1.2;font-weight:700;cursor:pointer";

/** Another control on a line of its own. */
export const SECONDARY_WIDE =
  "display:block;width:100%;min-height:52px;margin:12px 0;padding:6px 14px;border:2px solid #23504c;border-radius:14px;background-color:#fffaf0;color:#23504c;font-family:inherit;font-size:17px;line-height:1.2;font-weight:700;cursor:pointer";

/** A control for rare things. */
export const QUIET =
  "min-height:44px;margin:0 18px 0 0;padding:0;border:0;background-color:transparent;color:#23504c;font-family:inherit;font-size:16px;font-weight:600;text-decoration:underline;cursor:pointer";

/** One of two choices. */
export function choice(chosen: boolean): string {
  return `flex:1 1 140px;min-height:52px;padding:6px 12px;border-radius:14px;border:3px solid ${
    chosen ? "#23504c" : "#cbb893"
  };background-color:${
    chosen ? "#dcebe4" : "#fffaf0"
  };color:#2b2623;font-family:inherit;font-size:16px;line-height:1.2;font-weight:${
    chosen ? 700 : 500
  };cursor:pointer`;
}

/** What a field is for. */
export const FIELD_LABEL =
  "display:block;margin:0 0 4px;font-size:18px;font-weight:700";

/** Where someone writes. */
export const FIELD =
  "display:block;width:100%;box-sizing:border-box;margin:6px 0 12px;min-height:102px;padding:12px;border:2px solid #a8926a;border-radius:12px;background-color:#ffffff;color:#2b2623;font-family:inherit;font-size:18px;font-weight:500;line-height:1.35";

/** What someone fills in about the pin on the card. */
export const WORK =
  "margin:0 0 12px;padding:12px;border:2px dashed #a8926a;border-radius:12px";

/** A photo of a repair. */
export const PHOTO =
  "display:block;width:100%;max-height:340px;margin:12px 0;border-radius:12px;object-fit:cover";

/** One line of the history. */
export const NOTE = "margin:0;padding:9px 0;border-bottom:1px solid #dccba9";

/** When something happened. */
export const WHEN = "color:#5d5146;font-size:15px";

/** The name of the bakery. */
export const NAME_OF_ROOM = "margin:0;font-size:19px;line-height:1.3";

/** A photo of the real room in place of the drawing. */
export const ROOM_PHOTO =
  "position:absolute;left:0;top:0;width:100%;height:100%;object-fit:cover";

/** Returns the sign in a pin's head. */
export function pinSign(state: string): string {
  return state === "fixed" ? "✓" : state === "unsure" ? "?" : "!";
}

/**
 * The paper label with a pin's first words. It hangs under the pin, or stands
 * above it near the top of the picture. Every pin head lies above every label,
 * so a long label cannot hide a pin.
 */
export function pinLabel(y: number): string {
  return `z-index:2;position:absolute;left:calc(22px - 4.3em);${
    y < 0.34 ? "bottom" : "top"
  }:42px;width:8.6em;box-sizing:border-box;padding:.3em .45em;border-radius:3px;overflow:hidden;background-color:#fffdf4;color:#2b2623;box-shadow:0 .16em .4em rgba(30,20,10,.45);font-family:inherit;font-size:1em;line-height:1.2;font-weight:600;text-align:center`;
}

/** Shows one card of the column and hides the others. */
export function card(shown: boolean): string {
  return `display:${shown ? "block" : "none"}`;
}

/** Shows a card of the column while `front` holds its number. */
export function onlyFor(front: number, number: number): string {
  return card(front === number);
}

/** The strip of places under the picture. Its dots show where pins are. */
export const PLACES = "position:relative;display:flex;background-color:#23504c";

/** One place on the strip. */
export function placeButton(here: boolean): string {
  return `position:relative;z-index:1;flex:1 1 0;min-width:0;min-height:58px;padding:22px 2px 4px;border:0;border-bottom:5px solid ${
    here ? "#ffd23f" : "#23504c"
  };background-color:transparent;color:#fff6e4;font-family:inherit;font-size:14px;line-height:1.15;font-weight:600;cursor:pointer`;
}

/** One pin on the strip. */
export function stripDot(along: number, state: string, isNew: boolean): string {
  const size = isNew ? 14 : 8;
  const paint = isNew
    ? "background-color:#ffd23f"
    : state === "unsure"
    ? "box-sizing:border-box;border:2px solid #f0a98c"
    : "background-color:#f0a98c";
  return `position:absolute;z-index:0;left:${along * 100}%;top:${
    13 - size / 2
  }px;width:${size}px;height:${size}px;margin-left:${
    -size / 2
  }px;border-radius:50%;${paint}`;
}

/** One change since the last shift. */
export const NEWS =
  "display:block;width:100%;box-sizing:border-box;margin:0 0 10px;padding:11px 14px;border:0;border-left:6px solid #ffd23f;border-radius:4px;background-color:#fdf0c4;color:#2b2623;font-family:inherit;font-size:17px;line-height:1.35;text-align:left;cursor:pointer";

/** One of the two sliders that move the marked place. */
export const SLIDER = "display:block;margin:12px 0 0;font-weight:600";

/** The slider itself, tall enough for a thumb. */
export const RANGE = "display:block;width:100%;height:44px;margin:0";
