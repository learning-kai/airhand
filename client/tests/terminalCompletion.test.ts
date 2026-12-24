import assert from "node:assert/strict";
import { test } from "node:test";
import {
  computeInlineGhost,
  computeTerminalSuggestions,
  extractRemotePathQuery,
  predictCwdAfterCommand,
} from "../src/lib/terminalCompletion.ts";

test("completes git subcommands with cursor inside commit quotes", () => {
  const list = computeTerminalSuggestions("git co", true, [], null, []);
  const commit = list.find((s) => s.insertText === 'git commit -m ""');
  assert.ok(commit);
  assert.equal(commit.cursorPos, 'git commit -m ""'.length - 1);
  assert.equal(commit.kind, "subcmd");
});

test("prioritizes history and quotes remote directories with spaces", () => {
  const q = extractRemotePathQuery("cd Pro", "C:\\Users\\demo", true);
  assert.ok(q);
  assert.equal(q.dirPath, "C:\\Users\\demo");
  assert.equal(q.dirsOnly, true);

  const list = computeTerminalSuggestions(
    "cd Pro",
    true,
    ["cd Projects\\airhand"],
    q,
    [
      { name: "Projects", isDir: true },
      { name: "Program Files", isDir: true },
      { name: "profile.txt", isDir: false },
    ],
  );
  assert.equal(list[0].insertText, "cd Projects\\airhand");
  assert.equal(list[0].kind, "history");
  assert.equal(list.some((s) => s.insertText === "cd Projects\\" && s.kind === "dir"), true);
  assert.equal(list.some((s) => s.insertText === 'cd "Program Files\\"' && s.kind === "dir"), true);
  assert.equal(list.some((s) => s.label.includes("profile.txt")), false);
});

test("tracks cwd heuristically across cd commands", () => {
  assert.equal(predictCwdAfterCommand("C:\\Users\\demo", "cd airhand", true), "C:\\Users\\demo\\airhand");
  assert.equal(predictCwdAfterCommand("C:\\Users\\demo", "cd ..", true), "C:\\Users");
  assert.equal(predictCwdAfterCommand("/home/user", "cd app", false), "/home/user/app");
  assert.equal(predictCwdAfterCommand("/home/user", "cd ..", false), "/home");
});

test("supports Fig-style flags, fuzzy subsequence, pipe chains, and Fish inline ghost", () => {
  // 1. Flag 选项补全
  const flags = computeTerminalSuggestions("journalctl --", false, [], null, []);
  assert.ok(flags.some((s) => s.kind === "flag" && s.label.includes("--no-pager")));

  // 2. 模糊子序列匹配（dk ps -> docker ps -a）
  const fuzzy = computeTerminalSuggestions("dk ps", false, [], null, []);
  assert.ok(fuzzy.some((s) => s.insertText === "docker ps -a"));

  // 3. 管道链感知（只补全 | 之后的新命令）
  const pipe = computeTerminalSuggestions("ps aux | gr", false, [], null, []);
  assert.ok(pipe.some((s) => s.insertText.startsWith("ps aux | grep")));

  // 4. Fish 风格行内幽灵预测文本
  const ts = computeTerminalSuggestions("tailscale st", false, [], null, []);
  assert.equal(computeInlineGhost("tailscale st", ts), "atus");
});
