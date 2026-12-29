// Runs the page drawing of the Sign or Convert module away from the page's own thread.
// The app serves this one file at /app/sign/page-worker.js and /app/convert/page-worker.js.
const app = new URL(import.meta.url).pathname.split('/')[2];

// This handler comes before the first await, or the browser drops messages that arrive during the start.
self.onmessage = async ({ data }) => {
  try {
    const { worker_open, worker_render } = await ready;
    let result;
    if (data.type === 'open') result = worker_open(new Uint8Array(data.bytes), data.max);
    else if (data.type === 'render') result = worker_render(data.index, data.width);
    else return;
    const transfer = result.ok && result.pixels ? [result.pixels.buffer] : [];
    self.postMessage({ id: data.id, result }, transfer);
  } catch (_) {
    self.postMessage({ id: data.id, result: { ok: false, error: 'Backend' } });
  }
};

async function start() {
  const module = await import(`/app/${app}/${app}.js`);
  await module.default({ module_or_path: `/app/${app}/${app}_bg.wasm` });
  return module;
}
const ready = start();
