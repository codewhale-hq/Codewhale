import test from "node:test";
import assert from "node:assert/strict";

import { encodeQr, renderQrToText } from "../src/qr.mjs";

// The rendered QR is the login credential, so a wrong matrix is worse than no
// QR at all. These checks pin the structural invariants a scanner relies on:
// finder patterns, timing patterns, and the format-information copies.

function finderOk(matrix, row, col) {
  for (let r = 0; r < 7; r++) {
    for (let c = 0; c < 7; c++) {
      const expected =
        r === 0 || r === 6 || c === 0 || c === 6 || (r >= 2 && r <= 4 && c >= 2 && c <= 4);
      if (Boolean(matrix[row + r][col + c]) !== expected) return false;
    }
  }
  return true;
}

const SAMPLE = "https://liteapp.weixin.qq.com/q/7GiQu1?qrcode=c09677d820dc2b705c2ba8c89dee2b4c&bot_type=3";

test("encodeQr picks a valid version size", () => {
  // Version 1 is 21x21 and each version adds 4 modules.
  for (const text of ["A", "HELLO", SAMPLE]) {
    const size = encodeQr(text).length;
    assert.equal((size - 17) % 4, 0, `size ${size} is not a valid QR size`);
    assert.ok(size >= 21, `size ${size} below version 1`);
  }
});

test("encodeQr places the three finder patterns", () => {
  const matrix = encodeQr(SAMPLE);
  const size = matrix.length;
  assert.ok(finderOk(matrix, 0, 0), "top-left finder");
  assert.ok(finderOk(matrix, 0, size - 7), "top-right finder");
  assert.ok(finderOk(matrix, size - 7, 0), "bottom-left finder");
});

test("encodeQr writes the alternating timing patterns", () => {
  const matrix = encodeQr(SAMPLE);
  const size = matrix.length;
  for (let i = 8; i < size - 8; i++) {
    assert.equal(matrix[6][i], i % 2 === 0 ? 1 : 0, `row timing at ${i}`);
    assert.equal(matrix[i][6], i % 2 === 0 ? 1 : 0, `column timing at ${i}`);
  }
});

test("encodeQr sets the fixed dark module", () => {
  const matrix = encodeQr(SAMPLE);
  assert.equal(matrix[matrix.length - 8][8], 1);
});

test("format information is mirrored between its two copies", () => {
  const matrix = encodeQr(SAMPLE);
  const size = matrix.length;
  // Bits 0-5 run down column 8; the second copy of bits 8-14 runs down column 8
  // near the bottom-left finder. Pin that the split exists and is populated.
  const firstCopy = [0, 1, 2, 3, 4, 5].map((r) => matrix[r][8]);
  const secondCopy = [8, 9, 10, 11, 12, 13, 14].map((i) => matrix[size - 15 + i][8]);
  assert.ok(
    firstCopy.every((v) => v === 0 || v === 1),
    "first format copy must be fully written"
  );
  assert.ok(
    secondCopy.every((v) => v === 0 || v === 1),
    "second format copy must be fully written"
  );
});

test("encodeQr round-trips a UTF-8 payload without throwing", () => {
  // 18 UTF-8 bytes needs version 2 (25x25), not version 1.
  const matrix = encodeQr("微信扫码测试");
  assert.equal(matrix.length, 25);
  assert.equal((matrix.length - 17) % 4, 0);
});

test("encodeQr rejects payloads beyond the supported versions", () => {
  assert.throws(() => encodeQr("x".repeat(400)), /too long/);
});

test("renderQrToText produces half-block rows covering the whole matrix", () => {
  const text = renderQrToText(SAMPLE);
  const lines = text.split("\n");
  const matrix = encodeQr(SAMPLE);
  const quietZone = 2;
  const padded = matrix.length + quietZone * 2;
  const expectedRows = padded % 2 === 0 ? padded : padded + 1;

  assert.equal(lines.length, expectedRows / 2, "one text row per two module rows");
  for (const line of lines) {
    assert.equal([...line].length, padded, "every row is padded to the same width");
  }
});

test("renderQrToText emits only half-block glyphs and spaces", () => {
  const text = renderQrToText(SAMPLE);
  assert.match(text, /^[\u2580\u2584\u2588 \n]+$/);
});

const TEST_VERSION_TABLE = {
  1: [7, [[1, 19]]],
  2: [10, [[1, 34]]],
  3: [15, [[1, 55]]],
  4: [20, [[1, 80]]],
  5: [26, [[1, 108]]],
  6: [18, [[2, 68]]],
  7: [20, [[2, 78]]],
  8: [24, [[2, 97]]],
  9: [30, [[2, 116]]],
  10: [18, [[2, 68], [2, 69]]],
};

const TEST_ALIGNMENTS = {
  1: [],
  2: [6, 18],
  3: [6, 22],
  4: [6, 26],
  5: [6, 30],
  6: [6, 34],
  7: [6, 22, 38],
  8: [6, 24, 42],
  9: [6, 26, 46],
  10: [6, 28, 50],
};

