import '/app/capture/recorder.js';

const API = '/app/capture/api';
const MIME = 'audio/webm;codecs=opus';
const PART_SLICES = 60; // one-second slices
const LONGEST = 4 * 3600 * 1000;

async function json(path, options) {
  const response = await fetch(API + path, {cache: 'no-store', redirect: 'error', ...options});
  if (!response.ok) throw Object.assign(new Error(String(response.status)), {status: response.status});
  return response.json();
}

const post = (body) => ({method: 'POST', body, signal: AbortSignal.timeout(30000)});

// Repeats a request until the server has it. Only an answer that will not change ends it.
// The server accepts the same part twice, so a lost receipt does no harm.
async function persist(path, body, state) {
  for (let wait = 1000; ; wait = Math.min(wait * 2, 15000)) {
    try {
      const receipt = await json(path, post(body));
      state.waiting(0);
      return receipt;
    } catch (error) {
      const final = error.status >= 400 && error.status < 500 && ![401, 408, 429].includes(error.status);
      if (final || state.closed()) throw error;
      state.waiting(error.status || -1);
      await new Promise((resolve) => {
        const done = () => { clearTimeout(timer); removeEventListener('online', done); resolve(); };
        const timer = setTimeout(done, wait);
        addEventListener('online', done);
      });
    }
  }
}

