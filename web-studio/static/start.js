'use strict';
// Signs back in with the kept session, once every screen is ready.

(async function start() {
  const saved = stored(SESSION);
  if (saved.user) $('user').value = saved.user;
  if (!saved.auth?.startsWith('Session ')) return signedOut();
  Object.assign(state, { auth: saved.auth, user: saved.user || '' });
  try {
    await enter();
  } catch (e) {
    signedOut(e.status === 401 ? 'Your session has ended. Sign in again.' : e.message);
    if (e.offline) setTimeout(() => { if (!state.me && !$('pass').value) start(); }, 5000);
  }
})();
