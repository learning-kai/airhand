import assert from "node:assert/strict";
import { test } from "node:test";
import { sameSshTarget, sshPinKey } from "../src/lib/sshPower.ts";

test("SSH power targets the selected account, host, port, and jump route", () => {
  const target = { id: "example", username: "alice", authType: "key", host: "demo.example", port: 22 };
  assert.ok(sameSshTarget(target, { ...target, host: "DEMO.EXAMPLE" }));
  assert.ok(!sameSshTarget(target, { ...target, username: "bob" }));
  assert.ok(!sameSshTarget(target, { ...target, port: 2222 }));
  const viaJump = { ...target, jump: { host: "jump.example", port: 22, username: "alice" } };
  assert.notEqual(sshPinKey(target), sshPinKey(viaJump));
  assert.ok(!sameSshTarget(target, viaJump));
});
