// 轻量级 VT100 / xterm-256color / 24-bit TrueColor 虚拟终端屏，
// 支持普通命令行回滚历史与 `codex` / `claude` / `vim` 等全屏 TUI 应用的光标定位、备用屏与真彩渲染。

export interface VtSpan {
  text: string;
  color?: string;
  bg?: string;
  bold?: boolean;
  dim?: boolean;
}

interface Cell {
  ch: string;
  fg: string;
  bg: string;
  bold: boolean;
  dim: boolean;
}

const ANSI_16 = [
  "#6b7280", "#f87171", "#4ade80", "#facc15", "#60a5fa", "#c084fc", "#22d3ee", "#e5e7eb",
  "#9ca3af", "#fca5a5", "#86efac", "#fde047", "#93c5fd", "#d8b4fe", "#67e8f9", "#ffffff",
];

function xterm256(idx: number): string {
  const n = Math.max(0, Math.min(255, idx | 0));
  if (n < 16) return ANSI_16[n];
  if (n < 232) {
    const v = n - 16;
    const lv = [0, 95, 135, 175, 215, 255];
    return `rgb(${lv[Math.floor(v / 36)]},${lv[Math.floor(v / 6) % 6]},${lv[v % 6]})`;
  }
  const g = 8 + (n - 232) * 10;
  return `rgb(${g},${g},${g})`;
}

export class VtScreen {
  readonly cols: number;
  readonly rows: number;
  private readonly maxScrollback: number;
  private grid: Cell[][];
  private scrollback: Cell[][] = [];
  private altGrid: Cell[][] | null = null;
  private savedMainGrid: Cell[][] | null = null;
  private savedMainRow = 0;
  private savedMainCol = 0;
  inAltScreen = false;
  cursorVisible = true;

  private curRow = 0;
  private curCol = 0;
  private savedRow = 0;
  private savedCol = 0;
  private scrollTop = 0;
  private scrollBottom: number;
  private pendingWrap = false;

  private curFg = "";
  private curBg = "";
  private curBold = false;
  private curDim = false;
  private curInverse = false;

  private state: "text" | "esc" | "csi" | "osc" | "osc_esc" = "text";
  private csiBuf = "";

  constructor(cols = 110, rows = 32, maxScrollback = 1200) {
    this.cols = cols;
    this.rows = rows;
    this.maxScrollback = maxScrollback;
    this.scrollBottom = rows - 1;
    this.grid = Array.from({ length: rows }, () => this.blankLine());
  }

  private blankCell(): Cell {
    return { ch: " ", fg: "", bg: "", bold: false, dim: false };
  }

  private blankLine(): Cell[] {
    return Array.from({ length: this.cols }, () => this.blankCell());
  }

  clear(): void {
    this.grid = Array.from({ length: this.rows }, () => this.blankLine());
    this.scrollback = [];
    this.curRow = 0;
    this.curCol = 0;
    this.scrollTop = 0;
    this.scrollBottom = this.rows - 1;
    this.pendingWrap = false;
  }

  feed(text: string): void {
    for (let i = 0; i < text.length; i++) {
      this.processChar(text[i]);
    }
  }

