// The Draft editor page: open, save, Apply, download and hand-off to Share.
// Unsaved work is only in this tab. Nothing here writes to browser storage, and no address holds an ID.
const byId = (id) => document.getElementById(id);
const root = byId('draft-editor');
const canvas = byId('wordcraft_canvas');
const fields = byId('draft-fields');
const id = root.dataset.id;
const readOnly = root.dataset.readOnly === 'true';
const version = root.dataset.version ? Number(root.dataset.version) : null;
const AUTOSAVE_MS = 60000;
const EDITOR_MS = 60000;

let revision = Number(root.dataset.revision);
let versionList = null;   // the version list on the page
let fileName = 'Document';
let savedAt = null;
let ready = false;       // the editor runs
let opened = false;      // the editor has the document
let failed = false;      // the editor cannot run
let dirty = false;       // the editor has changes that it did not give to this page
let pending = null;      // text from the editor that the server did not confirm
let unsure = false;      // the server can have the pending text
let unapplied = false;   // the fields of the document have changes that are not in it
let caseEdited = false;  // the Case tab has changes that are not saved
let conflict = false;
let locked = false;
let working = '';           // the words for the work in progress
let problem = '';        // the last save failed
let waiting = null;      // the next file from the editor goes here

class Fault extends Error {
  constructor(code, message, reply) { super(message || code); this.code = code; this.reply = reply || {}; }
}

// The editor puts its own text field next to the canvas, so that is inside the form of the panels.
function inEditor(event) { return byId('draft-canvas').contains(event.target); }
function inResearch(event) { return !!byId('draft-research') && byId('draft-research').contains(event.target); }

// ── state on the page ────────────────────────────────────────────────────────

function unsaved() { return dirty || pending !== null; }

function show() {
  const busy = working !== '';
  let words;
  if (busy) { words = working; }
  else if (conflict) { words = 'Conflict. Your changes are not saved.'; }
  else if (unsaved()) { words = problem ? 'Unable to save. ' + problem : 'Not saved'; }
  else if (savedAt) { words = 'Saved ' + savedAt.toLocaleTimeString([], {hour: 'numeric', minute: '2-digit'}); }
  if (words && !readOnly) { setText(byId('draft-state'), words); }
  // Save case also puts the other fields in, so only one of these shows.
  if (!readOnly) {
    byId('draft-case-unsaved').hidden = !caseEdited;
    byId('draft-unapplied').hidden = !unapplied || caseEdited;
  }
  byId('draft-changed').hidden = caseEdited || readOnly || !byId('draft-changed').firstElementChild;
  // A new case always has its buttons.
  root.querySelectorAll('[data-draft-case-save]').forEach((place) => { place.hidden = !caseEdited && fields.elements.case_id.value !== ''; });
  byId('draft-conflict').hidden = !conflict;
  if (byId('draft-save')) setText(byId('draft-save'), problem && unsaved() ? 'Retry save' : 'Save');
  const stop = busy || conflict || locked;
  for (const [name, off] of [['draft-save', stop || !opened], ['draft-apply', stop || !(opened || failed)], ['draft-copy', busy], ['draft-newer', busy]]) {
    if (byId(name)) { byId(name).disabled = off; }
  }
  root.querySelectorAll('[data-draft-restore], [data-draft-export], [data-draft-discard]').forEach((button) => { button.disabled = stop; });
  // These change the document, so they need the text of the editor first.
  root.querySelectorAll('[data-draft-case]').forEach((button) => { button.disabled = stop || (['save', 'use', 'keep'].includes(button.dataset.draftCase) && !(opened || failed)); });
  // shell.js asks before the page closes or updates while this is set.
  if (!readOnly && (unsaved() || unapplied || caseEdited || conflict || busy)) { document.body.dataset.busy = 'draft'; } else { delete document.body.dataset.busy; }
}

function setText(node, words) { if (node.textContent !== words) { node.textContent = words; } }

function message(words) {
  const box = byId('draft-message');
  box.textContent = words;
  box.hidden = !words;
}

// ── server ───────────────────────────────────────────────────────────────────

const OFFLINE = 'Linchpin cannot be reached. Check your connection. Your work is still in this tab.';

