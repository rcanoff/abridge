// A local simulation. Only the sample state below changes; reloading discards edits.
'use strict';
const $ = q => document.querySelector(q);
const images = { bridge: 'assets/app-icon.png' };
for (const app of ['reminders', 'calendar', 'mail', 'contacts', 'messages', 'notes', 'maps', 'location', 'vision'])
  images[app] = `assets/${app}.webp`;
for (const client of ['Grok', 'OMP', 'ClaudeCode', 'Codex', 'Hermes', 'Pi', 'OpenClaw', 'Antigravity'])
  images[client] = `assets/agents/${client}.webp`;

const paths = {
  shield: 'M12 2 3.5 5.4v6c0 5.1 3.8 8.8 8.5 10.6 4.7-1.8 8.5-5.5 8.5-10.6v-6Z M8.7 12l2.2 2.2 4.6-4.9',
  envelope: 'M4 4.5h16q2 0 2 2v11q0 2-2 2H4q-2 0-2-2v-11q0-2 2-2Z M3 6l9 7 9-7',
  bin: 'M3 6h18M9 6V3h6v3M5.5 6l1 14a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1l1-14M10 10v7m4-7v7',
  activity: 'M1.5 12h5L10 3l4 18 3.5-9h5',
  add: 'M12 4v16M4 12h16',
  chevron: 'm9 5 7 7-7 7',
  edit: 'm4 15 12-12a2.1 2.1 0 0 1 3 0l2 2a2.1 2.1 0 0 1 0 3L9 20l-6 1z M14 5l5 5',
  play: 'M6 4.8a1 1 0 0 1 1.5-.9l12 7.3a1 1 0 0 1 0 1.6l-12 7.3a1 1 0 0 1-1.5-.9Z',
  pause: 'M8 5v14M16 5v14',
  more: 'M5 11.4a.7.7 0 1 1 0 1.4.7.7 0 0 1 0-1.4 M12 11.4a.7.7 0 1 1 0 1.4.7.7 0 0 1 0-1.4 M19 11.4a.7.7 0 1 1 0 1.4.7.7 0 0 1 0-1.4',
  lock: 'M6.5 10h11q1.5 0 1.5 1.5v8q0 1.5-1.5 1.5h-11Q5 21 5 19.5v-8Q5 10 6.5 10Z M8 10V7a4 4 0 1 1 8 0v3 M12 14v3',
  full: 'M3 5.5 5 8l4-5M3 13l2 2 4-5M3 20l2 2 4-5M12 6h9M12 13h9M12 20h9',
  check: 'm5 12 4.5 4.5L19 6.5',
  key: 'M21 8a5.8 5.8 0 0 1-7.5 5.5L11 16v3H8v3H2v-5L10.5 9A5.8 5.8 0 1 1 21 8Z M16.5 6.5h.2',
  change: 'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0 M5 5l14 14',
  eye: 'M2 12q10-15 20 0-10 15-20 0ZM9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0',
  hide: 'M3 3l18 18M9.8 5a12 12 0 0 1 12 7l-3 4M5.2 7.6 2 12q6 10 15 5.5',
  alert: 'M10.2 4.5a2 2 0 0 1 3.6 0l8 14a2 2 0 0 1-1.8 3H4a2 2 0 0 1-1.8-3zM12 9v5m0 3v.2',
  sidebar: 'M2 6q0-2 2-2h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2zM9 4v16M5 8h1m-1 4h1',
  info: 'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0M12 11v5m0-9v.3',
};
function icon(k, s = 17) {
  return `<svg aria-hidden="true" viewBox="0 0 24 24" style="--size:${s}px" fill="none" stroke="currentColor" stroke-width="${k === 'pause' ? 3 : 1.85}" stroke-linecap="round" stroke-linejoin="round"><path d="${paths[k]}"/></svg>`;
}
const esc = t =>
  String(t).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const image = (k, s = 30) =>
  `<img alt="" class="${k === 'bridge' ? 'applogo' : 'provider'}" style="--s:${s}px" src="${images[k]}">`;
const tile = (k, s = 40) => `<span class="tile" style="--s:${s}px">${icon(k, s * 0.6)}</span>`;
const glyph = (k, s = 29) => (images[k] ? image(k, s) : tile(k, s));
const clients = {
  Custom: 'Custom',
  Grok: 'Grok',
  OMP: 'OMP',
  Dot: 'Dot',
  ClaudeCode: 'Claude Code',
  Codex: 'Codex',
  Hermes: 'Hermes',
  Pi: 'Pi',
  OpenClaw: 'OpenClaw',
  Antigravity: 'Antigravity',
};
function avatar(b, s = 30) {
  const c = b.client;
  return `<span style="--s:${s}px" class="botlogo ${c === 'Dot' ? 'dot' : ''}">${images[c] ? `<img alt="" src="${images[c]}" style="padding:${['OMP', 'Codex', 'Pi'].includes(c) ? 0 : 12}%">` : c === 'Dot' ? '' : esc(Array.from(b.name || 'B')[0].toUpperCase())}</span>`;
}
const btn = (action, text, cls = 'button', extra = '') =>
  `<button type="button" class="${cls}" data-do="${action}" ${extra}>${text}</button>`;
const ib = (act, symbol, label, cls = 'tinybtn', sz = 16) =>
  btn(act, icon(symbol, sz), cls, `aria-label="${esc(label)}" title="${esc(label)}"`);
const options = (items, selected) =>
  items
    .map(([id, text]) => `<option value="${esc(id)}" ${id === selected ? 'selected' : ''}>${esc(text)}</option>`)
    .join('');
