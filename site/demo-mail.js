// Sample mail accounts and per-bot tool selection for the local ABridge demo.
'use strict';

const mailProviders = {
  icloud: {
    name: 'iCloud',
    imapHost: 'imap.mail.me.com',
    smtpHost: 'smtp.mail.me.com',
    help: 'iCloud uses an app-specific password from Apple Account → Sign-In and Security.',
  },
  gmail: {
    name: 'Gmail',
    imapHost: 'imap.gmail.com',
    smtpHost: 'smtp.gmail.com',
    help: 'Gmail uses a Google app password. Turn on 2-Step Verification first.',
  },
  custom: { name: 'Other (IMAP)', help: 'Use an app-specific password if your mail provider offers one.' },
};
function sampleAccounts() {
  return [
    {
      id: 'Work',
      name: 'Work',
      address: 'alex@studio.example',
      sender: 'Alex Morgan',
      aliases: ['team@studio.example'],
      provider: 'custom',
      imapHost: 'imap.studio.example',
      imapPort: 993,
      smtpHost: 'smtp.studio.example',
      smtpPort: 587,
      security: 'STARTTLS',
      username: 'alex@studio.example',
    },
    {
      id: 'Personal',
      name: 'Personal',
      address: 'alex@example.com',
      sender: 'Alex',
      aliases: [],
      provider: 'icloud',
    },
  ];
}

function mailPage() {
  const rows = state.accounts
    .map(a => {
      const shared = state.bots.filter(
        b => b.token && b.permissions.mail?.on && b.permissions.mail.accounts[a.id]?.length
      );
      const sharing = shared.length ? `Shared with ${shared.map(b => b.name).join(', ')}` : 'Not shared';
      return `<div class="row mailAccount"><span class="logglyph">${icon('envelope', 17)}</span>
   <div class="grow break"><strong>${esc(a.name || a.address)}</strong><span class="mailProvider">${mailProviders[a.provider]?.name || 'Setup needed'}</span>${a.name ? `<small>${esc(a.address)}</small>` : ''}</div>
   <span class="grantLabel break">${esc(sharing)}</span>
   ${btn('editAccount', 'Edit…', 'button', `data-id="${a.id}" aria-label="Edit ${esc(a.address)}"`)}
   ${btn('removeAccount', icon('bin', 16), 'tinybtn', `data-id="${a.id}" aria-label="Remove ${esc(a.address)}" title="Remove account"`)}</div>`;
    })
    .join('');
  const bots = state.bots
    .map(b => {
      const p = b.permissions.mail;
      const access = !b.token
        ? 'Access revoked'
        : p?.on
          ? summary('mail', p)
          : p
            ? 'Mail off · Choices saved'
            : 'No mail access';
      return btn(
        'botMail',
        `${avatar(b, 30)}<span class="grow break"><strong>${esc(b.name)}</strong><small>${esc(access)}</small></span><span class="chevron">${icon('chevron', 14)}</span>`,
        'row mailBot',
        `data-id="${b.id}" aria-label="Review Mail for ${esc(b.name)}"`
      );
    })
    .join('');
  return `<div class="note blue">${icon('lock', 17)}<div>New accounts are private. Adding an address doesn’t give any agent access.</div></div>
 <div class="grouphead"><h2>Accounts <span class="muted">· ${state.accounts.length}</span></h2>${btn('addAccount', icon('add', 15) + 'Add account…', 'button primary')}</div>
 <div class="group">${rows || '<div class="empty">No accounts yet. Add an email address to get started.</div>'}</div>
 <p class="hint">Use sample addresses only. The demo never connects to a mail provider.</p>
 <div class="grouphead"><h2>Access by agent</h2></div>
 ${bots ? `<div class="group">${bots}</div>
 <p class="hint">Select an agent to open Permissions → Mail. Only that agent’s access will change.</p>` : `<p class="hint">To share a mail account, choose ${btn('add', 'Add Agent', 'link')}.</p>`}`;
}