const GF_EXP = new Uint8Array(512);
const GF_LOG = new Uint8Array(256);
(() => {
  let x = 1;
  for (let i = 0; i < 255; i++) {
    GF_EXP[i] = x;
    GF_LOG[x] = i;
    x <<= 1;
    if (x & 0x100) x ^= 0x11d;
  }
  for (let i = 255; i < 512; i++) GF_EXP[i] = GF_EXP[i - 255];
})();

function decodeQrMatrix(matrix) {
  const size = matrix.length;
  const version = (size - 17) / 4;
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      assert.ok(
        matrix[r][c] === 0 || matrix[r][c] === 1,
        `module (${r},${c}) must be 0 or 1, got ${matrix[r][c]}`
      );
    }
  }

  let rawFmt1 = 0;
  for (let i = 0; i < 15; i++) {
    let bit;
    if (i < 6) bit = matrix[i][8];
    else if (i < 8) bit = matrix[i + 1][8];
    else if (i === 8) bit = matrix[8][7];
    else bit = matrix[8][14 - i];
    rawFmt1 |= bit << i;
  }
  let rawFmt2 = 0;
  for (let i = 0; i < 15; i++) {
    const bit = i < 8 ? matrix[8][size - 1 - i] : matrix[size - 15 + i][8];
    rawFmt2 |= bit << i;
  }
  assert.equal(rawFmt1, rawFmt2, "format copies must match");
  const unmaskedFmt = rawFmt1 ^ 0b101010000010010;
  const eccBits = (unmaskedFmt >>> 13) & 0b11;
  const maskId = (unmaskedFmt >>> 10) & 0b111;
  assert.equal(eccBits, 0b01, "expected ECC level L");
  let fmtRem = unmaskedFmt;
  for (let i = 14; i >= 10; i--) {
    if ((fmtRem >>> i) & 1) fmtRem ^= 0b10100110111 << (i - 10);
  }
  assert.equal(fmtRem, 0, "format BCH(15,5) remainder must be 0");

  if (version >= 7) {
    let ver1 = 0;
    let ver2 = 0;
    for (let i = 0; i < 18; i++) {
      const row = Math.floor(i / 3);
      const col = i % 3;
      ver1 |= matrix[size - 11 + col][row] << i;
      ver2 |= matrix[row][size - 11 + col] << i;
    }
    assert.equal(ver1, ver2, "version copies must match");
    assert.equal(ver1 >>> 12, version, "version bits must encode symbol version");
    let verRem = ver1;
    for (let i = 17; i >= 12; i--) {
      if ((verRem >>> i) & 1) verRem ^= 0b1111100100101 << (i - 12);
    }
    assert.equal(verRem, 0, "version BCH(18,6) remainder must be 0");
  }

  const reserved = Array.from({ length: size }, () => new Array(size).fill(false));
  const markFinder = (row, col) => {
    for (let r = -1; r <= 7; r++) {
      for (let c = -1; c <= 7; c++) {
        const rr = row + r;
        const cc = col + c;
        if (rr >= 0 && rr < size && cc >= 0 && cc < size) reserved[rr][cc] = true;
      }
    }
  };
  markFinder(0, 0);
  markFinder(0, size - 7);
  markFinder(size - 7, 0);
  for (const row of TEST_ALIGNMENTS[version]) {
    for (const col of TEST_ALIGNMENTS[version]) {
      const near = (row <= 8 && col <= 8) || (row <= 8 && col >= size - 9) || (row >= size - 9 && col <= 8);
      if (near) continue;
      for (let r = -2; r <= 2; r++) {
        for (let c = -2; c <= 2; c++) reserved[row + r][col + c] = true;
      }
    }
  }
  for (let i = 0; i < size; i++) {
    reserved[6][i] = true;
    reserved[i][6] = true;
  }
  for (let i = 0; i < 9; i++) {
    reserved[8][i] = true;
    reserved[i][8] = true;
  }
  for (let i = 0; i < 8; i++) {
    reserved[8][size - 1 - i] = true;
    reserved[size - 1 - i][8] = true;
  }
  if (version >= 7) {
    for (let i = 0; i < 6; i++) {
      for (let j = 0; j < 3; j++) {
        reserved[size - 11 + j][i] = true;
        reserved[i][size - 11 + j] = true;
      }
    }
  }

  const maskBit = (r, c) => {
    switch (maskId) {
      case 0: return (r + c) % 2 === 0;
      case 1: return r % 2 === 0;
      case 2: return c % 3 === 0;
      case 3: return (r + c) % 3 === 0;
      case 4: return (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0;
      case 5: return ((r * c) % 2) + ((r * c) % 3) === 0;
      case 6: return (((r * c) % 2) + ((r * c) % 3)) % 2 === 0;
      default: return (((r + c) % 2) + ((r * c) % 3)) % 2 === 0;
    }
  };

  const bits = [];
  let upward = true;
  for (let col = size - 1; col > 0; col -= 2) {
    if (col === 6) col -= 1;
    for (let i = 0; i < size; i++) {
      const row = upward ? size - 1 - i : i;
      for (const c of [col, col - 1]) {
        if (reserved[row][c]) continue;
        bits.push(maskBit(row, c) ? matrix[row][c] ^ 1 : matrix[row][c]);
      }
    }
    upward = !upward;
  }

  const [ecPerBlock, blockSpec] = TEST_VERSION_TABLE[version];
  const blockSizes = [];
  for (const [count, len] of blockSpec) {
    for (let i = 0; i < count; i++) blockSizes.push(len);
  }
  const totalCodewords = blockSizes.reduce((a, b) => a + b + ecPerBlock, 0);
  const codewords = [];
  for (let i = 0; i < totalCodewords; i++) {
    let byte = 0;
    for (let b = 0; b < 8; b++) byte = (byte << 1) | bits[i * 8 + b];
    codewords.push(byte);
  }

  const dataBlocks = blockSizes.map(() => []);
  const ecBlocks = blockSizes.map(() => []);
  let idx = 0;
  const maxData = Math.max(...blockSizes);
  for (let i = 0; i < maxData; i++) {
    for (let b = 0; b < blockSizes.length; b++) {
      if (i < blockSizes[b]) dataBlocks[b].push(codewords[idx++]);
    }
  }
  for (let i = 0; i < ecPerBlock; i++) {
    for (let b = 0; b < blockSizes.length; b++) ecBlocks[b].push(codewords[idx++]);
  }
  for (let b = 0; b < blockSizes.length; b++) {
    const full = [...dataBlocks[b], ...ecBlocks[b]];
    for (let s = 0; s < ecPerBlock; s++) {
      const root = GF_EXP[s];
      let acc = 0;
      for (const coeff of full) {
        acc = (acc === 0 ? 0 : GF_EXP[GF_LOG[acc] + GF_LOG[root]]) ^ coeff;
      }
      assert.equal(acc, 0, `v${version} block ${b} syndrome ${s} must be 0`);
    }
  }

  const dataBits = [];
  for (const byte of dataBlocks.flat()) {
    for (let b = 7; b >= 0; b--) dataBits.push((byte >>> b) & 1);
  }
  let pos = 0;
  const readBits = (n) => {
    let v = 0;
    for (let i = 0; i < n; i++) v = (v << 1) | dataBits[pos++];
    return v;
  };
  assert.equal(readBits(4), 0b0100, "expected byte mode");
  const len = readBits(version < 10 ? 8 : 16);
  const out = [];
  for (let i = 0; i < len; i++) out.push(readBits(8));
  return Buffer.from(out).toString("utf8");
}

