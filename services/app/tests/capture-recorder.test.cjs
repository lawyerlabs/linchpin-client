'use strict';
// Unit tests for services/app/assets/capture-recorder.js. Fake recorder and
// callbacks only: no microphone, no network, no endpoint contract.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { createCaptureRecorder, createPartRecorder } = require('../assets/capture-recorder.js');

const MIME = 'audio/webm;codecs=opus';

function makeTrack() {
  return { stopped: 0, stop() { this.stopped += 1; } };
}

class FakeRecorder {
  constructor() {
    this.state = 'inactive';
    this.listeners = new Map();
    this.stream = { getTracks: () => this.tracks };
    this.tracks = [makeTrack(), makeTrack()];
    this.startCalls = 0;
    this.startArgs = [];
    this.stopCalls = 0;
    this.startError = null;
  }
  addEventListener(type, fn) {
    const list = this.listeners.get(type) || [];
    list.push(fn);
    this.listeners.set(type, list);
  }
  emit(type, event) {
    (this.listeners.get(type) || []).forEach((fn) => fn(event));
  }
  start(...args) {
    this.startCalls += 1;
    this.startArgs.push(args);
    if (this.startError) { throw this.startError; }
    this.state = 'recording';
  }
  stop() { this.stopCalls += 1; this.state = 'inactive'; }
  data(blob) { this.emit('dataavailable', { data: blob }); }
  stopEvent() { this.emit('stop', {}); }
  errorEvent(error) { this.emit('error', { error }); }
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const flush = () => new Promise((resolve) => setImmediate(resolve));

function blobOf(bytes, type = MIME) {
  return new Blob([new Uint8Array(bytes)], { type });
}

test('uploads non-empty blobs in arrival order, skipping empty ones, preserving the blob', async () => {
  const recorder = new FakeRecorder();
  const uploaded = [];
  const capture = createCaptureRecorder({
    recorder,
    upload: async (blob, seq) => { uploaded.push({ blob, seq }); return seq + 1; },
    finalize: async () => {}
  });
  capture.start();
  const first = blobOf([1, 2, 3]);
  const second = blobOf([4, 5]);
  recorder.data(blobOf([])); // empty: not uploaded, no sequence consumed
  recorder.data(first);
  recorder.data(second);
  await flush();
  assert.equal(uploaded.length, 2);
  assert.equal(uploaded[0].blob, first);
  assert.equal(uploaded[0].seq, 0);
  assert.equal(uploaded[1].blob, second);
  assert.equal(uploaded[1].seq, 1);
  assert.equal(uploaded[0].blob.type, MIME); // never relabelled as WAV
});

test('finalize waits for the final dataavailable, the stop event, and every upload acknowledgement', async () => {
  const recorder = new FakeRecorder();
  const gate = deferred();
  const uploaded = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (blob, seq) => { uploaded.push(seq); await gate.promise; return seq + 1; },
    finalize: async () => { finalizeCalls += 1; }
  });
  capture.start();
  recorder.data(blobOf([1]));
  const done = capture.stop();
  assert.equal(recorder.stopCalls, 1);
  recorder.data(blobOf([2])); // final chunk arrives after stop() was requested
  recorder.stopEvent();
  await flush();
  assert.equal(finalizeCalls, 0); // uploads still unacknowledged
  gate.resolve();
  await done;
  assert.deepEqual(uploaded, [0, 1]);
  assert.equal(finalizeCalls, 1);
  assert.equal(capture.state, 'done');
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('finalize does not run on a timeslice prefix without the stop event', async () => {
  const recorder = new FakeRecorder();
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => { finalizeCalls += 1; }
  });
  capture.start();
  recorder.data(blobOf([1]));
  const done = capture.stop();
  await flush();
  assert.equal(finalizeCalls, 0);
  recorder.stopEvent();
  await done;
  assert.equal(finalizeCalls, 1);
});

