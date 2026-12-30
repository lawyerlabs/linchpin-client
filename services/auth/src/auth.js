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

  function show(message, tone) {
    const region = status();
    if (!region) return;
    region.textContent = message;
    // Only the application page has a colour for each result.
    region.dataset.tone = tone || 'bad';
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

  // Runs the browser half of a passkey check; null means a message is on screen.
  async function getCredential(options) {
    let credential;
    try {
      credential = await navigator.credentials.get(requestOptions(options));
    } catch {
      show('The passkey request was cancelled or failed. Try again.');
      return null;
    }
    if (!credential) show('No passkey was selected. Try again.');
    return credential;
  }

  // A new mail server: the settings go up once, and the passkey approves them.
  async function passkeyMail(form) {
    const body = await envelope(await post(form.action, form.dataset.csrf, new FormData(form)));
    const credential = body && (await getCredential(body.options));
    if (!credential) return;
    show('Testing the new server…', 'info');
    const finish = await post('/mail/finish', form.dataset.csrf, { credential: credentialJson(credential, false) });
    const message = await finish.text();
    if (finish.ok) {
      const place = form.closest('[data-auth-mail]');
      if (place) await mailInPlace(place, '/mail');
      else window.location.assign(form.dataset.redirect);
    } else {
      show(message || 'The test failed. Try again.');
    }
  }

  // Puts the mail form of Auth in a page of the application. The form still posts to Auth only.
  // When this does not work, the link to the Auth page stays.
  async function mailInPlace(place, path) {
    const response = await fetch(path, { credentials: 'same-origin', cache: 'no-store' });
    const page = new DOMParser().parseFromString(await response.text(), 'text/html');
    const part = page.getElementById('mail-change');
    if (!response.ok || !part) return;
    const region = document.createElement('p');
    region.id = 'status';
    region.className = 'message';
    region.setAttribute('role', 'status');
    const first = !place.dataset.loaded;
    place.dataset.loaded = 'true';
    // Clears what the person typed, so the application does not count the old form as unsaved work.
    for (const form of place.querySelectorAll('form')) form.reset();
    place.replaceChildren(...Array.from(part.childNodes, (node) => document.importNode(node, true)), region);
    const restart = place.querySelector('a[href="/mail?restart=1"]');
    if (restart) {
      restart.addEventListener('click', (event) => {
        event.preventDefault();
        mailInPlace(place, '/mail?restart=1').catch(() => window.location.assign(restart.href));
      });
      // A code that waits is not hidden behind a closed part.
      for (let closed = place.closest('details'); closed; closed = closed.parentElement.closest('details')) closed.open = true;
    }
    for (const form of place.querySelectorAll('form[data-csrf]')) {
      // After a new sign-in, the person comes back to this page.
      if (new URL(form.action).pathname === '/sign-out') form.dataset.redirect = `/login?next=${window.location.pathname}`;
      bind(form);
    }
    const field = place.querySelector('input');
    if (!first && field) field.focus();
  }

  async function passkeyLogin(form) {
    const started = await post(form.action, form.dataset.csrf);
    const csrf = started.headers.get('x-csrf-token');
    const body = await envelope(started);
    if (!body || !csrf) {
      if (body && !csrf) show('Passkey sign-in could not start. Try again.');
      return;
    }
    const credential = await getCredential(body.options);
    if (!credential) return;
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

  function bind(form) {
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
        if (form.dataset.passkey === 'mail') {
          await passkeyMail(form);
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
        show(text, response.ok ? 'good' : 'bad');
        const path = new URL(form.action).pathname;
        const stays = path === '/login/resend' || path === '/admin/recovery' || path === '/mail/confirm';
        // The code is spent; the result stays on screen.
        if (response.ok && path === '/mail/confirm') {
          form.hidden = true;
          const place = form.closest('[data-auth-mail]');
          if (place) {
            const told = response.headers.get('x-linchpin-notice') !== 'failed';
            const setup = window.location.pathname === '/app/admin/email' &&
              new URLSearchParams(window.location.search).get('from') === 'onboarding';
            window.location.assign(`${setup ? '/app/admin/onboarding' : window.location.pathname}?done=${told ? 'email' : 'email-no-notice'}`);
            return;
          }
        }
        const redirect = form.dataset.redirect || (stays ? null : path.startsWith('/admin/') ? '/admin' : '/');
        if (response.ok && redirect) window.location.assign(redirect);
      } catch {
        show('Request failed. Try again.');
      } finally {
        if (button) button.disabled = false;
      }
    });
  }

  for (const form of document.querySelectorAll('form[data-csrf]')) bind(form);
  const place = document.querySelector('[data-auth-mail]');
  if (place) mailInPlace(place, '/mail').catch(() => {});
})();