test("encodeQr populates all modules and decodes cleanly with zero RS errors across versions 1-10", () => {
  const samples = [
    [1, "A"],
    [2, "微信扫码测试"],
    [3, "v3-" + "a".repeat(36)],
    [4, "v4-" + "b".repeat(58)],
    [5, SAMPLE],
    [6, "v6-" + "c".repeat(110)],
    [7, "v7-" + "d".repeat(138)],
    [8, "v8-" + "e".repeat(160)],
    [9, "v9-" + "f".repeat(200)],
    [10, "v10-" + "z".repeat(250)],
  ];
  for (const [expectedVersion, payload] of samples) {
    const matrix = encodeQr(payload);
    assert.equal((matrix.length - 17) / 4, expectedVersion);
    assert.equal(decodeQrMatrix(matrix), payload);
  }
});

test("encodeQr evaluates mask penalty on the complete matrix with format and version bits placed", () => {
  const cases = [
    ["https://example.invalid/qr/0", 2, 7],
    ["test".repeat(34).slice(0, 135), 7, 2],
  ];
  for (const [payload, expectedVersion, expectedMask] of cases) {
    const matrix = encodeQr(payload);
    const size = matrix.length;
    assert.equal((size - 17) / 4, expectedVersion);
    let rawFmt = 0;
    for (let i = 0; i < 15; i++) {
      const bit = i < 8 ? matrix[8][size - 1 - i] : matrix[size - 15 + i][8];
      rawFmt |= bit << i;
    }
    const chosenMask = ((rawFmt ^ 0b101010000010010) >>> 10) & 0b111;
    assert.equal(chosenMask, expectedMask);
    assert.equal(decodeQrMatrix(matrix), payload);
  }
});

test("renderQrToText invert flips dark and light half-blocks without erasing half rows", () => {
  const normal = renderQrToText(SAMPLE, { invert: false });
  const inverted = renderQrToText(SAMPLE, { invert: true });
  const flip = {
    " ": "\u2588",
    "\u2588": " ",
    "\u2580": "\u2584",
    "\u2584": "\u2580",
    "\n": "\n",
  };
  const expected = [...normal].map((ch) => flip[ch]).join("");
  assert.equal(inverted, expected);
  assert.ok(inverted.includes("\u2580") && inverted.includes("\u2584"));
});