// Sample mail accounts and verification. The password is a non-editable label.
function mailConnection(draft) {
  const { imapHost, smtpHost } = mailProviders[draft.provider];
  return imapHost
    ? { imapHost, smtpHost, imapPort: 993, smtpPort: 587, security: 'STARTTLS', username: draft.address }
    : {
        imapHost: draft.imapHost,
        imapPort: draft.imapPort,
        smtpHost: draft.smtpHost,
        smtpPort: draft.smtpPort,
        security: draft.security,
        username: draft.username || draft.address,
      };
}
function serverSummary(c) {
  return `<div class="group">
  <div class="row between"><span class="muted">Incoming · IMAP</span><span class="break">${esc(c.imapHost)}:${c.imapPort} · SSL/TLS</span></div>
  <div class="row between"><span class="muted">Outgoing · SMTP</span><span class="break">${esc(c.smtpHost)}:${c.smtpPort} · ${esc(c.security)}</span></div>
 </div>`;
}
function accountForm(account, draft = account || {}) {
  let provider = draft.provider || (account ? 'custom' : 'icloud');
  const field = (id, label, prompt, value = '', extra = '', type = 'text') =>
    `<label class="field"><span>${label}</span><input id="${id}" type="${type}" value="${esc(value)}" placeholder="${esc(prompt)}" autocomplete="off" spellcheck="false" ${extra}></label>`;
  const port = (kind, value) =>
    field(
      `${kind}Port`,
      'Port',
      String(value),
      value,
      `inputmode="numeric" maxlength="5" aria-label="${kind.toUpperCase()} port"`
    );
  const tabs = Object.entries(mailProviders)
    .map(([id, p]) => btn('provider', p.name, '', `data-provider="${id}" aria-pressed="${id === provider}"`))
    .join('');
  dialog(
    account ? 'Edit account' : 'Add account',
    'Demo only · Use a sample address',
    image('mail', 40),
    `<div class="mailForm">
  <div class="segmented" role="group" aria-label="Mail provider">${tabs}</div>
  ${field('address', 'Email address', 'name@example.com', draft.address, `required maxlength="254" ${account ? 'readonly' : ''}`, 'email')}
  <div class="mailPair">
   ${field('accountName', 'Label <small>· Optional</small>', 'e.g. Work', draft.name, 'maxlength="40"')}
   ${field('sender', 'Sender name <small>· Optional</small>', 'Name recipients see', draft.sender, 'maxlength="100"')}
  </div>
  ${field('aliases', 'Aliases <small>· Separate addresses with commas</small>', 'team@example.com, info@example.com', draft.aliases?.join(', '), 'multiple', 'email')}
  <div><div class="field"><span>App-specific password</span>
   <div class="mailSecret">${icon('lock', 14)}<span aria-hidden="true">•••• •••• •••• ••••</span><small>Demo password · Not editable</small></div>
  </div><p class="sub authHelp" id="authHelp"></p></div>
  <section class="mailServers" id="automatic"></section>
  <section class="mailServers" id="manual" hidden>
   <div class="grouphead"><h3>Server settings</h3></div>
   <div class="mailServerRow">
    ${field('imapHost', 'Incoming server (IMAP)', 'imap.example.com', draft.imapHost)}
    ${port('imap', draft.imapPort ?? 993)}
    ${field('imapSecurity', 'Security', '', 'SSL/TLS', 'readonly aria-label="IMAP security"')}
   </div>
   <div class="mailServerRow">
    ${field('smtpHost', 'Outgoing server (SMTP)', 'smtp.example.com', draft.smtpHost)}
    ${port('smtp', draft.smtpPort ?? 587)}
    <label class="field">Security<select id="smtpSecurity" aria-label="SMTP security">${options(
      [
        ['STARTTLS', 'STARTTLS'],
        ['SSL/TLS', 'SSL/TLS'],
      ],
      draft.security || 'STARTTLS'
    )}</select></label>
   </div>
   ${field('username', 'User name', 'Same as email address', draft.username === draft.address ? '' : draft.username)}
  </section>
 </div>`,
    'Verify account',
    () => {
      const next = {
        address: value('address'),
        name: value('accountName'),
        sender: value('sender'),
        aliases: aliases(),
        provider,
      };
      if (provider === 'custom')
        Object.assign(next, {
          imapHost: value('imapHost'),
          imapPort: Number(value('imapPort')),
          smtpHost: value('smtpHost'),
          smtpPort: Number(value('smtpPort')),
          security: value('smtpSecurity'),
          username: value('username') || next.address,
        });
      reviewAccount(account, next);
    },
    { wide: true, footer: '<span id="accountError" role="status"></span>' }
  );
  const email = $('#address'),
    hint = $('#accountError'),
    form = sheet.querySelector('.mailForm');
  const value = id => document.getElementById(id).value.trim();
  const aliases = () =>
    value('aliases')
      ? value('aliases')
          .split(',')
          .map(s => s.trim())
      : [];
  const taken = new Set(
    state.accounts
      .filter(a => a !== account)
      .flatMap(a => [a.address, ...(a.aliases || [])])
      .map(s => s.toLowerCase())
  );
  function problem() {
    const address = value('address').toLowerCase();
    if (!address) return ['address', 'Enter an email address.'];
    if (!email.validity.valid) return ['address', 'Enter a valid email address.'];
    if (taken.has(address)) return ['address', 'Another account uses this address or alias.'];
    if (!$('#aliases').validity.valid) return ['aliases', 'Enter a full email address for each alias.'];
    const seen = new Set([address]);
    for (const entry of aliases()) {
      const alias = entry.toLowerCase();
      if (!alias) return ['aliases', 'Enter an email address for each alias.'];
      if (taken.has(alias) || seen.has(alias)) return ['aliases', 'This alias is already in use.'];
      seen.add(alias);
    }
    if (provider === 'custom') {
      for (const kind of ['imap', 'smtp']) {
        const title = kind.toUpperCase(),
          port = value(kind + 'Port');
        if (!/^[^\s/:@]+$/.test(value(kind + 'Host')))
          return [kind + 'Host', `Enter the ${title} host name only.`];
        if (!/^[0-9]+$/.test(port) || Number(port) < 1 || Number(port) > 65535)
          return [kind + 'Port', `Use an ${title} port from 1 to 65535.`];
      }
    }
  }
  function update() {
    form.querySelector('[aria-invalid]')?.removeAttribute('aria-invalid');
    const issue = problem();
    const invalid = issue && value(issue[0]) !== '';
    if (invalid) document.getElementById(issue[0]).setAttribute('aria-invalid', 'true');
    hint.textContent = issue?.[1] || 'Simulated · No server connection';
    hint.classList.toggle('bad', !!invalid);
    $('#apply').disabled = !!issue;
  }
  function choose(id) {
    provider = id;
    for (const button of form.querySelectorAll('[data-provider]'))
      button.setAttribute('aria-pressed', String(button.dataset.provider === id));
    $('#authHelp').textContent = mailProviders[id].help;
    $('#manual').hidden = id !== 'custom';
    $('#automatic').hidden = id === 'custom';
    if (id !== 'custom')
      $('#automatic').innerHTML =
        `<div class="grouphead"><h3>Server settings</h3><span class="muted">Automatic · ${mailProviders[id].name}</span></div>${serverSummary(mailConnection({ provider: id }))}<small>Your full email address is the user name.</small>`;
    update();
  }
  for (const button of form.querySelectorAll('[data-provider]'))
    button.onclick = () => choose(button.dataset.provider);
  form.oninput = update;
  choose(provider);
  (account ? $('#accountName') : email).focus();
}
function reviewAccount(account, draft) {
  const connection = mailConnection(draft);
  const previous = account?.provider ? mailConnection(account) : null;
  const changed = account && (!previous || Object.keys(connection).some(key => connection[key] !== previous[key]));
  const fields = [
    ['Provider', mailProviders[draft.provider].name],
    ['Email address', draft.address],
    ['Label', draft.name],
    ['Sender name', draft.sender],
    ['Aliases', draft.aliases.join(', ')],
    ['User name', connection.username],
  ];
  const access = changed
    ? 'Changing server or sign-in settings removes this account from every agent. Grant access again in each agent’s Permissions → Mail.'
    : account
      ? 'These changes keep this account’s existing agent permissions.'
      : 'No agent will have access until you choose this address in its Mail permissions.';
  dialog(
    'Review account',
    'Verification preview · No sign-in attempted',
    image('mail', 40),
    `<div class="mailReview">
  <div class="note blue">${icon('info')}<div>In ABridge, verification checks IMAP and SMTP sign-in without sending mail. This preview only checks the fields.</div></div>
  <div class="grouphead"><h3>Account</h3></div><div class="group">${fields
    .filter(([, v]) => v)
    .map(([k, v]) => `<div class="row"><span>${k}</span><span>${esc(v)}</span></div>`)
    .join('')}</div>
  <div class="grouphead"><h3>Server settings</h3></div>${serverSummary(connection)}
  <p class="sub ${changed ? 'warn' : ''}">${access}</p></div>`,
    'Save account',
    () => {
      if (account) {
        if (changed) clearMailAccess(account);
        state.accounts[state.accounts.indexOf(account)] = { id: account.id, ...draft };
      } else state.accounts.push({ id: randomId(), ...draft });
      done(
        !account
          ? 'Account added · Not shared with any agent'
          : changed
            ? 'Account updated · Agent access cleared'
            : 'Account updated'
      );
    },
    { wide: true, footer: btn('backAccount', 'Back', 'link') }
  );
  sheet.querySelector('[data-do=backAccount]').onclick = () => accountForm(account, draft);
}
function clearMailAccess(account) {
  for (const b of state.bots) {
    const p = b.permissions.mail;
    if (!p?.accounts[account.id]) continue;
    delete p.accounts[account.id];
    if (!Object.keys(p.accounts).length) delete b.permissions.mail;
    record(b, 'Mail access removed', account.address, 'change');
  }
}
function removeAccount(account) {
  const affected = state.bots.filter(b => b.permissions.mail?.accounts[account.id]).map(b => b.name);
  confirmAction(
    `Remove ${account.address}?`,
    `${affected.length ? 'This clears saved access for ' + affected.join(', ') + '. ' : ''}Adding it again won’t restore permissions. No messages will be deleted from the email provider.`,
    'Remove account',
    () => {
      state.accounts = state.accounts.filter(a => a.id !== account.id);
      clearMailAccess(account);
      done('Account removed');
    }
  );
}