  private processChar(ch: string): void {
    if (this.state === "text") {
      if (ch === "\x1b") {
        this.state = "esc";
      } else if (ch === "\r") {
        this.curCol = 0;
        this.pendingWrap = false;
      } else if (ch === "\n") {
        this.lineFeed();
      } else if (ch === "\b") {
        this.pendingWrap = false;
        if (this.curCol > 0) this.curCol--;
      } else if (ch === "\t") {
        this.pendingWrap = false;
        this.curCol = Math.min(this.cols - 1, (Math.floor(this.curCol / 8) + 1) * 8);
      } else if (ch >= " ") {
        this.putChar(ch);
      }
      return;
    }

    if (this.state === "esc") {
      if (ch === "[") {
        this.csiBuf = "";
        this.state = "csi";
      } else if (ch === "]") {
        this.state = "osc";
      } else if (ch === "7") {
        this.savedRow = this.curRow;
        this.savedCol = this.curCol;
        this.state = "text";
      } else if (ch === "8") {
        this.curRow = Math.max(0, Math.min(this.rows - 1, this.savedRow));
        this.curCol = Math.max(0, Math.min(this.cols - 1, this.savedCol));
        this.pendingWrap = false;
        this.state = "text";
      } else if (ch === "M") {
        this.reverseIndex();
        this.state = "text";
      } else if (ch === "c") {
        this.clear();
        this.resetAttrs();
        this.state = "text";
      } else {
        this.state = "text";
      }
      return;
    }

    if (this.state === "csi") {
      const code = ch.charCodeAt(0);
      if (code >= 0x40 && code <= 0x7e) {
        this.handleCsi(this.csiBuf, ch);
        this.state = "text";
      } else if (this.csiBuf.length < 64) {
        this.csiBuf += ch;
      }
      return;
    }

    if (this.state === "osc") {
      if (ch === "\x07") this.state = "text";
      else if (ch === "\x1b") this.state = "osc_esc";
      return;
    }

    this.state = "text";
  }

  private putChar(ch: string): void {
    if (this.pendingWrap) {
      this.curCol = 0;
      this.lineFeed();
      this.pendingWrap = false;
    }
    const cell = this.grid[this.curRow][this.curCol];
    cell.ch = ch;
    if (this.curInverse) {
      cell.fg = this.curBg || "#0d1117";
      cell.bg = this.curFg || "#e6edf3";
    } else {
      cell.fg = this.curFg;
      cell.bg = this.curBg;
    }
    cell.bold = this.curBold;
    cell.dim = this.curDim;
    if (this.curCol >= this.cols - 1) {
      this.pendingWrap = true;
    } else {
      this.curCol++;
    }
  }

  private lineFeed(): void {
    this.pendingWrap = false;
    if (this.curRow === this.scrollBottom) {
      this.scrollUp(1);
    } else if (this.curRow < this.rows - 1) {
      this.curRow++;
    }
  }

  private reverseIndex(): void {
    this.pendingWrap = false;
    if (this.curRow === this.scrollTop) {
      this.scrollDown(1);
    } else if (this.curRow > 0) {
      this.curRow--;
    }
  }

  private scrollUp(count: number): void {
    const n = Math.max(1, Math.min(count, Math.max(1, this.scrollBottom - this.scrollTop + 1)));
    for (let k = 0; k < n; k++) {
      if (!this.inAltScreen && this.scrollTop === 0 && this.scrollBottom === this.rows - 1) {
        this.scrollback.push(this.grid[0]);
        if (this.scrollback.length > this.maxScrollback) this.scrollback.shift();
      }
      for (let r = this.scrollTop; r < this.scrollBottom; r++) {
        this.grid[r] = this.grid[r + 1];
      }
      this.grid[this.scrollBottom] = this.blankLine();
    }
  }

  private scrollDown(count: number): void {
    const n = Math.max(1, Math.min(count, Math.max(1, this.scrollBottom - this.scrollTop + 1)));
    for (let k = 0; k < n; k++) {
      for (let r = this.scrollBottom; r > this.scrollTop; r--) {
        this.grid[r] = this.grid[r - 1];
      }
      this.grid[this.scrollTop] = this.blankLine();
    }
  }

  private resetAttrs(): void {
    this.curFg = "";
    this.curBg = "";
    this.curBold = false;
    this.curDim = false;
    this.curInverse = false;
  }

  private parseParams(raw: string): number[] {
    if (!raw) return [];
    return raw.split(";").map((x) => Number.parseInt(x, 10) || 0);
  }

