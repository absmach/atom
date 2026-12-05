// The agent pane of the desktop app: one coding agent in a terminal, run by
// the app (see apps/desktop). Outside the app (a plain browser tab) none of
// this is available.

export const desktop = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const agent = $state({ id: null, kind: null, error: '' });

async function invoke(cmd, args) {
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke(cmd, args);
}

export async function listen(event, fn) {
  const { listen } = await import('@tauri-apps/api/event');
  return listen(event, (e) => fn(e.payload));
}

export async function start(kind, cols, rows) {
  agent.error = '';
  try {
    agent.id = await invoke('agent_start', { kind, cols, rows });
    agent.kind = kind;
  } catch (e) {
    agent.error = String(e);
  }
}

export const write = (data) => agent.id && invoke('agent_write', { id: agent.id, data });
export const resize = (cols, rows) => agent.id && invoke('agent_resize', { id: agent.id, cols, rows });

/** The window's settings, kept by the app (`{}` outside it). */
export const loadPrefs = () => (desktop ? invoke('prefs_load') : Promise.resolve({}));
export const savePrefs = (prefs) => desktop && invoke('prefs_save', { prefs });

/** Pick another project folder; the app then moves the window to it. */
export const openProject = () => invoke('open_project');

export async function stop() {
  await invoke('agent_stop');
  agent.id = null;
}

/** Type a request into the agent, pasted as one block, and submit it. */
export async function ask(text) {
  await write(`\x1b[200~${text}\x1b[201~`);
  await new Promise((r) => setTimeout(r, 120));
  await write('\r');
}

/** What to ask the agent about a check that did not prove. */
export function fixRequest(f) {
  return (
    `Neutron ${f.status === 'unknown' ? 'could not decide' : 'refuted'} "${f.title}" (${f.id}): ${f.message}. ` +
    'Call the neutron `prove` tool to see the full counterexample, then fix the Cedar policies in schema/ ' +
    'and prove again until it holds. Keep the properties in access.props.cedar as they are; ' +
    'if the property itself is wrong, explain why instead of changing it.'
  );
}