const check = v => (v ? 'checked' : '');
const list = s => (s ? s.split('|') : []);
function app(name, read, write = '', grant = null, unit = '', items = '') {
  const ro = list(read),
    rw = list(write);
  return { name, ro, rw, all: ro.concat(rw), grant, unit, items: list(items) };
}
const apps = {
  reminders: app(
    'Reminders',
    'List lists|List reminders|Get a reminder|Search reminders',
    'Create reminders|Create lists|Edit reminders|Move reminders|Complete reminders|Reopen reminders|Set alarms|Set recurrence|Alarms on create & edit|Recurrence on create & edit|Delete reminders|Delete lists',
    'reminders',
    'list',
    'Shopping|Personal|Work'
  ),
  calendar: app(
    'Calendars',
    'List calendars|List events|Get an event|Search events',
    'Create events|Edit events|Move events|Delete events|Set alarms|Set recurrence|Alarms on create & edit|Recurrence on create & edit|Accept invitations|Decline invitations|Mark tentative|Create calendars|Edit calendars|Delete calendars',
    'calendar',
    'calendar',
    'Work|Personal|Family'
  ),
  mail: app(
    'Mail',
    'List accounts|List mailboxes|List threads|Get a thread|Get a message|Get attachments|Search messages',
    'Export messages|Create drafts|Delete drafts|Send drafts|Send messages|Edit messages|Move messages|Delete messages',
    null,
    'account'
  ),
  contacts: app(
    'Contacts',
    'List contacts|List groups|List accounts|Get a contact|Search contacts',
    'Create contacts|Create groups|Edit contacts|Link contacts|Unlink contacts|Edit groups|Delete contacts|Delete groups',
    'contacts'
  ),
  messages: app('Messages', 'List chats|List messages|Search messages|Get attachments', 'Send messages', 'disk'),
  notes: app(
    'Notes',
    'List folders|List notes|Get a note|Get attachments|Search notes',
    'Create notes|Edit notes|Move notes|Delete notes|Create folders|Delete folders',
    'disk'
  ),
  maps: app(
    'Maps',
    'Search places|Search nearby|Get a place|Find coordinates|Find an address|Calculate routes|Estimate travel time',
    'Open navigation'
  ),
  location: app('Location', 'Get current location', '', 'location'),
  vision: app('Vision', 'Recognize text|Read documents|Detect barcodes|Detect faces'),
};
const mac = {
  calendar: [
    'Calendars',
    'calendar',
    'To read or change events, ABridge needs Full Access to Calendars. You choose the calendars each agent can use.',
  ],
  reminders: [
    'Reminders',
    'reminders',
    'To read or create reminders, ABridge needs Full Access to Reminders. You choose the lists each agent can use.',
  ],
  contacts: ['Contacts', 'contacts', 'To look up or edit people and groups, ABridge needs access to Contacts.'],
  location: [
    'Location Services',
    'location',
    'To get your current location, ABridge needs Location Services. Searching a place by name doesn’t require it.',
  ],
  disk: [
    'App folders',
    'shield',
    'The demo groups folder access into one switch. On your Mac, choose the folders for Notes, Messages and attachments separately. You still decide which tools each agent can use.',
  ],
  messages: [
    'Messages Automation',
    'messages',
    'To send a message, ABridge also needs permission to control Messages. Reading messages doesn’t need Automation.',
  ],
  notes: [
    'Notes Automation',
    'notes',
    'To create, edit or delete notes, ABridge also needs permission to control Notes. Reading notes doesn’t need Automation.',
  ],
  experimental: [
    'Experimental features',
    'shield',
    'Choose folders to read Notes or Messages. Sending messages or editing notes also needs Automation.',
  ],
};
const ids = Object.keys(apps);
const standardApps = ids.filter(k => apps[k].grant !== 'disk');
const visibleApps = () => (state.os.experimental ? ids : standardApps);
const addedTool = t => t === 'Create lists' || t === 'Create calendars';
function requires(k, tools) {
  const a = apps[k];
  if (!a.grant || !tools.length) return [];
  if (a.grant !== 'disk') return [a.grant];
  return tools.some(t => a.rw.includes(t)) ? ['experimental', 'disk', k] : ['experimental', 'disk'];
}
function missing(k, tools) {
  const needs = requires(k, tools).filter(r => !state.os[r]);
  return needs.includes('experimental') ? ['experimental'] : needs;
}

const randomId = () =>
  Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, '0')).join('');
const genToken = () => `demo_${randomId()}`;
const when = mins => Date.now() - mins * 60000;
const permission = (tools, items = null) => ({ on: true, tools: [...tools], items });
function makeBot(name, client, permissions = {}) {
  return { id: randomId(), name, client, permissions, token: genToken(), last: null, issued: Date.now(), log: [] };
}
function record(b, text, detail = '', type = 'shield', time = Date.now()) {
  b.log.unshift({ text, detail, type, time });
  b.log.length = Math.min(100, b.log.length);
}
function demo() {
  const g = makeBot('Grok Bot', 'Grok', { reminders: permission(['Create reminders'], ['Shopping']) });
  const o = makeBot('OMP', 'OMP', {
    reminders: permission(apps.reminders.all),
    calendar: permission(apps.calendar.ro, ['Work', 'Personal']),
    contacts: permission(apps.contacts.ro),
    mail: { on: true, accounts: { Work: [...apps.mail.ro] } },
    maps: permission(apps.maps.all),
    vision: permission(apps.vision.ro),
  });
  const d = makeBot('Dot', 'Dot', {
    calendar: permission(apps.calendar.ro, ['Family']),
    contacts: permission(['Search contacts']),
  });
  for (const [b, min, text, detail] of [
    [g, 2, 'Created a reminder', 'Shopping'],
    [o, 8, 'Read a calendar', 'Work'],
    [d, 52, 'Searched contacts', 'Contacts'],
  ]) {
    b.last = when(min);
    b.issued = when(2880 + min);
    record(b, 'Token created', '', 'key', b.issued);
    record(b, text, detail, 'check', b.last);
  }
  return {
    bots: [g, o, d],
    accounts: sampleAccounts(),
    os: { calendar: true, reminders: true, contacts: true, experimental: false },
    paused: false,
  };
}
function ago(time) {
  if (!time) return 'Never used';
  const m = Math.max(0, Math.floor((Date.now() - time) / 60000));
  return !m
    ? 'Just now'
    : m < 60
      ? `${m} min ago`
      : m < 1440
        ? `${Math.floor(m / 60)} hr ago`
        : m < 2880
          ? 'Yesterday'
          : `${Math.floor(m / 1440)} days ago`;
}
let state = demo();
let current = state.bots[0],
  tab = 'Permissions',
  page = 'bot',
  reveal = false,
  toastTimer;
if (location.hash === '#experimental') {
  state.os.experimental = true;
  page = 'mac';
}
const tabs = ['Permissions', 'Access token', 'Activity'];
const shell = $('#window'),
  side = $('#side'),
  main = $('#detail'),
  sheet = $('#sheet'),
  promptBox = $('#permission');
