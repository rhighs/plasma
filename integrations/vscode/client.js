'use strict';
(() => {
  const vscode = acquireVsCodeApi();
  const $ = id => document.getElementById(id);
  const log = $('log'), input = $('input'), status = $('status'), elapsedEl = $('elapsed');
  const stop = $('stop'), menu = $('menu'), modes = $('modes'), chips = $('chips');
  const model = $('model'), jump = $('jump'), usageEl = $('usage'), usageFill = $('usage-fill'), usagePct = $('usage-pct');
  const planEl = $('plan'), planCount = $('plan-count'), planList = $('plan-list'), planToggle = $('plan-toggle');
  const ctxBar = $('context-bar'), ctxPill = $('ctx-pill'), sendBtn = $('send-btn');
  const modePill = modes.querySelector('.mode-pill');
  const MODE_LIST = ['ask', 'edit', 'explore'];
  const MODE_TITLES = { ask: 'Answers only', edit: 'Reviewed edits', explore: 'Evidence only' };

  let commands = [], mode = 'ask', running = false, startedAt = 0, timerId = 0;
  let streaming = null, activeContext = null, history = [], historyIndex = -1, draft = '';

  const escape = text => String(text).replace(/[&<>"']/g, ch => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch]));

  function formatDur(ms) {
    const s = Math.max(0, ms) / 1000;
    if (s < 60) return s.toFixed(1) + 's';
    const mins = Math.floor(s / 60);
    const rem = Math.floor(s % 60);
    return `${mins}m ${rem < 10 ? '0' : ''}${rem}s`;
  }

  function formatTokens(n) {
    if (n >= 1000000) return (n / 1000000).toFixed(1) + 'M';
    if (n >= 1000) return (n / 1000).toFixed(1) + 'k';
    return String(n);
  }

  function shortPath(p) {
    const parts = String(p || '').split('/');
    return parts.length > 2 ? parts.slice(-2).join('/') : String(p || '');
  }

  function fileRefHtml(rawCode) {
    const match = rawCode.match(/^([A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)*\.[A-Za-z0-9]{1,12}):(\d+)(?:-(\d+))?$/);
    if (!match) return `<code>${escape(rawCode)}</code>`;
    const filePath = match[1];
    if (filePath.split('/').includes('..')) return `<code>${escape(rawCode)}</code>`;
    const line = match[2];
    const end = match[3] || line;
    return `<button type="button" class="file-ref" data-path="${escape(filePath)}" data-line="${line}" data-end="${end}" title="Open ${escape(rawCode)}"><code>${escape(rawCode)}</code></button>`;
  }

  function inline(text) {
    const tokens = [];
    const masked = String(text).replace(/`([^`]+)`/g, (_, code) => {
      const idx = tokens.length;
      tokens.push(fileRefHtml(code));
      return `\u0000C${idx}\u0000`;
    });
    let out = escape(masked)
      .replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2">$1</a>')
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/~~([^~]+)~~/g, '<del>$1</del>')
      .replace(/(^|[\s(])\*([^*\n]+)\*(?=$|[\s.,;:!?)])/g, '$1<em>$2</em>');
    out = out.replace(/\u0000C(\d+)\u0000/g, (_, idx) => tokens[Number(idx)] || '');
    return out;
  }

  function markdown(text) {
    const out = [];
    const parts = String(text || '').split('```');
    parts.forEach((part, index) => {
      if (index % 2) {
        const nl = part.indexOf('\n');
        const lang = nl >= 0 ? part.slice(0, nl).trim().slice(0, 24) : '';
        const body = (nl >= 0 ? part.slice(nl + 1) : part).replace(/\n$/, '');
        out.push(`<div class="code-wrap"><div class="code-head"><span class="code-lang">${escape(lang || 'code')}</span><button type="button" class="code-copy">Copy</button></div><pre><code>${escape(body)}</code></pre></div>`);
        return;
      }
      let listTag = '', listItems = '', quoteLines = [];
      const flushList = () => {
        if (listItems) { out.push(`<${listTag}>${listItems}</${listTag}>`); listItems = ''; listTag = ''; }
      };
      const flushQuote = () => {
        if (quoteLines.length) { out.push(`<blockquote>${quoteLines.map(l => `<p>${inline(l)}</p>`).join('')}</blockquote>`); quoteLines = []; }
      };
      for (const line of part.split('\n')) {
        const quote = line.match(/^\s*>\s?(.*)$/);
        if (quote) { flushList(); quoteLines.push(quote[1]); continue; }
        flushQuote();
        const ul = line.match(/^\s*[-*]\s+(.*)$/);
        if (ul) {
          if (listTag && listTag !== 'ul') flushList();
          listTag = 'ul';
          listItems += `<li>${inline(ul[1])}</li>`;
          continue;
        }
        const ol = line.match(/^\s*\d+[.)]\s+(.*)$/);
        if (ol) {
          if (listTag && listTag !== 'ol') flushList();
          listTag = 'ol';
          listItems += `<li>${inline(ol[1])}</li>`;
          continue;
        }
        flushList();
        if (!line.trim()) continue;
        if (/^\s*(?:---|\*\*\*|___)\s*$/.test(line)) { out.push('<hr>'); continue; }
        const heading = line.match(/^(#{1,3})\s+(.*)$/);
        if (heading) out.push(`<h${heading[1].length}>${inline(heading[2])}</h${heading[1].length}>`);
        else out.push(`<p>${inline(line)}</p>`);
      }
      flushQuote();
      flushList();
    });
    return out.join('');
  }

  const modeButtons = [];
  for (const name of MODE_LIST) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.textContent = name;
    btn.title = MODE_TITLES[name];
    btn.dataset.mode = name;
    btn.addEventListener('click', () => {
      if (mode !== name) {
        updateModes(name);
        vscode.postMessage({ type: 'mode', mode: name });
      }
    });
    modes.append(btn);
    modeButtons.push(btn);
  }

  function updateModes(next) {
    if (!MODE_LIST.includes(next)) return;
    mode = next;
    const idx = MODE_LIST.indexOf(mode);
    modePill.style.transform = `translateX(${idx * 100}%)`;
    modeButtons.forEach((btn, i) => {
      const on = i === idx;
      btn.className = on ? 'on' : '';
      btn.setAttribute('aria-pressed', on ? 'true' : 'false');
    });
  }
  updateModes('ask');

  let follow = true;
  const atBottom = () => log.scrollHeight - log.scrollTop - log.clientHeight < 44;
  const updateJump = () => {
    const show = !follow && log.scrollHeight > log.clientHeight + 24;
    jump.dataset.visible = show ? 'true' : 'false';
  };
  const toBottom = () => { log.scrollTop = log.scrollHeight; follow = true; updateJump(); };
  log.addEventListener('scroll', () => { follow = atBottom(); updateJump(); });
  jump.addEventListener('click', () => toBottom());

  function flashCopied(btn, original) {
    btn.textContent = 'Copied ✓';
    btn.classList.add('copied');
    clearTimeout(Number(btn.dataset.copyTimer || 0));
    btn.dataset.copyTimer = String(setTimeout(() => {
      btn.textContent = original;
      btn.classList.remove('copied');
    }, 1400));
  }

  function removeEmpty() {
    const empty = log.querySelector('.empty');
    if (empty) empty.remove();
  }

  function renderEmpty() {
    log.innerHTML = '';
    const box = document.createElement('div');
    box.className = 'empty';
    const sub = activeContext ? `Ready on ${activeContext.file}` : 'Open a project file to pair';
    box.innerHTML = `<div class="empty-head"><svg class="empty-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 2.5L14.35 9.65L21.5 12L14.35 14.35L12 21.5L9.65 14.35L2.5 12L9.65 9.65L12 2.5Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/><circle cx="12" cy="12" r="2" fill="currentColor"/></svg><span class="empty-title">Plasma</span></div><div class="empty-sub">${escape(sub)}</div><div class="starters"><button type="button" class="starter" data-prompt="Explain this code">Explain this code</button><button type="button" class="starter" data-prompt="Explain why this code behaves this way and reveal supporting evidence beside me.">Show me why</button><button type="button" class="starter" data-prompt="What edge cases does this code need to handle?">Check edge cases</button></div>`;
    log.append(box);
  }

  function syncContextBar() {
    ctxBar.hidden = ctxPill.hidden && !chips.childElementCount;
  }

  function renderContext(ctx) {
    activeContext = ctx && ctx.file ? ctx : null;
    if (!activeContext) {
      ctxPill.hidden = true;
    } else {
      const rangeText = activeContext.selected && activeContext.endLine > activeContext.startLine
        ? `${activeContext.startLine}–${activeContext.endLine}`
        : String(activeContext.startLine);
      ctxPill.hidden = false;
      ctxPill.dataset.selected = activeContext.selected ? 'true' : 'false';
      ctxPill.innerHTML = `<span class="ctx-dot" aria-hidden="true"></span><span>${escape(shortPath(activeContext.file))}:${rangeText}</span>`;
      ctxPill.title = `${activeContext.file}:${rangeText} · click to reveal`;
    }
    syncContextBar();
    const emptySub = log.querySelector('.empty-sub');
    if (emptySub) emptySub.textContent = activeContext ? `Ready on ${activeContext.file}` : 'Open a project file to pair';
  }

  function renderUsage(u) {
    if (!u || !u.size) { usageEl.hidden = true; return; }
    const ratio = Math.min(1, Math.max(0, u.used / u.size));
    const pct = Math.round(ratio * 100);
    usageEl.hidden = false;
    usageEl.dataset.level = pct >= 90 ? 'high' : pct >= 75 ? 'warn' : 'ok';
    usageFill.style.transform = `scaleX(${ratio.toFixed(4)})`;
    usagePct.textContent = `${pct}%`;
    const costText = u.cost && typeof u.cost.amount === 'number'
      ? ` · $${u.cost.amount.toFixed(4)} ${u.cost.currency || 'USD'}` : '';
    usageEl.title = `${formatTokens(u.used)} / ${formatTokens(u.size)} tokens (${pct}%)${costText}`;
  }

  function renderPlan(entries) {
    const items = Array.isArray(entries) ? entries : [];
    if (!items.length) { planEl.hidden = true; planList.innerHTML = ''; return; }
    planEl.hidden = false;
    const done = items.filter(i => i.status === 'completed').length;
    planCount.textContent = `${done}/${items.length}`;
    planList.innerHTML = '';
    for (const item of items) {
      const row = document.createElement('div');
      row.className = 'plan-item';
      row.dataset.status = item.status || 'pending';
      const mark = document.createElement('span');
      mark.className = 'plan-mark';
      mark.textContent = item.status === 'completed' ? '✓'
        : item.status === 'in_progress' ? '●'
          : item.status === 'cancelled' ? '–' : '○';
      const text = document.createElement('span');
      text.textContent = item.content;
      row.append(mark, text);
      planList.append(row);
    }
  }

  planToggle.addEventListener('click', () => {
    const collapsed = planEl.dataset.collapsed === 'true';
    planEl.dataset.collapsed = collapsed ? 'false' : 'true';
    planToggle.textContent = collapsed ? '▾' : '▸';
    planToggle.setAttribute('aria-expanded', collapsed ? 'true' : 'false');
  });

  function addTurn(className, who, raw) {
    removeEmpty();
    const turn = document.createElement('div');
    turn.className = 'turn ' + className;
    const label = document.createElement('div');
    label.className = 'who';
    const whoName = document.createElement('span');
    whoName.textContent = who;
    const whoMeta = document.createElement('span');
    whoMeta.className = 'who-meta';
    label.append(whoName, whoMeta);
    const body = document.createElement('div');
    body.className = 'body';
    turn.append(label, body);
    if (className === 'you') body.textContent = raw || '';
    else if (raw) body.innerHTML = markdown(raw);
    if (className === 'plasma') {
      const acts = document.createElement('div');
      acts.className = 'acts';
      const copy = document.createElement('button');
      copy.type = 'button';
      copy.textContent = 'Copy';
      copy.addEventListener('click', () => {
        vscode.postMessage({ type: 'copy', text: turn.dataset.raw || '', silent: true });
        flashCopied(copy, 'Copy');
      });
      const retry = document.createElement('button');
      retry.type = 'button';
      retry.textContent = 'Retry';
      retry.addEventListener('click', () => { if (!running) vscode.postMessage({ type: 'retry' }); });
      acts.append(copy, retry);
      turn.append(acts);
    }
    log.append(turn);
    if (follow) toBottom();
    else updateJump();
    return turn;
  }

  function ensureStreaming() {
    if (streaming) return streaming;
    const el = addTurn('plasma', 'Plasma', '');
    streaming = {
      el,
      bodyEl: el.querySelector('.body'),
      whoMetaEl: el.querySelector('.who-meta'),
      startedAt: startedAt || Date.now(),
      raw: '',
      thoughtEl: null,
      thoughtLabelEl: null,
      thoughtBodyEl: null,
      thoughtRaw: '',
      thoughtStartedAt: 0,
      thoughtUserToggled: false,
      thoughtDone: false,
      toolsEl: null,
      toolsSummaryEl: null,
      toolsListEl: null,
      toolsMap: new Map(),
      toolsOrder: [],
    };
    return streaming;
  }

  function finishThought(s) {
    if (!s?.thoughtEl || s.thoughtDone) return;
    s.thoughtDone = true;
    const dur = formatDur(Date.now() - s.thoughtStartedAt);
    s.thoughtLabelEl.removeAttribute('data-live');
    s.thoughtLabelEl.textContent = `Thought · ${dur}`;
    if (!s.thoughtUserToggled) s.thoughtEl.open = false;
  }

  function appendThought(text) {
    if (!text) return;
    const s = ensureStreaming();
    if (!s.thoughtEl) {
      const details = document.createElement('details');
      details.className = 'thought';
      details.open = true;
      const summary = document.createElement('summary');
      const chev = document.createElement('span');
      chev.className = 'chev';
      chev.setAttribute('aria-hidden', 'true');
      chev.textContent = '▸';
      const label = document.createElement('span');
      label.className = 'thought-label';
      label.dataset.live = 'true';
      label.textContent = 'Thinking…';
      summary.append(chev, label);
      summary.addEventListener('click', () => { s.thoughtUserToggled = true; });
      const body = document.createElement('div');
      body.className = 'thought-body';
      details.append(summary, body);
      s.el.insertBefore(details, s.bodyEl);
      s.thoughtEl = details;
      s.thoughtLabelEl = label;
      s.thoughtBodyEl = body;
      s.thoughtStartedAt = Date.now();
    }
    s.thoughtRaw += text;
    s.thoughtBodyEl.textContent = s.thoughtRaw;
    s.thoughtBodyEl.scrollTop = s.thoughtBodyEl.scrollHeight;
    if (follow) toBottom();
  }

  function renderToolRow(row, tool) {
    const icon = row.querySelector('.tool-icon');
    icon.innerHTML = '';
    const st = tool.status || 'in_progress';
    if (st === 'completed') {
      icon.className = 'tool-icon tool-ok';
      icon.textContent = '✓';
    } else if (st === 'failed' || st === 'cancelled') {
      icon.className = 'tool-icon tool-err';
      icon.textContent = '×';
    } else {
      icon.className = 'tool-icon';
      const spin = document.createElement('span');
      spin.className = 'tool-spin';
      icon.append(spin);
    }
    const titleEl = row.querySelector('.tool-title');
    titleEl.textContent = tool.title || tool.name || 'Tool';
    const oldBadge = row.querySelector('.tool-badge');
    if (oldBadge) oldBadge.remove();
    const oldLoc = row.querySelector('.tool-loc');
    if (oldLoc) oldLoc.remove();
    if (tool.hasDiff) {
      const badge = document.createElement('span');
      badge.className = 'tool-badge';
      badge.textContent = 'diff';
      row.append(badge);
    }
    const loc = Array.isArray(tool.locations) && tool.locations[0];
    if (loc && loc.path) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'tool-loc';
      btn.dataset.path = loc.path;
      if (loc.line) btn.dataset.line = String(loc.line);
      const label = shortPath(loc.path) + (loc.line ? `:${loc.line}` : '');
      btn.textContent = label;
      btn.title = `Open ${loc.path}${loc.line ? ':' + loc.line : ''}`;
      row.append(btn);
    }
  }

  function updateToolsSummary(s, settled) {
    if (!s?.toolsSummaryEl) return;
    const count = s.toolsOrder.length;
    const noun = count === 1 ? 'step' : 'steps';
    if (!settled) {
      const active = [...s.toolsMap.values()].filter(t => t.status === 'pending' || t.status === 'in_progress');
      s.toolsSummaryEl.textContent = active.length
        ? `${active[active.length - 1].title || active[active.length - 1].name || 'Working'} · ${count} ${noun}`
        : `Working · ${count} ${noun}`;
      return;
    }
    const names = s.toolsOrder.map(id => {
      const t = s.toolsMap.get(id);
      return t?.title || t?.name || 'step';
    });
    const preview = names.slice(0, 3).join(', ') + (names.length > 3 ? ', …' : '');
    s.toolsSummaryEl.textContent = `${count} ${noun} · ${preview}`;
  }

  function upsertTool(tool) {
    if (!tool || !tool.id) return;
    const s = ensureStreaming();
    if (!s.toolsEl) {
      const details = document.createElement('details');
      details.className = 'tools-rail';
      details.open = true;
      const summary = document.createElement('summary');
      const chev = document.createElement('span');
      chev.className = 'chev';
      chev.setAttribute('aria-hidden', 'true');
      chev.textContent = '▸';
      const label = document.createElement('span');
      label.className = 'tools-summary';
      label.textContent = 'Working';
      summary.append(chev, label);
      const list = document.createElement('div');
      list.className = 'tools-list';
      details.append(summary, list);
      s.el.insertBefore(details, s.bodyEl);
      s.toolsEl = details;
      s.toolsSummaryEl = label;
      s.toolsListEl = list;
    }
    const prev = s.toolsMap.get(tool.id);
    const merged = {
      id: tool.id,
      title: tool.title || prev?.title,
      name: tool.name || prev?.name,
      kind: tool.kind || prev?.kind,
      status: tool.status || prev?.status || 'in_progress',
      locations: tool.locations && tool.locations.length ? tool.locations : (prev?.locations || []),
      hasDiff: Boolean(tool.hasDiff || prev?.hasDiff),
      row: prev?.row,
    };
    if (!merged.row) {
      const row = document.createElement('div');
      row.className = 'tool-row';
      const icon = document.createElement('span');
      icon.className = 'tool-icon';
      const titleEl = document.createElement('span');
      titleEl.className = 'tool-title';
      row.append(icon, titleEl);
      s.toolsListEl.append(row);
      merged.row = row;
      s.toolsOrder.push(tool.id);
    }
    s.toolsMap.set(tool.id, merged);
    renderToolRow(merged.row, merged);
    updateToolsSummary(s, false);
    if (follow) toBottom();
  }

  function settleStreaming(cancelled) {
    if (!streaming) return;
    const s = streaming;
    finishThought(s);
    if (s.toolsEl) {
      for (const id of s.toolsOrder) {
        const t = s.toolsMap.get(id);
        if (t && (t.status === 'pending' || t.status === 'in_progress')) {
          t.status = cancelled ? 'cancelled' : 'completed';
          renderToolRow(t.row, t);
        }
      }
      updateToolsSummary(s, true);
      s.toolsEl.open = false;
    }
    if (s.startedAt) s.whoMetaEl.textContent = formatDur(Date.now() - s.startedAt);
    streaming = null;
  }

  function renderTurn(turn) {
    const el = addTurn(turn.role === 'user' ? 'you' : 'plasma', turn.role === 'user' ? 'You' : 'Plasma', turn.content);
    el.dataset.raw = turn.content;
    return el;
  }

  function note(text) {
    const empty = log.querySelector('.empty');
    if (empty) {
      let el = empty.querySelector('.empty-note');
      if (!el) {
        el = document.createElement('div');
        el.className = 'empty-note';
        empty.append(el);
      }
      el.textContent = text;
      return;
    }
    const el = document.createElement('div');
    el.className = 'note';
    el.textContent = text;
    log.append(el);
    if (follow) toBottom();
    else updateJump();
  }

  function addNotice(n) {
    if (!n || !n.title) return;
    removeEmpty();
    const el = document.createElement('div');
    el.className = 'notice';
    el.dataset.severity = n.severity || 'info';
    const title = document.createElement('div');
    title.className = 'notice-title';
    title.textContent = n.title;
    el.append(title);
    if (n.description) {
      const desc = document.createElement('div');
      desc.className = 'notice-desc';
      desc.textContent = n.description;
      el.append(desc);
    }
    log.append(el);
    if (follow) toBottom();
    else updateJump();
  }

  function updateClock() {
    if (!running || !startedAt) {
      elapsedEl.hidden = true;
      return;
    }
    elapsedEl.hidden = false;
    elapsedEl.textContent = formatDur(Date.now() - startedAt);
    if (streaming && streaming.thoughtEl && !streaming.thoughtDone && streaming.thoughtStartedAt) {
      streaming.thoughtLabelEl.textContent = `Thinking… ${formatDur(Date.now() - streaming.thoughtStartedAt)}`;
    }
  }

  function renderChrome(state) {
    running = !!state.running;
    document.body.dataset.running = running ? 'true' : 'false';
    document.body.dataset.error = state.hasError ? 'true' : 'false';
    status.textContent = state.status || 'Ready';
    stop.hidden = !running;
    sendBtn.disabled = running;
    $('new').disabled = running;
    $('attach').disabled = running || (state.attached || []).length >= 3;
    if (running) {
      if (!startedAt) startedAt = state.startedAt || Date.now();
      updateClock();
      if (!timerId) timerId = setInterval(updateClock, 100);
    } else {
      startedAt = 0;
      if (timerId) { clearInterval(timerId); timerId = 0; }
      elapsedEl.hidden = true;
    }
    if (state.mode) updateModes(state.mode);
    model.textContent = state.info && (state.info.model || state.info.effort)
      ? [state.info.model ? state.info.model.split('/').pop() : '', state.info.effort].filter(Boolean).join(' · ')
      : 'Model';
    model.title = state.info && state.info.model
      ? `${state.info.model}${state.info.effort ? ' (' + state.info.effort + ')' : ''}`
      : 'Model and reasoning effort';
    if ('context' in state) renderContext(state.context);
    if ('usage' in state) renderUsage(state.usage);
    if ('plan' in state) renderPlan(state.plan);
    chips.innerHTML = '';
    for (const item of state.attached || []) {
      const chip = document.createElement('span');
      chip.className = 'chip';
      const name = document.createElement('b');
      name.textContent = shortPath(item.path);
      name.title = item.path + (item.note ? ` (${item.note})` : '');
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = '×';
      remove.title = 'Remove ' + item.path;
      remove.addEventListener('click', () => vscode.postMessage({ type: 'detach', path: item.path }));
      chip.append(name, remove);
      chips.append(chip);
    }
    syncContextBar();
    if (Array.isArray(state.commands)) commands = state.commands;
    if (!running) input.focus();
  }

  function resizeInput() {
    input.style.height = 'auto';
    input.style.height = Math.min(input.scrollHeight, 168) + 'px';
  }

  function matches(query) {
    const clean = query.slice(1).split(/\s/)[0].toLowerCase();
    return commands.filter(([name]) => name.startsWith(clean));
  }

  let selected = 0;
  function closeMenu() {
    menu.dataset.open = 'false';
    menu.dataset.count = '0';
    menu.innerHTML = '';
  }

  function drawMenu() {
    const value = input.value;
    const suggestions = value.startsWith('/') && !value.includes('\n') && !/^\S+\s\S/.test(value) ? matches(value) : [];
    if (!suggestions.length) { closeMenu(); return; }
    menu.innerHTML = '';
    selected = Math.min(selected, Math.max(suggestions.length - 1, 0));
    suggestions.forEach(([name, description], index) => {
      const button = document.createElement('button');
      button.type = 'button';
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
    menu.dataset.open = 'true';
  }

  function complete(name) {
    input.value = '/' + name + ' ';
    closeMenu();
    resizeInput();
    input.focus();
  }

  function submitText(raw) {
    const text = String(raw || '').trim();
    if (!text) return;
    if (running && !text.startsWith('/')) { note('Stop the current reply first.'); return; }
    if (!history.includes(text)) history.push(text);
    historyIndex = -1;
    draft = '';
    input.value = '';
    closeMenu();
    resizeInput();
    vscode.postMessage({ type: 'send', text });
  }

  function submit() { submitText(input.value); }

  input.addEventListener('input', () => { selected = 0; drawMenu(); resizeInput(); });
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
      if (event.key === 'Escape') { event.preventDefault(); closeMenu(); return; }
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
      resizeInput();
      return;
    }
    if (event.key === 'Escape' && running) { event.preventDefault(); vscode.postMessage({ type: 'stop' }); return; }
    if (event.key === 'Enter' && !event.shiftKey) { event.preventDefault(); submit(); }
  });
  input.addEventListener('blur', () => { if (input.value !== draft) draft = input.value; });

  log.addEventListener('click', event => {
    const copyBtn = event.target.closest('.code-copy');
    if (copyBtn) {
      const wrap = copyBtn.closest('.code-wrap');
      const code = wrap && wrap.querySelector('pre code');
      if (code) {
        vscode.postMessage({ type: 'copy', text: code.textContent || '', silent: true });
        flashCopied(copyBtn, 'Copy');
      }
      return;
    }
    const refBtn = event.target.closest('.file-ref, .tool-loc');
    if (refBtn && refBtn.dataset.path) {
      const line = Number(refBtn.dataset.line || 0) || undefined;
      const endLine = Number(refBtn.dataset.end || 0) || line;
      vscode.postMessage({ type: 'openFile', path: refBtn.dataset.path, line, endLine });
      return;
    }
    const starter = event.target.closest('.starter');
    if (starter && starter.dataset.prompt) {
      submitText(starter.dataset.prompt);
    }
  });

  ctxPill.addEventListener('click', () => vscode.postMessage({ type: 'openContext' }));
  sendBtn.addEventListener('click', () => submit());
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
      case 'context':
        renderContext(data.context);
        break;
      case 'user':
        settleStreaming(false);
        renderTurn({ role: 'user', content: data.text });
        break;
      case 'thought':
        appendThought(data.text);
        break;
      case 'tool':
        upsertTool(data.tool);
        break;
      case 'chunk': {
        const s = ensureStreaming();
        finishThought(s);
        s.raw += data.text;
        s.el.dataset.raw = s.raw;
        s.bodyEl.innerHTML = markdown(s.raw);
        if (follow) toBottom();
        else updateJump();
        break;
      }
      case 'plan':
        renderPlan(data.entries);
        break;
      case 'usage':
        renderUsage(data.usage);
        break;
      case 'compaction':
        if (data.status === 'in_progress') note('Compacting conversation context…');
        else if (data.status === 'completed') note('Conversation context compacted.');
        break;
      case 'notice':
        addNotice(data.notice);
        break;
      case 'done':
        settleStreaming(false);
        break;
      case 'stopped':
        settleStreaming(true);
        break;
      case 'error': {
        const s = ensureStreaming();
        s.bodyEl.innerHTML += `<p class="err">${escape(data.text)}</p>`;
        settleStreaming(true);
        if (follow) toBottom();
        else updateJump();
        break;
      }
      case 'note':
        note(data.text);
        break;
      case 'restore':
        log.innerHTML = '';
        streaming = null;
        if (data.turns && data.turns.length) {
          for (const turn of data.turns) renderTurn(turn);
          toBottom();
        } else {
          renderEmpty();
        }
        break;
      default:
    }
  });

  vscode.postMessage({ type: 'ready' });
  input.focus();
})();