async function call(name, body) {
  const form = body instanceof URLSearchParams;
  let response;
  let reply;
  try {
    response = await fetch('/app/draft/api/' + name, {
      method: 'POST',
      cache: 'no-store',
      redirect: 'error',
      headers: {'Content-Type': form ? 'application/x-www-form-urlencoded' : 'application/json', 'X-Linchpin-Person': root.dataset.person},
      body: form ? body.toString() : JSON.stringify(body)
    });
    reply = await response.json();
  } catch (_) {
    throw new Fault('outcome_unknown', OFFLINE);
  }
  if (response.ok) { return reply; }
  if (reply.error === 'signed_out') { lock(); throw new Fault('signed_out', 'Your session ended. Sign in again.'); }
  if (reply.error === 'other_person') { leave(); throw new Fault('other_person', 'Another person signed in.'); }
  throw new Fault(reply.error, reply.message || 'Draft cannot do this now. Try again later.', reply);
}

// The session ended: the work stays in the tab, and nobody can see it until the same person signs in.
function lock() {
  if (locked) { return; }
  locked = true;
  root.dispatchEvent(new Event("draft-lock"));
  fields.hidden = true;
  byId('draft-locked').hidden = false;
  byId('draft-unlock').focus();
  show();
}

// A different person signed in, so this tab must not show or keep the document.
function leave() {
  pending = null;
  dirty = unapplied = caseEdited = conflict = false;
  delete document.body.dataset.busy;
  root.dispatchEvent(new Event("draft-lock"));
  root.remove();
  location.replace('/app/');
}

async function unlock() {
  const state = byId('draft-locked-state');
  state.textContent = 'Checking…';
  try {
    const person = await call('person', {});
    root.dispatchEvent(new CustomEvent('draft-unlock', {detail: person.tag}));
  } catch (fault) {
    state.textContent = fault.code === 'signed_out' ? 'You are not signed in yet.' : fault.message;
    return;
  }
  state.textContent = '';
  locked = false;
  fields.hidden = false;
  byId('draft-locked').hidden = true;
  show();
  canvas.focus();
  if (unsaved()) { run('Saving…', () => save('manual')); }
}

// One piece of work at a time, in order.
let chain = Promise.resolve();
function run(words, job) {
  const next = chain.then(async () => {
    working = words;
    message('');
    show();
    try {
      await job();
    } catch (fault) {
      if (!(fault instanceof Fault)) { console.error('Draft page error'); }
      if (!locked && fault.code !== 'conflict') { message(fault instanceof Fault ? fault.message : 'Something went wrong. Your work is still in this tab.'); }
    } finally {
      working = '';
      show();
    }
  });
  chain = next;
  return next;
}

// ── bytes ────────────────────────────────────────────────────────────────────

function encode(bytes) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(',') + 1));
    reader.onerror = () => reject(new Fault('file', 'The browser could not read the document.'));
    reader.readAsDataURL(new Blob([bytes]));
  });
}

function decode(text) { return Uint8Array.from(atob(text), (c) => c.charCodeAt(0)); }

// ── editor ───────────────────────────────────────────────────────────────────

// Runs one editor command and gives the file that the editor makes.
function editorFile(command, extension) {
  if (!ready || !opened) { return Promise.reject(new Fault('editor', 'The editor is not ready.')); }
  return new Promise((resolve, reject) => {
    const finish = (end, value) => { clearTimeout(timer); waiting = null; end(value); };
    const timer = setTimeout(() => finish(reject, new Fault('editor', 'The editor did not answer. Try again.')), EDITOR_MS);
    waiting = {extension, give: (bytes) => finish(resolve, bytes)};
    Promise.resolve().then(() => window.wordcraft.execute(command, {})).catch(() => {
      if (waiting) { finish(reject, new Fault('editor', 'The editor could not make the file. Try again.')); }
    });
  });
}

canvas.addEventListener('wordcraft:save', (event) => {
  const name = String(event.detail.name).toLowerCase();
  const bytes = new Uint8Array(event.detail.bytes);
  if (waiting && name.endsWith(waiting.extension)) { waiting.give(bytes); return; }
  // The person used a command inside the editor.
  if (readOnly) { message('This document is open to read only. Use Download.'); return; }
  if (name.endsWith('.docx') && !event.detail.saveAs) {
    pending = bytes;
    run('Saving…', () => save('manual'));
  } else if (name.endsWith('.pdf')) {
    run('Making the PDF…', () => exportFile('pdf'));
  } else {
    message('Draft keeps Word files only. Use Download to get a copy.');
  }
});
canvas.addEventListener('wordcraft:dirty', (event) => {
  dirty = !readOnly && !!event.detail.dirty;
  show();
});
canvas.addEventListener('wordcraft:failed', editorFailed);

function editorFailed() {
  failed = true;
  ready = false;
  byId('draft-canvas').hidden = true;
  byId('draft-failed').hidden = false;
  show();
}