const isNarrow = matchMedia('(max-width:720px)');
function toast(text) {
  const t = $('#toast');
  t.textContent = text;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 2500);
}
function nav(open) {
  shell.classList.toggle('show-side', open);
  main.inert = open;
  if (open) (side.querySelector('[aria-current]') || side.querySelector('[data-do=add]')).focus();
  else if (isNarrow.matches) main.querySelector('.navToggle')?.focus({ preventScroll: true });
}
isNarrow.addEventListener('change', () => nav(false));
function menuItems() {
  return (
    btn('rename', icon('edit', 15) + 'Rename…', '') +
    btn('duplicate', icon('copy', 15) + 'Duplicate…', '') +
    '<hr>' +
    btn('clear', icon('shield', 15) + 'Clear permissions…', '') +
    (current.token
      ? btn('revoke', icon('change', 15) + 'Revoke access…', 'danger')
      : btn('issue', icon('key', 15) + 'Issue new token…', '')) +
    '<hr>' +
    btn('deleteBot', icon('bin', 15) + 'Delete agent…', 'danger')
  );
}
function navigation() {
  const old = side.querySelector('.nav-scroll')?.scrollTop || 0;
  const active = bool => (bool ? 'aria-current="page"' : '');
  side.innerHTML = `<div class="traffic" aria-hidden="true"><i></i><i></i><i></i></div>
 <div class="brand">${image('bridge', 39)}<div><strong>ABridge</strong><small>Settings</small></div></div>
 <nav aria-label="Settings">${btn('mac', icon('shield', 20) + 'macOS Access', 'navitem', active(page === 'mac'))}${btn('mail', icon('envelope', 20) + 'Mail Accounts', 'navitem', active(page === 'mail'))}${btn('logs', icon('activity', 20) + 'All Activity', 'navitem', active(page === 'logs'))}</nav>
 <hr><div class="navlabel">Agents</div>
 <nav class="nav-scroll" aria-label="Agents">${state.bots
   .map(b => {
     const blocked = visibleApps().some(k => b.permissions[k]?.on && missing(k, b.permissions[k].tools).length);
     return btn(
       'choose',
       `${avatar(b, 27)}<span class="grow ell">${esc(b.name)}</span>${!b.token ? `<span class="muted" aria-label="Revoked" title="Revoked">${icon('change', 15)}</span>` : blocked ? `<span class="warn" aria-label="Needs macOS access" title="Needs macOS access">${icon('alert', 15)}</span>` : ''}`,
       'navitem bot',
       `${active(b === current && page === 'bot')} data-id="${b.id}"`
     );
   })
   .join('')}${btn('add', icon('add', 19) + 'Add Agent', 'navitem add')}</nav>
 <div class="server between"><div><div class="flex tight"><i class="point ${state.paused ? 'amber' : ''}"></i><strong>Server ${state.paused ? 'paused' : 'running'}</strong></div><small>127.0.0.1:3020</small></div>${ib('pause', state.paused ? 'play' : 'pause', state.paused ? 'Resume server' : 'Pause server', 'round', 15)}</div>`;
  side.querySelector('.nav-scroll').scrollTop = old;
}
const navBtn = ib('showNav', 'sidebar', 'Show agents and settings', 'mobile navToggle', 19);
function barTitle() {
  if (page === 'mail')
    return `<div class="top">${navBtn}${image('mail', 46)}<div class="identity"><h1>Mail Accounts</h1><p class="sub">Add an account once, then choose its permissions separately for each agent.</p></div></div>`;
  if (page !== 'bot')
    return `<div class="top">${navBtn}${tile(page === 'mac' ? 'shield' : 'activity', 46)}<div class="identity"><h1>${page === 'mac' ? 'macOS Access' : 'All Activity'}</h1><p class="sub">${page === 'mac' ? 'Give ABridge access on this Mac. Choose tools separately for each agent.' : 'Requests and access changes across all agents.'}</p></div></div>`;
  const b = current;
  const status = !b.token ? 'Revoked' : state.paused ? 'Paused' : 'Active';
  return `<header class="top">${navBtn}${avatar(b, 49)}<div class="identity"><div class="flex"><h1 class="ell" title="${esc(b.name)}">${esc(b.name)}</h1>${ib('rename', 'edit', 'Rename agent', 'tinybtn', 14)}</div>
 <div class="flex sub"><i class="point ${!b.token ? 'red' : state.paused ? 'amber' : ''}"></i>${status}<span>·</span><span>${b.last ? 'Last used ' + ago(b.last).toLowerCase() : 'Never used'}</span></div></div>
 <div class="buttons">${btn('test', icon('play', 14) + '<span>Test access</span>', 'lightbtn testBtn', 'aria-label="Test access" title="Test access"')}<div class="actions">${btn('menu', icon('more', 20), 'lightbtn round', 'aria-label="Agent actions" aria-expanded="false" aria-controls="menu"')}<div class="menu" id="menu" hidden>${menuItems()}</div></div></div></header>
 <div class="segbox"><div class="segmented" role="group" aria-label="Agent settings">${tabs.map(t => btn('tab', t, '', `data-tab="${t}" aria-pressed="${tab === t}"`)).join('')}</div></div>`;
}
function toolSummary(a, tools) {
  const n = tools.length;
  return !n
    ? 'No access'
    : n === 1
      ? tools[0]
      : n === a.all.length && a.rw.length
        ? 'Full access'
        : n === a.ro.length && tools.every(t => a.ro.includes(t))
          ? 'Read-only'
          : `${n} tools`;
}
function summary(k, p) {
  if (!p?.on) return 'Off';
  const a = apps[k];
  if (k === 'mail')
    return (
      state.accounts
        .filter(acc => p.accounts[acc.id]?.length)
        .map(acc => `${acc.name || acc.address}: ${toolSummary(a, p.accounts[acc.id])}`)
        .join(' · ') || 'Off'
    );
  const rights = toolSummary(a, p.tools);
  const scope = a.unit
    ? p.items === null
      ? `All ${a.unit}s`
      : p.items.length === 1
        ? p.items[0] + ` ${a.unit}`
        : `${p.items.length} ${a.unit}s`
    : '';
  return rights + (scope ? ' · ' + scope : '');
}
function appList() {
  const b = current,
    visible = visibleApps(),
    enabled = visible.filter(k => b.permissions[k]?.on);
  let notice = '';
  if (!b.token)
    notice = `<div class="note attention notice">${icon('change')}<div class="grow">Access revoked. Your choices are saved, but this agent can’t connect.</div>${btn('issue', 'Issue token…', 'link')}</div>`;
  else if (state.paused)
    notice = `<div class="note attention notice">${icon('pause')}<div class="grow">The server is paused for all agents.</div>${btn('pause', 'Resume', 'link')}</div>`;
  return `${notice}<div class="grouphead"><h2>Apps <span class="muted">· ${enabled.length} enabled</span></h2><div class="buttons">${btn('read', icon('shield', 15) + 'Read-only…')}${btn('full', icon('full', 15) + 'Full access…')}</div></div>
 <div class="group">${visible
   .map(k => {
     const a = apps[k],
       p = b.permissions[k],
       gaps = missing(k, p?.on ? p.tools : a.ro),
       blocked = p?.on && gaps.length;
     const msg = blocked ? 'Needs ' + mac[gaps[0]][0] : esc(summary(k, p));
     const hint =
       gaps.length && !blocked
         ? `<span class="pill" title="Requires ${mac[gaps[0]][0]}">${icon('lock', 13)}<span>${mac[gaps[0]][0]}</span></span>`
         : '';
     return `<div class="row appRow">${btn('app', `${image(k, 29)}<span class="grow"><strong>${a.name}</strong><small class="${blocked ? 'warn' : ''}">${msg}</small></span>${hint}<span class="chevron">${icon('chevron', 14)}</span>`, 'appOpen', `data-app="${k}" aria-label="Edit ${a.name} permissions"`)}${btn('switch', '<i></i>', 'switch', `data-app="${k}" role="switch" aria-label="${a.name}" aria-checked="${!!p?.on}"`)}</div>`;
   })
   .join(
     ''
   )}</div><p class="hint">Select an app to choose its tools. Turning it off keeps this agent’s choices.</p>`;
}
function tokenTab() {
  const b = current;
  return `<div class="grouphead"><h2>Access token</h2><span class="pillbadge">Preview only</span></div>
 <div class="group"><div class="keyarea">${
   b.token
     ? `<strong class="break">${esc(b.name)}</strong><small>Issued ${ago(b.issued).toLowerCase()} · Clients using this token share this agent’s permissions.</small>
 <div class="flex tokenline"><code class="grow" id="tokenValue">${reveal ? b.token : 'demo_••••••••••••••••••••' + b.token.slice(-5)}</code>${ib('reveal', reveal ? 'hide' : 'eye', reveal ? 'Hide token' : 'Reveal token')}</div><p class="sub">This demo token can’t connect to a real ABridge server.</p>`
     : `<strong class="bad">Access revoked</strong><p class="sub">The previous token is invalid. The agent’s permissions are saved.</p>`
 }</div>
 ${b.token ? `<div class="row"><div class="grow"><strong>Regenerate token</strong><small>The old token stops working immediately.</small></div>${btn('rotate', 'Regenerate…')}</div><div class="row"><div class="grow"><strong>Revoke access</strong><small>Disconnect this agent without affecting other agents.</small></div>${btn('revoke', 'Revoke…', 'button bad')}</div>` : `<div class="row"><div class="grow"><strong>Restore access</strong><small>Reconnect using a new token.</small></div>${btn('issue', 'Issue new token…', 'button primary')}</div>`}</div>`;
}
function logs(bots) {
  const items = bots.flatMap(b => b.log.map(e => ({ ...e, b }))).sort((a, b) => b.time - a.time);
  return `<div class="grouphead"><h2>Recent activity</h2></div><div class="group">${items.map(e => `<div class="log">${page === 'logs' ? avatar(e.b, 30) : `<span class="logglyph">${icon(e.type, 16)}</span>`}<div class="grow break"><strong class="${e.type === 'change' ? 'bad' : ''}">${esc(e.text)}</strong><small>${[page === 'logs' ? e.b.name : '', e.detail].filter(Boolean).map(esc).join(' · ')}</small></div><time title="${new Date(e.time).toLocaleString()}">${ago(e.time)}</time></div>`).join('') || '<p class="empty">No activity yet.</p>'}</div>`;
}
function macPage() {
  const privacy = Object.keys(mac).filter(k => standardApps.includes(k));
  const experimental = state.os.experimental ? ['disk', 'messages', 'notes'] : [];
  const granted = privacy.filter(key => state.os[key]).length;
  const row = key => {
    const [label, glyphName, description] = mac[key];
    const allowed = state.os[key];
    if (key === 'experimental') {
      const hint = allowed ? description : 'Show additional apps and their access requirements in Settings.';
      return `<div class="row osRow">${glyph(glyphName, 30)}<div class="grow"><strong>${label}</strong><small>${hint}</small></div>${btn('os', allowed ? 'Turn off…' : 'Enable…', 'button', 'data-grant="experimental"')}</div>`;
    }
    const action = allowed ? icon('check', 15) + 'Allowed' + icon('chevron', 12) : 'Request…';
    return `<div class="row osRow">${glyph(glyphName, 30)}<div class="grow"><strong>${label}</strong><small>${description}</small></div>${btn('os', action, allowed ? 'grant' : 'button', `data-grant="${key}" aria-label="${allowed ? 'Manage' : 'Request'} ${label}"`)}</div>`;
  };
  return `<div class="note blue">${icon('info', 18)}<div>macOS grants access to ABridge, not individual agents. Allowing a permission here doesn’t add tools to any agent.</div></div>
 <div class="grouphead"><h2>Privacy &amp; Security <span class="muted">· ${granted} of ${privacy.length} allowed</span></h2></div><div class="group">${privacy.map(row).join('')}</div>
 <p class="hint">Connect email addresses in ${btn('mail', 'Mail Accounts', 'link')}. Maps and Vision don’t need a macOS permission.</p>
 <section id="experimental" class="group" aria-label="Experimental features">${row('experimental')}${experimental.map(row).join('')}</section>`;
}
// The two columns are rebuilt from one source of truth after each saved change.
function render(keep = false) {
  const active = document.activeElement.dataset;
  const scroll = keep ? main.querySelector('.scroll')?.scrollTop : 0;
  navigation();
  if (page === 'bot' && !current) {
    main.innerHTML = `<div class="top mobile">${navBtn}</div>
      <div class="vstack emptyBots">${tile('add', 46)}<h1>Add your first agent</h1>
      <p class="muted">Each agent gets its own token. Nothing is shared until you choose its tools.</p>
      ${btn('add', 'Add Agent', 'button primary')}</div>`;
    return;
  }
  main.innerHTML =
    barTitle() +
    `<section class="scroll" aria-label="${page === 'bot' ? tab : page === 'mac' ? 'macOS permissions' : page === 'mail' ? 'Mail Accounts' : 'Activity'}">${page === 'mac' ? macPage() : page === 'mail' ? mailPage() : page === 'logs' ? logs(state.bots) : tab === 'Activity' ? logs([current]) : tab === 'Access token' ? tokenTab() : appList()}</section>`;
  main.querySelector('.scroll').scrollTop = scroll || 0;
  if (active?.do) {
    const target = [...shell.querySelectorAll('button[data-do]')].find(button =>
      ['do', 'id', 'tab', 'app', 'grant'].every(attr => button.dataset[attr] === active[attr])
    );
    target?.focus({ preventScroll: true });
  }
}
function go(b, section = 'bot', t = 'Permissions') {
  nav(false);
  current = b;
  page = section;
  tab = t;
  reveal = false;
  render();
  if (isNarrow.matches && document.activeElement === document.body)
    main.querySelector('.navToggle')?.focus({ preventScroll: true });
  else if (!isNarrow.matches && page === 'bot')
    side.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' });
}
let osReturn, refreshSheet;
function dialog(
  title,
  subtitle,
  badge,
  body,
  action,
  save,
  { wide = false, destructive = false, footer = '', cancel = 'Cancel' } = {}
) {
  // A previous dialog’s close event may fire after this one has opened.
  sheet.onchange = null;
  refreshSheet = null;
  sheet.className = wide ? 'wide' : '';
  sheet.innerHTML = `<div class="sheetTop flex">${badge}<div class="grow"><h2 id="sheetTitle">${esc(title)}</h2>${subtitle ? `<small>${esc(subtitle)}</small>` : ''}</div></div><div class="sheetBody">${body}</div><div class="foot"><div id="footnote" class="grow small">${footer}</div>${btn('close', cancel)}${action ? btn('apply', action, `button ${destructive ? 'destructive' : 'primary'}`, 'id="apply"') : ''}</div>`;
  if (action) $('#apply').onclick = save;
  if (!sheet.open) sheet.showModal();
}
function done(text) {
  sheet.close();
  reveal = false;
  render(true);
  if (text) toast(text);
}
function confirmAction(title, text, label, fn, destructive = true) {
  dialog(title, '', tile(destructive ? 'alert' : 'key'), `<p class="break">${esc(text)}</p>`, label, fn, {
    destructive,
  });
}
function requestOS(k, after) {
  const [name, , desc] = mac[k],
    already = state.os[k];
  const affected = state.bots
    .filter(b =>
      ids.some(app => {
        const p = b.permissions[app];
        return p?.on && requires(app, p.tools).includes(k);
      })
    )
    .map(b => b.name);
  osReturn = after;
  promptBox.innerHTML = `<div class="sheetTop flex">${image('bridge', 43)}<div class="grow"><small>Simulated macOS request</small><h2 id="permissionTitle">${name}</h2></div></div>
 <div class="sheetBody vstack"><p>${desc}</p><p class="sub">${already ? 'Removing this permission blocks the affected tools for every agent. Their saved choices stay in place.' : 'Allowing this gives ABridge access on the Mac. It does not select tools for any agent.'}</p>
 ${affected.length ? `<div class="note attention break">${already ? 'Affected agents' : 'Previously configured tools will resume for'}: ${affected.map(esc).join(', ')}</div>` : ''}</div>
 <div class="foot"><div class="grow"></div>${btn('osCancel', already ? 'Cancel' : 'Don’t allow')}${btn('osConfirm', already ? 'Remove access' : 'Allow', `button ${already ? 'destructive' : 'primary'}`, `data-grant="${k}"`)}</div>`;
  promptBox.showModal();
}
function requireRows(grants) {
  return [...new Set(grants)]
    .map(
      r =>
        `<div class="row">${icon('lock', 16)}<div class="grow"><strong>${mac[r][0]} needed</strong><small>${mac[r][2]}</small></div>${btn('os', 'Request…', 'button', `data-grant="${r}" aria-label="Request ${mac[r][0]}"`)}</div>`
    )
    .join('');
}
function sheetCheck(selector) {
  return [...sheet.querySelectorAll(selector + ':checked')].map(e => e.value);
}
function editable(a, items, tools) {
  return a.unit && items !== null ? tools.filter(t => !addedTool(t)) : tools;
}

