export interface FrameCellStyle {
  fg: string;
  bg: string;
  bold?: true;
  italic?: true;
  dim?: true;
  underline?: true;
  strike?: true;
  wide?: true;
}

export type FrameCell = [string, FrameCellStyle];

export const DEFAULT_FG: string;
export const DEFAULT_BG: string;

export function displayWidth(text: string): number;
export function parse(ansi: string, columns: number, rows: number, where: string): FrameCell[][];
export const COLOR_TOLERANCE: number;
export function compact(cellRows: FrameCell[][], tolerance?: number): { styles: FrameCellStyle[]; lines: [string, number][][] };
export function strip(ansi: string): string;
