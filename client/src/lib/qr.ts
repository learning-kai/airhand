// Lightweight zero-dependency QR Code (Byte mode, EC Level L) matrix generator for SVG rendering.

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

function gfMul(a: number, b: number): number {
  return a === 0 || b === 0 ? 0 : GF_EXP[GF_LOG[a] + GF_LOG[b]];
}

function rsPoly(ecLen: number): Uint8Array {
  let poly = new Uint8Array([1]);
  for (let i = 0; i < ecLen; i++) {
    const next = new Uint8Array(poly.length + 1);
    const factor = GF_EXP[i];
    for (let j = 0; j < poly.length; j++) {
      next[j] ^= poly[j];
      next[j + 1] ^= gfMul(poly[j], factor);
    }
    poly = next;
  }
  return poly;
}

function rsEncode(data: Uint8Array, ecLen: number): Uint8Array {
  const gen = rsPoly(ecLen);
  const res = new Uint8Array(data.length + ecLen);
  res.set(data);
  for (let i = 0; i < data.length; i++) {
    const coef = res[i];
    if (coef !== 0) {
      for (let j = 0; j < gen.length; j++) {
        res[i + j] ^= gfMul(gen[j], coef);
      }
    }
  }
  return res.slice(data.length);
}

// [version]: [totalCodewords, ecPerBlock, blocksG1, dataG1, blocksG2, dataG2, alignCoords]
const VERSIONS: Array<[number, number, number, number, number, number, number[]]> = [
  [0, 0, 0, 0, 0, 0, []], // 0 unused
  [26, 7, 1, 19, 0, 0, []],
  [44, 10, 1, 34, 0, 0, [6, 18]],
  [70, 15, 1, 55, 0, 0, [6, 22]],
  [100, 20, 1, 80, 0, 0, [6, 26]],
  [134, 26, 1, 108, 0, 0, [6, 30]],
  [172, 18, 2, 68, 0, 0, [6, 34]],
  [196, 20, 2, 78, 0, 0, [6, 22, 38]],
  [242, 24, 2, 97, 0, 0, [6, 24, 42]],
  [292, 30, 2, 116, 0, 0, [6, 26, 46]],
  [346, 18, 2, 68, 2, 69, [6, 28, 50]],
  [404, 20, 4, 81, 0, 0, [6, 30, 54]],
  [466, 24, 2, 92, 2, 93, [6, 32, 58]],
  [532, 26, 4, 107, 0, 0, [6, 34, 62]],
  [581, 30, 3, 115, 1, 116, [6, 26, 46, 66]],
  [655, 22, 5, 87, 1, 88, [6, 26, 48, 70]],
  [733, 24, 5, 98, 1, 99, [6, 26, 50, 74]],
  [815, 28, 1, 107, 5, 108, [6, 30, 54, 78]],
  [901, 30, 5, 120, 1, 121, [6, 30, 56, 82]],
  [991, 28, 3, 113, 4, 114, [6, 30, 58, 86]],
  [1085, 28, 3, 107, 5, 108, [6, 34, 62, 90]],
  [1156, 28, 4, 116, 4, 117, [6, 28, 50, 72, 94]],
  [1258, 28, 2, 111, 7, 112, [6, 26, 50, 74, 98]],
  [1364, 30, 4, 121, 5, 122, [6, 30, 54, 78, 102]],
  [1474, 30, 6, 117, 4, 118, [6, 28, 54, 80, 106]],
  [1588, 26, 8, 106, 4, 107, [6, 32, 58, 84, 110]],
  [1706, 28, 10, 114, 2, 115, [6, 30, 58, 86, 114]],
  [1828, 30, 8, 122, 4, 123, [6, 34, 62, 90, 118]],
  [1921, 30, 3, 117, 10, 118, [6, 26, 50, 74, 98, 122]],
  [2051, 30, 7, 116, 7, 117, [6, 30, 54, 78, 102, 126]],
  [2185, 30, 5, 115, 10, 116, [6, 26, 52, 78, 104, 130]],
  [2323, 30, 13, 115, 3, 116, [6, 30, 56, 82, 108, 134]],
  [2465, 30, 17, 115, 0, 0, [6, 34, 60, 86, 112, 138]],
  [2611, 30, 17, 115, 1, 116, [6, 30, 58, 86, 114, 142]],
  [2761, 30, 13, 115, 6, 116, [6, 34, 62, 90, 118, 146]],
  [2876, 30, 12, 121, 7, 122, [6, 30, 54, 78, 102, 126, 150]],
  [3034, 30, 6, 121, 14, 122, [6, 24, 50, 76, 102, 128, 154]],
  [3196, 30, 17, 122, 4, 123, [6, 28, 54, 80, 106, 132, 158]],
  [3362, 30, 4, 122, 18, 123, [6, 32, 58, 84, 110, 136, 162]],
  [3532, 30, 20, 117, 4, 118, [6, 26, 54, 82, 110, 138, 166]],
  [3706, 30, 19, 118, 6, 119, [6, 30, 58, 86, 114, 142, 170]],
];

