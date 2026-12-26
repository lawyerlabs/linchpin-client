'use strict';
// Capture recorder lifecycle helper.
//
// The caller supplies an already-consented MediaRecorder and network-bound
// upload/finalize callbacks. This helper requests no microphone, makes no
// network calls, and never relabels the recorder's bytes: blobs reach
// `upload` unchanged, in arrival order, with their original MIME type.
//
// MediaRecorder timeslice blobs form one stream: later blobs depend on the
// first, and a missing final blob can still decode silently shorter. So
// `finalize` runs only after the final `dataavailable`, the recorder's
// `stop` event, and every upload acknowledgement. On any upload or recorder
// error, owned tracks are released, the failure is surfaced, and `finalize`
// is never called.
//
// Callback contract: `upload(blob, seq)` must resolve to the acknowledged
// next count, `seq + 1`. A missing or wrong receipt is a failure. After a
// user-requested stop and a full drain, `finalize(acknowledgedCount)` is
// called once with the exact acknowledged count. An optional
// `maxPendingBytes` bounds bytes not yet acknowledged (queued plus
// in-flight); exceeding it fails and frees the microphone. A stop event
// that arrives without a user-requested `stop()` is an unexpected failure,
// never a completed recording.
function createCaptureRecorder(options) {
  const { recorder, upload, finalize, onError, maxPendingBytes } = options || {};
  if (!recorder || typeof recorder.addEventListener !== 'function' ||
      typeof recorder.start !== 'function' || typeof recorder.stop !== 'function') {
    throw new TypeError('createCaptureRecorder requires a MediaRecorder');
  }
  if (typeof upload !== 'function' || typeof finalize !== 'function') {
    throw new TypeError('createCaptureRecorder requires upload and finalize callbacks');
  }
  if (maxPendingBytes !== undefined &&
      (typeof maxPendingBytes !== 'number' || !Number.isFinite(maxPendingBytes) || maxPendingBytes <= 0)) {
    throw new TypeError('createCaptureRecorder requires maxPendingBytes to be a positive number');
  }

  let state = 'idle';
  let stopping = false;
  let stopEventSeen = false;
  let finalizeCalled = false;
  let tracksReleased = false;
  let failure = null;
  let nextSeq = 0;
  let acknowledgedCount = 0;
  let pendingBytes = 0;
  const queue = [];
  let draining = false;
  let stopPromise = null;
  let resolveStop = null;
  let rejectStop = null;

  function releaseTracks() {
    if (tracksReleased) { return; }
    tracksReleased = true;
    const stream = recorder.stream;
    if (stream && typeof stream.getTracks === 'function') {
      stream.getTracks().forEach(function (track) {
        try { track.stop(); } catch (_) { /* already stopped */ }
      });
    }
  }

  function surface(error) {
    if (failure) { return; }
    failure = error instanceof Error ? error : new Error(String(error));
    state = 'failed';
    releaseTracks();
    if (typeof onError === 'function') {
      try { onError(failure); } catch (_) { /* reporting must not mask the failure */ }
    }
    if (rejectStop) { rejectStop(failure); }
  }

  function maybeFinalize() {
    if (failure || finalizeCalled || !stopping || !stopEventSeen || draining || queue.length) { return; }
    finalizeCalled = true;
    Promise.resolve().then(function () { return finalize(acknowledgedCount); }).then(function () {
      state = 'done';
      releaseTracks();
      if (resolveStop) { resolveStop(); }
    }, surface);
  }

  async function drain() {
    if (draining) { return; }
    draining = true;
    try {
      while (queue.length && !failure) {
        const item = queue.shift();
        let receipt;
        try {
          receipt = await upload(item.blob, item.seq);
        } catch (error) {
          pendingBytes -= item.blob.size;
          surface(error);
          break;
        }
        pendingBytes -= item.blob.size;
        if (receipt !== item.seq + 1) {
          surface(new Error('upload acknowledgement for sequence ' + item.seq +
            ' expected count ' + (item.seq + 1) + ', got ' + String(receipt)));
          break;
        }
        acknowledgedCount = receipt;
      }
    } finally {
      draining = false;
      maybeFinalize();
    }
  }

  function onDataAvailable(event) {
    const blob = event && event.data;
    if (!blob || blob.size === 0 || failure) { return; }
    if (maxPendingBytes !== undefined && pendingBytes + blob.size > maxPendingBytes) {
      surface(new Error('pending byte limit ' + maxPendingBytes + ' exceeded'));
      return;
    }
    pendingBytes += blob.size;
    queue.push({ blob: blob, seq: nextSeq++ });
    void drain();
  }

  function onStop() {
    if (state !== 'recording' && state !== 'stopping') { return; }
    stopEventSeen = true;
    releaseTracks(); // prompt: do not hold the microphone while uploads await
    if (!stopping) {
      // Stop event without a user-requested stop(): device loss or other
      // unexpected termination. Never report it as a completed recording.
      surface(new Error('unexpected recorder stop'));
      return;
    }
    maybeFinalize();
  }

  function onRecorderError(event) {
    surface(event && event.error ? event.error : new Error('recorder error'));
  }

  recorder.addEventListener('dataavailable', onDataAvailable);
  recorder.addEventListener('stop', onStop);
  recorder.addEventListener('error', onRecorderError);

  return {
    get state() { return state; },
    start(timeslice) {
      if (state !== 'idle') { throw new Error('capture recorder already started'); }
      state = 'recording';
      try {
        if (timeslice === undefined) { recorder.start(); } else { recorder.start(timeslice); }
      } catch (error) {
        surface(error);
        throw error;
      }
    },
    stop() {
      if (state === 'idle') { return Promise.reject(new Error('capture recorder is not recording')); }
      if (failure) { return Promise.reject(failure); } // already failed: reject promptly, do not re-stop
      if (stopPromise) { return stopPromise; }
      stopping = true;
      state = 'stopping';
      stopPromise = new Promise(function (resolve, reject) {
        resolveStop = resolve;
        rejectStop = reject;
      });
      if (!stopEventSeen) {
        try {
          recorder.stop();
        } catch (error) {
          surface(error);
        }
      }
      maybeFinalize();
      return stopPromise;
    }
  };
}