// The editors read the current grant and apply a new selection only on Save.
function editApp(k) {
  if (k === 'mail') {
    editMail();
    return;
  }
  const a = apps[k],
    b = current,
    old = b.permissions[k];
  const tools = old?.tools || [];
  const all = old?.items === null;
  const choice = (name, type, checked, disabled = false) =>
    `<label class="choice"><input type="checkbox" value="${name}" class="${type}" ${check(checked)} ${disabled ? 'disabled' : ''}>${name}</label>`;
  const group = (title, rows) =>
    rows.length
      ? `<section class="toolgroup"><h3>${title}</h3><div class="choices">${rows.map(t => choice(t, 'tool', tools.includes(t))).join('')}</div></section>`
      : '';
  const scopes = a.unit
    ? `<div class="grouphead"><h3>Shared ${a.unit}s</h3></div><div class="scope">${choice('All ' + a.unit + 's', 'allItems', all)}${a.items.map(item => choice(item, 'resource', old?.items?.includes(item))).join('')}</div><small class="scopeHint"></small>`
    : '';
  const explainer = a.grant ? mac[a.grant][2] : 'No macOS permission is required for these tools.';
  dialog(
    a.name,
    `Permissions for ${b.name}`,
    image(k, 40),
    `<div id="required" class="reqs"></div><p id="reason" class="sub"></p>${scopes}
 <div class="grouphead"><h3>Tools</h3><div class="toolsTop">${btn('toolsNone', 'Clear', 'link')}${btn('toolsRead', 'Read-only')}${btn('toolsFull', 'Full access')}</div></div>
 ${group('Read & search', a.ro)}${group('Actions', a.rw)}<small class="warningtext" id="toolHint"></small>`,
    'Save',
    () => {
      const p = selection();
      if (!p.tools.length) {
        delete b.permissions[k];
      } else b.permissions[k] = p;
      record(b, a.name + (p.tools.length ? ' permissions updated' : ' turned off'), summary(k, p));
      done(`${a.name} saved for ${b.name}`);
    },
    { wide: true }
  );
  function selection() {
    return {
      on: !!sheet.querySelector('.tool:checked'),
      tools: sheetCheck('.tool'),
      items: !a.unit || sheet.querySelector('.allItems').checked ? null : sheetCheck('.resource'),
    };
  }
  function update() {
    const items = selection().items;
    const limited = items !== null;
    if (a.unit) {
      for (const e of sheet.querySelectorAll('.resource')) e.disabled = !limited;
      sheet.querySelector('.scopeHint').textContent = limited
        ? `Only selected ${a.unit}s are visible to ${b.name}.`
        : `All ${a.unit}s, including new ones, will be shared.`;
    }
    for (const e of sheet.querySelectorAll('.tool')) {
      e.disabled = limited && addedTool(e.value);
      if (e.disabled) e.checked = false;
    }
    $('#toolHint').textContent =
      limited && a.rw.some(addedTool)
        ? `Creating ${a.unit}s requires “All ${a.unit}s”.`
        : k === 'messages'
          ? 'Select Send messages separately. The demo never sends messages.'
          : '';
    const p = selection(),
      needs = missing(k, p.tools.length ? p.tools : a.ro),
      off = !p.tools.length && old?.on;
    $('#required').innerHTML = off ? '' : requireRows(needs);
    $('#reason').innerHTML =
      needs.length || off
        ? ''
        : `${a.grant ? '<span class="good">' + icon('check', 14) + ' macOS access allowed.</span> ' : ''}${esc(explainer)}`;
    const error = !p.tools.length
      ? 'Choose at least one tool.'
      : limited && !items.length
        ? `Select a ${a.unit}.`
        : needs.length
          ? 'Allow macOS access to save.'
          : '';
    $('#apply').disabled = !off && !!error;
    $('#apply').textContent = off ? 'Turn off' : 'Save';
    $('#footnote').textContent = off
      ? 'No tools selected.'
      : error || `${p.tools.length} of ${a.all.length} tools selected`;
  }
  refreshSheet = update;
  sheet.onchange = update;
  sheet.querySelector('.toolsTop').onclick = e => {
    const action = e.target.closest('button')?.dataset.do;
    if (!action) return;
    for (const el of sheet.querySelectorAll('.tool'))
      el.checked =
        !el.disabled &&
        (action === 'toolsFull'
          ? k !== 'messages' || el.value !== 'Send messages' || el.checked
          : action === 'toolsRead' && a.ro.includes(el.value));
    update();
  };
  update();
}
function toggleApp(k) {
  const p = current.permissions[k];
  if (!p || (!p.on && missing(k, p.tools).length)) {
    editApp(k);
    return;
  }
  p.on = !p.on;
  record(current, apps[k].name + (p.on ? ' enabled' : ' turned off'), p.on ? summary(k, p) : 'Selections saved');
  render(true);
  main.querySelector(`[role=switch][data-app="${k}"]`)?.focus({ preventScroll: true });
}
function preset(full) {
  const b = current,
    label = full ? 'Full access' : 'Read-only',
    visible = visibleApps(),
    showSending = full && visible.includes('messages');
  dialog(
    `${label} for ${b.name}`,
    '',
    tile(full ? 'full' : 'shield'),
    `<p>${full ? 'Allow all tools in the apps you select, including deleting and sending mail.' : 'Allow only read and search tools in the apps you select.'}${showSending ? ' Sending in Messages is a separate choice.' : ''} Unchecked apps are cleared.</p>
 <div class="grouphead"><h3>Apps</h3><div class="buttons">${btn('allApps', 'Select all', 'link')}${btn('noApps', 'Clear', 'link')}</div></div>
 <div class="choices">${visible.map(k => `<label class="choice"><input type="checkbox" class="pApp" value="${k}" ${check(b.permissions[k]?.on)}>${image(k, 21)}${apps[k].name}</label>`).join('')}</div>
 <section id="presetMail" hidden><div class="grouphead"><h3>Mail accounts for this agent</h3></div><div class="scope mailChips">${state.accounts.map(a => `<label class="choice"><input type="checkbox" class="pMail" value="${a.id}" ${check(b.permissions.mail?.accounts[a.id])}>${esc(a.address)}</label>`).join('') || btn('mail', 'Open Mail Accounts…', 'link')}</div></section>
 ${showSending ? `<label class="choice" id="sendChoice" hidden><input type="checkbox" id="allowSend" ${check(b.permissions.messages?.on && b.permissions.messages.tools.includes('Send messages'))}>Allow Send messages</label>` : ''}
 <p class="hint">Only checked mail accounts are shared. Existing list and calendar selections stay restricted. New list and calendar grants include all items.</p><div id="required" class="reqs"></div>`,
    'Apply',
    () => {
      const chosen = sheetCheck('.pApp');
      for (const k of visible) {
        if (chosen.includes(k)) b.permissions[k] = get(k);
        else delete b.permissions[k];
      }
      record(
        b,
        `${label} preset applied`,
        chosen
          .map(k => apps[k].name)
          .join(', ')
      );
      done(`${label} applied to ${b.name}`);
    },
    { wide: true }
  );
  function get(k) {
    const a = apps[k],
      tools = full && (k !== 'messages' || $('#allowSend').checked) ? a.all : a.ro;
    if (k === 'mail')
      return { on: true, accounts: Object.fromEntries(sheetCheck('.pMail').map(id => [id, [...tools]])) };
    const items = b.permissions[k]?.items ?? null;
    return permission(editable(a, items, tools), items);
  }
  function update() {
    const chosen = sheetCheck('.pApp'),
      needs = chosen.flatMap(k => missing(k, get(k).tools));
    $('#presetMail').hidden = !chosen.includes('mail');
    if (showSending) {
      $('#sendChoice').hidden = !chosen.includes('messages');
      if ($('#sendChoice').hidden) $('#allowSend').checked = false;
    }
    const noMail = chosen.includes('mail') && !sheetCheck('.pMail').length;
    $('#required').innerHTML = requireRows(needs);
    $('#apply').disabled = !!needs.length || !chosen.length || noMail;
    $('#footnote').textContent = noMail
      ? 'Choose a mail account.'
      : needs.length
        ? 'Allow macOS access first.'
        : chosen.length
          ? `${chosen.length} ${chosen.length === 1 ? 'app' : 'apps'} selected`
          : 'Select at least one app.';
  }
  refreshSheet = update;
  sheet.onchange = update;
  for (const a of ['allApps', 'noApps'])
    sheet.querySelector(`[data-do=${a}]`).onclick = () => {
      for (const e of sheet.querySelectorAll('.pApp')) e.checked = a === 'allApps';
      update();
    };
  update();
}
function botForm(mode) {
  const b = current,
    rename = mode === 'rename',
    dup = mode === 'duplicate',
    name = rename ? b.name : dup ? `${b.name.slice(0, 27)} copy` : '',
    client = rename || dup ? b.client : 'Custom';
  dialog(
    rename ? 'Rename agent' : dup ? 'Duplicate agent' : 'Add Agent',
    rename
      ? 'Changing the name keeps the same token.'
      : dup
        ? 'Copy permissions with a separate token.'
        : 'Each agent gets its own access token.',
    rename || dup ? avatar(b, 41) : tile('add'),
    `<div class="vstack"><label class="field">Agent name<input type="text" id="botName" autocomplete="off" placeholder="e.g. Work assistant" maxlength="32" value="${esc(name)}"></label>
 ${rename ? '' : `<label class="field">Client<select id="client">${options(Object.entries(clients), client)}</select></label>`}
 <div id="nameHint" class="small-error" hidden></div>${rename ? '' : `<div class="note">${icon('info')}<div>${dup ? 'The copy starts with the same permissions and its own new token. Future changes won’t be shared.' : 'New agents start without access to any apps. Choose exactly what this agent can do after you create it.'}</div></div>`}</div>`,
    rename ? 'Save' : dup ? 'Duplicate' : 'Create Agent',
    () => {
      const next = $('#botName').value.trim();
      if (rename) {
        record(b, 'Agent renamed', `Previously ${b.name}`, 'edit');
        b.name = next;
        done('Agent renamed');
        return;
      }
      const fresh = makeBot(next, $('#client').value, dup ? structuredClone(b.permissions) : {});
      record(
        fresh,
        dup ? `Permissions copied from ${b.name}` : 'Agent created',
        dup ? 'Independent token issued' : 'No access granted',
        'key'
      );
      state.bots.push(fresh);
      sheet.close();
      go(fresh);
      toast(`${fresh.name} created`);
    }
  );
  const input = $('#botName');
  function update() {
    const val = input.value.trim(),
      error = state.bots.some(bot => (!rename || bot !== b) && bot.name.toLowerCase() === val.toLowerCase())
        ? 'There’s already an agent with that name.'
        : '';
    $('#apply').disabled = !!error || !val || (rename && val === b.name);
    $('#nameHint').textContent = error;
    $('#nameHint').hidden = !error;
  }
  input.oninput = update;
  input.onkeydown = e => {
    if (e.key === 'Enter' && !e.isComposing) $('#apply').click();
  };
  input.focus();
  input.select();
  update();
}
function credential(action) {
  const b = current,
    revoke = action === 'revoke',
    issue = action === 'issue';
  const message = revoke
    ? 'This token will stop working immediately. Permissions and history will be saved.'
    : issue
      ? 'A new token will restore this agent’s saved permissions. The old token will stay invalid.'
      : 'The old token will stop working immediately. You’ll need to update the client with the new token.';
  confirmAction(
    `${revoke ? 'Revoke access for' : issue ? 'Restore access for' : 'Regenerate token for'} ${b.name}?`,
    message + ' Other agents won’t be affected.',
    revoke ? 'Revoke access' : issue ? 'Issue token' : 'Regenerate',
    () => {
      b.token = revoke ? null : genToken();
      b.issued = revoke ? null : Date.now();
      const text = revoke ? 'Access revoked' : issue ? 'New token issued' : 'Token regenerated';
      record(b, text, '', revoke ? 'change' : 'key');
      sheet.close();
      go(b, 'bot', 'Access token');
      toast(text);
    },
    !issue
  );
}
function deleteBot() {
  const bot = current;
  main.querySelector('[data-do=menu]').focus();
  confirmAction(
    `Delete agent “${bot.name}”?`,
    'This permanently deletes the agent and its permissions. Any client using its token will lose access immediately.',
    'Delete agent',
    () => {
      const index = state.bots.indexOf(bot);
      bot.token = null;
      state.bots.splice(index, 1);
      sheet.close();
      go(state.bots[index] ?? state.bots.at(-1));
      main.querySelector('[data-do=menu], [data-do=add]').focus({ preventScroll: true });
      toast('Agent deleted');
    }
  );
}

