// Test page: the editor and the field panel in one document, without an iframe.
const canvas = document.getElementById('wordcraft_canvas');
const loading = document.getElementById('wordcraft_loading');
const form = document.getElementById('fields');
const button = document.getElementById('apply');
const message = document.getElementById('message');
const state = document.getElementById('state');
const LISTS = ['applicants', 'respondents'];

let saved; // The field values that built the open document.
let bytes; // The last file that the editor or the service gave us.
let dirty = false;
let waiting; // Resolves when the editor gives us a save.

const toBase64 = (b) => {
  let s = '';
  for (let i = 0; i < b.length; i += 32768) s += String.fromCharCode(...b.subarray(i, i + 32768));
  return btoa(s);
};
const fromBase64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
const show = (values) => { for (const [k, v] of Object.entries(values)) if (form.elements[k]) form.elements[k].value = LISTS.includes(k) ? v.join('\n') : v; };
const read = () => {
  const values = { ...saved };
  for (const [k, v] of new FormData(form)) values[k] = LISTS.includes(k) ? v.split('\n').map((x) => x.trim()).filter(Boolean) : v.trim();
  return values;
};

async function post(path, body) {
  const reply = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const answer = await reply.json();
  if (!reply.ok) throw new Error(answer.error);
  return fromBase64(answer.docx);
}

function open(docx) {
  bytes = docx;
  dirty = false;
  canvas.dispatchEvent(new CustomEvent('wordcraft:open', { detail: { name: 'affidavit.docx', bytes: docx.slice().buffer } }));
}

async function current() {
  if (!dirty) return bytes;
  const file = new Promise((resolve, reject) => {
    waiting = resolve;
    setTimeout(() => reject(new Error('The editor did not save. Your work is still in the page.')), 15000);
  });
  await window.wordcraft.execute('file.save', {});
  return file;
}

canvas.addEventListener('wordcraft:save', (e) => {
  bytes = new Uint8Array(e.detail.bytes);
  dirty = false;
  if (waiting) { waiting(bytes); waiting = null; }
});
canvas.addEventListener('wordcraft:dirty', (e) => {
  dirty = typeof e.detail === 'boolean' ? e.detail : !!(e.detail && e.detail.dirty);
  state.textContent = dirty ? 'Edited' : 'No unsaved edits';
});
canvas.addEventListener('wordcraft:failed', () => { loading.textContent = 'The editor could not start.'; });
canvas.addEventListener('wordcraft:ready', async () => {
  try {
    saved = await (await fetch('/fields.json')).json();
    show(saved);
    open(await post('/build', { fields: saved }));
    loading.hidden = true;
    button.disabled = false;
    state.textContent = 'Ready';
  } catch (e) { loading.textContent = 'Could not open the document: ' + e.message; }
});

form.addEventListener('submit', async (event) => {
  event.preventDefault();
  message.textContent = '';
  button.disabled = true;
  state.textContent = 'Applying';
  try {
    const fields = read();
    open(await post('/apply', { docx: toBase64(await current()), saved, fields }));
    saved = fields;
    state.textContent = 'Applied';
  } catch (e) {
    message.textContent = 'Not applied. ' + e.message + '. Your document did not change.';
    state.textContent = 'Not applied';
  } finally { button.disabled = false; }
});

const assets = await (await fetch('/assets.json')).json();
const { default: init } = await import('/' + assets.js);
await init({ module_or_path: '/' + assets.wasm });