async function startEditor() {
  if (!root.dataset.js) { throw new Fault('editor'); }
  const running = new Promise((resolve, reject) => {
    canvas.addEventListener('wordcraft:ready', resolve, {once: true});
    canvas.addEventListener('wordcraft:failed', reject, {once: true});
  });
  const {default: init} = await import('/app/draft/editor/' + root.dataset.js);
  await init({module_or_path: '/app/draft/editor/' + root.dataset.wasm});
  await running;
  ready = true;
}

// ── outline ──────────────────────────────────────────────────────────────────

let headings = [];        // the headings on the page
const MAX_BLOCKS = 2000;  // the editor describes no more than this

// The words of each heading, its level, and its place among the parts of the document.
async function readHeadings() {
  const {blocks} = await window.wordcraft.docInspect();
  const found = blocks.flatMap((block) => {
    const level = /^Heading ?([1-9])$/.exec(block.style || '');
    const words = (block.text || '').replace(/\s+/g, ' ').trim();
    return block.type === 'paragraph' && level && words ? [{words, level: Math.min(Number(level[1]), 3), block: block.index}] : [];
  });
  return {found, complete: blocks.length < MAX_BLOCKS};
}

async function outline() {
  if (!ready || !opened) { return; }
  let now;
  try { now = await readHeadings(); } catch (_) { setText(byId('draft-outline-state'), 'The outline cannot be read now.'); return; }
  const list = byId('draft-headings');
  const same = now.found.length === headings.length && now.found.every((h, i) => h.words === headings[i].words && h.level === headings[i].level);
  headings = now.found;
  setText(byId('draft-outline-state'), !headings.length ? 'This document has no headings.' : now.complete ? '' : 'This document is long. The outline shows only its first part.');
  if (same) { return; }
  // The keyboard focus stays at the same place in the list.
  const focus = Array.from(list.querySelectorAll('button')).indexOf(document.activeElement);
  list.replaceChildren(...headings.map((heading) => {
    const item = document.createElement('li');
    const button = document.createElement('button');
    item.dataset.level = String(heading.level);
    button.type = 'button';
    button.className = 'row';
    button.textContent = heading.words;
    item.append(button);
    return item;
  }));
  if (focus >= 0) {
    const buttons = list.querySelectorAll('button');
    (buttons[Math.min(focus, buttons.length - 1)] || byId('draft-workspace-outline-tab')).focus();
  }
}

// Goes from a panel to the text. On a phone the open panel pushes the document off the screen.
function showText(panel) {
  if (matchMedia('(max-width: 700px), (max-width: 950px) and (max-height: 500px)').matches) { root.querySelector(panel + ' .product-panel-heading button').click(); }
  canvas.focus();
  canvas.scrollIntoView({block: 'nearest'});
}

// The text can have changed after the list was made, so this finds the heading again.
async function goTo(number) {
  const wanted = headings[number];
  await outline();
  const same = headings.filter((h) => h.words === wanted.words);
  if (!same.length) { message('That heading is not in the document now.'); return; }
  const target = same.reduce((a, b) => Math.abs(b.block - wanted.block) < Math.abs(a.block - wanted.block) ? b : a).block;
  // The editor counts paragraphs, and a table before the heading has many. Each step comes closer.
  let paragraph = target + 1;
  for (let step = 0; step < 50; step += 1) {
    const {focus} = await window.wordcraft.execute('edit.goto', {paragraph});
    if (focus.path[0] === target) {
      showText('.product-workspace');
      return;
    }
    paragraph += target - focus.path[0];
  }
  throw new Fault('editor', 'The editor could not go to that heading.');
}

// ── research ─────────────────────────────────────────────────────────────────

// Where the citations of this tab came from. The server keeps those whose link is in the text, so
// Undo before a save removes the source, and Redo brings it back.
const sources = [];
const MAX_SOURCES = 100;
let plugins = '';        // '', 'reading' or 'shown'

function researchState(words) { setText(byId('draft-research-state') || document.querySelector('[data-research-state]'), words); }

// Reads which plugins there are. This sends nothing to a plugin.
async function readPlugins() {
  if (plugins) { return; }
  plugins = 'reading';
  researchState('Loading…');
  try {
    byId('draft-research').innerHTML = (await call('research', {})).html;
    plugins = 'shown';
    researchState('');
  } catch (fault) {
    plugins = '';
    researchState(fault.message);
  }
}

