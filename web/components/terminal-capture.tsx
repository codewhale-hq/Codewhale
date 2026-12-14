import type { CSSProperties } from "react";
import type { TerminalCaptureFrame, TerminalCaptureStyle } from "@/lib/terminal-capture-types";

export type TerminalCaptureData = Pick<TerminalCaptureFrame, "file" | "cols"> & {
  styles: readonly TerminalCaptureStyle[];
  lines: readonly (readonly (readonly [string, number])[])[];
};

const BRAILLE = /[⠀-⣿]/;

function runStyle(style: TerminalCaptureStyle): CSSProperties {
  return {
    color: style.fg,
    backgroundColor: style.bg,
    fontWeight: style.bold ? 700 : undefined,
    fontStyle: style.italic ? "italic" : undefined,
    opacity: style.dim ? 0.6 : undefined,
    textDecoration: style.underline ? "underline" : style.strike ? "line-through" : undefined,
  };
}

/**
 * A real terminal frame as live HTML text: the PTY cells the terminal
 * emulator parsed (lib/terminal-captures/released, compacted by
 * scripts/render-released-capture.mjs), drawn as styled runs in the system
 * monospace font. Nothing is staged and no character is changed; cells
 * whose colours are within COLOR_TOLERANCE of each other share a run.
 *
 * The frame or a contiguous detail scales with the frame's width and the
 * grid's column count, staying live, selectable text.
 * Assistive technology gets one summary (`label`); the glyph-by-glyph grid
 * is presentation. Braille cells (the whale mark) are pinned to one column
 * each, and double-width cells such as emoji to two, because system
 * monospace fonts draw them from a fallback font.
 */
export function TerminalCapture({
  label,
  regionLabel,
  rows,
  data,
}: {
  data: TerminalCaptureData;
  label: string;
  regionLabel: string;
  rows?: readonly [number, number];
}) {
  const start = rows ? Math.max(0, Math.min(data.lines.length - 1, rows[0])) : 0;
  const end = rows ? Math.max(start + 1, Math.min(data.lines.length, rows[1])) : data.lines.length;
  const lines = data.lines.slice(start, end);
  const styles = data.styles;
  // The padding around the grid continues the frame's own top and bottom rows.
  const top = styles[lines[0][0][1]].bg;
  const bottom = styles[lines[lines.length - 1][0][1]].bg;
  return (
    <div className="term-capture-scroll" dir="ltr" lang="en" role="region" aria-label={regionLabel} tabIndex={0}>
      <pre
        className="term-capture"
        role="img"
        aria-label={label}
        data-capture-file={data.file}
        data-capture-row-start={start + 1}
        data-capture-row-end={end}
        style={{ background: `linear-gradient(${top}, ${bottom})`, ["--cols" as string]: data.cols } as CSSProperties}
      >
        {lines.map((runs, row) => (
          <span key={row} className="term-capture-row">
            {runs.map(([text, index], run) => (
              <span key={run} style={runStyle(styles[index])}>
                {styles[index].wide ? (
                  <span className="term-capture-cell term-capture-wide">{text}</span>
                ) : BRAILLE.test(text)
                  ? [...text].map((ch, i) =>
                      BRAILLE.test(ch) ? (
                        <span key={i} className="term-capture-cell">
                          {ch}
                        </span>
                      ) : (
                        ch
                      ),
                    )
                  : text}
              </span>
            ))}
          </span>
        ))}
      </pre>
    </div>
  );
}
