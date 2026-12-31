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

// Our own line drawings on a 24-unit grid, as in the server-rendered lists.
const RING = 'M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0';
const ICONS = {
  back: 'M14.5 6l-6 6 6 6',
  bad: RING + 'M9 9l6 6M15 9l-6 6',
  bin: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5',
  good: RING + 'M8 12.5l2.7 2.7L16 9.5',
  info: RING + 'M12 7v5l3 2',
  retry: 'M4 12a8 8 0 1 0 2.5-5.8L4 8.5M4 4v4.5h4.5',
  save: 'M12 4v11m-5-5 5 5 5-5M4 20h16',
  warn: 'M12 4 2.5 20h19zM12 10v4.5M12 17.2v.3'
};
function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const path = document.createElementNS(svg.namespaceURI, 'path');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  path.setAttribute('d', ICONS[name]);
  svg.append(path);
  return svg;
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
    delete shell.button.dataset.started;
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
    const name = error?.name;
    const message = name === 'NotAllowedError' || name === 'SecurityError'
      ? 'Microphone access was denied or blocked. Allow microphone access for this site in your browser, then try again.'
      : name === 'NotFoundError' || name === 'DevicesNotFoundError'
      ? 'No microphone was found. Connect a microphone, then try again.'
      : name === 'NotReadableError' || name === 'TrackStartError'
      ? 'Linchpin cannot use the microphone. Another app may be using it. Close that app or choose another microphone, then try again.'
      : name === 'OverconstrainedError' || name === 'ConstraintNotSatisfiedError'
      ? 'This microphone does not support the needed recording settings. Choose another microphone, then try again.'
      : name === 'AbortError'
      ? 'The microphone stopped before recording could start. Check that it is connected, then try again.'
      : error?.status === 507
      ? 'Your storage for recordings is full. Delete recordings that you do not need, then try again.'
      : recording
        ? 'Recording stopped, because Linchpin could not save more of it. The part that was saved is in Your recordings.'
        : 'Recording could not start. Check your microphone and connection, then try again.';
    finish(message);
    shell.problem(message);
    // Consent is the first step to try again, so leave keyboard focus there.
    if (!closed) consent.focus();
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
  // A browser gives no microphone to a page that did not come over a secure connection.
  if (!globalThis.isSecureContext) status.textContent = 'Recording needs a secure connection. Open Linchpin at its address that starts with https://.';
  else if (!supported) status.textContent = 'This browser cannot record. Use a current Chrome or Edge.';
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
      shell.button.dataset.started = new Date().toISOString();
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