test('upload error releases tracks, surfaces the failure, and never finalizes', async () => {
  const recorder = new FakeRecorder();
  const failure = new Error('upload failed');
  const surfaced = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async () => { throw failure; },
    finalize: async () => { finalizeCalls += 1; },
    onError: (error) => surfaced.push(error)
  });
  capture.start();
  recorder.data(blobOf([1]));
  const done = capture.stop();
  recorder.stopEvent();
  await assert.rejects(done, /upload failed/);
  assert.equal(finalizeCalls, 0);
  assert.deepEqual(surfaced, [failure]);
  assert.equal(capture.state, 'failed');
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('recorder error releases tracks, surfaces the failure, and never finalizes', async () => {
  const recorder = new FakeRecorder();
  const failure = new Error('device lost');
  const surfaced = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => { finalizeCalls += 1; },
    onError: (error) => surfaced.push(error)
  });
  capture.start();
  recorder.data(blobOf([1]));
  const done = capture.stop();
  recorder.errorEvent(failure);
  await assert.rejects(done, /device lost/);
  recorder.stopEvent();
  await flush();
  assert.equal(finalizeCalls, 0);
  assert.deepEqual(surfaced, [failure]);
  assert.equal(capture.state, 'failed');
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('upload failure before Stop makes a later stop reject promptly with the original failure and no finalize', async () => {
  const recorder = new FakeRecorder();
  const failure = new Error('chunk upload failed');
  const surfaced = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async () => { throw failure; },
    finalize: async () => { finalizeCalls += 1; },
    onError: (error) => surfaced.push(error)
  });
  capture.start();
  recorder.data(blobOf([1]));
  await flush(); // failure lands while still recording, before any stop request
  assert.equal(capture.state, 'failed');
  assert.deepEqual(surfaced, [failure]);
  await assert.rejects(capture.stop(), /chunk upload failed/);
  assert.equal(recorder.stopCalls, 0); // recorder already failed; do not stop it again
  await flush();
  assert.equal(finalizeCalls, 0);
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('recorder failure before Stop makes a later stop reject with the original failure and no finalize', async () => {
  const recorder = new FakeRecorder();
  const failure = new Error('device lost');
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => { finalizeCalls += 1; }
  });
  capture.start();
  recorder.errorEvent(failure);
  await assert.rejects(capture.stop(), /device lost/);
  assert.equal(finalizeCalls, 0);
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('start throwing releases tracks and surfaces the original error', () => {
  const recorder = new FakeRecorder();
  recorder.startError = new Error('recorder unavailable');
  const surfaced = [];
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => {},
    onError: (error) => surfaced.push(error)
  });
  assert.throws(() => capture.start(), /recorder unavailable/);
  assert.equal(capture.state, 'failed');
  assert.deepEqual(surfaced, [recorder.startError]);
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('stop event releases tracks promptly while upload awaits, before finalize', async () => {
  const recorder = new FakeRecorder();
  const gate = deferred();
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => { await gate.promise; return seq + 1; },
    finalize: async () => { finalizeCalls += 1; }
  });
  capture.start();
  recorder.data(blobOf([1]));
  const done = capture.stop();
  recorder.stopEvent();
  assert.ok(recorder.tracks.every((t) => t.stopped === 1)); // released now, not after the await
  await flush();
  assert.equal(finalizeCalls, 0);
  gate.resolve();
  await done;
  assert.equal(finalizeCalls, 1);
});

test('unsolicited recorder stop is reported as an unexpected failure, never as a completed recording', async () => {
  const recorder = new FakeRecorder();
  const surfaced = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => { finalizeCalls += 1; },
    onError: (error) => surfaced.push(error)
  });
  capture.start();
  recorder.data(blobOf([1]));
  recorder.stopEvent(); // recorder stopped itself (e.g. device loss); helper.stop() was never called
  await flush();
  assert.equal(capture.state, 'failed');
  assert.equal(surfaced.length, 1);
  assert.match(surfaced[0].message, /unexpected recorder stop/);
  assert.equal(finalizeCalls, 0);
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
  await assert.rejects(capture.stop(), /unexpected recorder stop/);
  assert.equal(recorder.stopCalls, 0);
});

test('finalize receives the exact acknowledged count after Stop and drain', async () => {
  const recorder = new FakeRecorder();
  const finalizedWith = [];
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async (count) => { finalizedWith.push(count); }
  });
  capture.start();
  recorder.data(blobOf([1]));
  recorder.data(blobOf([2]));
  const done = capture.stop();
  recorder.stopEvent();
  await done;
  assert.deepEqual(finalizedWith, [2]);
});

test('wrong acknowledgement receipt fails without finalizing', async () => {
  const recorder = new FakeRecorder();
  const surfaced = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq, // receipt must be seq + 1
    finalize: async () => { finalizeCalls += 1; },
    onError: (error) => surfaced.push(error)
  });
  capture.start();
  recorder.data(blobOf([1]));
  await flush();
  assert.equal(capture.state, 'failed');
  assert.match(surfaced[0].message, /acknowledgement/);
  await assert.rejects(capture.stop(), /acknowledgement/);
  assert.equal(finalizeCalls, 0);
  assert.ok(recorder.tracks.every((t) => t.stopped === 1));
});

test('missing acknowledgement receipt fails without finalizing', async () => {
  const recorder = new FakeRecorder();
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    upload: async () => undefined,
    finalize: async () => { finalizeCalls += 1; }
  });
  capture.start();
  recorder.data(blobOf([1]));
  await flush();
  assert.equal(capture.state, 'failed');
  await assert.rejects(capture.stop(), /acknowledgement/);
  assert.equal(finalizeCalls, 0);
});

