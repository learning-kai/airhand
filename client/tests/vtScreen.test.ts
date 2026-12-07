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
