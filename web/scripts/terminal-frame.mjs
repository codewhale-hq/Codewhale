import { hex, paletteColor } from "./terminal-palette.mjs";

export const DEFAULT_FG = paletteColor(252);
export const DEFAULT_BG = paletteColor(234);

const HYPERLINK = /\x1b\]8;[^\x07\x1b]*(?:\x07|\x1b\\)/gu;
const WIDE = /[\p{Emoji_Presentation}\u1100-\u115f\u2e80-\u303e\u3041-\u33ff\u3400-\u4dbf\u4e00-\u9fff\ua000-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff01-\uff60\uffe0-\uffe6\u{20000}-\u{3fffd}]/u;
const ZERO_WIDTH = /[\p{Mn}\u1160-\u11ff\u200d\ufe0f]/u;
const ESCAPE_OR_CONTROL = /\x1b\[([0-9;]*)m|[\x00-\x1f\x7f]/gu;

export function displayWidth(text) {
  let width = 0;
  for (const ch of text) width += ZERO_WIDTH.test(ch) ? 0 : WIDE.test(ch) ? 2 : 1;
  return width;
}

function freshState() {
  return { fg: null, bg: null, bold: false, dim: false, italic: false, underline: false, strike: false, reverse: false };
}

function applySgr(state, params, where) {
  const p = params.length ? params : [0];
  for (let i = 0; i < p.length; i++) {
    const c = p[i];
    if (c === 0) Object.assign(state, freshState());
    else if (c === 1) state.bold = true;
    else if (c === 2) state.dim = true;
    else if (c === 3) state.italic = true;
    else if (c === 4) state.underline = true;
    else if (c === 7) state.reverse = true;
    else if (c === 9) state.strike = true;
    else if (c === 22) state.bold = state.dim = false;
    else if (c === 23) state.italic = false;
    else if (c === 24) state.underline = false;
    else if (c === 27) state.reverse = false;
    else if (c === 29) state.strike = false;
    else if (c >= 30 && c <= 37) state.fg = paletteColor(c - 30);
    else if (c >= 90 && c <= 97) state.fg = paletteColor(c - 90 + 8);
    else if (c >= 40 && c <= 47) state.bg = paletteColor(c - 40);
    else if (c >= 100 && c <= 107) state.bg = paletteColor(c - 100 + 8);
    else if (c === 39) state.fg = null;
    else if (c === 49) state.bg = null;
    else if ((c === 38 || c === 48) && p[i + 1] === 5 && p[i + 2] <= 255) {
      state[c === 38 ? "fg" : "bg"] = paletteColor(p[i + 2]);
      i += 2;
    } else if ((c === 38 || c === 48) && p[i + 1] === 2 && p.slice(i + 2, i + 5).every((v) => v <= 255) && i + 4 < p.length) {
      state[c === 38 ? "fg" : "bg"] = hex(p[i + 2], p[i + 3], p[i + 4]);
      i += 4;
    } else {
      throw new Error(`${where}: unhandled SGR ${params.join(";")}`);
    }
  }
}

function styleOf(state) {
  let fg = state.fg ?? DEFAULT_FG;
  let bg = state.bg ?? DEFAULT_BG;
  if (state.reverse) [fg, bg] = [bg, fg];
  return {
    fg,
    bg,
    ...(state.bold ? { bold: true } : {}),
    ...(state.italic ? { italic: true } : {}),
    ...(state.dim ? { dim: true } : {}),
    ...(state.underline ? { underline: true } : {}),
    ...(state.strike ? { strike: true } : {}),
  };
}

export function parse(ansi, columns, rows, where) {
  const state = freshState();
  const input = (ansi.endsWith("\n") ? ansi.slice(0, -1) : ansi).replace(HYPERLINK, "");
  const cellRows = input.split("\n").map((line, row) => {
    const cells = [];
    let width = 0;
    let last = 0;
    const put = (text) => {
      for (const ch of text) {
        if (ZERO_WIDTH.test(ch)) {
          if (cells.length) cells.at(-1)[0] += ch;
        } else if (WIDE.test(ch)) {
          cells.push([ch, { ...styleOf(state), wide: true }]);
          width += 2;
        } else {
          cells.push([ch, styleOf(state)]);
          width += 1;
        }
      }
    };
    for (const match of line.matchAll(ESCAPE_OR_CONTROL)) {
      put(line.slice(last, match.index));
      if (match[1] === undefined) throw new Error(`${where} row ${row + 1}: unhandled control ${JSON.stringify(match[0])}`);
      applySgr(state, match[1] === "" ? [] : match[1].split(";").map(Number), `${where} row ${row + 1}`);
      last = match.index + match[0].length;
    }
    put(line.slice(last));
    if (width > columns) throw new Error(`${where} row ${row + 1}: ${width} cells, wider than ${columns}`);
    const blank = styleOf(freshState());
    for (; width < columns; width++) cells.push([" ", blank]);
    return cells;
  });
  if (cellRows.length !== rows) throw new Error(`${where}: ${cellRows.length} rows, provenance says ${rows}`);
  return cellRows;
}

export const COLOR_TOLERANCE = 4;

function channels(color) {
  return [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16));
}

function near(a, b, tolerance) {
  if (a === b) return true;
  const x = channels(a);
  const y = channels(b);
  return x.every((value, at) => Math.abs(value - y[at]) <= tolerance);
}

const decoration = (style) => `${style.underline ? 1 : 0}${style.strike ? 1 : 0}${style.dim ? 1 : 0}`;
const weight = (style) => `${style.bold ? 1 : 0}${style.italic ? 1 : 0}`;

export function compact(cellRows, tolerance = COLOR_TOLERANCE) {
  const styles = [];
  const styleIndex = new Map();
  const indexOf = (style) => {
    const key = JSON.stringify(style);
    if (!styleIndex.has(key)) {
      styleIndex.set(key, styles.length);
      styles.push(style);
    }
    return styleIndex.get(key);
  };
  const lines = cellRows.map((cells) => {
    const runs = [];
    for (const [ch, style] of cells) {
      const blank = ch === " ";
      const lined = Boolean(style.underline || style.strike);
      const last = runs.at(-1);
      const joins =
        last &&
        !style.wide &&
        !last.style.wide &&
        decoration(last.style) === decoration(style) &&
        near(last.style.bg, style.bg, tolerance) &&
        (!lined || near(last.style.fg, style.fg, tolerance)) &&
        (blank || last.blank || (weight(last.style) === weight(style) && near(last.style.fg, style.fg, tolerance)));
      if (joins) {
        if (last.blank && !blank) {
          last.style = { ...style, bg: last.style.bg, ...(lined ? { fg: last.style.fg } : {}) };
          last.blank = false;
        }
        last.text += ch;
        continue;
      }
      const plain = { fg: lined ? style.fg : DEFAULT_FG, bg: style.bg, ...(style.dim ? { dim: true } : {}), ...(style.underline ? { underline: true } : {}), ...(style.strike ? { strike: true } : {}) };
      runs.push({ text: ch, style: blank ? plain : style, blank });
    }
    return runs.map((run) => [run.text, indexOf(run.style)]);
  });
  return { styles, lines };
}

export function strip(ansi) {
  return ansi.replace(HYPERLINK, "").replace(ESCAPE_OR_CONTROL, (m, sgr) => {
    if (sgr === undefined && m !== "\n") throw new Error(`unhandled control ${JSON.stringify(m)}`);
    return sgr === undefined ? m : "";
  });
}
