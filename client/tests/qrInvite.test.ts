import assert from "node:assert/strict";
import test from "node:test";
import { encodeQrMatrix } from "../src/lib/qr.ts";
import {
  formatDeviceInvite,
  formatScanDropServerInvite,
  formatWebDavInvite,
  parseAnyInvite,
} from "../src/lib/qrInvite.ts";

const FP = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

test("QR matrix grows beyond version 12 and rejects oversized UTF-8 payloads", () => {
  for (const [bytes, version] of [[17, 1], [367, 12], [368, 13], [710, 18], [2953, 40]]) {
    const matrix = encodeQrMatrix("x".repeat(bytes));
    assert.equal(matrix.length, 17 + 4 * version);
    assert.ok(matrix.every((row) => row.length === matrix.length));
  }
  assert.equal(encodeQrMatrix("云".repeat(123)).length, 69);
  assert.deepEqual(encodeQrMatrix(""), []);
  assert.deepEqual(encodeQrMatrix("x".repeat(2954)), []);
  assert.deepEqual(encodeQrMatrix("云".repeat(985)), []);
});

test("round-trips device invite with pairing and server", () => {
  const uri = formatDeviceInvite({
    code: "123 456",
    pairing: "654 321",
    name: "My Work PC",
    server: "relay.example.com:4433",
    fp: FP,
  });
  assert.ok(uri.startsWith("airhand://device?"));
  const parsed = parseAnyInvite(uri);
  assert.deepEqual(parsed, {
    kind: "device",
    code: "123456",
    pairing: "654321",
    name: "My Work PC",
    server: "relay.example.com:4433",
    fp: FP,
  });
});

test("round-trips webdav invite", () => {
  const uri = formatWebDavInvite({
    url: "https://dav.example.com/airhand/",
    username: "alice",
    password: "s3cret&value=1",
    remoteFile: "sync.json",
  });
  const parsed = parseAnyInvite(uri);
  assert.deepEqual(parsed, {
    kind: "webdav",
    url: "https://dav.example.com/airhand/",
    username: "alice",
    password: "s3cret&value=1",
    remoteFile: "sync.json",
  });
});

test("round-trips scandrop server and parses scandrop room URL", () => {
  const serverUri = formatScanDropServerInvite("https://drop.example.com/");
  assert.deepEqual(parseAnyInvite(serverUri), {
    kind: "scandropServer",
    url: "https://drop.example.com/",
  });

  const room = parseAnyInvite("https://drop.example.com/?room=abcd1234#k=secretkey");
  assert.deepEqual(room, {
    kind: "scandropRoom",
    url: "https://drop.example.com/?room=abcd1234#k=secretkey",
    roomId: "abcd1234",
    baseUrl: "https://drop.example.com/",
    keyB64: "secretkey",
  });

  const hexRoom = parseAnyInvite("https://drop.example.com/?room=0123456789abcdef0123456789abcdef#k=secretkey");
  assert.equal(hexRoom?.kind, "scandropRoom");
  assert.equal(hexRoom?.kind === "scandropRoom" ? hexRoom.accountRoom : true, undefined);

  const accountRoom = parseAnyInvite("https://drop.example.com/?room=0123456789abcdef0123456789abcdef&account=1#k=secretkey");
  assert.equal(accountRoom?.kind === "scandropRoom" ? accountRoom.accountRoom : false, true);
});

test("parses server invite", () => {
  const parsed = parseAnyInvite(`airhand://server?addr=relay.example.com:4433&fp=${FP}&name=Home`);
  assert.deepEqual(parsed, {
    kind: "server",
    addr: "relay.example.com:4433",
    fp: FP,
    name: "Home",
  });
});

test("round-trips unified device + ScanDrop room invite and parses auth QR", () => {
  const key = "0123456789abcdef0123456789abcdef0123456789a";
  const uri = formatDeviceInvite({
    code: "315589",
    pairing: "123456",
    name: "LEOVO",
    sdRoom: "ab12cd34",
    sdKey: key,
  });
  assert.deepEqual(parseAnyInvite(uri), {
    kind: "device",
    code: "315589",
    pairing: "123456",
    name: "LEOVO",
    server: undefined,
    fp: undefined,
    sdRoom: "ab12cd34",
    sdKey: key,
  });

  assert.deepEqual(parseAnyInvite("airhand://auth?id=wtluW3hW3F9ffRX84SIfpyZu"), {
    kind: "authQr",
    qrId: "wtluW3hW3F9ffRX84SIfpyZu",
  });
});
