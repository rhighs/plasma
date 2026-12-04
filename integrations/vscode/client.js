'use strict';
(() => {
  const vscode = acquireVsCodeApi();
  const $ = id => document.getElementById(id);
  const log = $('log'), input = $('input'), status = $('status'), stop = $('stop'), menu = $('menu');
  const modes = $('modes'), chips = $('chips'), model = $('model');
  let commands = [], mode = 'ask', running = false, streaming, history = [], historyIndex = -1, draft = '';

  const escape = text => text.replace(/[&<>"']/g, char => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[char]));
  const inline = text => escape(text)
    .replace(/`([^`]+)`/g, '<code>$1</code>')
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/\[([^\]]+)\]\((https?:[^)\s]+)\)/g, '<a href="$2">$1</a>');

  function markdown(text) {
    const out = [];
    text.split(/```/).forEach((part, index) => {
      if (index % 2) {
        const body = part.includes('\n') ? part.slice(part.indexOf('\n') + 1) : part;
        out.push(`<pre><code>${escape(body.replace(/\n$/, ''))}</code></pre>`);
        return;
      }
      let list = '';
      for (const line of part.split('\n')) {
        const item = line.match(/^\s*(?:[-*]|\d+[.)])\s+(.*)$/);
        if (item) { list += `<li>${inline(item[1])}</li>`; continue; }
        if (list) { out.push(`<ul>${list}</ul>`); list = ''; }
        if (!line.trim()) continue;
        const heading = line.match(/^(#{1,3})\s+(.*)$/);
        if (heading) out.push(`<h${heading[1].length}>${inline(heading[2])}</h${heading[1].length}>`);
        else out.push(`<p>${inline(line)}</p>`);
      }
      if (list) out.push(`<ul>${list}</ul>`);
    });
    return out.join('');
  }

  let follow = true;
  const atBottom = () => log.scrollHeight - log.scrollTop - log.clientHeight < 40;
  const toBottom = () => { log.scrollTop = log.scrollHeight; };
  log.addEventListener('scroll', () => { follow = atBottom(); });

  function addTurn(className, who, raw) {
    const turn = document.createElement('div');
    turn.className = 'turn ' + className;
    const label = document.createElement('div');
    label.className = 'who';
    label.textContent = who;
    const body = document.createElement('div');
    body.className = 'body';
    turn.append(label, body);
    if (className === 'you') body.textContent = raw || '';
    else body.innerHTML = markdown(raw || '');
    if (className === 'plasma') {
      const acts = document.createElement('div');
      acts.className = 'acts';
      const copy = document.createElement('button');
      copy.textContent = 'Copy';
      copy.addEventListener('click', () => vscode.postMessage({ type: 'copy', text: turn.dataset.raw || '' }));
      const retry = document.createElement('button');
      retry.textContent = 'Retry';
      retry.addEventListener('click', () => { if (!running) vscode.postMessage({ type: 'retry' }); });
      acts.append(copy, retry);
      turn.append(acts);
    }
    log.append(turn);
    if (follow) toBottom();
    return turn;
  }

  function renderTurn(turn) {
    const el = addTurn(turn.role === 'user' ? 'you' : 'plasma', turn.role === 'user' ? 'You' : 'Plasma', turn.content);
    el.dataset.raw = turn.content;
    return el;
  }

  function note(text) {
    const el = document.createElement('div');
    el.className = 'note';
    el.textContent = text;
    log.append(el);
    if (follow) toBottom();
  }

  function renderChrome(state) {
    running = !!state.running;
    status.textContent = state.status || 'Ready';
    stop.hidden = !running;
    $('new').disabled = running;
    $('attach').disabled = running || (state.attached || []).length >= 3;
    model.textContent = state.info && (state.info.model || state.info.effort)
      ? [state.info.model, state.info.effort].filter(Boolean).join(' · ') : 'Model';
    model.title = 'Model and reasoning effort';
    modes.innerHTML = '';
    for (const name of ['ask', 'edit', 'explore']) {
      const button = document.createElement('button');
      button.textContent = name;
      button.title = name === 'edit' ? 'Reviewed edits' : name === 'explore' ? 'Evidence only' : 'Answers only';
      button.className = mode === name ? 'on' : '';
      button.setAttribute('aria-pressed', mode === name ? 'true' : 'false');
      button.addEventListener('click', () => vscode.postMessage({ type: 'mode', mode: name }));
      modes.append(button);
    }
    chips.innerHTML = '';
    for (const item of state.attached || []) {
      const chip = document.createElement('span');
      chip.className = 'chip';
      const name = document.createElement('b');
      name.textContent = item.path;
      const remove = document.createElement('button');
      remove.textContent = '×';
      remove.title = 'Remove ' + item.path;
      remove.addEventListener('click', () => vscode.postMessage({ type: 'detach', path: item.path }));
      chip.append(name, remove);
      chips.append(chip);
    }
    if (Array.isArray(state.commands)) commands = state.commands;
    if (!running) input.focus();
  }

  function matches(query) {
    const clean = query.slice(1).split(/\s/)[0].toLowerCase();
    return commands.filter(([name]) => name.startsWith(clean));
  }

  let selected = 0;
  function drawMenu() {
    const value = input.value;
    const suggestions = value.startsWith('/') && !value.includes('\n') && !/^\S+\s\S/.test(value) ? matches(value) : [];
    menu.innerHTML = '';
    selected = Math.min(selected, Math.max(suggestions.length - 1, 0));
    suggestions.forEach(([name, description], index) => {
      const button = document.createElement('button');
      button.className = index === selected ? 'sel' : '';
      const label = document.createElement('em');
      label.textContent = '/' + name;
      const detail = document.createElement('span');
      detail.textContent = description;
      button.append(label, detail);
      button.addEventListener('mousedown', event => { event.preventDefault(); complete(name); });
      menu.append(button);
    });
    menu.dataset.count = String(suggestions.length);
  }

  function complete(name) {
    input.value = '/' + name + ' ';
    menu.innerHTML = '';
    input.focus();
  }

  function submit() {
    const text = input.value.trim();
    if (!text) return;
    if (running && !text.startsWith('/')) { note('Stop the current reply first.'); return; }
    if (!history.includes(text)) history.push(text);
    historyIndex = -1;
    draft = '';
    input.value = '';
    menu.innerHTML = '';
    if (!text.startsWith('/')) {
      addTurn('you', 'You', text);
      streaming = undefined;
    }
    vscode.postMessage({ type: 'send', text });
  }

  input.addEventListener('input', () => { selected = 0; drawMenu(); });
  input.addEventListener('keydown', event => {
    if (event.isComposing) return;
    const count = Number(menu.dataset.count || 0);
    if (count) {
      if (event.key === 'ArrowDown') { event.preventDefault(); selected = (selected + 1) % count; drawMenu(); return; }
      if (event.key === 'ArrowUp') { event.preventDefault(); selected = (selected - 1 + count) % count; drawMenu(); return; }
      if (event.key === 'Tab' || (event.key === 'Enter' && !event.shiftKey)) {
        event.preventDefault();
        const button = menu.children[selected];
        if (button) complete(button.querySelector('em').textContent.slice(1));
        else submit();
        return;
      }
      if (event.key === 'Escape') { event.preventDefault(); menu.innerHTML = ''; return; }
    }
    if ((event.key === 'ArrowUp' || event.key === 'ArrowDown') && !input.value.includes('\n')) {
      if (!history.length) return;
      event.preventDefault();
      if (historyIndex === -1) draft = input.value;
      historyIndex = event.key === 'ArrowUp'
        ? (historyIndex === -1 ? history.length - 1 : Math.max(0, historyIndex - 1))
        : historyIndex + 1;
      if (historyIndex >= history.length) { historyIndex = -1; input.value = draft; }
      else input.value = history[historyIndex];
      return;
    }
    if (event.key === 'Escape' && running) { event.preventDefault(); vscode.postMessage({ type: 'stop' }); return; }
    if (event.key === 'Enter' && !event.shiftKey) { event.preventDefault(); submit(); }
  });
  input.addEventListener('blur', () => { if (input.value !== draft) draft = input.value; });

  stop.addEventListener('click', () => vscode.postMessage({ type: 'stop' }));
  $('new').addEventListener('click', () => vscode.postMessage({ type: 'new' }));
  $('attach').addEventListener('click', () => vscode.postMessage({ type: 'attach' }));
  $('actions').addEventListener('click', () => vscode.postMessage({ type: 'actions' }));
  model.addEventListener('click', () => vscode.postMessage({ type: 'settings' }));

  window.addEventListener('message', event => {
    const data = event.data;
    switch (data.type) {
      case 'state':
        renderChrome(data);
        break;
      case 'user':
        streaming = undefined;
        renderTurn({ role: 'user', content: data.text });
        break;
      case 'chunk':
        if (!streaming) {
          streaming = addTurn('plasma', 'Plasma');
        }
        streaming.dataset.raw = (streaming.dataset.raw || '') + data.text;
        streaming.querySelector('.body').innerHTML = markdown(streaming.dataset.raw);
        if (follow) toBottom();
        break;
      case 'done':
      case 'stopped':
        streaming = undefined;
        break;
      case 'error':
        if (!streaming) streaming = addTurn('plasma', 'Plasma');
        streaming.querySelector('.body').innerHTML += `<p class="err">${escape(data.text)}</p>`;
        streaming = undefined;
        if (follow) toBottom();
        break;
      case 'note':
        note(data.text);
        break;
      case 'restore':
        log.innerHTML = '';
        streaming = undefined;
        for (const turn of data.turns) renderTurn(turn);
        if (!data.turns.length) note('New conversation.');
        toBottom();
        break;
      default:
    }
  });

  vscode.postMessage({ type: 'ready' });
  input.focus();
})();
