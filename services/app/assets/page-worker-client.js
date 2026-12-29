// The page's side of page-worker.js. Each app has its own copy at its own address, and so its own worker.
let nextId = 0;
const pending = new Map();
let worker;

function fail(error = new Error('Backend')) {
  for (const { reject } of pending.values()) reject(error);
  pending.clear();
  if (worker) worker.terminate();
  worker = undefined;
}

function start() {
  if (worker) return worker;
  worker = new Worker(new URL('page-worker.js', import.meta.url), { type: 'module' });
  worker.onmessage = ({ data }) => {
    const request = pending.get(data.id);
    if (!request) return;
    pending.delete(data.id);
    request.resolve(data.result);
  };
  worker.onerror = () => fail();
  worker.onmessageerror = () => fail();
  return worker;
}

function request(message, transfer = []) {
  return new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, { resolve, reject });
    try {
      start().postMessage({ id, ...message }, transfer);
    } catch (error) {
      pending.delete(id);
      reject(error);
      fail(error);
    }
  });
}

export function open(bytes, max) {
  return request({ type: 'open', bytes: bytes.buffer, max }, [bytes.buffer]);
}

export function render(index, width) {
  return request({ type: 'render', index, width });
}

export function reset() {
  fail();
}
