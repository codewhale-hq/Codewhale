#!/usr/bin/env node
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const WALL = join(ROOT, "..", "docs", "assets", "contributors.png");
const PEOPLE = join(ROOT, "..", "docs", "contributors.json");
const LATTICE = join(ROOT, "data", "whale-lattice.json");
const RECORD = join(ROOT, "data", "contributor-whale.json");
const SIZES = [768, 1536];
const COLUMNS = 26;
const CELL = 52;
const FACE = 44;
const LEFT = 28;
const TOP = 80;
const GOLDEN = 0.6180339887498949;

const file = (size) => join(ROOT, "public", "brand", `contributors-${size}.webp`);
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");

const { size: BOX, crowd } = JSON.parse(readFileSync(LATTICE, "utf8"));
const seats = crowd.rows.flatMap((line, row) =>
  Array.from(line).flatMap((cell, column) => (cell === "." ? [] : [{ x: crowd.x + column * crowd.pitch, y: crowd.y + row * crowd.pitch, pouch: cell === "o" }])),
);
const { people, unlinked_commit_names: unlinked } = JSON.parse(readFileSync(PEOPLE, "utf8"));
const logins = people.map((person) => person.login);
const known = new Set(logins.map((login) => login.toLowerCase()));
const names = [...logins, ...unlinked.filter((name) => !known.has(name.toLowerCase()))];
const describe = () =>
  `${JSON.stringify({ source: "docs/assets/contributors.png", sha256: sha(readFileSync(WALL)), people: seats.length, images: Object.fromEntries(SIZES.map((size) => [size, sha(readFileSync(file(size)))])) }, null, 1)}\n`;
const escape = (text) => text.replace(/[&<>]/g, (sign) => `&#${sign.charCodeAt(0)};`);
if (names.length !== seats.length) throw new Error(`[contributor-whale] ${names.length} names for ${seats.length} places. Run npm run media:whale`);

if (process.argv.includes("--check")) {
  if (!existsSync(RECORD) || SIZES.some((size) => !existsSync(file(size))) || readFileSync(RECORD, "utf8") !== describe()) {
    console.error("[contributor-whale] stale. Run npm run media:whale");
    process.exit(1);
  }
} else {
  const { default: sharp } = await import("sharp");
  const order = seats.map((_, index) => index).sort((left, right) => ((left * GOLDEN) % 1) - ((right * GOLDEN) % 1));
  for (const size of SIZES) {
    const scale = size / BOX;
    const across = Math.round(crowd.pitch * scale * 0.93);
    const middle = across / 2;
    const disc = (inner) => Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="${across}" height="${across}">${inner}</svg>`);
    const mask = disc(`<circle cx="${middle}" cy="${middle}" r="${middle - 0.5}"/>`);
    const line = size / 1100;
    const ring = (color) => disc(`<circle cx="${middle}" cy="${middle}" r="${middle - 0.5 - line / 2}" fill="none" stroke="${color}" stroke-width="${line}"/>`);
    const initials = (name) =>
      disc(
        `<rect width="100%" height="100%" fill="#dce9f7"/><text x="50%" y="50%" dy="0.36em" text-anchor="middle" font-family="Helvetica Neue, Hiragino Sans GB, sans-serif" font-weight="500" font-size="${across * 0.42}" fill="#23508f">${escape(Array.from(name).slice(0, 2).join(""))}</text>`,
      );
    const layers = await Promise.all(
      seats.map(async (seat, index) => {
        const person = order[index];
        const tile = await sharp(WALL)
          .extract({ left: LEFT + (person % COLUMNS) * CELL + 1, top: TOP + Math.floor(person / COLUMNS) * CELL + 1, width: FACE - 2, height: FACE - 2 })
          .removeAlpha()
          .png()
          .toBuffer();
        const blank = (await sharp(tile).stats()).channels.every((channel) => channel.max < 40);
        const picture = blank || person >= logins.length ? initials(names[person]) : tile;
        const face = await sharp(picture)
          .resize(across, across)
          .ensureAlpha()
          .composite([{ input: mask, blend: "dest-in" }, { input: ring(seat.pouch ? "#35b3a0" : "#5b8fdc") }])
          .png()
          .toBuffer();
        return { input: face, left: Math.round(seat.x * scale - middle), top: Math.round(seat.y * scale - middle) };
      }),
    );
    const { size: bytes } = await sharp({ create: { width: size, height: size, channels: 4, background: { r: 0, g: 0, b: 0, alpha: 0 } } })
      .composite(layers)
      .webp({ quality: 80, alphaQuality: 90, effort: 6 })
      .toFile(file(size));
    console.log(`[contributor-whale] ${file(size)} ${Math.round(bytes / 1024)} KB`);
  }
  writeFileSync(RECORD, describe());
}
console.log(`[contributor-whale] ${seats.length} people`);
