// A local simulation. The form controls hold all state; nothing talks to ABridge.
(() => {
  const apps = [
    {
      name: 'Reminders', icon: 'reminders', scope: 'lists',
      groups: { Reminders: ['Read', 'Search', 'Create', 'Edit', 'Complete', 'Delete', 'Alarms', 'Recurrence'] },
      examples: [
        ['Add “Pick up coffee” to Personal.', 'Reminders: Create', 'Personal'],
        ['What’s due on my Work list?', 'Reminders: Read', 'Work'],
        ['Mark “Order supplies” complete in Work.', 'Reminders: Complete', 'Work']
      ]
    },
    {
      name: 'Calendars', icon: 'calendar', scope: 'calendars',
      groups: {
        Calendars: ['Read', 'Create', 'Edit', 'Delete'],
        Events: ['Read', 'Search', 'Create', 'Edit', 'Delete', 'Alarms', 'Recurrence']
      },
      examples: [
        ['What’s on my Work calendar tomorrow?', 'Events: Read', 'Work'],
        ['Move my dentist appointment to noon.', 'Events: Edit', 'Personal'],
        ['Find my next team meeting.', 'Events: Search', 'Work']
      ]
    },
    {
      name: 'Messages', icon: 'messages',
      groups: { Messages: ['Read', 'Search', 'Send'] },
      examples: [
        ['Text Sam “I’m on the ferry.”', 'Messages: Send'],
        ['Read my last message from Sam.', 'Messages: Read'],
        ['Find the link Sam sent last week.', 'Messages: Search']
      ]
    },
    {
      name: 'Notes', icon: 'notes',
      groups: { Notes: ['Read', 'Search', 'Create', 'Edit', 'Delete'] },
      examples: [
        ['Find my packing list.', 'Notes: Search'],
        ['Create a note for the trip.', 'Notes: Create'],
        ['Add a raincoat to my packing list.', 'Notes: Edit']
      ]
    }
  ];
  const demo = document.querySelector('#settings-demo');
  const canRead = tool => tool === 'Read' || tool === 'Search';
  const scopes = ['Personal', 'Work', 'Family'];
  const toggle = (name, checked, text) => `<input type="checkbox" role="switch" name="${name}" aria-label="${text}" ${checked ? 'checked' : ''}>`;

  function panel(app, index) {
    const tools = Object.entries(app.groups).map(([group, labels]) => `
      <fieldset class="tools"><legend>${group} tools</legend>${labels.map(label => {
        const read = canRead(label);
        const checked = read || (index === 0 && label === 'Create');
        return `<label><input type="checkbox" name="${read ? 'lookup' : 'change'}" value="${group}: ${label}" ${checked ? 'checked' : ''}>${label}</label>`;
      }).join('')}</fieldset>`).join('');
    return `<div class="access-panel" id="access-${index}" ${index ? 'hidden' : ''}>
      <div class="access-heading"><img src="assets/${app.icon}.webp" alt=""><h3>${app.name}</h3>
        ${toggle('share', !!app.scope, `Share ${app.name}`)}
      </div>
      ${app.scope ? `<fieldset class="scopes"><legend>Shared ${app.scope}</legend>${scopes.map(scope =>
        `<label><input type="checkbox" name="scope" value="${scope}" ${scope === 'Family' ? '' : 'checked'}>${scope}</label>`).join('')}</fieldset>` :
        `<p class="requirement">In ABridge, enable Experimental and grant Full Disk Access to read. ${index === 2 ? 'Sending also needs Messages Automation.' : 'Changes also need Notes Automation.'}</p>`}
      ${tools}
      <div class="presets"><button type="button" value="read">Use read-only</button><button type="button" value="full">Allow full access</button></div>
      <div class="trial">
        <label>Example request<select name="request">${app.examples.map(([prompt]) => `<option>${prompt}</option>`).join('')}</select></label>
        <p role="status"></p>
      </div>
    </div>`;
  }

  demo.innerHTML = `<form aria-label="Simulated ABridge permissions" autocomplete="off">
    <div class="titlebar"><span class="traffic" aria-hidden="true"></span>Permissions <span class="simulation">Simulation</span><button type="button">Reset</button></div>
    <div class="sandbox">
      <div class="providers" role="group" aria-label="Choose an app">
        ${apps.map((app, index) => `<button type="button" aria-pressed="${index === 0}" aria-controls="access-${index}">
          <img src="assets/${app.icon}.webp" alt=""><span>${app.name}<small></small></span></button>`).join('')}
      </div>
      ${apps.map(panel).join('')}
    </div>
    <p class="sandbox-note">Sample settings only. No access to your Mac, no messages sent.</p>
  </form>`;

  const form = demo.querySelector('form');
  const buttons = [...form.querySelectorAll('.providers button')];
  const panels = [...form.querySelectorAll('.access-panel')];
  function choose(index) {
    panels.forEach((element, i) => {
      element.hidden = i !== index;
      buttons[i].setAttribute('aria-pressed', i === index);
    });
  }

  const refresh = panels.map((element, index) => {
    const app = apps[index];
    const share = element.querySelector('[name=share]');
    const options = [...element.querySelectorAll('.tools input')];
    const lists = [...element.querySelectorAll('[name=scope]')];
    const request = element.querySelector('select');
    const outcome = element.querySelector('[role=status]');
    const readOnly = element.querySelector('[value=read]');
    const full = element.querySelector('[value=full]');
    const enabled = item => item.checked;

    function update() {
      const active = options.filter(enabled);
      const changes = active.some(input => input.name === 'change');
      const summary = !share.checked ? 'Off' : !changes ? 'Read-only' : active.length === options.length ? 'Full access' : `${active.length} of ${options.length} tools`;
      buttons[index].querySelector('small').textContent = summary;
      readOnly.disabled = !changes;
      full.disabled = !share.checked || active.length === options.length;
      const lastList = lists.filter(enabled).length === 1;
      for (const list of lists) list.disabled = lastList && list.checked;
      const [, permission, scope] = app.examples[request.selectedIndex];
      let reason;
      if (!share.checked) reason = `${app.name} is off.`;
      else if (scope && !lists.some(input => input.value === scope && input.checked)) reason = `${scope} isn’t shared.`;
      else if (!active.some(input => input.value === permission)) reason = `${permission} is off.`;
      outcome.classList.toggle('allowed', !reason);
      outcome.textContent = reason ? `Blocked · ${reason}` : permission === 'Messages: Send'
        ? 'Allowed · Your agent should ask for approval before sending.'
        : `Allowed · ${permission}${scope ? ` in ${scope}` : ''}.`;
    }

    buttons[index].onclick = () => choose(index);
    element.onchange = event => {
      const input = event.target;
      if (input === share && share.checked && !options.some(enabled)) {
        options.forEach(item => { item.checked = item.name === 'lookup'; });
      }
      if (options.includes(input)) {
        if (input.checked) share.checked = true;
        else if (!options.some(enabled)) share.checked = false;
      }
      update();
    };
    readOnly.onclick = () => {
      for (const item of options) if (item.name === 'change') item.checked = false;
      if (!options.some(enabled)) share.checked = false;
      update();
    };
    full.onclick = () => {
      for (const item of options) item.checked = true;
      update();
    };
    update();
    return update;
  });
  form.querySelector('.titlebar button').onclick = () => {
    form.reset();
    refresh.forEach(update => update());
    choose(0);
  };
})();
