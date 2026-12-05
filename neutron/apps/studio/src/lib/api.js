async function call(method, path, body) {
  const res = await fetch(`api${path}`, {
    method,
    headers: body ? { 'content-type': 'application/json' } : {},
    body: body ? JSON.stringify(body) : undefined
  });
  const data = await res.json();
  if (!res.ok) throw new Error(data.error ?? res.statusText);
  return data;
}

export const api = {
  project: () => call('GET', '/project'),
  save: (name, text) => call('PUT', '/file', { name, text }),
  prove: () => call('POST', '/prove'),
  matrix: () => call('POST', '/matrix'),
  sql: (dialect, as) => call('GET', `/sql?dialect=${dialect}&as=${encodeURIComponent(as ?? '')}`),
  tests: () => call('POST', '/tests'),
  explain: (body) => call('POST', '/explain', body),
  query: (sql) => call('POST', '/query', { sql }),
  migrate: (dialect, name) => call('POST', '/migrate', { dialect, name })
};

/** Calls `fn` whenever a project file changes on disk. */
export function onChange(fn) {
  const es = new EventSource('api/events');
  let timer;
  es.addEventListener('change', () => {
    clearTimeout(timer);
    timer = setTimeout(fn, 150);
  });
  return () => es.close();
}

/** Text for a field type of the Schema IR. */
export function typeText(f) {
  const t = f.ty;
  let s;
  switch (t.kind) {
    case 'scalar': s = t.scalar; break;
    case 'enum': s = t.values.join(' | '); break;
    case 'ref': s = t.target; break;
    case 'principal_ref': s = 'principal'; break;
    case 'many': s = `${t.target}[]`; break;
    case 'roles': s = 'roles'; break;
    default: s = t.kind;
  }
  return s + (f.optional ? '?' : '');
}

export function ent(e) {
  return `${e.model}#${e.id}`;
}

export function val(v) {
  if (v === null || v === undefined) return 'null';
  if (Array.isArray(v)) return `[${v.map((x) => (typeof x === 'object' ? ent(x) : JSON.stringify(x))).join(', ')}]`;
  if (typeof v === 'object') return ent(v);
  if (typeof v === 'string') return `'${v}'`;
  return String(v);
}
