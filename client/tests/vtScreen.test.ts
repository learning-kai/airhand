import assert from "node:assert/strict";
import { test } from "node:test";
import { VtScreen } from "../src/lib/vtScreen.ts";

test("renders cursor-positioned TUI in alternate screen and restores main buffer", () => {
  const vt = new VtScreen(40, 6);
  vt.feed("PS C:\\Users\\demo> codex\r\n");
  assert.equal(vt.inAltScreen, false);
  assert.ok(vt.plainText().includes("codex"));

  vt.feed("\x1b[?1049h\x1b[1;1H\x1b[38;2;96;165;250mCodex CLI\x1b[0m\x1b[3;1H> Ask anything");
  assert.equal(vt.inAltScreen, true);
  assert.equal(vt.plainText(), "Codex CLI\n\n> Ask anything");
  assert.equal(vt.renderSpans()[0].color, "rgb(96,165,250)");

  vt.feed("\x1b[?1049l");
  assert.equal(vt.inAltScreen, false);
  assert.ok(vt.plainText().includes("PS C:\\Users\\demo> codex"));
});

test("handles carriage return progress overwrite and erase line", () => {
  const vt = new VtScreen(40, 4);
  vt.feed("Downloading 10%\rDownloading 100%\x1b[K");
  assert.equal(vt.plainText(), "Downloading 100%");
});

test("renders background colors, inverse highlight, and cursor block", () => {
  const vt = new VtScreen(40, 6);
  vt.feed("\x1b[42mBG\x1b[0m \x1b[7mSEL\x1b[27m ");
  const spans = vt.renderSpans(false);
  assert.ok(spans.some((s) => s.text === "BG" && s.bg === "#4ade80"));
  assert.ok(spans.some((s) => s.text === "SEL" && s.bg === "#e6edf3" && s.color === "#0d1117"));

  const withCursor = vt.renderSpans(true);
  assert.ok(withCursor.some((s) => s.bg === "#60a5fa"));

  vt.feed("\x1b[?25l");
  assert.equal(vt.cursorVisible, false);
  const hidden = vt.renderSpans(true);
  assert.ok(!hidden.some((s) => s.bg === "#60a5fa"));
});