function editMail() {
  const b = current,
    prior = b.permissions.mail,
    a = apps.mail;
  if (!state.accounts.length) {
    dialog(
      'Mail',
      `Permissions for ${b.name}`,
      image('mail', 40),
      '<div class="mailEmpty"><strong>No mail accounts yet</strong><p class="sub">First add an address in Mail Accounts. Then come back here to choose what this agent can do.</p></div>',
      'Open Mail Accounts',
      actions.mail
    );
    return;
  }
  const cards = state.accounts
    .map(acc => {
      const address = esc(acc.address),
        tools = prior?.accounts[acc.id] || [];
      const group = (title, rows) =>
        `<section class="toolgroup"><h3>${title}</h3><div class="choices">${rows.map(t => `<label class="choice"><input type="checkbox" value="${t}" ${check(tools.includes(t))}>${t}</label>`).join('')}</div></section>`;
      return `<div class="mailCard" data-id="${acc.id}"><div class="mailHead">
   ${btn('mailTools', `<span class="chevron">${icon('chevron', 13)}</span><span class="grow break"><strong>${esc(acc.name || acc.address)}</strong>${acc.name ? `<small>${address}</small>` : ''}</span>`, 'mailToggle', `aria-expanded="false" aria-controls="tools-${acc.id}" aria-label="Tools for ${address}"`)}
   <select aria-label="Access for ${address}"><option value="off">No access</option><option value="read">Read-only</option><option value="full">Full access</option><option value="custom">Custom…</option></select></div>
   <div class="mailTools" id="tools-${acc.id}" hidden>${group('Read & search', a.ro)}${group('Actions', a.rw)}</div></div>`;
    })
    .join('');
  dialog(
    'Mail',
    `Permissions for ${b.name}`,
    image('mail', 40),
    `<p class="sub mailNote">Set access per address. Choose Custom to pick individual tools.</p>
 <div class="grouphead"><h3>Accounts</h3>${btn('mail', 'Manage accounts…', 'link')}</div>${cards}
 <p class="hint" id="mailWarning"></p>`,
    'Save',
    () => {
      const accounts = selection();
      if (Object.keys(accounts).length) b.permissions.mail = { on: true, accounts };
      else delete b.permissions.mail;
      record(b, 'Mail permissions updated', summary('mail', b.permissions.mail));
      done(`Mail saved for ${b.name}`);
    },
    { wide: true }
  );
  const allCards = [...sheet.querySelectorAll('.mailCard')];
  function selection() {
    const picked = {};
    for (const card of allCards) {
      const tools = [...card.querySelectorAll('input:checked')].map(e => e.value);
      if (tools.length) picked[card.dataset.id] = tools;
    }
    return picked;
  }
  function update() {
    const accounts = selection(),
      count = Object.keys(accounts).length;
    const empty = allCards.some(
      card => card.querySelector('select').value === 'custom' && !accounts[card.dataset.id]
    );
    const sending = Object.values(accounts).some(tools => tools.some(t => t.startsWith('Send ')));
    $('#mailWarning').textContent = sending
      ? 'This agent can send mail from the accounts where you allowed sending. This preview never sends mail.'
      : 'New accounts start with no access.';
    $('#footnote').textContent = empty
      ? 'Choose a tool or select No access.'
      : count
        ? `${count} of ${allCards.length} accounts selected`
        : 'No accounts selected.';
    $('#apply').textContent = !count && prior ? 'Turn off' : 'Save';
    $('#apply').disabled = empty || (!count && !prior);
  }
  for (const card of allCards) {
    const select = card.querySelector('select'),
      toggle = card.querySelector('button'),
      panel = card.querySelector('.mailTools');
    function expand(show) {
      panel.hidden = !show;
      toggle.setAttribute('aria-expanded', String(show));
    }
    function sync() {
      const tools = [...card.querySelectorAll('input:checked')].map(e => e.value);
      select.value = !tools.length
        ? 'off'
        : tools.length === a.all.length
          ? 'full'
          : tools.length === a.ro.length && tools.every(t => a.ro.includes(t))
            ? 'read'
            : 'custom';
      select.lastElementChild.textContent = select.value === 'custom' ? `Custom · ${tools.length}` : 'Custom…';
    }
    toggle.onclick = () => expand(panel.hidden);
    select.onchange = () => {
      if (select.value === 'custom') expand(true);
      else {
        for (const input of panel.querySelectorAll('input'))
          input.checked = select.value === 'full' || (select.value === 'read' && a.ro.includes(input.value));
        sync();
      }
      update();
    };
    panel.onchange = () => {
      sync();
      update();
    };
    sync();
  }
  update();
}
