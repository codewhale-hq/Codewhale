import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { COLOR_TOLERANCE, compact, displayWidth, parse, strip } from "../scripts/terminal-frame.mjs";

const text = (cells: [string, unknown][]) => cells.map(([ch]) => ch).join("");

describe("terminal frame parser", () => {
  it("gives a double-width character two columns and keeps the row at its width", () => {
    const [row] = parse("a✅✅ b", 10, 1, "fixture");
    expect(text(row)).toBe("a✅✅ b   ");
    expect(displayWidth(text(row))).toBe(10);
    expect(row.filter(([, style]) => style.wide).map(([ch]) => ch)).toEqual(["✅", "✅"]);
  });

  it("keeps each double-width character in a run of its own", () => {
    const { styles, lines } = compact(parse("a✅✅ b", 10, 1, "fixture"));
    const wide = lines[0].filter(([, index]) => styles[index].wide);
    expect(wide.map(([run]) => run)).toEqual(["✅", "✅"]);
    expect(lines[0].map(([run]) => run).join("")).toBe("a✅✅ b   ");
  });

  it("joins a combining mark to the cell before it", () => {
    const [row] = parse("e\u0301 x", 6, 1, "fixture");
    expect(row.slice(0, 3).map(([ch]) => ch)).toEqual(["e\u0301", " ", "x"]);
    expect(displayWidth(text(row))).toBe(6);
  });

  it("measures full-width and half-width East Asian text the way a terminal does", () => {
    expect(displayWidth("ユーザー")).toBe(8);
    expect(displayWidth("ｱｲｳ")).toBe(3);
    expect(displayWidth("中文한글")).toBe(8);
    expect(displayWidth("✅🚀🟢")).toBe(6);
    expect(displayWidth("─┃▏⠐●◆✓›…")).toBe(9);
  });

  it("skips a hyperlink that spans a style change and keeps the linked text", () => {
    const ansi = "\x1b]8;;file:///tmp/demo/ls.py\x1b\\\x1b[1mls\x1b[0m.py\x1b]8;;\x1b\\ ok";
    const [row] = parse(ansi, 10, 1, "fixture");
    expect(text(row)).toBe("ls.py ok  ");
    expect(row.map(([, style]) => Boolean(style.bold))).toEqual([true, true, false, false, false, false, false, false, false, false]);
    expect(strip(ansi)).toBe("ls.py ok");
  });

  it("refuses a row wider than the frame", () => {
    expect(() => parse("ab✅", 3, 1, "fixture")).toThrow(/wider than 3/);
  });
});

const channels = (color: string) => [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16));
const distance = (a: string, b: string) => Math.max(...channels(a).map((value, at) => Math.abs(value - channels(b)[at])));

describe("terminal frame runs", () => {
  const on = (bg: [number, number, number], run: string) => `\x1b[48;2;${bg.join(";")}m${run}`;

  it("draws neighbouring cells as one run while their colours stay within the tolerance of the run's first cell", () => {
    const cells = parse(`${on([11, 50, 80], "a")}${on([11, 52, 83], "b")}${on([11, 54, 84], "c")}${on([11, 60, 96], "d")}\x1b[0m`, 4, 1, "fixture");
    const { styles, lines } = compact(cells);
    expect(lines[0].map(([run]) => run)).toEqual(["abc", "d"]);
    expect(styles[lines[0][0][1]].bg).toBe("#0b3250");
    expect(styles[lines[0][1][1]].bg).toBe("#0b3c60");
    expect(compact(cells, 0).lines[0].map(([run]) => run)).toEqual(["a", "b", "c", "d"]);
  });

  it("measures a run against its first cell, so a slow gradient cannot drift", () => {
    const green = (g: number, ch: string) => `\x1b[48;2;0;${g};0m${ch}`;
    const cells = parse(`${green(50, "a")}${green(53, "b")}${green(56, "c")}${green(59, "d")}\x1b[0m`, 4, 1, "fixture");
    const { styles, lines } = compact(cells);
    expect(lines[0].map(([run]) => run)).toEqual(["ab", "cd"]);
    expect(lines[0].map(([, index]) => styles[index].bg)).toEqual(["#003200", "#003800"]);
    const grey = (v: number, ch: string) => `\x1b[38;2;${v};${v};${v}m${ch}`;
    const adopted = compact(parse(`  ${grey(100, "a")}${grey(103, "b")}${grey(106, "c")}\x1b[0m`, 5, 1, "fixture"));
    expect(adopted.lines[0].map(([run]) => run)).toEqual(["  ab", "c"]);
  });

  it("keeps the colour of an underline under a space", () => {
    const ink = (rgb: string, run: string) => `\x1b[4;38;2;${rgb}m${run}`;
    const { styles, lines } = compact(parse(`${ink("200;40;40", " ")}${ink("40;40;200", "a")}\x1b[0m`, 2, 1, "fixture"));
    expect(lines[0].map(([run]) => run)).toEqual([" ", "a"]);
    expect(lines[0].map(([, index]) => styles[index].fg)).toEqual(["#c82828", "#2828c8"]);
  });

  it("keeps a change of weight, underline or text colour as its own run", () => {
    const cells = parse("a\x1b[1mb\x1b[0m\x1b[4mc\x1b[0m\x1b[38;2;200;40;40md\x1b[0m", 4, 1, "fixture");
    const { styles, lines } = compact(cells);
    expect(lines[0].map(([run]) => run)).toEqual(["a", "b", "c", "d"]);
    expect(lines[0].map(([, index]) => Boolean(styles[index].bold))).toEqual([false, true, false, false]);
    expect(lines[0].map(([, index]) => Boolean(styles[index].underline))).toEqual([false, false, true, false]);
  });

  it("keeps every released cell within the tolerance of its capture, in frames light enough to ship", () => {
    const dir = new URL("./terminal-captures/released/", import.meta.url);
    const provenance = JSON.parse(readFileSync(new URL("provenance.json", dir), "utf8")) as {
      frames: { file: string; columns: number; rows: number }[];
    };
    let runs = 0;
    let rows = 0;
    for (const entry of provenance.frames) {
      const cellRows = parse(readFileSync(new URL(entry.file, dir), "utf8"), entry.columns, entry.rows, entry.file);
      const { styles, lines } = compact(cellRows);
      cellRows.forEach((cells, row) => {
        const drawn = lines[row].flatMap(([run, index]) => [...run].map((ch) => [ch, styles[index]] as const));
        const captured = cells.flatMap(([cell, style]) => [...cell].map((ch) => [ch, style] as const));
        expect(drawn.map(([ch]) => ch).join(""), `${entry.file} row ${row}`).toBe(captured.map(([ch]) => ch).join(""));
        const off = captured.filter(([ch, style], at) => {
          const got = drawn[at][1];
          if (distance(style.bg, got.bg) > COLOR_TOLERANCE || Boolean(style.dim) !== Boolean(got.dim)) return true;
          if (Boolean(style.underline) !== Boolean(got.underline) || Boolean(style.strike) !== Boolean(got.strike)) return true;
          if (ch === " " && !style.underline && !style.strike) return false;
          return distance(style.fg, got.fg) > COLOR_TOLERANCE || Boolean(style.bold) !== Boolean(got.bold) || Boolean(style.italic) !== Boolean(got.italic);
        });
        expect(off, `${entry.file} row ${row}`).toEqual([]);
        runs += lines[row].length;
        rows += 1;
      });
    }
    expect(COLOR_TOLERANCE).toBeLessThanOrEqual(4);
    expect(runs / rows).toBeLessThan(10);
  });
});