  private handleCsi(raw: string, cmd: string): void {
    if (raw.startsWith("?")) {
      this.handlePrivateMode(raw.slice(1), cmd);
      return;
    }
    if (raw.startsWith(">") || raw.startsWith("!") || raw.startsWith("=")) return;

    const params = this.parseParams(raw);
    const p = (i: number, def: number) => (params[i] && params[i] > 0 ? params[i] : def);
    const p0 = (i: number, def: number) => (i < params.length ? params[i] : def);

    switch (cmd) {
      case "A":
        this.curRow = Math.max(this.scrollTop, this.curRow - p(0, 1));
        this.pendingWrap = false;
        break;
      case "B":
      case "e":
        this.curRow = Math.min(this.scrollBottom, this.curRow + p(0, 1));
        this.pendingWrap = false;
        break;
      case "C":
      case "a":
        this.curCol = Math.min(this.cols - 1, this.curCol + p(0, 1));
        this.pendingWrap = false;
        break;
      case "D":
        this.curCol = Math.max(0, this.curCol - p(0, 1));
        this.pendingWrap = false;
        break;
      case "E":
        this.curRow = Math.min(this.scrollBottom, this.curRow + p(0, 1));
        this.curCol = 0;
        this.pendingWrap = false;
        break;
      case "F":
        this.curRow = Math.max(this.scrollTop, this.curRow - p(0, 1));
        this.curCol = 0;
        this.pendingWrap = false;
        break;
      case "G":
      case "`":
        this.curCol = Math.max(0, Math.min(this.cols - 1, p(0, 1) - 1));
        this.pendingWrap = false;
        break;
      case "d":
        this.curRow = Math.max(0, Math.min(this.rows - 1, p(0, 1) - 1));
        this.pendingWrap = false;
        break;
      case "H":
      case "f":
        this.curRow = Math.max(0, Math.min(this.rows - 1, p(0, 1) - 1));
        this.curCol = Math.max(0, Math.min(this.cols - 1, p(1, 1) - 1));
        this.pendingWrap = false;
        break;
      case "J":
        this.eraseDisplay(p0(0, 0));
        break;
      case "K":
        this.eraseLine(p0(0, 0));
        break;
      case "L": {
        const n = Math.min(p(0, 1), this.scrollBottom - this.curRow + 1);
        if (this.curRow >= this.scrollTop && this.curRow <= this.scrollBottom) {
          for (let k = 0; k < n; k++) {
            for (let r = this.scrollBottom; r > this.curRow; r--) this.grid[r] = this.grid[r - 1];
            this.grid[this.curRow] = this.blankLine();
          }
        }
        break;
      }
      case "M": {
        const n = Math.min(p(0, 1), this.scrollBottom - this.curRow + 1);
        if (this.curRow >= this.scrollTop && this.curRow <= this.scrollBottom) {
          for (let k = 0; k < n; k++) {
            for (let r = this.curRow; r < this.scrollBottom; r++) this.grid[r] = this.grid[r + 1];
            this.grid[this.scrollBottom] = this.blankLine();
          }
        }
        break;
      }
      case "P": {
        const n = Math.min(p(0, 1), this.cols - this.curCol);
        const line = this.grid[this.curRow];
        for (let c = this.curCol; c < this.cols - n; c++) line[c] = line[c + n];
        for (let c = this.cols - n; c < this.cols; c++) line[c] = this.blankCell();
        break;
      }
      case "@": {
        const n = Math.min(p(0, 1), this.cols - this.curCol);
        const line = this.grid[this.curRow];
        for (let c = this.cols - 1; c >= this.curCol + n; c--) line[c] = line[c - n];
        for (let c = this.curCol; c < Math.min(this.cols, this.curCol + n); c++) line[c] = this.blankCell();
        break;
      }
      case "X": {
        const n = Math.min(p(0, 1), this.cols - this.curCol);
        const line = this.grid[this.curRow];
        for (let c = this.curCol; c < Math.min(this.cols, this.curCol + n); c++) line[c] = this.blankCell();
        break;
      }
      case "S":
        this.scrollUp(p(0, 1));
        break;
      case "T":
        this.scrollDown(p(0, 1));
        break;
      case "r": {
        const top = Math.max(0, Math.min(this.rows - 1, p(0, 1) - 1));
        const bot = Math.max(top, Math.min(this.rows - 1, p(1, this.rows) - 1));
        this.scrollTop = top;
        this.scrollBottom = bot;
        this.curRow = 0;
        this.curCol = 0;
        this.pendingWrap = false;
        break;
      }
      case "s":
        this.savedRow = this.curRow;
        this.savedCol = this.curCol;
        break;
      case "u":
        this.curRow = Math.max(0, Math.min(this.rows - 1, this.savedRow));
        this.curCol = Math.max(0, Math.min(this.cols - 1, this.savedCol));
        this.pendingWrap = false;
        break;
      case "m":
        this.handleSgr(params.length ? params : [0]);
        break;
    }
  }