function timestamp(milliseconds) {
  const seconds = Math.floor(milliseconds / 1000);
  const pad = (value) => String(value).padStart(2, '0');
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor(seconds / 60) % 60;
  return (hours ? hours + ':' + pad(minutes) : minutes) + ':' + pad(seconds % 60);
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
  let notice = '';
  // Shows what the person must know while recording: `text` replaces the usual state.
  const say = (text) => {
    if (text === notice) return;
    notice = text;
    status.textContent = text || (stop.disabled ? 'Saving the recording…' : 'Recording.');
    if (text) shell.problem(text);
  };
  const connection = {
    closed: () => closed || !busy,
    waiting(reason) {
      say(!reason ? '' : reason === 401
        ? 'You are signed out. Sign in again in another tab to save this recording. Keep this tab open and stay on this page.'
        : 'Linchpin cannot save right now and keeps trying. Your recording continues. Keep this tab open.');
    }
  };
  // A computer that sleeps stops the microphone, so ask the screen to stay on.
  let wake;
  const stayAwake = () => {
    if (busy && document.visibilityState === 'visible') {
      navigator.wakeLock?.request('screen').then((lock) => { if (busy) wake = lock; else lock.release(); }).catch(() => {});
    }
  };
  const release = () => { stream?.getTracks().forEach((track) => track.stop()); };
  function finish(message) {
    clearInterval(timer);
    release();
    recording = null;
    busy = false;
    notice = '';
    wake?.release();
    wake = null;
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
      : error?.status === 507
      ? 'Your storage for recordings is full. Delete recordings that you do not need, then try again.'
      : recording
        ? 'Recording stopped, because Linchpin could not save more of it. Your recordings has the part that was saved.'
        : 'Recording could not start. Check your microphone and connection, then try again.';
    finish(message);
    shell.problem(message);
  }
  // The firm's own text comes before the confirmation, so the person cannot confirm without it.
  const firmNotice = read('[data-firm-notice]');
  async function showFirmNotice() {
    if (!supported || busy) return;
    try {
      const response = await fetch('/app/capture/notice', {cache: 'no-store', redirect: 'error'});
      if (!response.ok) throw new Error(String(response.status));
      const {notice: text} = await response.json();
      if (busy) return;
      if (text !== (firmNotice.textContent || null)) consent.checked = false;
      firmNotice.textContent = text || '';
      firmNotice.hidden = !text;
      consent.disabled = false;
      if (status.dataset.noticeFailed) { status.textContent = ''; delete status.dataset.noticeFailed; }
    } catch (_) {
      if (busy) return;
      consent.disabled = true;
      consent.checked = false;
      status.textContent = 'Record is unavailable. Check your connection, then open this tool again.';
      status.dataset.noticeFailed = 'true';
    }
    refresh();
  }
  new MutationObserver(() => { if (!tool.hidden) showFirmNotice(); }).observe(tool, {attributes: true, attributeFilter: ['hidden']});
  if (!supported) status.textContent = 'This browser cannot record. Use a current Chrome or Edge.';
  else if (!tool.hidden) showFirmNotice();
  consent.addEventListener('change', refresh);
  record.addEventListener('click', async () => {
    if (record.disabled) return;
    busy = true;
    document.body.dataset.captureBusy = 'true';
    consent.disabled = true;
    status.textContent = 'Waiting for microphone access…';
    refresh();
    try {
      stream = await navigator.mediaDevices.getUserMedia({audio: {channelCount: 1}});
      if (closed) { release(); return; }
      const {id} = await json('/sessions?webm=true', post());
      const session = '/sessions/' + encodeURIComponent(id);
      await json(session + '/consent', post());
      if (closed) { release(); return; }
      recording = globalThis.CaptureRecorder.createCaptureRecorder({
        recorder: globalThis.CaptureRecorder.createPartRecorder({
          stream,
          slicesPerPart: PART_SLICES,
          // Clear speech needs no more, and a meeting stays small enough to keep through a lost connection.
          newRecorder: (source) => new MediaRecorder(source, {mimeType: MIME, audioBitsPerSecond: 32000}),
          onEnded: () => end('The microphone stopped. Linchpin saves what was recorded until now.')
        }),
        maxPendingBytes: 64 * 1024 * 1024,
        onError: failed,
        async upload(blob, seq) {
          const receipt = await persist(session + '/chunks?seq=' + seq + '&duration_ms=0', blob, connection);
          return receipt.seq === seq ? seq + 1 : undefined;
        },
        async finalize(count) {
          await persist(session + '/uploads/complete?chunk_count=' + count, undefined, connection);
          await persist(session + '/stop', undefined, connection);
          savedId = id;
          open.hidden = false;
          finish('Recording saved. The transcript follows in Your recordings. You can close this tab.');
        }
      });
      stayAwake();
      const started = performance.now();
      const tick = () => {
        elapsed.textContent = timestamp(performance.now() - started);
        showActive(elapsed.textContent);
        if (performance.now() - started >= LONGEST) end('A recording can be four hours long. Linchpin stopped and saves this one.');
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
      open.hidden = true;
    } catch (error) {
      failed(error);
    }
  });
  async function end(reason) {
    if (!recording || stop.disabled) return;
    stop.disabled = true;
    clearInterval(timer);
    elapsed.hidden = true;
    showActive('');
    stripLabel.textContent = 'Saving';
    status.textContent = 'Saving the recording…';
    if (reason) shell.problem(status.textContent = reason);
    try { await recording.stop(); } catch (error) { failed(error); }
  }
  stop.addEventListener('click', () => end());

  open.addEventListener('click', () => shell.open(savedId));

  const lifecycle = new AbortController();
  const pageHidden = () => {
    closed = true;
    if (busy) finish('Recording ended before all of it was saved.');
    release();
  };
  window.addEventListener('pagehide', pageHidden, {signal: lifecycle.signal});
  document.addEventListener('visibilitychange', stayAwake, {signal: lifecycle.signal});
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
  const list = read('[data-recordings]');
  const listStatus = read('[data-list-status]');
  const lifecycle = new AbortController();
  let openRequest = 0;
  let closePreview;
  let poll;

  function button(label, name, action) {
    const node = element('button', label);
    node.type = 'button';
    node.setAttribute('aria-label', label + ', ' + name);
    node.addEventListener('click', () => action(node));
    return node;
  }
  function state(item) {
    if (item.status === 'recording') {
      // A part arrives each minute, so a recording that is silent for longer has a problem.
      return Date.now() - new Date(item.updated_at) < 300000 ? 'Recording' : 'Interrupted. Not all of it may be saved.';
    }
    if (item.status === 'transcribing') return 'Transcribing, ' + item.parts_done + ' of ' + item.parts + ' parts done';
    if (item.status === 'failed') return item.transcript ? 'Part of the transcript is missing' : 'Transcription failed';
    return item.interrupted ? 'Ready. The recording was interrupted, so its end may be missing.' : 'Ready';
  }
  async function change(id, action, method) {
    try {
      const response = await fetch(API + '/sessions/' + encodeURIComponent(id) + action, {method, cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(30000)});
      if (!response.ok) throw new Error(String(response.status));
      await showRecordings();
      return true;
    } catch (_) {
      listStatus.textContent = 'The change was not made. Try again.';
      return false;
    }
  }
  function row(item) {
    const when = new Date(item.started_at).toLocaleString([], {dateStyle: 'medium', timeStyle: 'short'});
    const line = element('tr');
    const name = element('th', when);
    name.scope = 'row';
    const actions = element('td');
    const buttons = element('div');
    buttons.className = 'product-actions';
    if (item.transcript) buttons.append(button('Open', when, (node) => showTranscript(item.id, node)));
    if (item.status === 'failed' && item.parts) buttons.append(button('Try again', when, () => change(item.id, '/retry', 'POST')));
    if (state(item).startsWith('Interrupted')) buttons.append(button('Save what was recorded', when, () => change(item.id, '/finish', 'POST')));
    if (item.status !== 'recording' || state(item) !== 'Recording') {
      buttons.append(button('Delete', when, (asked) => {
        const question = element('p', 'Delete the audio and the transcript for good?');
        const yes = button('Delete now', when, async () => {
          if (await change(item.id, '', 'DELETE')) { listStatus.textContent = 'Recording deleted.'; listStatus.focus(); }
        });
        const no = button('Keep', when, () => { actions.replaceChildren(buttons); asked.focus(); });
        const answer = element('div');
        answer.className = 'product-actions';
        answer.append(yes, no);
        actions.replaceChildren(question, answer);
        no.focus();
      }));
    }
    actions.append(buttons);
    line.append(name, element('td', item.duration_ms ? timestamp(item.duration_ms) : '–'), element('td', state(item)), actions);
    return line;
  }
  let shown = '';
  // Asks again while there is something to wait for. The list keeps its place and its focus
  // when nothing changed, and waits while the person answers a delete question.
  async function showRecordings() {
    clearTimeout(poll);
    let items;
    try { items = await json('/recordings'); } catch (_) {
      listStatus.textContent = 'The list of recordings is unavailable. Reload the page to try again.';
      return;
    }
    if (lifecycle.signal.aborted) return;
    const next = JSON.stringify(items.map((item) => [item.id, state(item), item.transcript, item.duration_ms]));
    if (next !== shown) {
      const focused = list.contains(document.activeElement) && document.activeElement.getAttribute('aria-label');
      list.tBodies[0].replaceChildren(...items.map(row));
      if (focused) [...list.querySelectorAll('button')].find((node) => node.getAttribute('aria-label') === focused)?.focus();
      shown = next;
    }
    list.hidden = !items.length;
    listStatus.textContent = items.length ? '' : 'You have no recordings.';
    if (items.some((item) => ['recording', 'transcribing'].includes(item.status))) later();
    return items;
  }
  function later() {
    poll = setTimeout(() => (list.querySelector('td > p') || document.hidden ? later() : showRecordings()), 5000);
  }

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
  showRecordings().then((items) => {
    if (!wanted || lifecycle.signal.aborted) return;
    const item = items?.find(({id}) => id === wanted);
    if (item && !item.transcript) {
      listStatus.textContent = 'The transcript is not ready. This page updates by itself.';
      listStatus.focus();
    } else {
      showTranscript(wanted, form.elements.phrase);
    }
  });

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const phrase = form.elements.phrase.value.trim();
    if (!phrase) return;
    const submit = form.querySelector('button');
    submit.disabled = true;
    searchStatus.textContent = 'Searching…';
    results.replaceChildren();
    try {
      const hits = await json('/search?q=' + encodeURIComponent(phrase));
      for (const [id, text] of hits) {
        const item = element('li');
        const button = element('button', 'Open transcript');
        button.type = 'button';
        button.addEventListener('click', () => showTranscript(id, button));
        item.append(element('p', text), button);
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
    lifecycle.abort();
    clearTimeout(poll);
    openRequest++;
    if (closePreview) closePreview(false);
  };
}