// Sends the words of this plugin's fields, and nothing else.
async function research(button) {
  const section = button.closest('[data-research-plugin]');
  const id = section.dataset.researchPlugin;
  const typed = (place) => Array.from(place.querySelectorAll('[data-research-field]'));
  const values = Object.fromEntries(typed(section).map((field) => [field.dataset.researchField, field.value]));
  const buttons = byId('draft-research').querySelectorAll('[data-research-run]:not(:disabled)');
  buttons.forEach((other) => { other.disabled = true; });
  section.querySelector('[data-research-result]').replaceChildren();
  researchState('Searching…');
  let shown = section;
  try {
    const reply = await call('research_run', {package: id, revision: section.dataset.revision, action: button.dataset.researchRun, values});
    if (reply.changed) {
      plugins = '';
      await readPlugins();
      shown = byId('draft-research').querySelector('[data-research-plugin="' + id + '"]');
      if (shown) { typed(shown).forEach((field) => { field.value = values[field.dataset.researchField] || ''; }); }
    }
    let place = shown && shown.querySelector('[data-research-result]');
    if (!place) { place = document.createElement('div'); place.tabIndex = -1; byId('draft-research').prepend(place); }
    place.innerHTML = reply.html;
    if (readOnly) { place.querySelectorAll("[data-research-insert]").forEach((button) => button.remove()); }
    researchState('');
    place.focus();
  } catch (fault) {
    researchState(fault.message);
  } finally {
    buttons.forEach((other) => { other.disabled = false; });
  }
}

// Puts one citation at the cursor, as one step for Undo.
async function insertCitation(button) {
  const {researchInsert: text, url, name, fetched} = button.dataset;
  const say = (words) => { researchState(words); };
  const panel = button.closest('#tool-research');
  const allowed = () => root.isConnected && button.isConnected && !button.closest('[hidden]') && !readOnly && !locked && !working && !conflict && !pending && !unsure && opened && ready;
  if (!allowed()) { say('The document cannot change now. Try again.'); return; }
  if (sources.length >= MAX_SOURCES && !sources.some((source) => source.url === url)) { say('You inserted 100 citations. Save the document and open it again. Then insert more.'); return; }
  const section = button.closest('[data-research-plugin]');
  const before = await window.wordcraft.docInspect();
  const check = await call('citation', {id, package: section.dataset.researchPlugin, revision: section.dataset.revision});
  const {selection} = await window.wordcraft.docInspect();
  if (!allowed() || check.revision !== revision || JSON.stringify(before.selection) !== JSON.stringify(selection)) {
    say('The document or cursor changed. Check the document before inserting.'); return;
  }
  const {anchor, focus} = selection;
  if (JSON.stringify(anchor) !== JSON.stringify(focus)) { say('Text is selected. Put the cursor where the citation goes. Then try again.'); return; }
  try {
    await window.wordcraft.execute('insert.link', {url, text});
  } catch (_) {
    say('The citation cannot go here. Put the cursor in text that you can change. Then try again.');
    return;
  }
  const old = sources.findIndex((source) => source.url === url);
  if (old >= 0) { sources.splice(old, 1); }
  sources.push({name, url, fetched_at: fetched});
  say('The citation is in the document.');
  if (panel) {
    panel.dispatchEvent(new Event('citation-inserted'));
    canvas.focus();
    return;
  }
  showText('.product-tools');
}

// ── documents ────────────────────────────────────────────────────────────────

// The server draws the panels again. Each group stays open or closed as the person left it.
function setPart(place, html) {
  const open = new Map(Array.from(place.querySelectorAll('.setup-step'), (step) => [step.id, step.open]));
  place.innerHTML = html;
  place.querySelectorAll('.setup-step').forEach((step) => {
    if (open.has(step.id) && !step.querySelector('[aria-invalid], [autofocus]')) { step.open = open.get(step.id); }
  });
  localTimes(place);
}

function setPanels(reply) {
  if (reply.case !== undefined) { setPart(byId('draft-case'), reply.case); }
  if (reply.case_fields && byId('draft-case-fields')) { setPart(byId('draft-case-fields'), reply.case_fields); }
  if (reply.changed !== undefined) { byId('draft-changed').innerHTML = reply.changed; localTimes(byId('draft-changed')); }
  if (reply.details !== undefined) { setPart(byId('draft-details'), reply.details); }
  const focus = fields.querySelector('#draft-case [autofocus], #draft-details [autofocus]');
  if (focus) { focus.focus(); }
  show();
}

