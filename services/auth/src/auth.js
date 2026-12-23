// Original pilot glue: same-origin forms with custom-header CSRF protection and
// the browser half of WebAuthn. Values stay transient; nothing is stored here.
(() => {
  const status = () => document.getElementById('status');

  function base64url(buffer) {
    const bytes = new Uint8Array(buffer);
    let binary = '';
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  }

  function fromBase64url(value) {
    const base64 = value.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (value.length % 4)) % 4);
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
    return bytes.buffer;
  }

  // The server returns library options as JSON objects with base64url strings.
  // The browser API takes ArrayBuffers, so convert only the binary fields.
  function creationOptions(options) {
    const publicKey = options.publicKey || options;
    publicKey.challenge = fromBase64url(publicKey.challenge);
    publicKey.user.id = fromBase64url(publicKey.user.id);
    for (const credential of publicKey.excludeCredentials || []) credential.id = fromBase64url(credential.id);
    return { publicKey };
  }

  function requestOptions(options) {
    const publicKey = options.publicKey || options;
    publicKey.challenge = fromBase64url(publicKey.challenge);
    for (const credential of publicKey.allowCredentials || []) credential.id = fromBase64url(credential.id);
    return { publicKey };
  }

  // Serialize the standard PublicKeyCredential fields the library expects,
  // with ArrayBuffers converted back to unpadded base64url.
  function credentialJson(credential, registration) {
    const response = registration
      ? {
          attestationObject: base64url(credential.response.attestationObject),
          clientDataJSON: base64url(credential.response.clientDataJSON),
        }
      : {
          authenticatorData: base64url(credential.response.authenticatorData),
          clientDataJSON: base64url(credential.response.clientDataJSON),
          signature: base64url(credential.response.signature),
          userHandle: credential.response.userHandle ? base64url(credential.response.userHandle) : null,
        };
    return JSON.stringify({
      id: credential.id,
      rawId: base64url(credential.rawId),
      type: credential.type,
      response,
      clientExtensionResults: credential.getClientExtensionResults ? credential.getClientExtensionResults() : {},
    });
  }

  async function post(path, csrf, fields) {
    return fetch(path, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded', 'X-CSRF-Token': csrf },
      body: new URLSearchParams(fields || {}),
    });
  }

  function show(message) {
    const region = status();
    if (region) region.textContent = message;
  }

  async function envelope(response) {
    const text = await response.text();
    if (!response.ok) {
      show(text || 'Request failed. Try again.');
      return null;
    }
    try {
      return JSON.parse(text);
    } catch {
      show('The server returned an unusable response. Try again.');
      return null;
    }
  }

  async function passkeyLogin(form) {
    const started = await post(form.action, form.dataset.csrf);
    const csrf = started.headers.get('x-csrf-token');
    const body = await envelope(started);
    if (!body || !csrf) {
      if (body && !csrf) show('Passkey sign-in could not start. Try again.');
      return;
    }
    let credential;
    try {
      credential = await navigator.credentials.get(requestOptions(body.options));
    } catch {
      show('The passkey request was cancelled or failed. Try again.');
      return;
    }
    if (!credential) {
      show('No passkey was selected. Try again.');
      return;
    }
    const finish = await post('/passkeys/login/finish', csrf, { credential: credentialJson(credential, false) });
    const message = await finish.text();
    if (finish.ok) {
      window.location.assign(form.dataset.redirect || '/');
    } else {
      show(message || 'Passkey sign-in failed. Try again.');
    }
  }

  // Runs the browser half of registration; null means a message is on screen.
  async function createCredential(options) {
    let credential;
    try {
      credential = await navigator.credentials.create(creationOptions(options));
    } catch {
      show('The passkey request was cancelled or failed. Try again.');
      return null;
    }
    if (!credential) show('No passkey was created. Try again.');
    return credential;
  }

  async function passkeyRegister(form) {
    const started = await post(form.action, form.dataset.csrf);
    const body = await envelope(started);
    const credential = body && (await createCredential(body.options));
    if (!credential) return;
    const finish = await post('/passkeys/register/finish', form.dataset.csrf, {
      ceremony: body.ceremony,
      credential: credentialJson(credential, true),
    });
    const message = await finish.text();
    if (finish.ok) {
      window.location.assign('/passkeys');
    } else {
      show(message || 'Passkey registration failed. Try again.');
    }
  }

  // The first administrator's link carries its token in the fragment, which is
  // never sent to the server. Take it out of the address bar and history at once.
  let bootstrapToken = '';
  function takeBootstrapToken() {
    const token = window.location.hash.slice(1);
    if (!token) return;
    bootstrapToken = token;
    window.history.replaceState(null, '', window.location.pathname);
    show('');
  }

  async function passkeyBootstrap(form) {
    if (!bootstrapToken) {
      show('Open the complete link that the server printed.');
      return;
    }
    const started = await post(form.action, form.dataset.csrf, { token: bootstrapToken });
    const csrf = started.headers.get('x-csrf-token');
    const body = await envelope(started);
    const credential = body && (await createCredential(body.options));
    if (!credential) return;
    const finish = await post('/bootstrap/finish', csrf, { credential: credentialJson(credential, true) });
    const message = await finish.text();
    if (finish.ok) {
      window.location.assign(form.dataset.redirect);
    } else {
      show(message || 'Passkey registration failed. Try again.');
    }
  }

  if (document.querySelector('form[data-passkey="bootstrap"]')) {
    takeBootstrapToken();
    if (!bootstrapToken) show('Open the complete link that the server printed.');
    // A second link pasted into the same tab changes only the fragment.
    window.addEventListener('hashchange', takeBootstrapToken);
  }

  for (const form of document.querySelectorAll('form[data-csrf]')) {
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      const button = event.submitter;
      if (button) button.disabled = true;
      try {
        if (form.dataset.passkey === 'login') {
          await passkeyLogin(form);
          return;
        }
        if (form.dataset.passkey === 'bootstrap') {
          await passkeyBootstrap(form);
          return;
        }
        if (form.dataset.passkey === 'register') {
          await passkeyRegister(form);
          return;
        }
        const response = await fetch(form.action, {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/x-www-form-urlencoded', 'X-CSRF-Token': form.dataset.csrf },
          body: new URLSearchParams(new FormData(form)),
        });
        const text = await response.text();
        if (form.dataset.native) {
          // The body is the exact loopback callback URL. Navigate to it; the
          // script never fetches the loopback address itself.
          if (response.ok && /^http:\/\/(127\.0\.0\.1|\[::1\]):[1-9][0-9]{0,4}\/callback\?code=[0-9a-f]{64}&state=[0-9a-f]{64}$/.test(text)) {
            show('Returning to the desktop app.');
            window.location.assign(text);
          } else {
            show('Desktop sign-in could not be approved. Start again from the app.');
          }
          return;
        }
        show(text);
        const path = new URL(form.action).pathname;
        const stays = path === '/login/resend' || path === '/admin/recovery';
        const redirect = form.dataset.redirect || (stays ? null : path.startsWith('/admin/') ? '/admin' : '/');
        if (response.ok && redirect) window.location.assign(redirect);
      } catch {
        show('Request failed. Try again.');
      } finally {
        if (button) button.disabled = false;
      }
    });
  }
})();
