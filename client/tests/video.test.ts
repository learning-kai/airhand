import assert from "node:assert/strict";
import { test } from "node:test";
import { VideoPlayer } from "../src/lib/video.ts";

test("requests one fresh keyframe when the decoder has stopped producing output", () => {
  const originalDecoder = globalThis.VideoDecoder;
  const originalChunk = globalThis.EncodedVideoChunk;
  let resets = 0;
  let requests = 0;
  globalThis.VideoDecoder = class {
    state = "configured";
    decodeQueueSize = 0;
    configure() {}
    decode() {}
    close() { this.state = "closed"; resets++; }
  } as unknown as typeof VideoDecoder;
  globalThis.EncodedVideoChunk = class {} as unknown as typeof EncodedVideoChunk;
  const player = new VideoPlayer({
    canvas: { width: 16, height: 16 } as OffscreenCanvas,
    ctx: {} as OffscreenCanvasRenderingContext2D,
    sync: { onVideo: (_ts: number, now: number) => now } as any,
    requestKeyframe() { requests++; }, unsupported() {}, recovered() {}, resized() {},
  });
  try {
    player.push({ key: true, codec: "av1", seq: 1, width: 16, height: 16, captureUs: 0 }, new Uint8Array(1));
    player.recoverStalledDecoder(performance.now() + 1000);
    assert.equal(requests, 0);
    player.recoverStalledDecoder(performance.now() + 2100);
    player.recoverStalledDecoder(performance.now() + 3100);
    assert.equal(requests, 1);
    assert.equal(resets, 1);
  } finally {
    player.dispose();
    globalThis.VideoDecoder = originalDecoder;
    globalThis.EncodedVideoChunk = originalChunk;
  }
});

test("decoder configure errors recover; late output is closed without drawing", () => {
  const previous = (globalThis as any).VideoDecoder;
  const chunks = (globalThis as any).EncodedVideoChunk;
  const decoders: any[] = [];
  let fail = true;
  let drawn = 0, closed = 0, unsupported = 0, keys = 0;
  (globalThis as any).VideoDecoder = class {
    state = "unconfigured";
    decodeQueueSize = 0;
    callbacks: any;
    constructor(callbacks: any) { this.callbacks = callbacks; decoders.push(this); }
    configure() { if (fail) throw new Error("unsupported config"); this.state = "configured"; }
    close() { this.state = "closed"; }
    decode() {}
  };
  (globalThis as any).EncodedVideoChunk = class { constructor(_: any) {} };
  const player = new VideoPlayer({
    canvas: { width: 16, height: 16 } as any,
    ctx: { drawImage() { drawn++; } } as any,
    sync: { onVideo: (_h: number, now: number) => now } as any,
    requestKeyframe() { keys++; }, unsupported() { unsupported++; }, recovered() {}, resized() {},
  });
  const key = { seq: 1, key: true, codec: "av1" as const, width: 16, height: 16, captureUs: 0 };
  const data = new Uint8Array(1);
  try {
    assert.doesNotThrow(() => player.push(key, data));
    assert.equal(unsupported, 1);
    assert.equal(keys, 1);
    assert.equal(decoders[0].state, "closed");
    fail = false;
    player.push(key, data);
    player.reset();
    decoders[1].callbacks.output({ close() { closed++; } });
    assert.equal(closed, 1);
    assert.equal(drawn, 0);
  } finally {
    player.reset();
    (globalThis as any).VideoDecoder = previous;
    (globalThis as any).EncodedVideoChunk = chunks;
  }
});