// The same words as shell.js gives the times that come with the page.
function localTimes(place) {
  place.querySelectorAll('time[data-local]').forEach((time) => {
    time.textContent = new Date(time.dateTime).toLocaleString([], {dateStyle: 'medium', timeStyle: 'short'});
    time.removeAttribute('data-local');
  });
}

// Shows the newest saved revision. The caller saves first: this replaces the open text.
async function openDocument() {
  const reply = await call('open', {id, version, read_only: readOnly});
  unapplied = caseEdited = false;
  setPanels(reply);
  setSources(reply.sources);
  setVersions(reply.versions);
  setText(byId('draft-case-name'), reply.case_name);
  setCase(reply.proceeding);
  setRevision(reply.revision);
  fileName = reply.name;
  savedAt = new Date(reply.updated);
  if (ready) {
    const bytes = decode(reply.docx);
    canvas.dispatchEvent(new CustomEvent('wordcraft:open', {detail: {name: fileName + '.docx', bytes: bytes.buffer}}));
    opened = true;
    byId('draft-loading').hidden = true;
    await outline();
  }
}

// An unchanged list keeps its buttons, so the keyboard focus stays on them.
function setVersions(list) {
  if (!list || list === versionList) { return; }
  versionList = list;
  byId('draft-versions').innerHTML = list;
  localTimes(byId('draft-versions'));
}

// A new document from this page goes in the same case.
function setCase(id) {
  fields.elements.linked.value = id ? 'yes' : '';
  const form = byId('draft-new');
  let field = form.elements.proceeding;
  if (!id) { if (field) { field.remove(); } return; }
  if (!field) { field = document.createElement('input'); field.type = 'hidden'; field.name = 'proceeding'; form.append(field); }
  field.value = id;
}

function setSources(html) { if (byId('draft-sources').innerHTML !== html) { byId('draft-sources').innerHTML = html; } }

function setRevision(next) {
  revision = next;
  root.dataset.revision = String(next);
  byId('draft-word').elements.revision.value = String(next);
}

async function save(kind) {
  if (conflict) { throw new Fault('conflict'); }
  // Newer text replaces the text that did not reach the server.
  if (dirty) { pending = await editorFile('file.save', '.docx'); }
  if (pending === null) { return; }
  const sent = pending;
  const docx = await encode(sent);
  try {
    let reply;
    try {
      reply = await call('save', {id, revision, kind, docx, sources});
    } catch (fault) {
      if (fault.code !== 'conflict' || !unsure) { throw fault; }
      // The earlier save can have worked although its answer did not arrive.
      const now = await call('open', {id, version: null, read_only: false});
      if (now.docx !== docx) { throw fault; }
      reply = now;
    }
    setRevision(reply.revision);
    setVersions(reply.versions);
    setSources(reply.sources);
    if (pending === sent) { pending = null; }
    unsure = false;
    problem = '';
    savedAt = new Date();
    outline();
  } catch (fault) {
    if (fault.code === 'outcome_unknown' || fault.code === 'unconfirmed') { unsure = true; }
    if (fault.code === 'conflict') { conflict = true; }
    problem = fault.code === 'conflict' ? '' : fault.message;
    throw fault;
  }
}

function fieldValues(step) {
  const body = new URLSearchParams();
  for (const [name, value] of new FormData(fields)) { body.append(name, value); }
  body.set('revision', String(revision));
  body.set('do', step);
  return body;
}

// The open text and the panels wait while the server changes the document.
function hold(on) {
  ['draft-case', 'draft-details', 'draft-canvas'].forEach((name) => { byId(name).inert = on; });
  if (on && document.activeElement) { document.activeElement.blur(); }
}

// Shows the cases whose name or number has these words.
function findCase(text) {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  byId('draft-cases').querySelectorAll('li').forEach((row) => { row.hidden = !words.every((word) => row.textContent.toLowerCase().includes(word)); });
}

// Opens the revision that the server made. Text that a person typed during that time stays here.
async function openChanged() {
  if (unsaved()) { conflict = true; throw new Fault('conflict'); }
  await openDocument();
}

