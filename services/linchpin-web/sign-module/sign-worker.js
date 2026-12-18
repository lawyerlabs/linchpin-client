import init, { worker_open, worker_render } from '/app/sign/sign.js';

self.onmessage = async ({ data }) => {
  try {
    await ready;
    let result;
    if (data.type === 'open') result = worker_open(new Uint8Array(data.bytes));
    else if (data.type === 'render') result = worker_render(data.index, data.width);
    else return;
    const transfer = result.ok && result.rgba ? [result.rgba.buffer] : [];
    self.postMessage({ id: data.id, result }, transfer);
  } catch (_) {
    self.postMessage({ id: data.id, result: { ok: false, error: 'Backend' } });
  }
};

const ready = init({ module_or_path: '/app/sign/sign_bg.wasm' });
