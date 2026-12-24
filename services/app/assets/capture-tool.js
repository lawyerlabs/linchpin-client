import '/app/capture/recorder.js';

const API = '/app/capture/api';
const MIME = 'audio/webm;codecs=opus';

async function json(path, options) {
  const response = await fetch(API + path, {cache: 'no-store', redirect: 'error', ...options});
  if (!response.ok) throw new Error(String(response.status));
  return response.json();
}

function timestamp(milliseconds) {
  const seconds = Math.floor(milliseconds / 1000);
  return Math.floor(seconds / 60) + ':' + String(seconds % 60).padStart(2, '0');
}

function element(tag, text) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  return node;
}

// The Record tool on the right. The shell keeps it while the person moves between apps.
// `shell.button` is its strip button, `shell.open` shows a saved transcript, and
// `shell.problem` brings a failure to the person when the tool is closed.
export function mountRecorder(tool, shell) {
  const read = (selector) => tool.querySelector(selector);
  const consent = read('[data-consent]');
  const record = read('[data-record]');
  const stop = read('[data-stop]');
  const elapsed = read('[data-elapsed]');
  const status = read('[data-status]');
  const open = read('[data-open]');
  const stripLabel = shell.button.querySelector('span');
  const supported = !!navigator.mediaDevices?.getUserMedia && !!globalThis.MediaRecorder?.isTypeSupported(MIME);
  let recording;
  let timer;
  let stream;
  let savedId;
  let closed = false;
  let busy = false;

  const refresh = () => {
    record.disabled = !supported || !consent.checked || !!document.body.dataset.captureBusy;
  };
  // The strip always shows that a recording is active, also when the tool is closed.
  const showActive = (text) => {
    shell.button.toggleAttribute('data-recording', !!text);
    stripLabel.textContent = text ? 'Recording ' + text : 'Record';
  };
  const release = () => { stream?.getTracks().forEach((track) => track.stop()); };
  function finish(message) {
    clearInterval(timer);
    release();
    recording = null;
    busy = false;
    delete document.body.dataset.captureBusy;
    consent.disabled = false;
    consent.checked = false;
    stop.disabled = true;
    stop.hidden = true;
    record.hidden = false;
    elapsed.hidden = true;
    showActive('');
    status.textContent = message;
    refresh();
  }
  function failed(error) {
    if (closed || !busy) return;
    const message = error?.name === 'NotAllowedError'
      ? 'Microphone access was denied. Allow access in your browser and try again.'
      : 'Recording could not be saved. Check your microphone and connection, then try again.';
    finish(message);
    shell.problem(message);
  }
  if (!supported) status.textContent = 'This browser cannot record WebM audio.';
  consent.addEventListener('change', refresh);
  record.addEventListener('click', async () => {
    if (record.disabled) return;
    busy = true;
    document.body.dataset.captureBusy = 'true';
    consent.disabled = true;
    status.textContent = 'Waiting for microphone access…';
    refresh();
    try {
      stream = await navigator.mediaDevices.getUserMedia({audio: true});
      if (closed) { release(); return; }
      const recorder = new MediaRecorder(stream, {mimeType: MIME});
      const post = {method: 'POST', signal: AbortSignal.timeout(30000)};
      const {id} = await json('/sessions?webm=true', post);
      const session = '/sessions/' + encodeURIComponent(id);
      await json(session + '/consent', {method: 'POST', signal: AbortSignal.timeout(30000)});
      if (closed) { release(); return; }
      recording = globalThis.CaptureRecorder.createCaptureRecorder({
        recorder,
        maxPendingBytes: 4 * 1024 * 1024,
        onError: failed,
        async upload(blob, seq) {
          const receipt = await json(session + '/chunks?seq=' + seq + '&duration_ms=0', {
            method: 'POST', body: blob, signal: AbortSignal.timeout(30000)
          });
          return receipt.seq === seq ? seq + 1 : undefined;
        },
        async finalize(count) {
          const receipt = await json(session + '/uploads/complete?chunk_count=' + count, {
            method: 'POST', signal: AbortSignal.timeout(30000)
          });
          if (receipt.chunk_count !== count) throw new Error('Upload confirmation did not match');
          await json(session + '/stop', {method: 'POST', signal: AbortSignal.timeout(180000)});
          savedId = id;
          open.hidden = false;
          finish('Transcript saved.');
        }
      });
      const started = performance.now();
      const tick = () => {
        elapsed.textContent = timestamp(performance.now() - started);
        showActive(elapsed.textContent);
      };
      recording.start(1000);
      timer = setInterval(tick, 500);
      tick();
      elapsed.hidden = false;
      record.hidden = true;
      stop.hidden = false;
      stop.disabled = false;
      stop.focus();
      status.textContent = 'Recording.';
    } catch (error) {
      failed(error);
    }
  });
  stop.addEventListener('click', async () => {
    if (!recording || stop.disabled) return;
    stop.disabled = true;
    clearInterval(timer);
    status.textContent = 'Saving audio and transcribing…';
    try { await recording.stop(); } catch (error) { failed(error); }
  });

  open.addEventListener('click', () => shell.open(savedId));

  const lifecycle = new AbortController();
  const pageHidden = () => {
    closed = true;
    if (busy) finish('Recording ended before it was saved.');
    release();
  };
  window.addEventListener('pagehide', pageHidden, {signal: lifecycle.signal});
  window.addEventListener('pageshow', (event) => { if (event.persisted) closed = false; }, {signal: lifecycle.signal});
  refresh();
  return () => {
    lifecycle.abort();
    pageHidden();
  };
}

