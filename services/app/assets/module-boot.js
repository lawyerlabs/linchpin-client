// Starts the Sign or Share workspace. The page says "Loading" until the module hides that text.
// The app serves this one file at /app/sign/boot.js and /app/share/boot.js.
const app = new URL(import.meta.url).pathname.split('/')[2];

function failed() {
  const note = document.getElementById(app + '-needs-js');
  if (!note) return;
  const name = app === 'sign' ? 'Sign' : 'Share';
  if (typeof WebAssembly === 'undefined') {
    note.textContent = name + ' needs WebAssembly. Turn it on in your browser, or use a different browser.';
    return;
  }
  const reload = document.createElement('button');
  reload.type = 'button';
  reload.textContent = 'Reload';
  reload.addEventListener('click', () => location.reload());
  note.replaceChildren(name + ' could not start. Check your connection, then reload the page. ', reload);
}

try {
  const [module, signWorker] = await Promise.all([
    import(`/app/${app}/${app}.js`),
    app === 'sign' ? import('/app/sign/worker-client.js') : undefined,
  ]);
  if (signWorker) globalThis.signWorker = signWorker;
  await module.default({ module_or_path: `/app/${app}/${app}_bg.wasm` });
} catch (error) {
  failed();
  // A workspace switch in the shell shows its own message.
  throw error;
}
