import { TILE_WIDTH } from "./board-fit.ts";
import { TRUST_COLS } from "./ci-trust-layout.ts";
import { statusDotRules } from "./status-dot.ts";

export const LABELED_CELL_GRID_MARGIN_TOP = 9;
export const CHART_BOTTOM_INSET = 2;
const CELL_GRID_GAP = 1;
const CELL_GRID_MAX_SIZE = 7.5;
export const DASHBOARD_GRID_RULE =
  `.grid{display:grid;grid-auto-columns:${TILE_WIDTH}px;grid-auto-rows:1fr;justify-content:center;gap:12px;margin-bottom:12px}`;
export const TILE_BOX_RULE =
  `.tile{background:var(--surface);border:1px solid var(--border);border-radius:12px;padding:14px 16px;position:relative;isolation:isolate;overflow:hidden}`;
export const BOTTOM_CHART_RULES =
  `.tile.bottom-chart{display:flex;flex-direction:column}
  a.tile.link.bottom-chart{display:flex}
  .tile.bottom-chart .chart{margin-top:auto}`;
/**
 * The rows of the performance history pages. A benchmark's name takes as many
 * lines as it needs, and a job's name is cut to one line.
 */
export const HISTORY_ROW_RULES =
  `.brow,.crow{display:flex;align-items:center;gap:18px;background:var(--surface);border:1px solid var(--border);border-radius:10px;padding:8px 14px}
  .bspark,.cspark{flex:0 0 42%;min-width:0;position:relative}
  .bspark>div,.bspark>svg,.cspark>div,.cspark>svg{margin-top:0!important}
  .bmeta,.cmeta{flex:1 1 auto;min-width:0;display:flex;flex-direction:column;gap:2px}
  .bname,.cname{font-size:13px;color:var(--text-secondary)}
  .bname{overflow-wrap:anywhere}
  .cname{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}`;
/** The rows of a list of events in a tile, such as the recent commits. */
export const EVENT_ROW_RULES = `.ev{display:flex;align-items:center;gap:11px;padding:6px 0;font-size:13px}.ev+.ev{border-top:1px solid var(--divider)}
  .ev .t{color:var(--text-muted);min-width:54px;flex:none}
  .evtxt{flex:1;min-width:0;overflow:clip;overflow-clip-margin:3px;text-overflow:ellipsis;white-space:nowrap}
  .evtxt a{color:inherit;text-decoration:none;transition:color .1s}.evtxt:has(:focus-visible){white-space:normal}.evtxt a:hover{color:var(--text-strong)}.evtxt a.pr{color:var(--accent)}.evtxt a.pr:hover{text-decoration:underline}
  .evdur{color:var(--text-muted);text-decoration:none;text-align:right;min-width:64px;flex:none;font-variant-numeric:tabular-nums}
  a.evdur:hover{color:var(--accent)}
  .evarrow{color:var(--icon-subtle);text-decoration:none;flex:none;font-size:11px;transition:color .1s}
  .evarrow:hover{color:var(--text-subtle)}
  /* A list of rows wide enough to have room for them shows the columns marked
     evwide as well: how many lines the pull request that landed a row's
     commit removed and added, as red and green bars reaching left and right
     from a line in the middle, and how long it was open, as the time written
     out, aligned right, and a bar reaching right from a line. Both are on
     logarithmic scales, and both start at the same place in every row so
     their bars line up down the list. The sign at a bar's tip contrasts with
     the theme's red and green for lines in both themes. A bar of lines, and an
     age bar, is never narrower than a sliver, so the smallest changes and the
     quickest pull requests still show. */
  .evlist{container-type:inline-size}
  .evwide{display:none;flex:none;align-items:center;gap:6px;color:var(--text-muted);white-space:nowrap;font-variant-numeric:tabular-nums}
  @container (min-width:760px){.evwide{display:flex}}
  .evsize,.evbars{width:120px}
  .evbars{display:flex}
  .evhalf{flex:1;display:flex;height:11px}
  .evhalf:first-child{justify-content:flex-end;border-right:1px solid var(--text-faint)}
  .evbar{min-width:1px;height:100%;font-size:9px;line-height:11px;font-weight:700;color:var(--accent-contrast);overflow:hidden}
  .evbar.del{background:var(--lines-removed);border-radius:2px 0 0 2px;text-align:left}
  .evbar.add{background:var(--lines-added);border-radius:0 2px 2px 0;text-align:right}
  .evopen{width:85px}
  .evagetext{width:34px;text-align:right}
  .evtrack{display:flex;align-items:center;width:44px;height:11px;flex:none;border-left:1px solid var(--text-faint)}
  .evage{min-width:2px;height:5px;border-radius:0 2px 2px 0;background:var(--text-muted)}`;