test('pending byte limit counts in-flight plus queued and frees the mic without finalizing', async () => {
  const recorder = new FakeRecorder();
  const gate = deferred();
  const surfaced = [];
  let finalizeCalls = 0;
  const capture = createCaptureRecorder({
    recorder,
    maxPendingBytes: 15,
    upload: async (_blob, seq) => { await gate.promise; return seq + 1; },
    finalize: async () => { finalizeCalls += 1; },
    onError: (error) => surfaced.push(error)
  });
  capture.start();
  recorder.data(blobOf(new Array(10).fill(1))); // in flight, 10 pending
  recorder.data(blobOf(new Array(10).fill(2))); // would make 20 pending > 15
  await flush();
  assert.equal(capture.state, 'failed');
  assert.match(surfaced[0].message, /pending byte limit/);
  assert.ok(recorder.tracks.every((t) => t.stopped === 1)); // mic freed
  assert.equal(finalizeCalls, 0);
  gate.resolve();
  await assert.rejects(capture.stop(), /pending byte limit/);
});

test('invalid maxPendingBytes is rejected at construction', () => {
  assert.throws(() => createCaptureRecorder({
    recorder: new FakeRecorder(),
    maxPendingBytes: 0,
    upload: async () => 1,
    finalize: async () => {}
  }), /maxPendingBytes/);
});

test('start forwards a caller-supplied timeslice and chooses none itself', () => {
  const recorder = new FakeRecorder();
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => {}
  });
  capture.start(500);
  assert.deepEqual(recorder.startArgs, [[500]]);
  const plain = new FakeRecorder();
  createCaptureRecorder({
    recorder: plain,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => {}
  }).start();
  assert.deepEqual(plain.startArgs, [[]]); // no policy default injected
});

test('stop before start rejects and does not touch the recorder', async () => {
  const recorder = new FakeRecorder();
  const capture = createCaptureRecorder({
    recorder,
    upload: async (_blob, seq) => seq + 1,
    finalize: async () => {}
  });
  await assert.rejects(capture.stop(), /not recording/);
  assert.equal(recorder.stopCalls, 0);
});

// A row of recorders on one microphone, as the browser makes them.
function parts(slicesPerPart, onEnded = () => assert.fail('the microphone did not stop')) {
  const made = [];
  const seen = [];
  const recorder = createPartRecorder({
    stream: { getTracks: () => [] },
    slicesPerPart,
    onEnded,
    newRecorder: () => { const next = new FakeRecorder(); made.push(next); return next; }
  });
  recorder.addEventListener('dataavailable', (event) => seen.push(event.data));
  recorder.addEventListener('stop', () => seen.push('stop'));
  recorder.start(1000);
  return { recorder, made, seen };
}
const bytes = async (blob) => [...new Uint8Array(await blob.arrayBuffer())];

test('each part is one complete file, and the next recorder starts before the last one stops', async () => {
  const { recorder, made, seen } = parts(2);
  made[0].data(blobOf([1]));
  assert.equal(made.length, 1);
  const stop = made[0].stop;
  made[0].stop = function () { assert.equal(made[1].state, 'recording'); stop.call(this); };
  made[0].data(blobOf([2]));
  assert.equal(made[0].state, 'inactive');
  // The browser delivers the last slice of the old file after the new file began.
  made[1].data(blobOf([4]));
  made[0].data(blobOf([3]));
  recorder.stop();
  made[1].data(blobOf([5]));
  made[1].stopEvent();
  await flush();
  assert.deepEqual(seen, [], 'a later part waits for an earlier one');
  made[0].stopEvent();
  await flush();
  assert.deepEqual(await bytes(seen[0]), [1, 2, 3]);
  assert.deepEqual(await bytes(seen[1]), [4, 5]);
  assert.deepEqual(seen.slice(2), ['stop']);
  assert.equal(made.length, 2);
});

test('a microphone that stops by itself still delivers what was recorded', async () => {
  let capture;
  const uploads = [];
  let finalized;
  const { recorder, made } = parts(60, () => { capture.stop(); });
  recorder.start = () => {};
  capture = createCaptureRecorder({
    recorder,
    upload: async (blob, seq) => { uploads.push(await bytes(blob)); return seq + 1; },
    finalize: async (count) => { finalized = count; },
    onError: (error) => assert.fail(error)
  });
  capture.start(1000);
  made[0].data(blobOf([7]));
  made[0].state = 'inactive';
  made[0].stopEvent();
  await flush(); await flush(); await flush();
  assert.deepEqual(uploads, [[7]]);
  assert.equal(finalized, 1);
});