// Test access checks the selected bot, not the bot currently visible behind the sheet.
function assess(b, k, tool, resource) {
  if (!b.token) return 'This agent’s token has been revoked.';
  if (state.paused) return 'The server is paused for every agent.';
  const a = apps[k],
    p = b.permissions[k];
  if (!p?.on) return `${a.name} is off for ${b.name}.`;
  if (k === 'mail') {
    const account = state.accounts.find(a => a.id === resource);
    if (!account) return 'No mail account is available.';
    const allowed = p.accounts[resource];
    if (!allowed) return `${account.address} isn’t shared with ${b.name}.`;
    return allowed.includes(tool) ? '' : `${b.name} can’t use “${tool}” for ${account.address}.`;
  }
  if (!p.tools.includes(tool)) return `${b.name} doesn’t have permission to use “${tool}”.`;
  if (a.unit && p.items !== null && !p.items.includes(resource))
    return `The ${resource} ${a.unit} isn’t shared with ${b.name}.`;
  const absent = missing(k, [tool]);
  if (absent.length) return `ABridge needs ${mac[absent[0]][0]} on this Mac.`;
  return '';
}
function tryAccess() {
  const b = current,
    visible = visibleApps(),
    initial = visible.find(k => b.permissions[k]?.on) || 'reminders';
  dialog(
    'Test access',
    'Simulate a request without reading or changing any data.',
    tile('play'),
    `<div class="vstack">
 <label class="field">Agent<select id="tryBot">${options(
   state.bots.map(b => [b.id, b.name]),
   b.id
 )}</select></label>
 <label class="field">App<select id="tryApp">${options(
   visible.map(k => [k, apps[k].name]),
   initial
 )}</select></label>
 <label class="field">Tool<select id="tryTool"></select></label><label class="field" id="which"><span id="whichLabel"></span><select id="tryItem"></select></label>
 <div id="result" class="outcome" role="status">Run the test to see whether this request is allowed.</div></div>`,
    'Run test',
    () => {
      const bot = state.bots.find(b => b.id === $('#tryBot').value),
        k = $('#tryApp').value,
        t = $('#tryTool').value,
        item = $('#tryItem').value;
      const place = k === 'mail' ? state.accounts.find(a => a.id === item)?.address : item;
      const reason = assess(bot, k, t, item),
        detail = `${apps[k].name} · ${t}${place ? ' · ' + place : ''}`;
      $('#result').dataset.verdict = reason ? 'no' : 'yes';
      $('#result').innerHTML =
        `<strong class="flex ${reason ? 'bad' : 'good'}">${icon(reason ? 'change' : 'check')}${reason ? 'Blocked' : 'Allowed'}</strong>${esc(reason || `${bot.name} can use “${t}”${place ? ' in ' + place : ''}. Nothing was changed.`)}`;
      record(bot, reason ? 'Test blocked' : 'Test allowed', detail, reason ? 'change' : 'check');
      render(true);
    },
    { cancel: 'Done' }
  );
  function update() {
    const k = $('#tryApp').value,
      a = apps[k],
      p = state.bots.find(bot => bot.id === $('#tryBot').value).permissions[k];
    const items = k === 'mail' ? state.accounts.map(acc => [acc.id, acc.address]) : a.items.map(i => [i, i]);
    const item = k === 'mail' ? Object.keys(p?.accounts || {})[0] : p?.items?.[0];
    $('#tryTool').innerHTML = options(
      a.all.map(t => [t, t]),
      k === 'mail' ? p?.accounts[item]?.[0] : p?.tools[0]
    );
    $('#which').hidden = !a.unit;
    $('#whichLabel').textContent = a.unit ? a.unit[0].toUpperCase() + a.unit.slice(1) : '';
    $('#tryItem').innerHTML = options(items, item) || '<option value="">No accounts available</option>';
    $('#apply').disabled = k === 'mail' && !items.length;
  }
  sheet.onchange = e => {
    if (e.target.id === 'tryApp') update();
    $('#result').textContent = 'Run the test to check this request.';
    delete $('#result').dataset.verdict;
  };
  update();
}
function menu(open) {
  const list = $('#menu');
  if (!list) return;
  list.hidden = !open;
  main.querySelector('[data-do=menu]').setAttribute('aria-expanded', String(open));
  if (open) list.querySelector('button').focus();
}
const actions = {
  showNav: () => nav(true),
  hideNav: () => nav(false),
  mac: () => go(current, 'mac'),
  logs: () => go(current, 'logs'),
  mail: () => {
    if (sheet.open) sheet.close();
    go(current, 'mail');
  },
  addAccount: () => accountForm(),
  editAccount: el => accountForm(state.accounts.find(a => a.id === el.dataset.id)),
  removeAccount: el => removeAccount(state.accounts.find(a => a.id === el.dataset.id)),
  botMail: el => {
    go(state.bots.find(b => b.id === el.dataset.id));
    editMail();
  },
  choose: el => go(state.bots.find(b => b.id === el.dataset.id)),
  tab: el => go(current, 'bot', el.dataset.tab),
  menu: () => menu($('#menu').hidden),
  reset: () =>
    confirmAction(
      'Reset demo?',
      'Restore the three sample agents, demo tokens and simulated Mac permissions. Changes in this tab will be lost.',
      'Reset demo',
      () => {
        sheet.close();
        state = demo();
        go(state.bots[0]);
        toast('Demo reset');
      }
    ),
  pause: () => {
    state.paused = !state.paused;
    render(true);
    toast(state.paused ? 'Server paused for all agents' : 'Server resumed');
  },
  app: el => editApp(el.dataset.app),
  switch: el => toggleApp(el.dataset.app),
  read: () => preset(false),
  full: () => preset(true),
  clear: () =>
    confirmAction(
      `Clear permissions for ${current.name}?`,
      'This removes every app, tool and data selection from this agent. Its token stays active.',
      'Clear permissions',
      () => {
        current.permissions = {};
        record(current, 'All permissions cleared');
        done('Permissions cleared');
      }
    ),
  rename: () => botForm('rename'),
  duplicate: () => botForm('duplicate'),
  add: () => botForm('add'),
  revoke: () => credential('revoke'),
  deleteBot,
  rotate: () => credential('rotate'),
  issue: () => credential('issue'),
  reveal: () => {
    reveal = !reveal;
    render(true);
  },
  test: tryAccess,
  close: () => sheet.close(),
  os: el => requestOS(el.dataset.grant, sheet.open ? refreshSheet : null),
  osCancel: () => promptBox.close(),
  osConfirm: el => {
    const k = el.dataset.grant;
    state.os[k] = !state.os[k];
    promptBox.close();
    render(true);
    if (osReturn) osReturn();
    else if (k === 'experimental' && state.os[k])
      $('#experimental').scrollIntoView({ block: 'nearest', container: 'nearest' });
    else toast(mac[k][0] + (state.os[k] ? ' allowed for ABridge' : ' access removed'));
  },
};
document.addEventListener('click', e => {
  const button = e.target.closest('button[data-do],.veil');
  if (button?.dataset.do !== 'menu' && $('#menu') && !$('#menu').hidden) menu(false);
  if (button && !button.disabled) actions[button.dataset.do]?.(button);
});
document.addEventListener('keydown', e => {
  if (e.key !== 'Escape' || sheet.open || promptBox.open) return;
  if (shell.classList.contains('show-side')) nav(false);
  else if ($('#menu') && !$('#menu').hidden) {
    menu(false);
    main.querySelector('[data-do=menu]').focus();
  }
});
render();
