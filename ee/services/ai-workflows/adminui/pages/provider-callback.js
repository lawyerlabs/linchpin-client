(() => {
  const params = new URLSearchParams(location.search);
  history.replaceState(null, '', location.pathname);
  const status = document.getElementById('connection-status');
  const finish = document.getElementById('complete-connection');
  let code = params.get('code');
  if (params.getAll('code').length !== 1 || !code || code.length > 1024) {
    status.textContent = 'No valid authorization code was returned. Start again from provider settings.';
    return;
  }
  params.delete('code');
  status.textContent = 'Save the connection using the same administrator session that started it.';
  finish.hidden = false;
  finish.addEventListener('click', async () => {
    finish.disabled = true;
    status.textContent = 'Saving provider connection…';
    const body = new URLSearchParams({ code });
    code = null;
    try {
      const response = await fetch('/settings/providers/openrouter/complete', {
        method: 'POST', credentials: 'same-origin', mode: 'cors', redirect: 'error',
        // For a POST in CORS mode the browser sends Origin even with no referrer.
        referrerPolicy: 'no-referrer', body,
      });
      if (response.status === 204) {
        location.replace('/settings/providers');
        return;
      }
      status.textContent = await response.text();
    } catch {
      status.textContent = 'Connection outcome unknown. Inspect your keys at OpenRouter and revoke any unused key from this attempt before trying again.';
    } finally {
      body.delete('code');
    }
  }, { once: true });
})();