// Puts the fields into the saved document: its own fields (`apply`), and also a case (`use_case` with
// the ID and the revision, or `save_case`).
async function change(name, extra) {
  await save('manual');
  // Changes that a person makes in a panel during this would be lost, so the panels wait.
  const values = fieldValues('refresh');
  for (const [key, value] of Object.entries(extra || {})) { values.set(key, value); }
  hold(true);
  try {
    let result;
    try { result = await call(name, values); }
    catch (fault) {
      if (name !== 'apply' || fault.code !== 'edited_fields') { throw fault; }
      if (!window.confirm(fault.message)) { message('Nothing was applied. Your edits remain.'); return; }
      values.set('replace_edited', 'yes');
      result = await call(name, values);
    }
    const {check} = result;
    // The server changed the document, so the warning stays if the editor cannot open it now.
    addChecks(check);
    await openChanged();
    message('');
  } catch (fault) {
    if (fault.code === 'conflict') { conflict = true; }
    if (fault.code === 'case_conflict' && name === 'use_case') { await readCase(); }
    if (fault.code === 'values') { showProblem(fault.reply); } else if (fault.reply && fault.reply.case_fields) { setPanels(fault.reply); }
    throw fault;
  } finally {
    hold(false);
    if (!byId('draft-check').hidden) { byId('draft-check').focus(); }
  }
}

// The buttons of the Case tab and of the messages about the case.
function caseClick(button) {
  const {draftCase: action, id: chosen, revision: at} = button.dataset;
  if (action === 'save') { caseEdited = true; run('Saving the case…', () => change('save_case')); }
  else if (action === 'use') { run('Applying…', () => change('use_case', {use_id: chosen, use_revision: at})); }
  else if (action === 'cancel') { run('Updating…', discard); }
  else if (action === 'keep') {
    run('Updating…', async () => {
      await save('manual');
      await call('keep', {id, revision, linked_proceeding: {id: chosen, revision: Number(at)}});
      byId('draft-changed').replaceChildren();
      canvas.focus();
    });
  } else {
    run('Updating…', async () => {
      caseEdited = false;
      setPanels(await call('case', fieldValues(action)));
      const first = byId('draft-case').querySelector('input:not([type=hidden]), .workspace-item, button');
      if (first) { first.focus(); }
    });
  }
}

// Shows the case as it is now. The other fields stay as the person left them.
async function readCase() {
  const reply = await call('open', {id, version: null, read_only: false});
  if (reply.revision !== revision) { conflict = true; return; }
  setPanels({case: reply.case, changed: reply.changed});
}

// Shows the saved values again. The text in the editor stays.
async function discard() {
  const reply = await call('open', {id, version: null, read_only: false});
  if (reply.revision !== revision) { conflict = true; throw new Fault('conflict'); }
  unapplied = caseEdited = false;
  setPanels(reply);
}

// The paragraphs that kept an old value. A later Apply does not find them again, so they stay on the
// page until a person says that they are checked.
function addChecks(html) {
  if (!html) { return; }
  const list = byId('draft-check-list');
  const shown = Array.from(list.children, (row) => row.textContent);
  const rows = document.createElement('ul');
  rows.innerHTML = html;
  list.append(...Array.from(rows.children).filter((row) => !shown.includes(row.textContent)));
  byId('draft-check').hidden = false;
}

// Opens the panel with the wrong value and goes to the field.
function showProblem(reply) {
  setPanels(reply);
  goToField(reply.panel, reply.field);
}

function goToField(panel, name) {
  const group = fields.querySelector('[data-product-tabs="' + panel + '"]');
  const side = panel === 'draft-tools' ? '.tool-strip' : '.product-strip';
  if (group.hidden) {
    const opener = [fields.querySelector('.product-panel-open[aria-controls="' + panel + '-body"]'),
      root.ownerDocument.querySelector(side + ' .strip-button[aria-controls="' + panel + '-body"]')].find((node) => node && node.getClientRects().length);
    if (opener) { opener.click(); }
  }
  const tab = byId(panel + '-view-0-tab');
  if (tab) { tab.click(); }
  let field = byId(name);
  // Without a case, the first thing to do is to choose one.
  if (!field && panel === 'draft-workspace') { field = byId('draft-case'); }
  if (!field) { return; }
  const step = field.closest('.setup-step');
  if (step) { step.open = true; }
  if (!field.matches('input, select, textarea')) { field = field.querySelector('input:not([type=hidden]), select, textarea, button') || field; }
  field.focus();
  field.scrollIntoView({block: 'nearest'});
}

async function restore(number) {
  if (unapplied || caseEdited) { throw new Fault('unapplied', 'Apply or discard your changes in the panels first. Then restore the version.'); }
  await save('manual');
  hold(true);
  try {
    await call('restore', {id, revision, version: number});
    await openChanged();
  } catch (fault) {
    if (fault.code === 'conflict') { conflict = true; }
    throw fault;
  } finally {
    hold(false);
  }
  message('Version ' + number + ' is restored. The text before it is in Versions.');
}

// ── files out ────────────────────────────────────────────────────────────────

const WORD = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