export const TILE_LABEL_RULE =
  `.lbl{font-size:11px;line-height:15px;letter-spacing:.06em;text-transform:uppercase;color:var(--text-muted);margin:0 0 7px;display:flex;align-items:center;gap:7px;white-space:nowrap}`;

export function labeledCellGridRule(
  chartHeight: number,
): string {
  return `.cells.labeled{margin-top:${LABELED_CELL_GRID_MARGIN_TOP}px;height:${chartHeight}px;align-content:end;align-items:start;transform:translateY(-${CHART_BOTTOM_INSET}px)}`;
}

export function tileContentRules(
  chartHeight: number,
): string {
  return `${TILE_LABEL_RULE}
  .lbl .spacer{flex:1}
  .drill{min-width:0;overflow:hidden;text-overflow:ellipsis;font-size:10px;color:var(--text-muted);letter-spacing:0;text-transform:none}
  .hfacet{min-width:0;overflow:hidden;text-overflow:ellipsis;font-size:11px;color:var(--text-muted);letter-spacing:0;text-transform:none;font-variant-numeric:tabular-nums;margin-right:8px}
  .big{font-size:30px;font-weight:600;margin:0;line-height:1.2;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .big small{font-size:13px;font-weight:400;color:var(--text-muted)}
  .sub{font-size:13px;color:var(--text-muted);margin:5px 0 0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .running{display:inline-flex;align-items:center;gap:5px;font-size:10px;color:var(--text-muted);letter-spacing:.02em;text-transform:none;margin-top:10px}
  .lbl .running{margin-top:0;margin-right:8px}
  .rdot{width:7px;height:7px;border-radius:50%;background:var(--running);flex:none}
  .tile-detail-list{max-height:${
    chartHeight + 9
  }px;overflow-y:auto;overflow-x:hidden;scrollbar-gutter:stable}
  .tile-detail-list>div{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .tile-detail-list .dot{margin-right:6px;vertical-align:middle}
  .chart>span:last-child{bottom:${CHART_BOTTOM_INSET}px!important}
  .cells{display:grid;grid-template-columns:repeat(${TRUST_COLS},min(${CELL_GRID_MAX_SIZE}px,calc((100% - ${
    (TRUST_COLS - 1) * CELL_GRID_GAP
  }px)/${TRUST_COLS})));column-gap:${CELL_GRID_GAP}px;row-gap:${CELL_GRID_GAP}px;justify-content:space-between;margin-top:10px}
  ${labeledCellGridRule(chartHeight)}
  .cells.labeled .cell{width:100%}
  .cells.labeled+span{font-weight:700;text-shadow:-1px -1px 0 var(--surface),1px -1px 0 var(--surface),-1px 1px 0 var(--surface),1px 1px 0 var(--surface),0 0 4px var(--surface);z-index:1}
  .cell{aspect-ratio:1;border-radius:1px}
  ${statusDotRules()}
  .swatch{display:inline-block;width:8px;height:8px;border-radius:2px;vertical-align:middle}
  a.tile.link{display:block;text-decoration:none;color:inherit;cursor:pointer}
  .tile.link{transition:border-color .12s}
  a.tile-head{display:block;text-decoration:none;color:inherit}`;
}