  private handlePrivateMode(raw: string, cmd: string): void {
    if (cmd !== "h" && cmd !== "l") return;
    const enable = cmd === "h";
    for (const mode of this.parseParams(raw)) {
      if (mode === 25) {
        this.cursorVisible = enable;
      } else if (mode === 1049 || mode === 1047 || mode === 47) {
        if (enable && !this.inAltScreen) {
          this.savedMainGrid = this.grid;
          this.savedMainRow = this.curRow;
          this.savedMainCol = this.curCol;
          this.grid = this.altGrid ?? Array.from({ length: this.rows }, () => this.blankLine());
          for (let r = 0; r < this.rows; r++) this.grid[r] = this.blankLine();
          this.curRow = 0;
          this.curCol = 0;
          this.scrollTop = 0;
          this.scrollBottom = this.rows - 1;
          this.pendingWrap = false;
          this.inAltScreen = true;
        } else if (!enable && this.inAltScreen) {
          this.altGrid = this.grid;
          this.grid = this.savedMainGrid ?? Array.from({ length: this.rows }, () => this.blankLine());
          this.savedMainGrid = null;
          this.curRow = Math.max(0, Math.min(this.rows - 1, this.savedMainRow));
          this.curCol = Math.max(0, Math.min(this.cols - 1, this.savedMainCol));
          this.scrollTop = 0;
          this.scrollBottom = this.rows - 1;
          this.pendingWrap = false;
          this.inAltScreen = false;
        }
      }
    }
  }

  private eraseDisplay(mode: number): void {
    if (mode === 0) {
      this.eraseLine(0);
      for (let r = this.curRow + 1; r < this.rows; r++) this.grid[r] = this.blankLine();
    } else if (mode === 1) {
      for (let r = 0; r < this.curRow; r++) this.grid[r] = this.blankLine();
      this.eraseLine(1);
    } else if (mode === 2 || mode === 3) {
      for (let r = 0; r < this.rows; r++) this.grid[r] = this.blankLine();
      if (mode === 3) this.scrollback = [];
    }
  }

  private eraseLine(mode: number): void {
    const line = this.grid[this.curRow];
    if (mode === 0) {
      for (let c = this.curCol; c < this.cols; c++) line[c] = this.blankCell();
    } else if (mode === 1) {
      for (let c = 0; c <= Math.min(this.cols - 1, this.curCol); c++) line[c] = this.blankCell();
    } else if (mode === 2) {
      for (let c = 0; c < this.cols; c++) line[c] = this.blankCell();
    }
  }

