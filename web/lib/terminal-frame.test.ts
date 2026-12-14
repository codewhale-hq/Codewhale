import { describe, expect, it } from "vitest";
import { compact, displayWidth, parse, strip } from "../scripts/terminal-frame.mjs";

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