test("画面增强：canvas 变成显示的大小、用最后一帧马上重画；增强不了时用浏览器缩放；报的是画面的大小", () => {
  const previous = (globalThis as any).VideoDecoder;
  const chunks = (globalThis as any).EncodedVideoChunk;
  const decoders: any[] = [];
  (globalThis as any).VideoDecoder = class {
    state = "unconfigured";
    decodeQueueSize = 0;
    callbacks: any;
    constructor(callbacks: any) { this.callbacks = callbacks; decoders.push(this); }
    configure() { this.state = "configured"; }
    close() { this.state = "closed"; }
    decode() {}
  };
  (globalThis as any).EncodedVideoChunk = class { constructor(_: any) {} };
  const canvas = { width: 16, height: 16 };
  const draws: any[][] = [];
  const ctx: any = { drawImage: (...args: any[]) => draws.push([...args, ctx.imageSmoothingQuality]) };
  const sizes: number[][] = [];
  const enhanced: any[][] = [];
  let enhanceWorks = true;
  const enhancedCanvas = { width: 0, height: 0 };
  const player = new VideoPlayer({
    canvas: canvas as any, ctx,
    sync: { onVideo: (_h: number, now: number) => now } as any,
    requestKeyframe() {}, unsupported() {}, recovered() {},
    resized: (w, h) => sizes.push([w, h]),
    enhance: (frame, w, h, level) => {
      enhanced.push([frame.timestamp, w, h, level]);
      return enhanceWorks ? enhancedCanvas as any : null;
    },
  });
  const frame = (timestamp: number, w = 1280, h = 720) => ({
    timestamp, displayWidth: w, displayHeight: h, closed: false, close() { this.closed = true; },
  });
  try {
    player.push({ seq: 1, key: true, codec: "av1", width: 1280, height: 720, captureUs: 0 }, new Uint8Array(1));
    const output = (f: any) => decoders[0].callbacks.output(f);

    // 不增强：和以前一样按画面的大小画
    const a = frame(1);
    output(a);
    assert.deepEqual(sizes, [[1280, 720]]);
    assert.deepEqual([canvas.width, canvas.height], [1280, 720]);
    assert.deepEqual(draws.at(-1)!.slice(0, 3), [a, 0, 0]);
    assert.equal(a.closed, false, "最后一帧留着重画用");
    const b = frame(2);
    output(b);
    assert.equal(a.closed, true);
    assert.deepEqual(sizes, [[1280, 720]], "大小没变不再报");

    // 打开增强：没有新的帧也马上按显示的大小重画
    player.setLayout({ w: 1920, h: 1080 }, "medium");
    assert.deepEqual(enhanced, [[2, 1920, 1080, "medium"]]);
    assert.deepEqual([canvas.width, canvas.height], [1920, 1080]);
    assert.deepEqual(draws.at(-1)!.slice(0, 3), [enhancedCanvas, 0, 0]);
    assert.deepEqual(sizes, [[1280, 720]], "报的还是画面的大小，不是 canvas 的");
    const n = draws.length;
    player.setLayout({ w: 1920, h: 1080 }, "medium");
    assert.equal(draws.length, n, "没变不重画");

    // 新的帧也增强
    output(frame(3));
    assert.deepEqual(enhanced.at(-1), [3, 1920, 1080, "medium"]);

    // 增强不了（没有 WebGL2、出错）：用浏览器的高质量缩放画到显示的大小
    enhanceWorks = false;
    player.setLayout({ w: 2560, h: 1440 }, "high");
    assert.deepEqual([canvas.width, canvas.height], [2560, 1440]);
    assert.deepEqual(draws.at(-1)!.slice(1), [0, 0, 2560, 1440, "high"]);

    // 缩小也在显卡上完成，开关锐化时直接重画同一帧。
    enhanceWorks = true;
    player.setLayout({ w: 1000, h: 600 }, "high");
    assert.deepEqual(enhanced.at(-1), [3, 1000, 562, "high"]);
    assert.deepEqual([canvas.width, canvas.height], [1000, 562]);
    assert.deepEqual(draws.at(-1)!.slice(0, 3), [enhancedCanvas, 0, 0]);
    player.setLayout({ w: 1000, h: 600 }, "off");
    assert.deepEqual(enhanced.at(-1), [3, 1000, 562, "off"]);
    player.setLayout({ w: 1000, h: 600, fixed: true }, "off");
    assert.deepEqual(enhanced.at(-1), [3, 1000, 600, "off"]);
    assert.deepEqual(sizes, [[1280, 720]], "重采样不改变解码尺寸");

    // 缺少 WebGL2 时仍要画到目标大小，不能再用 CSS 缩小。
    enhanceWorks = false;
    player.setLayout({ w: 640, h: 360 }, "low");
    assert.deepEqual(draws.at(-1)!.slice(1), [0, 0, 640, 360, "high"]);
    assert.equal(ctx.imageSmoothingEnabled, true);
    enhanceWorks = true;

    // 回到原尺寸
    player.setLayout(null, "off");
    assert.deepEqual([canvas.width, canvas.height], [1280, 720]);
    assert.deepEqual(draws.at(-1)!.length, 4);

    // 增强的结果画不上去（浏览器不支持）：这次和以后都用浏览器缩放，不再增强
    const drawImage = ctx.drawImage;
    ctx.drawImage = (...args: any[]) => {
      if (args[0] === enhancedCanvas) throw new Error("unsupported");
      return drawImage(...args);
    };
    player.setLayout({ w: 1920, h: 1080 }, "low");
    assert.deepEqual(draws.at(-1)!.slice(1, 5), [0, 0, 1920, 1080]);
    const tried = enhanced.length;
    player.setLayout({ w: 2560, h: 1440 }, "low");
    assert.equal(enhanced.length, tried);
    assert.deepEqual(draws.at(-1)!.slice(1, 5), [0, 0, 2560, 1440]);

    const last = frame(4);
    output(last);
    player.dispose();
    assert.equal(last.closed, true, "不要这个画面了：最后一帧也放掉");
  } finally {
    player.dispose();
    (globalThis as any).VideoDecoder = previous;
    (globalThis as any).EncodedVideoChunk = chunks;
  }
});