  private handleSgr(params: number[]): void {
    for (let i = 0; i < params.length; i++) {
      const code = params[i];
      if (code === 0) this.resetAttrs();
      else if (code === 1) this.curBold = true;
      else if (code === 2) this.curDim = true;
      else if (code === 7) this.curInverse = true;
      else if (code === 22) {
        this.curBold = false;
        this.curDim = false;
      } else if (code === 27) this.curInverse = false;
      else if (code === 39) this.curFg = "";
      else if (code >= 30 && code <= 37) this.curFg = ANSI_16[code - 30];
      else if (code >= 90 && code <= 97) this.curFg = ANSI_16[code - 90 + 8];
      else if (code === 49) this.curBg = "";
      else if (code >= 40 && code <= 47) this.curBg = ANSI_16[code - 40];
      else if (code >= 100 && code <= 107) this.curBg = ANSI_16[code - 100 + 8];
      else if (code === 38) {
        const m = params[i + 1];
        if (m === 5 && i + 2 < params.length) {
          this.curFg = xterm256(params[i + 2]);
          i += 2;
        } else if (m === 2 && i + 4 < params.length) {
          const r = Math.max(0, Math.min(255, params[i + 2]));
          const g = Math.max(0, Math.min(255, params[i + 3]));
          const b = Math.max(0, Math.min(255, params[i + 4]));
          this.curFg = `rgb(${r},${g},${b})`;
          i += 4;
        }
      } else if (code === 48) {
        const m = params[i + 1];
        if (m === 5 && i + 2 < params.length) {
          this.curBg = xterm256(params[i + 2]);
          i += 2;
        } else if (m === 2 && i + 4 < params.length) {
          const r = Math.max(0, Math.min(255, params[i + 2]));
          const g = Math.max(0, Math.min(255, params[i + 3]));
          const b = Math.max(0, Math.min(255, params[i + 4]));
          this.curBg = `rgb(${r},${g},${b})`;
          i += 4;
        }
      }
    }
  }

  renderSpans(showCursor = false): VtSpan[] {
    const drawCursor = showCursor && this.cursorVisible;
    const lines: Cell[][] = [];
    const scrollOffset = this.inAltScreen ? 0 : this.scrollback.length;
    if (!this.inAltScreen) lines.push(...this.scrollback);
    let lastNonEmpty = -1;
    for (let r = this.rows - 1; r >= 0; r--) {
      if (this.grid[r].some((c) => c.ch !== " " || c.bg !== "") || ((this.inAltScreen || drawCursor) && r === this.curRow)) {
        lastNonEmpty = r;
        break;
      }
    }
    const limit = this.inAltScreen ? Math.max(1, lastNonEmpty + 1) : lastNonEmpty + 1;
    for (let r = 0; r < limit; r++) lines.push(this.grid[r]);
    const cursorLineIdx = scrollOffset + this.curRow;

    const spans: VtSpan[] = [];
    let curText = "";
    let curColor: string | undefined;
    let curBg: string | undefined;
    let curBold = false;
    let curDim = false;
    const flush = () => {
      if (!curText) return;
      spans.push({
        text: curText,
        color: curColor,
        bg: curBg,
        bold: curBold || undefined,
        dim: curDim || undefined,
      });
      curText = "";
    };

    for (let li = 0; li < lines.length; li++) {
      const line = lines[li];
      const isCursorLine = drawCursor && li === cursorLineIdx;
      let end = line.length - 1;
      while (end >= 0 && line[end].ch === " " && line[end].bg === "") end--;
      if (isCursorLine) {
        end = Math.max(end, Math.min(this.curCol, line.length - 1));
      }
      for (let c = 0; c <= end; c++) {
        const cell = line[c];
        const isCursorCell = isCursorLine && c === this.curCol;
        const color = isCursorCell ? "#0d1117" : cell.fg || undefined;
        const bg = isCursorCell ? "#60a5fa" : cell.bg || undefined;
        const bold = isCursorCell ? true : cell.bold;
        const dim = isCursorCell ? false : cell.dim;
        if (color !== curColor || bg !== curBg || bold !== curBold || dim !== curDim) {
          flush();
          curColor = color;
          curBg = bg;
          curBold = bold;
          curDim = dim;
        }
        curText += cell.ch;
      }
      if (li < lines.length - 1) {
        if (curBg !== undefined) {
          flush();
          curColor = undefined;
          curBg = undefined;
          curBold = false;
          curDim = false;
        }
        curText += "\n";
      }
    }
    flush();
    return spans;
  }

  plainText(): string {
    return this.renderSpans(false)
      .map((s) => s.text)
      .join("");
  }
}