// Presents one long recording as a row of complete files.
//
// A MediaRecorder makes one file, which only decodes as a whole. This object looks like a
// MediaRecorder to the helper above, but each `dataavailable` is a complete file of about
// `slicesPerPart` slices. The next recorder starts before the last one stops, so no sound is
// lost between parts. Parts keep their order. `stop` follows the last part.
//
// Slices, not a timer, end a part: a browser delays timers in a tab that is not in view.
// `onEnded` runs when the microphone stops by itself, before `stop`, so that the caller can
// save what was recorded instead of losing it.
function createPartRecorder({ stream, newRecorder, slicesPerPart, onEnded }) {
  const target = new EventTarget();
  let current = null;
  let stopping = false;
  let emitted = Promise.resolve();

  function begin(timeslice) {
    const recorder = newRecorder(stream);
    const slices = [];
    let ended;
    const whole = new Promise(function (resolve) { ended = resolve; });
    recorder.addEventListener('dataavailable', function (event) {
      if (event.data && event.data.size) { slices.push(event.data); }
      if (recorder !== current || stopping || slices.length < slicesPerPart) { return; }
      try { begin(timeslice); } catch (_) { return; } // this part goes on; the next slice tries again
      recorder.stop();
    });
    recorder.addEventListener('stop', function () {
      ended();
      if (recorder !== current) { return; }
      current = null;
      if (!stopping) { onEnded(); }
      emitted.then(function () { target.dispatchEvent(new Event('stop')); });
    });
    recorder.start(timeslice);
    current = recorder;
    emitted = emitted.then(function () { return whole; }).then(function () {
      if (!slices.length) { return; }
      const event = new Event('dataavailable');
      event.data = new Blob(slices, { type: slices[0].type });
      target.dispatchEvent(event);
    });
  }

  return {
    stream: stream,
    addEventListener: target.addEventListener.bind(target),
    start: begin,
    stop() {
      stopping = true;
      if (current && current.state !== 'inactive') { current.stop(); }
    }
  };
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = { createCaptureRecorder: createCaptureRecorder, createPartRecorder: createPartRecorder };
}
if (typeof globalThis !== 'undefined') {
  globalThis.CaptureRecorder = { createCaptureRecorder: createCaptureRecorder, createPartRecorder: createPartRecorder };
}
