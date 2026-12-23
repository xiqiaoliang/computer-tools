(() => {
  'use strict';

  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  const $ = (id) => document.getElementById(id);

  const els = {
    app: $('app'),
    mainView: $('main-view'),
    settingsView: $('settings-view'),
    dragbar: $('dragbar'),
    srcLang: $('src-lang'),
    tgtLang: $('tgt-lang'),
    swapBtn: $('swap-btn'),
    historyBtn: $('history-btn'),
    settingsBtn: $('settings-btn'),
    closeBtn: $('close-btn'),
    warnBanner: $('warn-banner'),
    input: $('input'),
    result: $('result'),
    status: $('status'),
    engineBadge: $('engine-badge'),
    copyBtn: $('copy-btn'),
    hotkeyHint: $('hotkey-hint'),
    toast: $('toast'),
    historyView: $('history-view'),
    historyBackBtn: $('history-back-btn'),
    historyList: $('history-list'),
    historyClearBtn: $('history-clear-btn'),
    backBtn: $('back-btn'),
    settingsWarn: $('settings-warn'),
    recTranslate: $('rec-translate'),
    recWidget: $('rec-widget'),
    targetSelect: $('target-select'),
    autostartCheck: $('autostart-check'),
    formError: $('form-error'),
    cancelBtn: $('cancel-btn'),
    saveBtn: $('save-btn'),
  };

  const TARGETS = [
    ['auto', '自动（中 ↔ 英）'],
    ['zh-CN', '中文'],
    ['en', 'English'],
    ['ja', '日本語'],
    ['ko', '한국어'],
    ['fr', 'Français'],
    ['de', 'Deutsch'],
    ['es', 'Español'],
    ['ru', 'Русский'],
  ];
  const TARGET_CODES = TARGETS.map(([code]) => code);

  const LANG_NAMES = {
    'zh-CN': '中文',
    'zh-TW': '繁體中文',
    zh: '中文',
    en: 'English',
    ja: '日本語',
    ko: '한국어',
    fr: 'Français',
    de: 'Deutsch',
    es: 'Español',
    ru: 'Русский',
  };

  const KEY_NAMES = {
    Space: 'Space',
    Enter: 'Enter',
    Tab: 'Tab',
    Backspace: 'Backspace',
    Delete: 'Delete',
    Insert: 'Insert',
    Home: 'Home',
    End: 'End',
    PageUp: 'PageUp',
    PageDown: 'PageDown',
    Comma: ',',
    Period: '.',
    Slash: '/',
    Semicolon: ';',
    Quote: "'",
    BracketLeft: '[',
    BracketRight: ']',
    Backslash: '\\',
    Minus: '-',
    Equal: '=',
    Backquote: '`',
    ArrowUp: '↑',
    ArrowDown: '↓',
    ArrowLeft: '←',
    ArrowRight: '→',
  };

  const MODIFIER_CODES = new Set([
    'ControlLeft',
    'ControlRight',
    'AltLeft',
    'AltRight',
    'ShiftLeft',
    'ShiftRight',
    'MetaLeft',
    'MetaRight',
    'OSLeft',
    'OSRight',
  ]);

  // Fallback for environments where KeyboardEvent.code is empty (some remote
  // desktop / automation tools inject keys without a physical scan code).
  const KEYCODE_CODES = {
    8: 'Backspace',
    9: 'Tab',
    13: 'Enter',
    16: 'ShiftLeft',
    17: 'ControlLeft',
    18: 'AltLeft',
    19: 'Pause',
    20: 'CapsLock',
    27: 'Escape',
    32: 'Space',
    33: 'PageUp',
    34: 'PageDown',
    35: 'End',
    36: 'Home',
    37: 'ArrowLeft',
    38: 'ArrowUp',
    39: 'ArrowRight',
    40: 'ArrowDown',
    45: 'Insert',
    46: 'Delete',
    91: 'MetaLeft',
    92: 'MetaRight',
    106: 'NumpadMultiply',
    107: 'NumpadAdd',
    109: 'NumpadSubtract',
    110: 'NumpadDecimal',
    111: 'NumpadDivide',
    144: 'NumLock',
    145: 'ScrollLock',
    186: 'Semicolon',
    187: 'Equal',
    188: 'Comma',
    189: 'Minus',
    190: 'Period',
    191: 'Slash',
    192: 'Backquote',
    219: 'BracketLeft',
    220: 'Backslash',
    221: 'BracketRight',
    222: 'Quote',
  };

  function eventCode(e) {
    if (e.code) return e.code;
    const kc = e.keyCode || e.which || 0;
    if (kc >= 65 && kc <= 90) return 'Key' + String.fromCharCode(kc);
    if (kc >= 48 && kc <= 57) return 'Digit' + String.fromCharCode(kc);
    if (kc >= 96 && kc <= 105) return 'Numpad' + (kc - 96);
    if (kc >= 112 && kc <= 135) return 'F' + (kc - 111);
    return KEYCODE_CODES[kc] || '';
  }

  // ------------------------------------------------------------------ state

  let config = null; // { hotkeys, targetLang, autostart, hotkeyErrors }
  let currentMode = 'widget'; // "translate" | "widget"
  let settingsOpen = false;
  let historyOpen = false;
  let historyItems = []; // cached list shown in the history view
  let clearTimer = null; // resets the two-step "clear history" confirmation
  let reqSeq = 0; // bumped on every translate request; stale responses are ignored
  let debounceTimer = null;
  let lastResult = null; // { text, detectedLang, targetLang, engine, truncated }
  let lastSourceText = ''; // input text that produced lastResult
  let lastRecorded = true; // whether lastResult is already in the history
  let pendingTarget = null; // target used by the latest request (for retry / swap)
  let pendingText = ''; // input text of the latest request (valid while loading)
  let pendingCopySeq = 0; // Enter pressed while translating: copy when this seq lands
  let recording = null; // { which: "translate" | "widget", label: string }
  let draft = null; // settings draft
  let toastTimer = null;
  let fitRaf = null;

  // ---------------------------------------------------------------- helpers

  function langName(code) {
    if (!code || code === 'auto') return '自动';
    if (LANG_NAMES[code]) return LANG_NAMES[code];
    const lower = String(code).toLowerCase();
    if (lower.startsWith('zh')) return lower === 'zh-tw' ? '繁體中文' : '中文';
    const base = lower.split('-')[0];
    return LANG_NAMES[base] || String(code).toUpperCase();
  }

  function targetLabel(code) {
    if (!code || code === 'auto') return '中 ↔ 英';
    return langName(code);
  }

  function keyName(code) {
    if (code.startsWith('Key')) return code.slice(3);
    if (code.startsWith('Digit')) return code.slice(5);
    if (code.startsWith('Numpad')) return 'Num' + code.slice(6);
    return KEY_NAMES[code] || code;
  }

  function fmtHotkey(hk, compact = false) {
    if (!hk) return '';
    const order = ['Ctrl', 'Alt', 'Shift', 'Meta'];
    const mods = [...hk.modifiers]
      .sort((a, b) => order.indexOf(a) - order.indexOf(b))
      .map((m) => (m === 'Meta' ? 'Win' : m));
    const parts = [...mods, keyName(hk.code)];
    return parts.join(compact ? '+' : ' + ');
  }

  function sameHotkey(a, b) {
    if (!a || !b) return false;
    const norm = (hk) => [...hk.modifiers].sort().join('+') + '|' + hk.code;
    return norm(a) === norm(b);
  }

  function showToast(msg) {
    els.toast.textContent = msg;
    els.toast.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => els.toast.classList.remove('show'), 1500);
  }

  function updateHint() {
    if (!config) return;
    const t = fmtHotkey(config.hotkeys.translate, true);
    const w = fmtHotkey(config.hotkeys.widget, true);
    els.hotkeyHint.textContent = `${t} 划词/剪贴板翻译 · ${w} 打开组件`;
  }

  function updatePlaceholder() {
    els.input.placeholder =
      currentMode === 'translate' ? '输入要翻译的文字…' : '输入或粘贴文字，自动翻译…';
  }

  function renderWarnings() {
    const errors = (config && config.hotkeyErrors) || [];
    const text = errors.join('；');
    for (const el of [els.warnBanner, els.settingsWarn]) {
      el.textContent = text;
      el.hidden = errors.length === 0;
    }
  }

  // ------------------------------------------------------------- layout sync

  function autoGrow() {
    els.input.style.height = 'auto';
    els.input.style.height = Math.min(els.input.scrollHeight, 116) + 'px';
  }

  function fit(seq = null) {
    const run = () => {
      const height = Math.ceil(els.app.getBoundingClientRect().height);
      const args = { height };
      if (seq != null) args.seq = seq;
      invoke('resize_popup', args).catch(() => {});
    };
    if (seq != null) {
      run();
      return;
    }
    if (fitRaf) cancelAnimationFrame(fitRaf);
    fitRaf = requestAnimationFrame(() => {
      fitRaf = null;
      run();
    });
  }

  // --------------------------------------------------------- result rendering

  function setLangBar(result, targetOverride = null) {
    if (result) {
      els.srcLang.textContent = langName(result.detectedLang);
      els.tgtLang.textContent = langName(result.targetLang);
    } else {
      els.srcLang.textContent = '自动';
      els.tgtLang.textContent = targetLabel(targetOverride || (config && config.targetLang) || 'auto');
    }
  }

  function resetCopyButton() {
    els.copyBtn.hidden = true;
    els.copyBtn.classList.remove('copied');
    els.copyBtn.textContent = '复制';
  }

  function setResultIdle() {
    els.result.dataset.state = 'idle';
    els.result.textContent = '';
    const span = document.createElement('span');
    span.textContent =
      currentMode === 'translate' ? '翻译结果会显示在这里' : '输入文字后自动翻译，Enter 复制译文';
    els.result.appendChild(span);
    els.engineBadge.hidden = true;
    resetCopyButton();
    els.status.textContent = '';
    els.status.hidden = true;
  }

  function setResultLoading() {
    els.result.dataset.state = 'loading';
    els.result.innerHTML =
      '<div class="skeleton"><div class="skeleton-line w90"></div><div class="skeleton-line w70"></div><div class="skeleton-line w45"></div></div>';
    els.engineBadge.hidden = true;
    resetCopyButton();
    els.status.textContent = '';
    els.status.hidden = true;
  }

  function renderSuccess(res) {
    els.result.dataset.state = 'success';
    els.result.textContent = res.text;
    els.engineBadge.hidden = false;
    els.engineBadge.textContent = res.engine;
    els.engineBadge.classList.toggle('fallback', res.engine !== 'Google');
    els.engineBadge.title = res.engine === 'Google' ? 'Google 翻译' : 'MyMemory 翻译（备用引擎）';
    lastResult = res;
    resetCopyButton();
    els.copyBtn.hidden = false;
    els.status.textContent = res.truncated ? '文本较长，已截断至前 5000 字' : '';
    els.status.hidden = !res.truncated;
  }

  function renderError(message) {
    els.result.dataset.state = 'error';
    els.result.textContent = '';
    const box = document.createElement('div');
    box.className = 'error-box';
    const text = document.createElement('div');
    text.className = 'error-text';
    text.textContent = message || '翻译失败';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'retry-btn';
    btn.textContent = '重试';
    btn.addEventListener('click', () => triggerTranslate({ target: pendingTarget }));
    box.append(text, btn);
    els.result.appendChild(box);
    els.engineBadge.hidden = true;
    resetCopyButton();
    els.status.textContent = '';
    els.status.hidden = true;
  }

  // -------------------------------------------------------------- translation

  // `record` tells the backend whether this translation should be written to the
  // history file. Typing previews pass false; explicit actions (Alt+T, swap,
  // retry) pass true. A preview becomes recorded when the user copies it
  // (copy button or Enter).
  async function runTranslate(text, target, seq, record) {
    pendingText = text;
    try {
      const res = await invoke('translate_text', { text, target, record });
      if (seq !== reqSeq) return;
      renderSuccess(res);
      lastSourceText = text;
      lastRecorded = !!record;
      setLangBar(res);
      fit();
      if (pendingCopySeq === seq) {
        // Enter was pressed while this translation was in flight.
        pendingCopySeq = 0;
        copyResult(res, text, !lastRecorded);
      }
    } catch (err) {
      if (seq !== reqSeq) return;
      if (pendingCopySeq === seq) pendingCopySeq = 0;
      lastResult = null;
      lastSourceText = '';
      lastRecorded = true;
      renderError(String(err));
      fit();
    }
  }

  function triggerTranslate({ target = null, record = true } = {}) {
    clearTimeout(debounceTimer);
    pendingCopySeq = 0;
    const text = els.input.value;
    if (!text.trim()) {
      reqSeq++;
      pendingText = '';
      lastResult = null;
      lastSourceText = '';
      lastRecorded = true;
      setResultIdle();
      setLangBar(null);
      fit();
      return 0;
    }
    pendingTarget = target;
    const seq = ++reqSeq;
    setResultLoading();
    setLangBar(null, target);
    fit();
    runTranslate(text, target, seq, record);
    return seq;
  }

  // ------------------------------------------------------------ main handlers

  function onInput() {
    autoGrow();
    clearTimeout(debounceTimer);
    pendingCopySeq = 0;
    pendingTarget = null;
    if (!els.input.value.trim()) {
      reqSeq++;
      pendingText = '';
      lastResult = null;
      lastSourceText = '';
      lastRecorded = true;
      setResultIdle();
      setLangBar(null);
      fit();
      return;
    }
    fit();
    // Live preview while typing: translated, but not written to the history.
    debounceTimer = setTimeout(() => triggerTranslate({ record: false }), 600);
  }

  function onSwap() {
    if (!lastResult || !lastResult.text) return;
    const text = lastResult.text;
    let newTarget = String(lastResult.detectedLang || '');
    if (newTarget.toLowerCase().startsWith('zh')) newTarget = 'zh-CN';
    if (!TARGET_CODES.includes(newTarget) || newTarget === 'auto') {
      newTarget = String(lastResult.targetLang || '').toLowerCase().startsWith('zh') ? 'en' : 'zh-CN';
    }

    els.input.value = text;
    autoGrow();
    els.input.focus({ preventScroll: true });
    els.input.setSelectionRange(text.length, text.length);
    triggerTranslate({ target: newTarget });

    els.swapBtn.classList.add('spinning');
    setTimeout(() => els.swapBtn.classList.remove('spinning'), 260);
  }

  // Copy a specific result to the clipboard. If `needsRecord` is true (the result
  // was only a live preview), it is also saved to history: copying means the
  // user accepted it. Shared by the 复制 button and the Enter key.
  async function copyResult(result, sourceText, needsRecord) {
    if (!result || !result.text) return;
    try {
      await invoke('copy_text', { text: result.text });
    } catch (err) {
      showToast('复制失败');
      return;
    }
    els.copyBtn.textContent = '已复制';
    els.copyBtn.classList.add('copied');
    setTimeout(() => {
      els.copyBtn.textContent = '复制';
      els.copyBtn.classList.remove('copied');
    }, 1400);

    if (needsRecord) {
      try {
        await invoke('save_history_entry', {
          text: sourceText,
          translated: result.text,
          detected: result.detectedLang,
          target: result.targetLang,
          engine: result.engine,
        });
        if (lastResult === result) lastRecorded = true;
      } catch (err) {
        /* history is best-effort, copying already succeeded */
      }
    }
  }

  function onCopy() {
    if (!lastResult || !lastResult.text) return;
    copyResult(lastResult, lastSourceText, !lastRecorded);
  }

  // Enter = copy the translation of what is currently in the input box:
  // - result already on screen for this exact text  -> copy it now
  // - translation for this exact text in flight      -> copy once it arrives
  // - otherwise (debounce pending / previous error)  -> translate now, then copy
  function copyCurrentTranslation() {
    const text = els.input.value;
    if (!text.trim()) return;
    const state = els.result.dataset.state;

    if (state === 'success' && lastResult && lastSourceText === text) {
      copyResult(lastResult, lastSourceText, !lastRecorded);
      return;
    }
    if (state === 'loading' && pendingText === text) {
      pendingCopySeq = reqSeq;
      return;
    }
    const seq = triggerTranslate({ record: true });
    if (seq) pendingCopySeq = seq;
  }

  function focusInput(selectAll, snapshot = '') {
    const apply = () => {
      if (settingsOpen) return;
      if (els.mainView.hidden) return;
      if (document.activeElement !== els.input) {
        els.input.focus({ preventScroll: true });
      }
      if (els.input.value !== snapshot) return; // user already started typing
      const len = els.input.value.length;
      if (selectAll) els.input.setSelectionRange(0, len);
      else els.input.setSelectionRange(len, len);
    };
    apply();
    setTimeout(apply, 40);
    setTimeout(apply, 150);
  }

  // ----------------------------------------------------------------- settings

  function collectModifiers(e) {
    const mods = [];
    if (e.ctrlKey) mods.push('Ctrl');
    if (e.altKey) mods.push('Alt');
    if (e.shiftKey) mods.push('Shift');
    if (e.metaKey) mods.push('Meta');
    return mods;
  }

  function renderSettings() {
    if (!draft) return;
    els.recTranslate.textContent =
      recording && recording.which === 'translate'
        ? recording.label
        : fmtHotkey(draft.hotkeys.translate, false);
    els.recWidget.textContent =
      recording && recording.which === 'widget'
        ? recording.label
        : fmtHotkey(draft.hotkeys.widget, false);
    els.recTranslate.classList.toggle('recording', !!recording && recording.which === 'translate');
    els.recWidget.classList.toggle('recording', !!recording && recording.which === 'widget');

    if (els.targetSelect.options.length !== TARGETS.length) {
      els.targetSelect.textContent = '';
      for (const [code, label] of TARGETS) {
        const opt = document.createElement('option');
        opt.value = code;
        opt.textContent = label;
        els.targetSelect.appendChild(opt);
      }
    }
    els.targetSelect.value = draft.targetLang;
    els.autostartCheck.checked = !!draft.autostart;
    renderWarnings();
  }

  function openSettings(seq = null) {
    settingsOpen = true;
    historyOpen = false;
    recording = null;
    if (config) {
      draft = JSON.parse(
        JSON.stringify({
          hotkeys: config.hotkeys,
          targetLang: config.targetLang,
          autostart: config.autostart,
        })
      );
    } else {
      draft = null;
    }
    els.mainView.hidden = true;
    els.historyView.hidden = true;
    els.settingsView.hidden = false;
    els.formError.textContent = '';
    renderSettings();
    if (document.activeElement && document.activeElement.blur) document.activeElement.blur();
    if (seq != null) fit(seq);
    else fit();
  }

  function closeSubViews() {
    settingsOpen = false;
    historyOpen = false;
    recording = null;
    els.settingsView.hidden = true;
    els.historyView.hidden = true;
    els.mainView.hidden = false;
    resetClearButton();
  }

  function cancelRecordingState() {
    if (!recording) return Promise.resolve();
    recording = null;
    return invoke('set_recording', { active: false }).catch(() => {});
  }

  async function closeSettings() {
    await cancelRecordingState();
    closeSubViews();
    draft = null;
    fit();
    if (lastResult) setLangBar(lastResult);
    else setLangBar(null);
    setTimeout(() => focusInput(false, els.input.value), 20);
  }

  function startRecording(which) {
    if (!draft) return;
    recording = { which, label: '请按下组合键…' };
    els.formError.textContent = '';
    invoke('set_recording', { active: true }).catch(() => {});
    renderSettings();
  }

  function handleRecordKey(e) {
    e.preventDefault();
    e.stopPropagation();
    if (!recording || !draft) return;
    const which = recording.which;
    const code = eventCode(e);

    if (code === 'Escape') {
      cancelRecordingState().then(() => {
        renderSettings();
        fit();
      });
      return;
    }

    if (!code) {
      els.formError.textContent = '无法识别这个按键，请换一个组合键';
      return;
    }

    if (MODIFIER_CODES.has(code)) {
      const mods = collectModifiers(e);
      recording.label = mods.length ? mods.join(' + ') + ' + …' : '请按下组合键…';
      renderSettings();
      return;
    }

    const mods = collectModifiers(e);
    if (!mods.includes('Ctrl') && !mods.includes('Alt')) {
      recording = null;
      invoke('set_recording', { active: false }).catch(() => {});
      els.formError.textContent = '快捷键至少需要包含 Ctrl 或 Alt';
      renderSettings();
      return;
    }

    const candidate = { modifiers: mods, code };
    const other = which === 'translate' ? 'widget' : 'translate';
    if (sameHotkey(candidate, draft.hotkeys[other])) {
      els.formError.textContent = '这个组合键已经分配给另一个操作';
      return;
    }

    draft.hotkeys[which] = candidate;
    recording = null;
    els.formError.textContent = '';
    invoke('set_recording', { active: false }).catch(() => {});
    renderSettings();
    fit();
  }

  async function saveSettings() {
    if (!draft) return;
    els.formError.textContent = '';
    await cancelRecordingState();
    els.saveBtn.disabled = true;
    try {
      const view = await invoke('save_config', { input: draft });
      config = view;
      draft = null;
      updateHint();
      renderWarnings();
      closeSubViews();
      if (!lastResult) setLangBar(null);
      fit();
      showToast('设置已保存');
      setTimeout(() => focusInput(false, els.input.value), 20);
    } catch (err) {
      els.formError.textContent = String(err || '保存失败');
      fit();
    } finally {
      els.saveBtn.disabled = false;
    }
  }

  // ------------------------------------------------------------------ history

  function formatTime(ms) {
    const d = new Date(ms);
    if (Number.isNaN(d.getTime())) return '';
    const pad = (n) => String(n).padStart(2, '0');
    const now = new Date();
    const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
    if (d.toDateString() === now.toDateString()) return `今天 ${hm}`;
    if (d.getFullYear() === now.getFullYear()) return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${hm}`;
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${hm}`;
  }

  function resetClearButton() {
    clearTimeout(clearTimer);
    clearTimer = null;
    if (!els.historyClearBtn) return;
    els.historyClearBtn.classList.remove('danger');
    els.historyClearBtn.textContent = '清空';
  }

  function renderHistory(items) {
    const list = els.historyList;
    const prevScroll = list.scrollTop;
    list.textContent = '';
    resetClearButton();
    els.historyClearBtn.hidden = items.length === 0;

    if (items.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'history-empty';
      empty.innerHTML =
        '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l3 2"/></svg><div>还没有翻译记录</div><div class="history-empty-sub">翻译成功后会自动保存在这里</div>';
      list.appendChild(empty);
      return;
    }

    const frag = document.createDocumentFragment();
    for (const item of items) {
      const row = document.createElement('div');
      row.className = 'history-item';
      row.dataset.id = item.id;

      const texts = document.createElement('div');
      texts.className = 'history-texts';
      const src = document.createElement('div');
      src.className = 'history-source';
      src.textContent = item.sourceText;
      const tgt = document.createElement('div');
      tgt.className = 'history-target';
      tgt.textContent = item.translatedText;
      const meta = document.createElement('div');
      meta.className = 'history-meta';
      meta.textContent = `${formatTime(item.createdAt)} · ${langName(item.detectedLang)} → ${langName(item.targetLang)} · ${item.engine}`;
      texts.append(src, tgt, meta);

      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'history-del';
      del.title = '删除这条记录';
      del.setAttribute('aria-label', '删除这条记录');
      del.innerHTML =
        '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18" /><path d="m6 6 12 12" /></svg>';
      del.addEventListener('click', async (ev) => {
        ev.stopPropagation();
        try {
          historyItems = await invoke('delete_history', { id: item.id });
          renderHistory(historyItems);
          fit();
        } catch (err) {
          showToast('删除失败');
        }
      });

      row.append(texts, del);
      row.addEventListener('click', () => applyHistoryEntry(item));
      frag.appendChild(row);
    }
    list.appendChild(frag);
    list.scrollTop = prevScroll;
  }

  async function openHistory() {
    historyOpen = true;
    resetClearButton();
    els.mainView.hidden = true;
    els.settingsView.hidden = true;
    els.historyView.hidden = false;
    els.historyList.textContent = '';
    els.historyClearBtn.hidden = true;
    const loading = document.createElement('div');
    loading.className = 'history-empty';
    loading.textContent = '加载中…';
    els.historyList.appendChild(loading);
    fit();
    try {
      historyItems = await invoke('get_history');
    } catch (err) {
      historyItems = [];
    }
    if (!historyOpen) return;
    renderHistory(historyItems);
    fit();
  }

  function closeHistory() {
    if (!historyOpen) return;
    historyOpen = false;
    resetClearButton();
    els.historyView.hidden = true;
    els.mainView.hidden = false;
    fit();
    setTimeout(() => focusInput(false, els.input.value), 20);
  }

  function applyHistoryEntry(entry) {
    historyOpen = false;
    resetClearButton();
    els.historyView.hidden = true;
    els.mainView.hidden = false;
    clearTimeout(debounceTimer);
    currentMode = 'translate';
    updatePlaceholder();
    els.input.value = entry.sourceText;
    autoGrow();
    els.input.scrollTop = 0;
    reqSeq++;
    pendingTarget = null;
    pendingCopySeq = 0;
    pendingText = '';
    lastResult = null;
    const res = {
      text: entry.translatedText,
      detectedLang: entry.detectedLang,
      targetLang: entry.targetLang,
      engine: entry.engine,
      truncated: false,
    };
    renderSuccess(res);
    lastSourceText = entry.sourceText;
    lastRecorded = true;
    setLangBar(res);
    fit();
    setTimeout(() => focusInput(false, entry.sourceText), 20);
  }

  async function onClearHistory() {
    if (historyItems.length === 0) return;
    if (!els.historyClearBtn.classList.contains('danger')) {
      els.historyClearBtn.classList.add('danger');
      els.historyClearBtn.textContent = '确认清空？';
      clearTimeout(clearTimer);
      clearTimer = setTimeout(resetClearButton, 3000);
      return;
    }
    resetClearButton();
    try {
      await invoke('clear_history');
      historyItems = [];
      renderHistory(historyItems);
      fit();
      showToast('历史已清空');
    } catch (err) {
      showToast('清空失败');
    }
  }

  // ------------------------------------------------------------- show events

  function focusSettings() {
    // Nothing is editable by default; blur the textarea so Enter doesn't translate.
    if (document.activeElement && document.activeElement.blur) document.activeElement.blur();
  }

  function handleShow(p) {
    clearTimeout(debounceTimer);
    if (recording) {
      recording = null;
      invoke('set_recording', { active: false }).catch(() => {});
    }
    if (p.mode === 'settings') {
      openSettings(p.seq);
      focusSettings();
      return;
    }

    closeSubViews();
    draft = null;

    currentMode = p.mode === 'translate' ? 'translate' : 'widget';
    const text = typeof p.text === 'string' ? p.text : '';
    els.input.value = text;
    autoGrow();
    updatePlaceholder();
    lastResult = null;
    lastSourceText = '';
    lastRecorded = true;
    pendingTarget = null;
    pendingCopySeq = 0;
    pendingText = '';
    els.input.scrollTop = 0;

    const seq = ++reqSeq;
    if (p.autoTranslate && text.trim()) {
      // Triggered by Alt+T (selection / clipboard): a committed translation.
      setResultLoading();
      setLangBar(null);
      fit(p.seq);
      runTranslate(text, null, seq, true);
    } else {
      setResultIdle();
      setLangBar(null);
      fit(p.seq);
    }
    focusInput(p.mode === 'widget', text);
  }

  // ---------------------------------------------------------------- listeners

  window.addEventListener(
    'keydown',
    (e) => {
      if (recording) {
        handleRecordKey(e);
        return;
      }
      if (e.isComposing || e.keyCode === 229) return;

      if (e.key === 'Escape') {
        e.preventDefault();
        if (settingsOpen) closeSettings();
        else if (historyOpen) closeHistory();
        else invoke('hide_popup').catch(() => {});
        return;
      }

      if (settingsOpen || historyOpen) return;

      if (e.key === 'Enter' && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
        if (e.target === els.input || e.target === document.body) {
          e.preventDefault();
          copyCurrentTranslation();
        }
      }
    },
    true
  );

  window.addEventListener('blur', () => {
    // The backend hides the popup on blur; just drop local transient state.
    if (recording) {
      recording = null;
      if (settingsOpen) renderSettings();
    }
    if (historyOpen) resetClearButton();
  });

  els.input.addEventListener('input', onInput);
  els.swapBtn.addEventListener('click', onSwap);
  els.copyBtn.addEventListener('click', onCopy);
  els.closeBtn.addEventListener('click', () => invoke('hide_popup').catch(() => {}));
  els.settingsBtn.addEventListener('click', () => openSettings());
  els.historyBtn.addEventListener('click', openHistory);
  els.historyBackBtn.addEventListener('click', closeHistory);
  els.historyClearBtn.addEventListener('click', onClearHistory);

  els.dragbar.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return;
    if (e.target.closest && e.target.closest('button')) return;
    invoke('start_drag').catch(() => {});
  });

  els.backBtn.addEventListener('click', closeSettings);
  els.cancelBtn.addEventListener('click', closeSettings);
  els.saveBtn.addEventListener('click', saveSettings);

  els.recTranslate.addEventListener('click', () => startRecording('translate'));
  els.recWidget.addEventListener('click', () => startRecording('widget'));

  els.targetSelect.addEventListener('change', () => {
    if (draft) draft.targetLang = els.targetSelect.value;
  });
  els.autostartCheck.addEventListener('change', () => {
    if (draft) draft.autostart = els.autostartCheck.checked;
  });

  // -------------------------------------------------------------------- boot

  (async () => {
    try {
      await listen('qt://show', (event) => handleShow(event.payload || {}));
    } catch (err) {
      console.error('listen failed', err);
    }
    try {
      config = await invoke('frontend_ready');
    } catch (err) {
      config = {
        hotkeys: {
          translate: { modifiers: ['Alt'], code: 'KeyT' },
          widget: { modifiers: ['Alt', 'Shift'], code: 'KeyT' },
        },
        targetLang: 'auto',
        autostart: false,
        hotkeyErrors: [],
      };
    }
    updateHint();
    updatePlaceholder();
    renderWarnings();
    setLangBar(null);
    setResultIdle();
    fit();
  })();
})();