// The Capture page: the list with its search, and one open transcript with its audio in place of the list.
export function mountTranscripts(page, wanted) {
  const read = (selector) => page.querySelector(selector);
  const form = read('[data-search]');
  const results = read('[data-results]');
  const searchStatus = read('[data-search-status]');
  const list = read('[data-recordings]');
  const listStatus = read('[data-list-status]');
  const listView = read('[data-list-view]');
  const preview = read('[data-transcript]');
  const lifecycle = new AbortController();
  let openRequest = 0;
  let closePreview;
  let openTrigger;
  let detail;
  let known = [];
  let poll;

  // Every button of this file. The class is one of the shared looks in shell.css; DESIGN.md says when to use each.
  function makeButton(look, words) {
    const node = element('button', words);
    node.type = 'button';
    node.className = look;
    return node;
  }
  function button(look, label, name, action) {
    const node = makeButton(look, label);
    node.setAttribute('aria-label', label + ', ' + name);
    node.addEventListener('click', () => action(node));
    return node;
  }
  function iconButton(glyph, label, name, action) {
    const node = button('icon-button', '', name, action);
    node.title = label;
    node.setAttribute('aria-label', label + ', ' + name);
    node.append(icon(glyph));
    return node;
  }
  function download(label, url, name) {
    return button('soft-button', label, name, () => {
      const link = element('a');
      link.href = url;
      link.download = '';
      document.body.append(link);
      link.click();
      link.remove();
    });
  }
  const date = (item) => new Date(item.started_at).toLocaleString([], {dateStyle: 'medium', timeStyle: 'short'});
  // The words carry the meaning. The icon and the colour repeat it.
  function stateLabel(item) {
    const words = state(item);
    const tone = item.status === 'failed' ? (item.transcript ? 'warn' : 'bad')
      : item.waiting_for_model ? 'warn'
      : words === 'Ready' ? 'good' : /interrupted/i.test(words) ? 'warn' : 'info';
    const label = element('span');
    label.className = 'state';
    label.dataset.tone = tone;
    label.append(icon(tone), words);
    return label;
  }
  // Asks in `place`, so the question stands where the button was.
  function bin(item, when, place, status, done) {
    return iconButton('bin', 'Delete', when, (asked) => {
      const before = [...place.childNodes];
      const question = element('p', 'Delete the audio and the transcript for good?');
      const yes = button('danger-button', 'Delete now', when, async () => {
        if (!await change(item.id, '', 'DELETE', status)) return;
        if (done) done();
        listStatus.textContent = 'Recording deleted.';
        listStatus.focus();
      });
      const no = button('soft-button', 'Keep', when, () => { place.replaceChildren(...before); asked.focus(); });
      const answer = element('div');
      answer.className = 'product-actions';
      answer.append(yes, no);
      place.replaceChildren(question, answer);
      no.focus();
    });
  }
  function state(item) {
    if (item.status === 'recording') {
      // A part arrives each minute, so a recording that is silent for longer has a problem.
      return Date.now() - new Date(item.updated_at) < 300000 ? 'Recording' : 'Interrupted. Not all of it may be saved.';
    }
    if (item.status === 'transcribing') {
      const progress = item.parts_done + ' of ' + item.parts + ' parts done';
      return item.waiting_for_model
        ? 'Waiting for the speech model, ' + progress
        : 'Transcribing, ' + progress;
    }
    if (item.status === 'failed') return item.transcript ? 'Part of the transcript is missing' : 'Transcription failed';
    return item.interrupted ? 'Ready. The recording was interrupted, so its end may be missing.' : 'Ready';
  }
  async function change(id, action, method, status = listStatus) {
    try {
      const response = await fetch(API + '/sessions/' + encodeURIComponent(id) + action, {method, cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(30000)});
      if (!response.ok) throw new Error(String(response.status));
      await showRecordings();
      if (action === '/retry') status.textContent = 'Transcription started again.';
      else if (action === '/finish') status.textContent = 'Recording saved.';
      return true;
    } catch (_) {
      status.textContent = 'The change was not made. Try again.';
      return false;
    }
  }
  function row(item) {
    const when = date(item);
    const length = item.duration_ms ? timestamp(item.duration_ms) : '–';
    const cell = (kind, text) => {
      const node = element(kind === 'name' ? 'th' : 'td', text);
      node.className = 'cell-' + kind;
      // The style sheet lays the table out as rows on a phone, and then a browser needs the roles.
      node.setAttribute('role', kind === 'name' ? 'rowheader' : 'cell');
      return node;
    };
    const line = element('tr');
    line.setAttribute('role', 'row');
    const canOpen = item.status !== 'recording';
    const name = cell('name', canOpen ? '' : when);
    name.scope = 'row';
    if (canOpen) {
      const open = makeButton('link-button', when);
      open.dataset.open = item.id;
      open.setAttribute('aria-label', when + ', open');
      open.addEventListener('click', () => showTranscript(item.id, open));
      name.append(open);
    }
    const below = element('div', length);
    below.className = 'narrow';
    name.append(below);
    const status = cell('state');
    status.append(stateLabel(item));
    const actions = cell('actions');
    const buttons = element('div');
    buttons.className = 'row-actions';
    if (item.status === 'failed' && item.parts) {
      const retry = iconButton('retry', 'Try again', when, () => change(item.id, '/retry', 'POST'));
      retry.dataset.rowId = item.id;
      buttons.append(retry);
    }
    if (state(item).startsWith('Interrupted')) {
      const save = iconButton('save', 'Save what was recorded', when, () => change(item.id, '/finish', 'POST'));
      save.dataset.rowId = item.id;
      buttons.append(save);
    }
    if (state(item) !== 'Recording') buttons.append(bin(item, when, actions, listStatus));
    actions.append(buttons);
    line.append(name, cell('detail', length), status, actions);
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
      if (waiting()) later();
      return;
    }
    if (lifecycle.signal.aborted) return;
    const next = JSON.stringify(items.map((item) => [item.id, state(item), item.transcript, item.duration_ms]));
    if (next !== shown) {
      const focused = list.contains(document.activeElement) ? document.activeElement : null;
      const focusedLabel = focused?.getAttribute('aria-label');
      const focusedRow = focused?.dataset?.rowId;
      list.tBodies[0].replaceChildren(...items.map(row));
      const restored = focusedLabel ? [...list.querySelectorAll('button')].find((node) => node.getAttribute('aria-label') === focusedLabel) : undefined;
      if (restored) restored.focus();
      // Try again and Save remove their own button: fall back to the row's Open control.
      else if (focusedRow) list.querySelector(`[data-open="${focusedRow}"]`)?.focus();
      shown = next;
    }
    known = items;
    // A failed refresh leaves the detail behind the list, so ask again until it matches.
    if (behind()) refreshDetail(detail.id);
    list.parentElement.hidden = !items.length;
    const spoken = element('span', items.length + (items.length === 1 ? ' recording' : ' recordings'));
    const count = element('span', String(items.length));
    spoken.className = 'visually-hidden';
    count.setAttribute('aria-hidden', 'true');
    read('[data-count]').replaceChildren(...(items.length ? [count, spoken] : []));
    listStatus.textContent = items.length ? '' : 'You have no recordings.';
    if (waiting()) later();
    return items;
  }
  function waiting() {
    return behind() || known.some((item) => ['recording', 'transcribing'].includes(item.status));
  }
  function later() {
    poll = setTimeout(() => (list.querySelector('td > p') || document.hidden ? later() : showRecordings()), 5000);
  }

  async function showTranscript(id, trigger) {
    openTrigger = trigger;
    const request = ++openRequest;
    const session = '/sessions/' + encodeURIComponent(id);
    const match = listed(id);
    try {
      const transcriptRequest = json(session + '/transcript').then(
        ({transcript}) => transcript,
        (error) => {
          if (error?.status === 400 || error?.status === 404) return null;
          throw error;
        },
      );
      const [transcript, segments] = await Promise.all([transcriptRequest, json(session + '/audio')]);
      if (request !== openRequest || !page.isConnected) return;
      if (closePreview) closePreview(false);
      const item = known.find((one) => one.id === id);
      const when = item ? date(item) : 'Transcript';
      const bar = element('header');
      bar.className = 'product-taskbar';
      const heading = element('div');
      const title = element('h1', when);
      title.tabIndex = -1;
      heading.append(title);
      if (item?.duration_ms) heading.append(element('p', timestamp(item.duration_ms)));
      const close = makeButton('quiet-button');
      close.append(icon('back'), 'Recordings');
      const body = element('div');
      body.className = 'product-preview-content';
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
      showCues(offsets, segments, select);
      audio.addEventListener('ended', () => {
        if (current + 1 < segments.length) select(current + 1, true);
      });
      audio.addEventListener('error', () => { if (audio.hasAttribute('src')) feedback.textContent = 'Audio is unavailable.'; });
      const actions = element('div');
      actions.className = 'product-actions';
      const audioBtn = download('Download audio', API + session + '/audio/download', when);
      const transcriptBtn = download('Download transcript', API + session + '/transcript/download', when);
      if (segments.length) actions.append(audioBtn);
      if (transcript !== null) actions.append(transcriptBtn);
      if (item) actions.append(bin(item, when, actions, feedback, () => closePreview?.(false)));
      bar.append(close, heading, actions);
      body.append(feedback);
      if (segments.length) {
        body.append(audio, offsets);
        select(0, false);
      } else {
        body.append(element('p', 'Audio is unavailable or has expired.'));
      }
      const wordsBox = element('div');
      const fillWords = (text, current) => {
        wordsBox.replaceChildren(...(text === null ? [element('p', current?.status === 'transcribing'
          ? current.waiting_for_model
            ? 'Waiting for the speech model. The transcript will appear here when it is ready.'
            : 'Transcribing. The transcript will appear here when it is ready.'
          : current?.status === 'failed'
          ? 'Transcription failed for this recording.'
          : 'No transcript is available for this recording.')] : text.split(/\n{2,}/).map((part) => element('p', part))));
      };
      fillWords(transcript, item);
      body.append(wordsBox);
      preview.replaceChildren(bar, body);
      preview.setAttribute('aria-label', transcript === null ? 'Recording' : 'Transcript');
      preview.hidden = false;
      listView.hidden = true;
      detail = {id, session, audio, feedback, offsets, wordsBox, actions, audioBtn, transcriptBtn, select, segments, transcript, item, when, fillWords, listed: match, key: JSON.stringify([transcript, segments, state(item), item?.waiting_for_model])};
      closePreview = (focus) => {
        audio.pause();
        audio.removeAttribute('src');
        audio.load();
        preview.replaceChildren();
        preview.hidden = true;
        listView.hidden = false;
        openTrigger = undefined;
        detail = undefined;
        // The list can be newer than the button that opened the transcript.
        const row = [...list.querySelectorAll('[data-open]')].find((node) => node.dataset.open === id);
        if (focus) (trigger?.isConnected ? trigger : row || form.elements.phrase).focus();
        closePreview = null;
      };
      close.addEventListener('click', () => closePreview(true));
      title.focus();
    } catch (_) {
      if (request === openRequest) searchStatus.textContent = 'Could not open the transcript.';
    }
  }
  // A cue keeps its button when its time becomes known, so keyboard focus stays on it.
  function showCues(offsets, segments, select) {
    segments.forEach(([, offset], index) => {
      let cue = offsets.children[index]?.firstChild;
      if (!cue) {
        cue = makeButton('cue-button');
        cue.addEventListener('click', () => select(index, true));
        const entry = element('li');
        entry.append(cue);
        offsets.append(entry);
      }
      cue.textContent = offset == null ? 'Part ' + (index + 1) : timestamp(offset);
      cue.setAttribute('aria-label', offset == null ? 'Play part ' + (index + 1) : 'Play from ' + timestamp(offset));
    });
    while (offsets.children.length > segments.length) offsets.lastChild.remove();
  }

  // What the list says about one recording. An open detail must match it.
  const listed = (id) => {
    const item = known.find((one) => one.id === id);
    return item && JSON.stringify([state(item), item.transcript, item.duration_ms]);
  };
  const behind = () => !!detail && !!listed(detail.id) && listed(detail.id) !== detail.listed;

  // Updates an open detail in place: the audio element and focus stay put.
  async function refreshDetail(id) {
    if (!detail || detail.id !== id || preview.hidden) return;
    const current = detail;
    const session = '/sessions/' + encodeURIComponent(id);
    const match = listed(id);
    let transcript, segments;
    try {
      transcript = await json(session + '/transcript').then(({transcript}) => transcript, (error) => {
        if (error?.status === 400 || error?.status === 404) return null;
        throw error;
      });
      segments = await json(session + '/audio');
    } catch (_) { return; }
    if (detail !== current || preview.hidden) return;
    const item = known.find((one) => one.id === id);
    const key = JSON.stringify([transcript, segments, item ? state(item) : '', item?.waiting_for_model]);
    current.listed = match;
    if (key === current.key) return;
    if (transcript !== current.transcript || JSON.stringify([item?.status, item?.waiting_for_model]) !== JSON.stringify([current.item?.status, current.item?.waiting_for_model])) {
      current.fillWords(transcript, item);
      if (transcript !== null && !current.actions.contains(current.transcriptBtn)) current.actions.append(current.transcriptBtn);
      if (transcript === null) current.transcriptBtn.remove();
      preview.setAttribute('aria-label', transcript === null ? 'Recording' : 'Transcript');
    }
    if (JSON.stringify(segments) !== JSON.stringify(current.segments)) {
      showCues(current.offsets, segments, current.select);
      if (segments.length && !current.actions.contains(current.audioBtn)) current.actions.append(current.audioBtn);
      if (!segments.length) current.audioBtn.remove();
    }
    current.segments = segments;
    current.transcript = transcript;
    current.item = item;
    current.key = key;
    current.feedback.textContent = transcript === null
      ? (item?.waiting_for_model ? 'Waiting for the speech model.' : 'The transcript is not ready yet.')
      : 'The transcript is ready.';
  }

  // Record and Search open this page with the recording to show.
  showRecordings().then((items) => {
    if (!wanted || lifecycle.signal.aborted) return;
    const item = items?.find(({id}) => id === wanted);
    if (!item) return;
    if (item.status === 'recording') {
      listStatus.textContent = 'The recording is still in progress. Open it from the list when it stops.';
      listStatus.focus();
    } else {
      showTranscript(wanted);
    }
  });

  form.elements.phrase.addEventListener('input', (event) => {
    if (event.target.value) return;
    results.replaceChildren();
    searchStatus.textContent = '';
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
        const found = known.find((one) => one.id === id);
        const open = makeButton('link-button', found ? date(found) : 'Open transcript');
        open.addEventListener('click', () => showTranscript(id, open));
        item.append(open, element('p', text));
        results.append(item);
      }
      searchStatus.textContent = hits.length ? hits.length + (hits.length === 1 ? ' matching transcript.' : ' matching transcripts.') : 'No matching transcripts.';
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
