// WebAuthn JSON conversion and credential prompts require browser APIs.
const form = document.querySelector('#passkey-form');
const status = document.querySelector('#passkey-status');
const button = form.querySelector('button');
const code = form.elements.namedItem('code');
const pk = window.PublicKeyCredential;
const purpose = form.dataset.purpose;
const enrolling = purpose === 'setup' || purpose === 'invite' || purpose === 'recover';
const issuing = purpose === 'invite-issue';
const parseOptions = enrolling ? pk?.parseCreationOptionsFromJSON : pk?.parseRequestOptionsFromJSON;
const issued = document.querySelector('#issued-invite');
const issuedCode = document.querySelector('#issued-code');
const cancel = document.querySelector('#cancel-invite');
const cancelButton = cancel?.querySelector('button');

function clearIssuedCode() {
  if (!issuedCode) return;
  issuedCode.value = '';
  issued.hidden = true;
}

if (cancel) {
  window.addEventListener('pagehide', clearIssuedCode);
  cancel.addEventListener('submit', async (event) => {
    event.preventDefault();
    const issueDisabled = button.disabled;
    button.disabled = true;
    cancelButton.disabled = true;
    try {
      const response = await fetch('/auth/invite/cancel', { method: 'POST' });
      if (!response.ok) throw new Error();
      clearIssuedCode();
      status.textContent = 'Any outstanding invitation you issued was cancelled.';
    } catch {
      status.textContent = 'Could not cancel the invitation. Check your session and try again.';
    } finally {
      button.disabled = issueDisabled;
      cancelButton.disabled = false;
      cancelButton.focus();
    }
  });
}

async function post(step, body) {
  return fetch(`/auth/${form.dataset.purpose}/${step}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
}

const credentialOperation = enrolling ? navigator.credentials?.create : navigator.credentials?.get;
if (window.isSecureContext && typeof parseOptions === 'function' &&
    typeof pk?.prototype?.toJSON === 'function' && typeof credentialOperation === 'function') {
  status.textContent = '';
  button.disabled = false;
  if (code) code.disabled = false;
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    button.disabled = true;
    if (cancelButton) cancelButton.disabled = true;
    let started = false;
    status.textContent = 'Starting passkey verification…';
    try {
      const begin = await post('begin', enrolling ? { code: code.value.trim() } : null);
      if (!begin.ok) throw new Error();
      started = true;
      if (code) code.value = '';
      const publicKey = parseOptions.call(pk, (await begin.json()).publicKey);
      const credential = enrolling
        ? await navigator.credentials.create({ publicKey })
        : await navigator.credentials.get({ publicKey });
      const finish = await post('finish', credential.toJSON());
      if (issuing && finish.status === 409) {
        status.textContent = 'An invitation is already outstanding or this console has reached its admin limit.';
        button.disabled = false;
        button.focus();
        return;
      }
      if (!finish.ok) throw new Error();
      if (issuing) {
        issuedCode.value = (await finish.json()).code;
        issued.hidden = false;
        status.textContent = 'Invitation created. Share the code directly with the intended administrator.';
        issuedCode.focus();
        button.disabled = false;
      } else {
        window.location.assign(enrolling ? '/?enrolled' : '/settings');
      }
    } catch {
      if (purpose === 'setup') {
        status.textContent = started ? 'Enrollment did not complete. Ask the operator for a new setup code.' : 'Could not start setup. Check the code or ask the operator for a new one.';
      } else if (purpose === 'recover') {
        status.textContent = started ? 'Recovery did not complete. Ask the deployment operator to start recovery again.' : 'Could not start recovery. Check the code and ask the deployment operator if the window is still open.';
      } else if (purpose === 'invite') {
        status.textContent = started ? 'Enrollment did not complete. Ask the issuing administrator for a new invitation.' : 'Could not start enrollment. Check the code or ask the issuing administrator for a new one.';
      } else if (issuing) {
        status.textContent = 'Could not create an invitation. Try again with the passkey for your current session.';
      } else {
        status.textContent = 'Passkey sign-in did not complete. Try again with an enrolled passkey.';
      }
      button.disabled = false;
      (code ?? button).focus();
    } finally {
      if (cancelButton) cancelButton.disabled = false;
    }
  });
  if (purpose === 'login' && new URLSearchParams(location.search).has('enrolled')) {
    status.textContent = 'Sign in with the passkey you just created.';
  }
}