export function encodeQrMatrix(text: string): boolean[][] {
  if (!text || text.length > 2953) return [];
  const bytes = new TextEncoder().encode(text);
  let ver = 1;
  while (ver < VERSIONS.length) {
    const [, , b1, d1, b2, d2] = VERSIONS[ver];
    const cap = b1 * d1 + b2 * d2;
    const headerBits = 4 + (ver <= 9 ? 8 : 16);
    if (headerBits + bytes.length * 8 <= cap * 8) break;
    ver++;
  }
  // Truncation produces a valid-looking QR with an impossible length prefix.
  if (ver >= VERSIONS.length) return [];

  const [, ecLen, b1, d1, b2, d2, align] = VERSIONS[ver];
  const totalData = b1 * d1 + b2 * d2;
  const bits: number[] = [];
  const pushBits = (val: number, len: number) => {
    for (let i = len - 1; i >= 0; i--) bits.push((val >> i) & 1);
  };
  pushBits(0b0100, 4); // Byte mode
  pushBits(bytes.length, ver <= 9 ? 8 : 16);
  for (const b of bytes) pushBits(b, 8);
  for (let i = 0; i < 4 && bits.length < totalData * 8; i++) bits.push(0);
  while (bits.length % 8 !== 0) bits.push(0);

  const dataBytes = new Uint8Array(totalData);
  for (let i = 0; i < bits.length; i += 8) {
    let v = 0;
    for (let j = 0; j < 8; j++) v = (v << 1) | bits[i + j];
    dataBytes[i >> 3] = v;
  }
  const pad = [0xec, 0x11];
  for (let i = bits.length >> 3, p = 0; i < totalData; i++, p ^= 1) {
    dataBytes[i] = pad[p];
  }

  const blocks: Uint8Array[] = [];
  const ecs: Uint8Array[] = [];
  let off = 0;
  for (let i = 0; i < b1; i++) {
    const sl = dataBytes.slice(off, off + d1);
    blocks.push(sl);
    ecs.push(rsEncode(sl, ecLen));
    off += d1;
  }
  for (let i = 0; i < b2; i++) {
    const sl = dataBytes.slice(off, off + d2);
    blocks.push(sl);
    ecs.push(rsEncode(sl, ecLen));
    off += d2;
  }

  const interleaved: number[] = [];
  const maxD = Math.max(d1, d2);
  for (let i = 0; i < maxD; i++) {
    for (const b of blocks) if (i < b.length) interleaved.push(b[i]);
  }
  for (let i = 0; i < ecLen; i++) {
    for (const e of ecs) interleaved.push(e[i]);
  }

  const size = ver * 4 + 17;
  const grid = Array.from({ length: size }, () => new Int8Array(size).fill(-1));
  const fixed = Array.from({ length: size }, () => new Uint8Array(size));

  const setFixed = (r: number, c: number, v: number) => {
    if (r >= 0 && r < size && c >= 0 && c < size) {
      grid[r][c] = v;
      fixed[r][c] = 1;
    }
  };

  const drawFinder = (r0: number, c0: number) => {
    for (let dr = -1; dr <= 7; dr++) {
      for (let dc = -1; dc <= 7; dc++) {
        const inBox = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6;
        const dark =
          inBox &&
          (dr === 0 ||
            dr === 6 ||
            dc === 0 ||
            dc === 6 ||
            (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4));
        setFixed(r0 + dr, c0 + dc, dark ? 1 : 0);
      }
    }
  };
  drawFinder(0, 0);
  drawFinder(0, size - 7);
  drawFinder(size - 7, 0);

  for (let i = 8; i < size - 8; i++) {
    setFixed(6, i, i % 2 === 0 ? 1 : 0);
    setFixed(i, 6, i % 2 === 0 ? 1 : 0);
  }
  setFixed(size - 8, 8, 1);

  for (const ar of align) {
    for (const ac of align) {
      const nearTopLeft = ar <= 8 && ac <= 8;
      const nearTopRight = ar <= 8 && ac >= size - 9;
      const nearBottomLeft = ar >= size - 9 && ac <= 8;
      if (nearTopLeft || nearTopRight || nearBottomLeft) continue;
      for (let dr = -2; dr <= 2; dr++) {
        for (let dc = -2; dc <= 2; dc++) {
          const dark = Math.max(Math.abs(dr), Math.abs(dc)) !== 1;
          setFixed(ar + dr, ac + dc, dark ? 1 : 0);
        }
      }
    }
  }

  // Version info (18-bit BCH(18, 6)) for version >= 7
  if (ver >= 7) {
    let rem = ver << 12;
    for (let i = 17; i >= 12; i--) {
      if ((rem >>> i) & 1) rem ^= 0x1f25 << (i - 12);
    }
    const vBits = (ver << 12) | rem;
    for (let i = 0; i < 18; i++) {
      const dark = ((vBits >>> i) & 1) === 1 ? 1 : 0;
      const a = Math.floor(i / 3);
      const b = size - 11 + (i % 3);
      setFixed(a, b, dark);
      setFixed(b, a, dark);
    }
  }

  // Reserve format info
  for (let i = 0; i < 9; i++) {
    if (!fixed[8][i]) fixed[8][i] = 1;
    if (!fixed[i][8]) fixed[i][8] = 1;
  }
  for (let i = 0; i < 8; i++) {
    if (!fixed[8][size - 1 - i]) fixed[8][size - 1 - i] = 1;
    if (!fixed[size - 1 - i][8]) fixed[size - 1 - i][8] = 1;
  }

  // Place data bits
  let bitIdx = 0;
  const totalBits = interleaved.length * 8;
  let dir = -1;
  for (let col = size - 1; col > 0; col -= 2) {
    if (col === 6) col--;
    for (let i = 0; i < size; i++) {
      const r = dir === -1 ? size - 1 - i : i;
      for (let c = col; c >= col - 1; c--) {
        if (fixed[r][c]) continue;
        let dark = false;
        if (bitIdx < totalBits) {
          dark = ((interleaved[bitIdx >> 3] >> (7 - (bitIdx & 7))) & 1) === 1;
          bitIdx++;
        }
        grid[r][c] = dark ? 1 : 0;
      }
    }
    dir = -dir;
  }

  // Mask 0 (even) with format info for EC=L (01), mask=000 -> 0b111011111000100
  const maskBit = (r: number, c: number) => ((r + c) & 1) === 0;
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      if (!fixed[r][c] && maskBit(r, c)) grid[r][c] ^= 1;
    }
  }

  const fmt = 0b111011111000100;
  const fmtCoordsA = [
    [8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8],
    [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8],
  ];
  const fmtCoordsB = [
    [size - 1, 8], [size - 2, 8], [size - 3, 8], [size - 4, 8],
    [size - 5, 8], [size - 6, 8], [size - 7, 8], [8, size - 8],
    [8, size - 7], [8, size - 6], [8, size - 5], [8, size - 4],
    [8, size - 3], [8, size - 2], [8, size - 1],
  ];
  for (let i = 0; i < 15; i++) {
    const bit = (fmt >> (14 - i)) & 1;
    grid[fmtCoordsA[i][0]][fmtCoordsA[i][1]] = bit;
    grid[fmtCoordsB[i][0]][fmtCoordsB[i][1]] = bit;
  }

  return grid.map((row) => Array.from(row, (v) => v === 1));
}