test("a stalled desktop decoder skips obsolete draws, preserves reference decoding and presents the last frame", () => {
  const originalDecoder = globalThis.VideoDecoder;
  const originalChunk = globalThis.EncodedVideoChunk;
  const drawn: number[] = [], decoded: number[] = [], closed: number[] = [];
  let output!: (frame: VideoFrame) => void;
  (globalThis as any).VideoDecoder = class {
    state = "configured"; decodeQueueSize = 0;
    constructor(options: VideoDecoderInit) { output = options.output; }
    configure() {} close() { this.state = "closed"; }
    decode(chunk: EncodedVideoChunk) { decoded.push(chunk.timestamp); }
  };
  (globalThis as any).EncodedVideoChunk = class {
    timestamp: number;
    constructor(init: EncodedVideoChunkInit) { this.timestamp = init.timestamp; }
  };
  const player = new VideoPlayer({
    canvas: { width: 16, height: 16 } as OffscreenCanvas,
    ctx: { drawImage(frame: VideoFrame) { drawn.push(frame.timestamp); } } as OffscreenCanvasRenderingContext2D,
    sync: { enabled: false, onVideo: (_ts: number, now: number) => now } as any,
    requestKeyframe() { assert.fail("decoded references remain valid"); },
    resized() {}, recovered() {}, unsupported() { assert.fail("codec unexpectedly rejected"); },
  });
  try {
    for (let seq = 1; seq <= 8; seq++) {
      player.push({ codec: "av1", key: seq === 1, seq, width: 16, height: 16, captureUs: seq * 16_667 }, new Uint8Array([0]));
    }
    assert.equal(decoded.length, 8);
    for (const ts of decoded) output({ timestamp: ts, displayWidth: 16, displayHeight: 16, close() { closed.push(ts); } } as VideoFrame);
    assert.deepEqual(drawn, [decoded[0], ...decoded.slice(-2)]);
    player.dispose();
    assert.deepEqual([...closed].sort((a,b) => a-b), decoded);
  } finally {
    player.dispose();
    globalThis.VideoDecoder = originalDecoder;
    globalThis.EncodedVideoChunk = originalChunk;
  }
});