// Each file is one saved revision, and the server records the revision before the file leaves.
async function exportFile(format, share) {
  if (!readOnly) { await save('manual'); }
  const pdf = format.endsWith('pdf');
  let bytes = null;
  if (pdf) {
    if (failed) { throw new Fault('editor', 'The editor makes the PDF, and it could not start. Download the Word file.'); }
    bytes = await editorFile('file.exportPdf', '.pdf');
    if (unsaved()) { throw new Fault('changed', 'The document changed while the PDF was made. Try again.'); }
  }
  let reply;
  try {
    reply = await call('export', {id, revision, format});
  } catch (fault) {
    if (fault.code === 'conflict' && !readOnly) { conflict = true; }
    throw fault.code === 'conflict' && readOnly ? new Fault('newer', fault.message + ' Open it from the list.') : fault;
  }
  const file = new File([pdf ? bytes : decode(reply.docx)], fileName + (pdf ? '.pdf' : '.docx'), {type: pdf ? 'application/pdf' : WORD});
  if (share) { await share(file); } else { download(file); }
}

function download(file) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(file);
  link.download = file.name;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}

// Opens Share now, because a browser permits a new tab only during the click. The file follows when
// Share is ready. Share keeps its own review step.
function shareTab() {
  const tab = window.open('/app/share');
  let heard;
  const shareReady = new Promise((resolve) => {
    heard = (event) => {
      if (event.origin === location.origin && event.source === tab && event.data === 'linchpin:share-ready') { resolve(); }
    };
    window.addEventListener('message', heard);
  });
  const stop = () => window.removeEventListener('message', heard);
  return {
    open: !!tab,
    close: () => { stop(); if (tab) { tab.close(); } },
    async give(file) {
      const late = new Promise((_, reject) => { setTimeout(() => reject(new Fault('share', 'Share did not start. Download the file and add it in Share.')), 60000); });
      try { await Promise.race([shareReady, late]); } finally { stop(); }
      tab.postMessage({type: 'linchpin:share-file', file}, location.origin);
    }
  };
}

function exportClick(format) {
  if (!format.startsWith('share_')) {
    run(format === 'pdf' ? 'Making the PDF…' : 'Preparing the file…', () => exportFile(format));
    return;
  }
  const tab = shareTab();
  if (!tab.open) { message('The browser blocked the Share tab. Permit new tabs for Linchpin, then try again.'); return; }
  run('Opening Share…', async () => {
    try { await exportFile(format, tab.give); } catch (fault) { tab.close(); throw fault; }
  });
}

// ── controls ─────────────────────────────────────────────────────────────────

function on(name, job) { if (byId(name)) { byId(name).addEventListener('click', job); } }
on('draft-save', () => run('Saving…', () => save('manual')));
on('draft-apply', () => run('Applying…', () => change('apply')));
on('draft-unlock', unlock);
on('draft-checked', () => {
  byId('draft-check-list').replaceChildren();
  byId('draft-check').hidden = true;
  showText('.product-preview');
});
on('draft-newer', () => {
  dirty = unapplied = caseEdited = conflict = false;
  pending = null;
  show();
  byId('draft-reopen').submit();
});
on('draft-copy', () => run('Saving…', async () => {
  if (dirty) { pending = await editorFile('file.save', '.docx'); }
  if (pending === null) { throw new Fault('empty', 'There is no changed text to save. Open the newer version.'); }
  const reply = await call('copy', {id, revision, docx: await encode(pending), sources});
  dirty = unapplied = caseEdited = conflict = false;
  pending = null;
  working = '';
  show();
  byId('draft-reopen').elements.id.value = reply.id;
  byId('draft-reopen').submit();
}));

['pointerenter', 'focusin'].forEach((name) => { byId('draft-outline').addEventListener(name, outline); });
byId('draft-headings').addEventListener('click', (event) => {
  const button = event.target.closest('button');
  const number = Array.from(byId('draft-headings').querySelectorAll('button')).indexOf(button);
  if (number >= 0) { goTo(number).catch(() => message('The editor could not go to that heading.')); }
});

let inserting = false;
async function insertOnce(button) {
  if (inserting) { return; }
  inserting = true;
  try { await insertCitation(button); }
  catch (_) { researchState('The editor could not insert the citation. Check access and try again.'); }
  finally { inserting = false; }
}
byId('tool-research')?.addEventListener('click', (event) => {
  const button = event.target.closest('[data-research-insert]');
  if (button) { insertOnce(button); }
});
if (byId('draft-research')) {
  // The plugins are read when the view opens for the first time.
  new IntersectionObserver((seen) => { if (seen.some((view) => view.isIntersecting)) { readPlugins(); } }).observe(byId('draft-research-state').parentElement);
  byId('draft-research').addEventListener('click', (event) => {
    const button = event.target.closest('[data-research-run], [data-research-insert]');
    if (!button) { return; }
    if (button.dataset.researchRun) { research(button); } else { insertOnce(button); }
  });
}