// The transcript page: search, and the open transcript with its audio.
export function mountTranscripts(page, wanted) {
  const read = (selector) => page.querySelector(selector);
  const form = read('[data-search]');
  const results = read('[data-results]');
  const searchStatus = read('[data-search-status]');
  let openRequest = 0;
  let closePreview;

  async function showTranscript(id, trigger) {
    const request = ++openRequest;
    const session = '/sessions/' + encodeURIComponent(id);
    try {
      const [{transcript}, segments] = await Promise.all([json(session + '/transcript'), json(session + '/audio')]);
      if (request !== openRequest || !page.isConnected) return;
      if (closePreview) closePreview(false);
      const preview = read('[data-transcript]');
      const title = element('h2', 'Transcript');
      title.tabIndex = -1;
      const close = element('button', 'Close transcript');
      close.type = 'button';
      const words = element('p', transcript);
      const audio = element('audio');
      audio.controls = true;
      audio.className = 'capture-playback';
      audio.preload = 'metadata';
      audio.setAttribute('aria-label', 'Recording playback');
      const feedback = element('p');
      feedback.setAttribute('role', 'status');
      const offsets = element('ol');
      offsets.setAttribute('aria-label', 'Recording timestamps');
      let current = -1;
      const select = (index, play) => {
        if (current !== index) {
          current = index;
          audio.src = API + session + '/chunks/' + segments[index][0];
          Array.from(offsets.children).forEach((item, i) => {
            if (i === index) item.firstChild.setAttribute('aria-current', 'true');
            else item.firstChild.removeAttribute('aria-current');
          });
        } else if (play) {
          audio.currentTime = 0;
        }
        feedback.textContent = '';
        if (play) audio.play().catch((error) => {
          if (error.name !== 'AbortError') feedback.textContent = 'Could not play this audio. Try the playback control.';
        });
      };
      segments.forEach(([, offset], index) => {
        const item = element('li');
        const cue = element('button', timestamp(offset));
        cue.type = 'button';
        cue.setAttribute('aria-label', 'Play from ' + timestamp(offset));
        cue.addEventListener('click', () => select(index, true));
        item.append(cue);
        offsets.append(item);
      });
      audio.addEventListener('ended', () => {
        if (current + 1 < segments.length) select(current + 1, true);
      });
      audio.addEventListener('error', () => { if (audio.hasAttribute('src')) feedback.textContent = 'Audio is unavailable.'; });
      preview.replaceChildren(title, close, words);
      if (segments.length) {
        preview.append(audio, offsets, feedback);
        select(0, false);
      } else {
        preview.append(element('p', 'Audio is unavailable or has expired.'));
      }
      closePreview = (focus) => {
        audio.pause();
        audio.removeAttribute('src');
        audio.load();
        preview.replaceChildren();
        if (focus) trigger.focus();
        closePreview = null;
      };
      close.addEventListener('click', () => closePreview(true));
      title.focus();
    } catch (_) {
      if (request === openRequest) searchStatus.textContent = 'Could not open the transcript.';
    }
  }
  // Record and Search open this page with the recording to show.
  if (wanted) showTranscript(wanted, form.elements.phrase);

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const phrase = form.elements.phrase.value.trim();
    if (!phrase) return;
    const submit = form.querySelector('button');
    submit.disabled = true;
    searchStatus.textContent = 'Searching…';
    results.replaceChildren();
    try {
      const query = '"' + phrase.replaceAll('"', '""') + '"';
      const hits = await json('/search?q=' + encodeURIComponent(query));
      for (const [id, text] of hits) {
        const item = element('li');
        const button = element('button', 'Open transcript');
        button.type = 'button';
        button.addEventListener('click', () => showTranscript(id, button));
        item.append(element('p', text.slice(0, 160)), button);
        results.append(item);
      }
      searchStatus.textContent = hits.length ? hits.length + ' matching transcripts.' : 'No matching transcripts.';
    } catch (_) {
      searchStatus.textContent = 'Transcript search is unavailable.';
    } finally {
      submit.disabled = false;
    }
  });

  return () => {
    openRequest++;
    if (closePreview) closePreview(false);
  };
}
