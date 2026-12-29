// Starts the Sign, Share or Convert workspace. The page says "Loading" until the module hides that text.
// The app serves this one file at the boot.js address of each app.
const app = new URL(import.meta.url).pathname.split('/')[2];

function failed() {
  const note = document.getElementById(app + '-needs-js');
  if (!note) return;
  const name = {sign: 'Sign', share: 'Share', convert: 'Convert'}[app];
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

// Plugins shows only if this person has a plugin that works in this app. The question names no document,
// and the workspace does not wait for it. After a fault, Plugins stays hidden.
async function offerPlugins() {
  const tab = document.querySelector(`[role=tab][data-plugin-app="${app}"]`);
  if (!tab) return;
  const reply = await fetch('/app/plugins/api/apps', { credentials: 'same-origin', cache: 'no-store', redirect: 'error' });
  if (reply.ok) tab.hidden = !(await reply.json()).includes(app);
}

try {
  const [module, worker] = await Promise.all([
    import(`/app/${app}/${app}.js`),
    app === 'share' ? undefined : import(`/app/${app}/worker-client.js`),
  ]);
  // Sign and Convert can be in one tab, so each has its own worker.
  if (worker) globalThis[app + 'Worker'] = worker;
  await module.default({ module_or_path: `/app/${app}/${app}_bg.wasm` });
} catch (error) {
  failed();
  // A workspace switch in the shell shows its own message.
  throw error;
}
offerPlugins().catch(() => {});