root.addEventListener('click', (event) => {
  const button = event.target.closest('[data-draft-export], [data-draft-restore], [data-draft-case], [data-draft-discard], [data-draft-go], [form="draft-other"], [form="draft-new"]');
  if (!button) { return; }
  if (button.hasAttribute('form') && !button.dataset.draftExport) {
    // Another document. The text of this one is saved first.
    if (!unsaved() || conflict || readOnly) { return; }
    event.preventDefault();
    run('Saving…', () => save('manual')).then(() => { if (!unsaved()) { byId(button.getAttribute('form')).requestSubmit(button); } });
    return;
  }
  // Without the editor script, this button sends the plain download form.
  event.preventDefault();
  if (button.dataset.draftCase) { caseClick(button); }
  else if (button.dataset.draftGo) { goToField(button.dataset.draftGo.startsWith('f-p.') ? 'draft-workspace' : 'draft-tools', button.dataset.draftGo); }
  else if (button.hasAttribute('data-draft-discard')) { run('Updating…', discard); }
  else if (button.dataset.draftRestore) { run('Restoring…', () => restore(Number(button.dataset.draftRestore))); }
  else {
    button.closest('details').open = false;
    exportClick(button.dataset.draftExport);
  }
});

if (!readOnly) {
  // The search and the lawyer from Settings are not values of the case.
  const changed = (target) => {
    if (target.closest('#draft-case')) { if (target.matches('[name^="p."], [name="do"]')) { caseEdited = true; } } else { unapplied = true; }
    show();
  };
  fields.addEventListener('input', (event) => {
    if (inEditor(event) || inResearch(event)) { return; }
    if (event.target.id === 'draft-case-find') { findCase(event.target.value); return; }
    changed(event.target);
  });
  const update = (step, focus, target) => {
    changed(target);
    run('Updating…', async () => {
      const body = fieldValues(step);
      body.set('focus', focus);
      const reply = await call('panels', body);
      setPanels(reply);
      if (reply.message) { message(reply.message); }
    });
  };
  fields.addEventListener('change', (event) => {
    if (event.target.matches('[data-refresh]')) { update('refresh', event.target.name, event.target); }
  });
  fields.addEventListener('submit', (event) => {
    event.preventDefault();
    const button = event.submitter;
    // Enter in a field uses the first button of the form. It must not move the focus.
    if (button && button.name === 'do' && !button.classList.contains('visually-hidden')) { update(button.value, '', button); }
  });
  setInterval(() => {
    if (unsaved() && !conflict && !locked && !working) { run('Saving…', () => save('autosave')); }
  }, AUTOSAVE_MS);
  window.addEventListener('online', () => {
    if (unsaved() && !working && !conflict && !locked) { run('Saving…', () => save('autosave')); }
  });
} else {
  fields.addEventListener('submit', (event) => event.preventDefault());
}

// Ctrl+S outside the editor. Inside it, the editor sends the file itself.
document.addEventListener('keydown', (event) => {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 's') { return; }
  if (inEditor(event)) { return; }
  event.preventDefault();
  if (!readOnly && !locked && !conflict && opened) { run('Saving…', () => save('manual')); }
});

// The editor uses Tab and Escape itself, so only F6 takes the keyboard out of the document.
document.addEventListener('keydown', (event) => {
  if (event.key !== 'F6' || event.ctrlKey || event.altKey || event.metaKey || locked) { return; }
  event.preventDefault();
  event.stopPropagation();
  if (!inEditor(event)) { if (ready) { canvas.focus(); } return; }
  const next = event.shiftKey ? '.product-taskbar .draft-actions :is(button, summary)' : '.tool-strip button, .product-taskbar-panels button';
  const place = Array.from(document.querySelectorAll(next)).find((node) => node.getClientRects().length && !node.disabled);
  if (place) { place.focus(); }
}, true);

// Somebody can sign out or sign in as another person while this tab is in the background.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible' && !locked) { call('person', {}).catch(() => {}); }
});

// ── start ────────────────────────────────────────────────────────────────────

show();
startEditor().catch(editorFailed).then(() => run('Opening…', openDocument));
