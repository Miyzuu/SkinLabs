const POWER_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2v10"/><path d="M18.4 6.6a9 9 0 1 1-12.77.04"/></svg>';
const SPIN_SVG = '<svg class="spin" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-6.219-8.56"/></svg>';
const SUN_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/></svg>';
const MOON_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/></svg>';
const WARN_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><path d="M12 9v4"/><path d="M12 17h.01"/></svg>';
const GEAR_SVG = document.querySelector('#settingsBtn svg').outerHTML;
const BACK_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m12 19-7-7 7-7"/><path d="M19 12H5"/></svg>';
const TRASH_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/></svg>';

let state = null;
let activeFilter = 'all';
let statusFilter = 'all';
let activeChampion = null; // the one chosen in Champion Skin ('': the mods without a champion)
let championsScroll = 0; // where the list of champions was left
let localProblems = []; // { text, details } of what this page asked for
let localImporting = false;
let localPicking = false;
let deleteTarget = null;
let checkingContainers = false; // asked for in the settings
let renderedGridKey = '';
let coverTurn = 0; // in the address of the pictures: the browser would show the ones it has
const freshCovers = () => { coverTurn += 1; renderedGridKey = ''; };
const rendered = {}; // what `banners`, `messages` and `championGroup` show
const dismissed = new Set(); // texts the user dismissed
let updating = false; // the new version is being downloaded
let updateShown = ''; // the version the user was told of
const pendingToggles = new Map(); // modId -> { enabled, seq }
let toggleSeq = 0;

// Errors of this page go into the log: a few, they may repeat.
let errorsLeft = 5;
function logError(text) {
  if (errorsLeft-- > 0) api('POST', '/api/page-error', { text: String(text) }).catch(() => {});
}
window.addEventListener('error', (e) => logError(`${e.message} (${e.filename}:${e.lineno})`));
window.addEventListener('unhandledrejection', (e) => logError(e.reason?.stack || e.reason));

// What the window calls (window.rs).
window.magnolia = {};

// Window: the page has the buttons and edges of its window. Without one (`window.ipc`), it is a plain page.
if (window.ipc) {
  const ask = (what) => window.ipc.postMessage(what);
  document.documentElement.classList.add('app');
  document.querySelectorAll('[data-window]').forEach(b => { b.onclick = () => { b.blur(); ask(b.dataset.window); }; });
  document.querySelectorAll('[data-edge]').forEach(d => {
    d.onmousedown = (e) => { if (e.button === 0) { e.preventDefault(); ask('resize:' + d.dataset.edge); } };
  });
  // The title bar where WebView2 is too old for `app-region` (before 123). Newer ones move the window
  // themselves and the page never sees this.
  document.querySelector('header').onmousedown = (e) => {
    if (e.button === 0 && !e.target.closest('button')) { e.preventDefault(); ask(e.detail === 2 ? 'maximize' : 'move'); }
  };
  window.magnolia.maximized = (on) => {
    document.documentElement.classList.toggle('maximized', on);
    const b = document.querySelector('[data-window="maximize"]');
    b.title = on ? 'Restaurar' : 'Maximizar';
    b.setAttribute('aria-label', b.title);
  };
  ask('ready');
}

// Theme: the page comes with the one chosen.
function showTheme(dark) {
  document.documentElement.classList.toggle('dark', dark);
  window.ipc?.postMessage(`theme:${dark ? 'dark' : 'light'}`); // the glass behind the window
  document.getElementById('themeBtn').innerHTML = dark ? SUN_SVG : MOON_SVG;
}
// The new theme fills the window, from the button outwards.
function fillWithTheme(dark) {
  if (!document.startViewTransition || matchMedia('(prefers-reduced-motion: reduce)').matches) return showTheme(dark);
  const { left, top, width, height } = document.getElementById('themeBtn').getBoundingClientRect();
  const x = left + width / 2, y = top + height / 2;
  const far = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  document.startViewTransition(() => showTheme(dark)).ready.then(() => {
    document.documentElement.animate({ clipPath: [`circle(0 at ${x}px ${y}px)`, `circle(${far}px at ${x}px ${y}px)`] },
      { duration: 520, easing: 'cubic-bezier(.4, 0, .2, 1)', pseudoElement: '::view-transition-new(root)' });
  }).catch(() => {}); // the window was hidden meanwhile: the theme is there all the same
}
document.getElementById('themeBtn').onclick = () => {
  const dark = !document.documentElement.classList.contains('dark');
  fillWithTheme(dark);
  ask('/api/look', { dark }).catch(e => fail(e.message));
};
showTheme(document.documentElement.classList.contains('dark'));

function fmtMb(bytes) {
  return (bytes / 1048576).toFixed(1) + ' MB';
}
function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
}
// The champions whose name is not just their key with a capital letter.
const CHAMPION_NAMES = {
  aurelionsol: 'Aurelion Sol', belveth: "Bel'Veth", chogath: "Cho'Gath", drmundo: 'Dr. Mundo', jarvaniv: 'Jarvan IV',
  kaisa: "Kai'Sa", khazix: "Kha'Zix", kogmaw: "Kog'Maw", ksante: "K'Sante", leblanc: 'LeBlanc', leesin: 'Lee Sin',
  masteryi: 'Master Yi', missfortune: 'Miss Fortune', monkeyking: 'Wukong', nunu: 'Nunu & Willump', reksai: "Rek'Sai",
  renata: 'Renata Glasc', tahmkench: 'Tahm Kench', twistedfate: 'Twisted Fate', velkoz: "Vel'Koz", xinzhao: 'Xin Zhao',
};
const championName = (c) => (c ? CHAMPION_NAMES[c.toLowerCase()] || c[0].toUpperCase() + c.slice(1) : 'Outros');
const categories = () => state?.categories || [];
const TAGS = {
  skin: 'Skin', chroma: 'Croma', map: 'Mapa', ui: 'UI', hud: 'HUD', vfx: 'VFX', loading_screen: 'Carregamento', sfx: 'SFX',
  voiceover: 'Voz', announcer: 'Locutor', font: 'Fonte', misc: 'Miscelânea',
};
const catLabel = (cat) => TAGS[cat] || categories().find(c => c.key === cat)?.label || '';
// A skin is offered in the champion select, or not; the other mods are in the game, or not.
const isOn = (m) => !!(m.is_skin ? m.available : m.enabled);
const DISABLED = 'Ativação de mods desativada temporariamente.';
const cantTurnOn = (m) => state.client.disabled && !isOn(m);
const switchTitle = (m) => cantTurnOn(m) ? DISABLED : m.is_skin ? 'Mostrar na seleção de campeões' : 'Habilitar para a próxima seleção de campeões';

// What the engine says, in Portuguese. What is not listed stays as it is.
const PT = [
  [/^League of Legends is running\. Close the game first\.$/, 'A partida está aberta. Feche o jogo primeiro.'],
  [/Something went wrong inside Magnolia\. Stop the patcher to get stock files back\./, 'Algo deu errado no motor. Desligue os mods para voltar aos arquivos originais.'],
  [/Magnolia is still busy\. Try again in a moment\./, 'O SkinLabs ainda está ocupado. Tente de novo em instantes.'],
  [/^Restoring stock files…$/, 'Devolvendo os arquivos originais…'],
  [/^Patcher stopped — recorded changes restored\.$/, 'O SkinLabs restaurou as alterações registradas.'],
  [/^Patcher stopped — no pending restoration records\.$/, 'Sem restaurações pendentes no SkinLabs. Se o Vanguard exibiu um alerta, repare o LoL no Riot Client.'],
  [/^Patcher stopped — some files.*$/, 'Alguns arquivos foram ignorados. Repare o LoL no Riot Client antes de jogar.'],
  [/^Your mods were still in the game from last time.*$/, 'Os mods tinham ficado no jogo da última vez, então os arquivos originais foram devolvidos.'],
  [/^Checking containers…$/, 'Conferindo o espaço para mods…'],
  [/^The containers could not be checked.*$/, 'O espaço para mods não pôde ser conferido. A lista anterior continua valendo.'],
  [/^Checking (.+?)(?: with the mods it shares files with)?, with smaller textures \(step (\d+)\)…$/, 'Conferindo $1 com texturas menores ($2)…'],
  [/^Checking (.+?)(?: with the mods it shares files with)?…$/, 'Conferindo $1…'],
  [/^Adding (.+)…$/, 'Aplicando $1…'], [/^Removing (.+)…$/, 'Tirando $1…'], [/^(Planning|Syncing)…$/, 'Preparando…'],
  [/^Reading the game's (files|shaders)…/, 'Lendo os arquivos do jogo…'], [/^Reading (the )?installed.*…$/, 'Lendo o jogo instalado…'],
  [/^Downloading( [\d.]+ MB)?…/, 'Baixando$1…'], [/^Fetching container tables/, 'Procurando espaço para mods'],
  [/^(League folder|Game files) changed: restoring.*$/, 'O jogo mudou: devolvendo os arquivos originais…'],
  [/^Patcher on, no mod turned on\.$/, 'Ligado, mas nenhum mod está escolhido.'],
  [/^(\d+) mods? (?:is|are) in the game\.$/, 'Mods no jogo: $1.'],
  [/^The game's files could not be changed\..*$/, 'Os arquivos do jogo não puderam ser trocados. Feche o que estiver usando eles e tente de novo.'],
  [/^(.+) could not be imported\. It isn't a mod file Magnolia can read\.$/, '$1 não pôde ser adicionado: não é um mod que o SkinLabs consiga ler.'],
  [/^(.+) can't be installed: some of its files are too big.*$/, '$1 não pode ser instalado: tem arquivos grandes demais para o espaço do jogo.'],
  [/^(.+) can't be installed: it comes with its own custom shader.*$/, '$1 não pode ser instalado: traz um shader próprio que não cabe ou está incompleto.'],
  [/^(.+) can't be installed: Magnolia could not read all.*$/, '$1 não pode ser instalado agora: o SkinLabs não conseguiu ler todos os arquivos do jogo. Feche o que estiver usando eles e tente de novo.'],
  [/^(.+) can't be installed: its file is damaged or missing.*$/, '$1 não pode ser instalado: o arquivo dele está quebrado ou sumiu. Remova e adicione de novo.'],
  [/^(.+) can't be installed: the game doesn't have the skin it is for\.$/, '$1 não pode ser instalado: o jogo não tem a skin para a qual ele foi feito.'],
  [/^(.+) can't be installed: Magnolia can't place.*$/, '$1 não pode ser instalado: não dá para encaixar os arquivos dele sem quebrar outra coisa.'],
  [/^Made for an older patch\. Magnolia repairs it each time it installs it: nothing to do\./, 'Feito para um patch antigo. O SkinLabs conserta ao aplicar: não precisa fazer nada.'],
  [/^Made for an older patch\. Magnolia repairs what it can, but (\d+) parts? of it no longer works?:.*?Look for a newer version of the mod\./, 'Feito para um patch antigo. O SkinLabs conserta o que dá, mas partes que não funcionam mais: $1. Pode faltar um efeito ou uma textura. Busque uma versão nova.'],
  [/ It also names .*?: an effect may look incomplete\.$/, ' Ele também cita arquivos que nunca trouxe: um efeito pode sair incompleto.'],
  [/^(.+) was turned off, because (.+) was turned on after it and .*$/, '$1 saiu do jogo porque $2 muda a mesma coisa e foi escolhido depois.'],
  [/^(.+) was turned off: there isn't enough room for it together with (.+), which.*$/, '$1 saiu do jogo: não há espaço para ele junto com $2.'],
  [/^(.+) was turned off: there isn't enough room for it next to your other mods\..*$/, '$1 saiu do jogo: não há espaço para ele junto com os outros. Desligue um deles primeiro.'],
  [/^Combined with (.+): they change the same game files\.$/, 'Aplicado junto com $1: mudam os mesmos arquivos.'],
  [/^(\d+) containers? ready for League ([\d.]+)\.$/, 'Pronto para o LoL $2 ($1 arquivos com espaço).'],
  [/^(\d+) containers?, not checked yet\.$/, 'Ainda não conferido ($1 arquivos com espaço).'],
];
const pt = (text) => PT.reduce((t, [from, to]) => t.replace(from, to), String(text ?? ''));
const categoryOptions = (chosen) => categories()
  .map(c => `<option value="${esc(c.key)}"${c.key === chosen ? ' selected' : ''}>${esc(catLabel(c.key))}</option>`).join('');

// Per-launch token the server put in this page; every API request carries it.
const API_TOKEN = document.querySelector('meta[name="magnolia-token"]')?.content || '';
async function api(method, url, body) {
  const opts = { method, headers: { 'X-Magnolia-Token': API_TOKEN } };
  if (body !== undefined) {
    opts.headers['Content-Type'] = 'application/json';
    opts.body = JSON.stringify(body);
  }
  const res = await fetch(url, opts);
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    const why = pt(data.error || ('HTTP ' + res.status));
    throw new Error(why[0].toUpperCase() + why.slice(1));
  }
  return data;
}

function applyPendingToggles(s) {
  if (!s || !Array.isArray(s.mods) || pendingToggles.size === 0) return s;
  for (const m of s.mods) {
    const p = pendingToggles.get(m.id);
    if (p !== undefined) m[m.is_skin ? 'available' : 'enabled'] = p.enabled;
  }
  return s;
}

let pollTimer = null;
let asking = 0; // requests of `ask` under way
let answers = 0; // counts them, sent and answered
async function refresh() {
  const before = answers;
  try {
    if (!asking && !document.hidden) {
      const s = await api('GET', '/api/state');
      // Something was asked for meanwhile: its answer is newer.
      if (before === answers) {
        state = applyPendingToggles(s);
        render();
        checkReport();
        if (!railAsked) { railAsked = true; plugins('list'); }
      }
    }
  } catch (e) {
    // Asked again soon.
  }
  follow();
}

// Ask again: soon while a job runs, now and then otherwise (mods are checked in the background, and
// League starts and ends).
function follow() {
  clearTimeout(pollTimer);
  pollTimer = setTimeout(refresh, state?.job?.running || state?.client?.checking || state?.client?.hunt ? 450 : 3000);
}

// Ask the server for something, and show the state it answers with. Throws when it refused.
async function ask(url, body) {
  asking += 1;
  answers += 1;
  try {
    const res = await api('POST', url, body);
    state = applyPendingToggles(res);
    return res;
  } finally {
    asking -= 1;
    answers += 1;
    render();
    follow();
  }
}

// `ask`, with a refusal shown in the element `errorId` of a dialog, or else on the page. True when it
// was done.
async function act(url, body, errorId) {
  const inDialog = errorId && document.getElementById(errorId);
  if (inDialog) inDialog.textContent = '';
  else localProblems = [];
  try {
    await ask(url, body);
    return true;
  } catch (e) {
    if (inDialog) inDialog.textContent = e.message;
    else fail(e.message);
    return false;
  }
}

function fail(text) {
  localProblems = [{ text, details: '' }];
  render();
}

let toastTimer = null;
function toast(text) {
  const el = document.getElementById('toast');
  el.textContent = text;
  el.classList.add('open');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.remove('open'), 5000);
}

// Dialogs: one at a time. What is behind can't be reached, with the keyboard either.
let dialog = null;
let focusBefore = null;
function openDialog(id, focus) {
  closeDialog();
  focusBefore = document.activeElement;
  dialog = document.getElementById(id);
  dialog.querySelectorAll('.error').forEach(e => { e.textContent = ''; });
  dialog.classList.add('open');
  blockBehind();
  (focus || dialog.querySelector('.modal')).focus();
}
function closeDialog() {
  if (!dialog || updating) return;
  dialog.classList.remove('open');
  dialog = null;
  blockBehind();
  focusBefore?.focus();
}
function blockBehind() {
  const blocked = localImporting || !!dialog;
  document.querySelector('header').inert = blocked;
  document.querySelector('.page').inert = blocked;
}
document.querySelectorAll('[data-close]').forEach(b => { b.onclick = closeDialog; });
window.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeDialog(); });
// A click beside a dialog closes it: pressed and released there, not a selection that ends there.
let pressed = null;
window.addEventListener('mousedown', (e) => { pressed = e.target; });
window.addEventListener('mouseup', (e) => {
  if (dialog && e.button === 0 && pressed === dialog && e.target === dialog) closeDialog();
});

function render() {
  if (!state) return;
  const mods = state.mods || [];
  checkGameFiles();
  renderHealth();
  renderPatcher(mods);
  renderBanners();
  renderMessages();
  // Only an import covers the page: the mods in the game are changed in the background.
  document.getElementById('busyOverlay').classList.toggle('open', localImporting);
  blockBehind();
  document.getElementById('version').textContent = `v${state.client.version}`;
  offerUpdate();

  const filterGroup = document.getElementById('filterGroup');
  if (!filterGroup.children.length) {
    filterGroup.innerHTML = [{ key: 'all' }, ...categories()]
      .map(c => `<button class="filter-btn" data-cat="${esc(c.key)}">${esc(c.key === 'all' ? 'Todos os mods' : catLabel(c.key))}<span></span></button>`).join('');
  }
  const more = document.getElementById('moreCategories');
  const showEmpty = more.getAttribute('aria-expanded') === 'true';
  let empty = 0;
  const compact = document.getElementById('compactCategory');
  const options = [];
  for (const button of filterGroup.children) {
    const key = button.dataset.cat;
    button.classList.toggle('active', key === activeFilter);
    button.setAttribute('aria-pressed', String(key === activeFilter));
    const count = key === 'all' ? mods.length : mods.filter(m => m.category === key).length;
    button.querySelector('span').textContent = count;
    const spare = !count && key !== 'all' && key !== activeFilter;
    empty += spare;
    button.hidden = spare && !showEmpty;
    if (!spare) options.push(`<option value="${esc(key)}">${esc(button.firstChild.textContent)} (${count})</option>`);
  }
  more.hidden = !empty;
  more.title = showEmpty ? '' : 'Mostrar as categorias sem mods';
  more.firstChild.textContent = showEmpty ? 'Ver menos' : `Ver mais ${empty}`;
  const menu = options.join('');
  if (compact.dataset.menu !== menu) {
    compact.innerHTML = menu;
    compact.dataset.menu = menu;
  }

  compact.value = activeFilter;
  const search = document.getElementById('librarySearch').value.trim().toLowerCase();
  const inCategory = mods.filter(m => (activeFilter === 'all' || m.category === activeFilter)
    && (statusFilter === 'all' || (statusFilter === 'issues'
      ? m.refused || (m.outdated && !m.outdated.repaired) || m.warnings?.length
      : isOn(m) === (statusFilter === 'enabled')))
    && [m.name, m.author, m.champion].some(value => (value || '').toLowerCase().includes(search)));
  const champions = ["skin", "chroma"].includes(activeFilter) ? byChampion(inCategory) : new Map();
  if (!champions.has(activeChampion)) activeChampion = null;
  renderChampionBar(champions);
  document.getElementById('viewButtons').hidden = isGrouped(champions) && !asList() && activeChampion === null;
  const shown = champions.get(activeChampion) || inCategory;
  const available = mods.filter(m => m.is_skin && m.available).length;
  const count = document.getElementById('countText');
  count.textContent = `${state.active_count || 0} no jogo · ${available} na seleção · ${shown.length} de ${mods.length} visíveis`;
  count.title = state.patcher_active ? 'Deixe o SkinLabs aberto enquanto joga' : '';
  const suspects = state.suspects || [];
  profile('suspectNotice').hidden = !suspects.length;
  profile('suspectNotice').textContent = 'Suspeitos neste patch por aparecerem em duas ou mais quedas: ' + suspects.join(', ') + '. A causa ainda não foi confirmada. Considere desativá-los antes de jogar.';
  renderContent(shown, champions);
  if (tutorial.open) positionTutorial();
  else if (!tutorialStarted && state.settings.tutorial_seen === false && !dialog && !localImporting &&
    !state.league_running && !document.getElementById('risk').open && !profileMenu.matches(':popover-open')) {
    startTutorial();
  }
}

// The button that starts and stops the patcher and tells what it does, and the one that disables all mods.
function renderPatcher(mods) {
  const totalEnabled = mods.filter(isOn).length;
  const activeCount = state.active_count || 0;
  const patcherOn = !!state.patcher_active;
  const jobRunning = !!state.job?.running;
  const patcherBtn = document.getElementById('patcherBtn');
  const patcherIcon = document.getElementById('patcherIconWrap');
  const patcherText = document.getElementById('patcherBtnText');
  const locked = state.client.integrity_locked || state.client.quarantined;
  const disabled = state.client.disabled;
  patcherBtn.disabled = localImporting || state.league_running || jobRunning || ((locked || disabled) && !canRestore());
  const wantedIcon = jobRunning ? 'spin' : 'power';
  if (patcherIcon.dataset.icon !== wantedIcon) {
    patcherIcon.dataset.icon = wantedIcon;
    patcherIcon.innerHTML = jobRunning ? SPIN_SVG : POWER_SVG;
  }
  if (jobRunning) {
    patcherBtn.className = 'btn btn-patcher-busy';
    patcherText.textContent = pt(state.job.step || 'Syncing…');
  } else if (canRestore()) {
    patcherBtn.className = 'btn btn-patcher-on';
    patcherText.textContent = locked || disabled || !patcherOn ? 'Restaurar arquivos' : `Aplicados ao jogo (${activeCount})`;
    patcherBtn.title = 'Clique para tirar os mods e devolver os arquivos originais';
  } else {
    patcherBtn.className = 'btn btn-outline';
    patcherText.textContent = locked ? 'Mods bloqueados' : disabled ? 'Ativação desativada' : state.client.stopped ? 'Retomar na seleção' : 'Pausar mods';
    patcherBtn.title = locked ? 'Consulte Saúde do jogo para ver o alerta de integridade.' : disabled ? DISABLED : state.client.stopped ? 'Permitir apenas na próxima seleção de campeões' : 'Pausar as próximas seleções';
  }

  document.getElementById('mendAllBtn').disabled = !mods.length || state.league_running || !!state.client.checking;
  const disableAllBtn = document.getElementById('disableAllBtn');
  disableAllBtn.disabled = !totalEnabled || jobRunning || localImporting || (patcherOn && state.league_running);
}

// Write what the element `id` shows, when it changes.
function put(id, parts) {
  const html = parts.join('');
  if (html === (rendered[id] || '')) return;
  rendered[id] = html;
  document.getElementById(id).innerHTML = html;
}

// What stays until it is no longer so.
let diagnosticKey = '', fileWarnings = [];
async function checkGameFiles() {
  if (state.job?.running || state.league_running) {
    diagnosticKey = '';
    fileWarnings = [];
    return;
  }
  const key = JSON.stringify([state.settings.game_dir, state.active_count, state.client.stopped]);
  if (key === diagnosticKey) return;
  diagnosticKey = key;
  try {
    const result = await api('POST', '/api/diagnostics', {});
    if (key !== diagnosticKey) return;
    fileWarnings = result.warnings;
  } catch {
    if (key !== diagnosticKey) return;
    fileWarnings = ['Não foi possível verificar os arquivos do jogo.'];
  }
  renderBanners();
  renderHealth();
}

const healthBtn = document.getElementById('healthBtn');
const healthCheck = document.getElementById('healthCheck');
const healthRepaired = document.getElementById('healthRepaired');
const healthRefresh = document.getElementById('healthRefresh');
const healthResult = document.getElementById('healthResult');
const healthHistory = document.getElementById('healthHistory');
let healthKey = '', comparing = false, unlocking = false;

function renderHealth() {
  const locked = state.client.integrity_locked;
  const quarantined = state.client.quarantined;
  const busy = state.job?.running || state.league_running;
  const key = JSON.stringify([state.settings.game_dir, state.active_count, locked, quarantined, busy, state.state_error]);
  if (healthKey !== key) {
    healthKey = key;
    healthResult.textContent = '';
    healthResult.removeAttribute('data-status');
    document.getElementById('healthError').textContent = '';
  }
  healthBtn.disabled = false;
  healthBtn.classList.toggle('attention', !!(locked || quarantined || fileWarnings.length || state.state_error));
  if (dialog?.id !== 'healthOverlay') return;
  healthCheck.disabled = !!(comparing || busy || !state.settings.game_dir);
  healthRepaired.hidden = !(locked || quarantined);
  healthRepaired.disabled = !!(unlocking || comparing || busy);
  healthRepaired.textContent = unlocking ? 'Conferindo arquivos…' : 'Já reparei o LoL';
  const title = locked ? 'Mods bloqueados por um alerta de integridade' :
    quarantined ? 'Restauração pendente de verificação' :
    state.state_error ? 'Estado da instalação indisponível' :
    state.client.disabled ? (state.active_count ? 'Mods aplicados' : 'Ativação de mods desativada') :
    state.client.stopped ? 'Mods pausados' : state.active_count ? 'Mods aplicados' : 'Nenhum mod aplicado';
  const notes = [...fileWarnings];
  if (quarantined) notes.unshift('O SkinLabs não conseguiu confirmar a integridade de todos os arquivos. Os backups foram preservados. Repare o jogo no Riot Client e clique em Já reparei o LoL.');
  if (locked) notes.unshift('Repare o LoL pelo Riot Client e só então clique em Já reparei o LoL. A comparação abaixo não remove o bloqueio.');
  if (state.state_error) notes.push(state.state_error);
  else if (state.active_count) notes.push(`Mods ainda aplicados ao jogo (${state.active_count}). Restaure os arquivos antes de jogar.`);
  else if (state.job?.last_ok === 'Patcher stopped — recorded changes restored.') notes.push(pt(state.job.last_ok));
  if (!state.settings.game_dir) notes.push('Informe a pasta do jogo em Configurações.');
  else if (busy) notes.push('Aguarde o fim da partida ou da operação para comparar os arquivos.');
  const box = document.getElementById('healthState');
  box.classList.toggle('attention', healthBtn.classList.contains('attention'));
  const summary = '<strong>' + title + '</strong>' + notes.map(n => '<p>' + esc(n) + '</p>').join('');
  if (box.innerHTML !== summary) box.innerHTML = summary;
}

healthBtn.onclick = () => {
  openDialog('healthOverlay');
  renderHealth();
  if (!healthRefresh.disabled) healthRefresh.click();
};

healthCheck.onclick = async () => {
  const key = healthKey;
  comparing = healthCheck.disabled = true;
  diagnosticKey = '';
  checkGameFiles();
  healthResult.removeAttribute('data-status');
  healthResult.textContent = 'Calculando SHA-256 dos arquivos…';
  try {
    const result = await api('POST', '/api/integrity-check', {});
    if (key !== healthKey) return;
    const labels = { match: 'Coincide com a referência', mismatch: 'Divergente', error: 'Erro de leitura', unknown: 'Sem referência' };
    const counts = { match: 0, mismatch: 0, error: 0, unknown: 0 };
    for (const file of result.files) counts[file.status]++;
    healthResult.dataset.status = result.status;
    healthResult.innerHTML = '<strong>' + esc(labels[result.status]) + '</strong> · ' +
      new Date().toLocaleString('pt-BR') + '<p>' + esc(result.message) + '</p>' +
      `<p>Coincidem (${counts.match}) · Divergentes (${counts.mismatch}) · Erros de leitura (${counts.error}) · Sem referência (${counts.unknown})</p>` +
      (result.files.length ? `<details><summary>Arquivos e SHA-256 (${result.files.length})</summary><ul>
        ${result.files.map(file => `<li>
          <div class="health-row"><span>${esc(file.name)}</span><strong>${esc(labels[file.status])}</strong></div>
          <p>SHA-256 ${file.sha256 ? `<code>${esc(file.sha256)}</code>` : 'indisponível'}</p>
        </li>`).join('')}</ul></details>` : '');
  } catch (e) {
    if (key === healthKey) {
      healthResult.dataset.status = 'error';
      healthResult.textContent = e.message;
    }
  } finally {
    comparing = false;
    renderHealth();
  }
};

healthRepaired.onclick = async () => {
  if (!confirm('O Riot Client já terminou de reparar o LoL? O bloqueio será removido' + (state.client.disabled ? '. A ativação de mods continua desativada.' : ' e os mods continuarão pausados. Se você retomar os mods, o alerta pode voltar e sua conta pode ser banida.'))) return;
  unlocking = true;
  renderHealth();
  const done = await act('/api/repaired', {}, 'healthError');
  unlocking = false;
  renderHealth();
  if (done) toast('Bloqueio removido. ' + (state.client.disabled ? DISABLED : 'Os mods continuam pausados.'));
};

healthRefresh.onclick = async () => {
  healthRefresh.disabled = true;
  healthHistory.textContent = 'Carregando histórico…';
  try {
    const { events } = await api('POST', '/api/history', {});
    const labels = { applied: 'Aplicado', restored: 'Restaurado pelo backup', stock: 'Já igual ao backup', pending: 'Pendente', skipped: 'Ignorado' };
    function report({ session, at_unix }) {
      if (!session) return '';
      const groups = [
        ['changed', 'WADs alterados registrados'], ['restored', 'Restaurados pelo backup'],
        ['stock', 'Já iguais ao backup'], ['skipped', 'Ignorados por divergência'],
        ['pending', 'Pendentes, incluindo divergências'],
      ];
      return `<details><summary>Restauração #${esc(session.id)} · ${new Date(at_unix * 1000).toLocaleString('pt-BR')}</summary>
        <p>Resultado registrado na data acima. A restauração usou os arquivos inteiros ou trechos guardados nos backups do SkinLabs.</p>
        ${groups.map(([key, title]) => `<p><strong>${title} (${session[key].length})</strong>
          ${esc(session[key].join(', '))}</p>`).join('')}</details>`;
    }
    healthHistory.innerHTML = events.length ? '<ol>' + events.map(event => `<li>
      ${report(event)}
      <div class="health-row"><strong>${esc(event.mod_name)}</strong><span>${esc(labels[event.action])} · ${new Date(event.at_unix * 1000).toLocaleString('pt-BR')}</span></div>
      <p>${esc(event.files.join(', '))}</p></li>`).join('') + '</ol>' : 'Nenhuma alteração registrada.';
  } catch (e) {
    healthHistory.textContent = 'Histórico indisponível. ' + e.message;
  } finally {
    healthRefresh.disabled = false;
  }
};

let pauseNoticeDismissed = false;
function renderBanners() {
  const banners = [];
  if (fileWarnings.length) {
    banners.push(`<div class="banner banner-warn"><div><strong>Diagnóstico do LoL</strong><ul>${fileWarnings.map(w => '<li>' + esc(w) + '</li>').join('')}</ul>Restaure as alterações antes de jogar. Se o Vanguard alertou sobre arquivos, repare o LoL no Riot Client.</div><button class="btn btn-outline btn-xs" data-recheck>Verificar novamente</button></div>`);
  }
  // Applied mods that are not safe in a game mode the user does not play: always shown while
  // they are applied (not dismissible).
  const modeWarnings = state.mode_warnings || [];
  if (modeWarnings.length) {
    const modes = (state.unsafe_modes || []).join(' ou ') || 'os modos que você não joga';
    const items = modeWarnings.map(w => `<li>${esc(w)}</li>`).join('');
    banners.push(`<div class="banner banner-mode"><div><strong>Desligue os mods antes de jogar ${esc(modes)}.</strong> Os mods ligados quebram lá (Configurações: modos que eu jogo).<details><summary>Detalhes</summary><ul>${items}</ul></details></div></div>`);
  }
  if (state.state_error) {
    banners.push(`<div class="banner banner-error"><span>${esc(state.state_error)}</span></div>`);
  }
  const client = state.client;
  if (!client.stopped) pauseNoticeDismissed = false;
  if (client.stopped && pauseNoticeDismissed !== (client.integrity_locked ? 'lock' : 'pause')) {
    const notice = client.integrity_locked
      ? '<strong>Mods bloqueados.</strong> O jogo indicou um erro de integridade. Repare o LoL no Riot Client antes de jogar.'
      : client.disabled ? `<strong>${DISABLED}</strong> Estamos resolvendo os alertas de integridade do LoL. Suas escolhas continuam salvas.`
      : '<strong>Mods pausados.</strong> A pausa continua entre partidas e reinicializações até você clicar em Retomar na seleção. Após um alerta do Vanguard, repare o jogo pelo Riot Client e não religue os mods.';
    banners.push('<div class="banner banner-error" role="alert"><span>' + notice + '</span><button type="button" class="btn btn-ghost btn-icon" data-dismiss-pause aria-label="Fechar aviso de mods" title="Fechar aviso"><svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M4 4l8 8M12 4l-8 8"/></svg></button></div>');
  }
  if (client.plugin_problem) {
    banners.push(`<div class="banner banner-warn"><span><strong>Sem botão na seleção de campeões.</strong> ${esc(client.plugin_problem)}</span></div>`);
  }
  const hunt = client.hunt;
  if (hunt) {
    const old = findMod(hunt.id), found = findMod(hunt.found);
    const named = (m) => `<strong>${esc(m.name)}</strong>${m.version ? ` ${esc(m.version)}` : ''}`;
    const other = old && found && old.champion !== found.champion ? ` Atenção: é de ${esc(championName(found.champion))}, não de ${esc(championName(old.champion))}.` : '';
    if (old && found) banners.push(`<div class="banner banner-update"><span>Chegou ${named(found)}. Trocar pela que você tem, ${named(old)}?${other}</span><div><button class="btn btn-primary btn-xs" data-swap>Trocar</button><button class="btn btn-ghost btn-xs" data-end-search>Manter as duas</button></div></div>`);
    else if (old) banners.push(`<div class="banner banner-update"><span>${hunt.said ? esc(hunt.said) : `Buscando versão nova de ${named(old)}: baixe o arquivo na página que abriu no navegador. Ele entra aqui sozinho.`}</span><div><button class="btn btn-ghost btn-xs" data-end-search>Parar</button></div></div>`);
  }
  put('banners', banners);
}

// What the user can dismiss: problems, and what the last job has to say.
function renderMessages() {
  const jobRunning = !!state.job?.running;
  // What was dismissed is said again when it happens again.
  if (jobRunning) for (const text of dismissed) if (text !== state.patch_notice) dismissed.delete(text);
  const messages = [];
  const problems = [...localProblems, ...(state.job?.problems || [])].filter(p => !dismissed.has(p.text));
  if (problems.length) {
    const items = problems.map(p => `<p>${esc(pt(p.text))}</p>${detailsHtml(p.details)}`).join('');
    messages.push(`<div class="banner banner-error" role="alert"><div>${items}</div><button class="btn btn-ghost btn-xs" onclick="dismiss('problems')">Fechar</button></div>`);
  }
  // Game patched since the mods were applied, and what the last job has to say besides.
  const said = [...new Set([state.patch_notice, ...(state.job?.notices || []), ...(state.job?.warnings || [])])]
    .filter(w => w && !dismissed.has(w));
  if (said.length) {
    const catalog = said.filter(w => /^Container (?:check details|.*not usable)/i.test(w));
    const other = said.filter(w => !catalog.includes(w));
    const items = other.slice(0, 4).map(w => `<p>${esc(pt(w))}</p>`).join('') + (catalog.length
      ? `<details><summary>Alguns arquivos do catálogo são incompatíveis com a versão do jogo. Ver detalhes</summary>${catalog.map(w => `<p>${esc(w)}</p>`).join('')}</details>`
      : '');
    const more = other.length > 4 ? `<p>… e mais ${other.length - 4}</p>` : '';
    messages.push(`<div class="banner banner-warn"><div>${items}${more}</div><button class="btn btn-ghost btn-xs" onclick="dismiss('notes')">Fechar</button></div>`);
  }
  put('messages', messages);
  if (mending !== null && !state.client.checking) {
    toast(mended(mending));
    mending = null;
  }
  if (checkingContainers && !jobRunning) {
    checkingContainers = false;
    if (!problems.length) toast(pt(state.catalog?.note || 'Conferido.'));
  }
}

// The mods by champion, in the order of their names; those without one last.
function byChampion(mods) {
  const champions = new Map();
  const order = (a, b) => !a.champion - !b.champion || championName(a.champion).localeCompare(championName(b.champion));
  for (const m of [...mods].sort(order)) {
    const c = m.champion || '';
    if (!champions.has(c)) champions.set(c, []);
    champions.get(c).push(m);
  }
  return champions;
}

// The skins are grouped by champion: a click on a champion shows its mods. Or they are all shown, with a
// filter for each champion.
const isGrouped = (champions) => champions.size > 1;
const asList = () => !!state.settings.look?.skin_list;

function renderChampionBar(champions) {
  const layoutGroup = document.getElementById('layoutGroup');
  layoutGroup.hidden = !isGrouped(champions);
  for (const b of layoutGroup.children) {
    b.classList.toggle('active', (b.dataset.layout === 'list') === asList());
    b.setAttribute('aria-pressed', String((b.dataset.layout === 'list') === asList()));
  }
  const championGroup = document.getElementById('championGroup');
  championGroup.hidden = !isGrouped(champions) || !asList();
  const championButtons = '<button class="filter-btn">Todos os campeões</button>'
    + [...champions.keys()].map(c => `<button class="filter-btn" data-champion="${esc(c)}">${esc(championName(c))}</button>`).join('');
  put('championGroup', [championButtons]);
  for (const b of championGroup.children) b.classList.toggle('active', (b.dataset.champion ?? null) === activeChampion);
}

// The champions, or the cards of the mods `shown`.
function renderContent(shown, champions) {
  // Written again only when it changes: a button pressed meanwhile stays the same button.
  const content = document.getElementById('content');
  const show = (key, html) => {
    if (key === renderedGridKey) return false;
    renderedGridKey = key;
    content.innerHTML = html();
    return true;
  };
  if (!state.mods?.length) {
    show('no mods', () => `
      <div class="empty">
        <h3>Nenhuma skin ainda</h3>
        <p>Clique em Adicionar skin e escolha arquivos <code>.fantome</code> ou <code>.modpkg</code>.</p>
        <button class="btn btn-primary" style="margin-top:0.35rem" onclick="triggerImport()">Adicionar skin</button>
      </div>`);
    return;
  }
  if (shown.length === 0) {
    show(`none in ${activeFilter}`, () => `
      <div class="empty">
        <h3>Nenhum mod encontrado</h3>
        <p>Experimente outro filtro ou termo de busca.</p>
      </div>`);
    return;
  }

  if (isGrouped(champions) && !asList() && activeChampion === null) {
    const tiles = [...champions].map(([c, itsMods]) => renderChampion(c, itsMods)).join('');
    show(tiles, () => `<div class="champions">${tiles}</div>`);
    return;
  }

  // The same cards as before are changed in place, which keeps the switches moving smoothly.
  const head = asList() || activeChampion === null ? ''
    : `<div class="champion-head"><button class="btn btn-ghost btn-xs" data-back>${BACK_SVG}Voltar</button><h3>${esc(championName(activeChampion))}</h3></div>`;
  const gridKey = head + JSON.stringify(shown.map(m => [m.id, !!m.has_thumb, m.name, m.category, m.champion]));
  if (!show(gridKey, () => `${head}<div class="grid">${shown.map(renderCard).join('')}</div>`)) {
    shown.forEach(updateCard);
  }
}

// Change the card of `m` in place.
function updateCard(m) {
  const card = document.querySelector(`.card[data-mod-id="${CSS.escape(m.id)}"]`);
  if (!card) return;
  card.classList.toggle('enabled', isOn(m));
  const sw = card.querySelector('.switch');
  if (sw) {
    sw.setAttribute('aria-checked', String(isOn(m)));
    sw.setAttribute('aria-disabled', String(cantTurnOn(m)));
    sw.title = switchTitle(m);
  }
  const dot = card.querySelector('.live-dot');
  if (dot) dot.style.display = m.applied ? '' : 'none';
  // Rebuilt only when its content changes (keeps an open popover open).
  const slot = card.querySelector('.card-warn-slot');
  const badge = cardBadge(m);
  if (slot && slot.badge !== badge) {
    slot.badge = badge;
    slot.innerHTML = badge;
  }
}

// Files an applied mod was installed without (not referenced by any BIN and unable to stay in
// their stock slot, or paths this patch does not have).
function skipCount(m) {
  return m.applied && Array.isArray(m.skipped) ? m.skipped.length : 0;
}
// `<wad>:<path or hash>: <reason>` -> the file name, or '' for a bare hash.
function shortFileLabel(entry) {
  const label = String(entry).split(': ')[0];
  const base = label.split('/').pop().split(':').pop().trim();
  return /^[0-9a-f]{16}$/i.test(base) ? '' : base;
}
function skipNotice(m) {
  const n = skipCount(m);
  if (!n) return '';
  const names = [...new Set(m.skipped.map(shortFileLabel).filter(Boolean))];
  const shown = names.slice(0, 3);
  const rest = n - shown.length;
  const list = shown.length ? ` (${shown.join(', ')}${rest > 0 ? ` +${rest}` : ''})` : '';
  return `Aplicado sem ${n} arquivo${n === 1 ? '' : 's'}${list}: nesses, fica o original do jogo.`;
}
const detailsHtml = (details) => details
  ? `<details class="details"><summary>Detalhes</summary><p>${esc(details)}</p></details>` : '';
// The badge of a card: why the mod can't be installed, that it is outdated, or what may look different in the
// game.
function cardBadge(m) {
  const notes = m.warnings || [];
  const pill = (kind, label, name, text) => `<span class="card-warn-wrap"><button type="button" class="card-warn ${kind}" aria-label="${name}: ${esc(m.name)}">${kind === 'repaired' ? '' : WARN_SVG}<span>${label}</span></button><div class="card-warn-pop" role="tooltip">${text}</div></span>`;
  const list = notes.length ? `<div class="card-warn-head">${WARN_SVG}<span>Aplicado com avisos</span></div><ul>${notes.map(w => `<li>${esc(pt(w))}</li>`).join('')}</ul>` : '';
  if (m.refused) return pill('refused', 'Quebrada', 'Não pode ser instalada', esc(pt(m.refused.text)));
  const old = m.outdated ? `<p>${esc(pt(m.outdated.text))}</p>` : '';
  if (m.outdated && !m.outdated.repaired) return pill('', 'Desatualizada', 'Desatualizada', old + list);
  if (notes.length) return pill('', String(notes.length), `${notes.length} aviso${notes.length === 1 ? '' : 's'}`, old + list);
  return old && pill('repaired', 'Consertada', 'Consertada', old);
}
// Everything there is to say about a mod, for its settings.
function modNotes(m) {
  const refused = m.refused ? `<li class="refused">${esc(pt(m.refused.text))}${detailsHtml(m.refused.details)}</li>` : '';
  return refused + [m.outdated?.text, ...(m.warnings || []), skipNotice(m), ...(m.notes || [])].filter(Boolean).map(w => `<li>${esc(pt(w))}</li>`).join('');
}

function renderChampion(c, itsMods) {
  const on = itsMods.filter(isOn).length;
  const withPicture = itsMods.find(m => m.has_thumb);
  const picture = c ? `/champion/${encodeURIComponent(c)}`
    : withPicture && `/api/thumb/${encodeURIComponent(withPicture.id)}?v=${coverTurn}`;
  return `
    <button class="champion ${on ? 'enabled' : ''}" data-champion="${esc(c)}">
      <span class="champion-face">${esc(championName(c).slice(0, 2))}${picture ? `<img src="${picture}" alt="" draggable="false" onerror="this.remove()" />` : ''}</span>
      <span class="champion-name">${esc(championName(c))}</span>
      <span class="champion-count">${itsMods.length} skin${itsMods.length === 1 ? '' : 's'}${on ? ` · <b>${on} na seleção</b>` : ''}</span>
    </button>`;
}

function renderCard(m) {
  const subParts = [];
  if (m.champion) subParts.push(championName(m.champion));
  if (m.author) subParts.push('por ' + m.author);
  else subParts.push(fmtMb(m.file_size));

  const preview = m.has_thumb
    ? `<img src="/api/thumb/${encodeURIComponent(m.id)}?v=${coverTurn}" alt="" draggable="false" />`
    : `<div class="card-placeholder"><div class="glyph">${esc((m.champion || m.name || '?').slice(0, 2))}</div><div style="font-size:0.72rem">${esc(fmtMb(m.file_size))}</div></div>`;

  return `
    <div class="card ${isOn(m) ? 'enabled' : ''}" data-mod-id="${esc(m.id)}">
      <div class="card-preview">
        ${preview}
        <span class="card-badge" data-tag="${esc(m.category)}">${esc(catLabel(m.category))}</span>
        ${m.champion ? `<img class="card-champion" src="/champion/${encodeURIComponent(m.champion)}" alt="${esc(championName(m.champion))}" title="${esc(championName(m.champion))}" draggable="false" onerror="this.remove()" />` : ''}
        <button class="card-del" title="Remover" aria-label="Remover ${esc(m.name)}" onclick="askDelete('${esc(m.id)}')">${TRASH_SVG}</button>
      </div>
      <div class="card-footer">
        <div class="card-meta">
          <div class="card-title" title="${esc(m.name)}">${esc(m.name)}</div>
          <div class="card-sub">
            <span class="live-dot" title="Está no jogo agora" style="${m.applied ? '' : 'display:none'}"></span>
            <span class="card-warn-slot">${cardBadge(m)}</span>
            <span class="card-sub-text" title="${esc(subParts.join(' · '))}">${esc(subParts.join(' · '))}</span>
          </div>
        </div>
        <button class="btn btn-ghost btn-icon card-gear" title="Ajustes, conserto e versão nova" aria-label="Ajustes de ${esc(m.name)}" onclick="openModSettings('${esc(m.id)}')">${GEAR_SVG}</button>
        <button class="switch" role="switch" aria-checked="${isOn(m)}" aria-disabled="${cantTurnOn(m)}" title="${switchTitle(m)}" aria-label="${m.is_skin ? 'Mostrar na seleção' : 'Habilitar'} ${esc(m.name)}" onclick="toggleMod('${esc(m.id)}')">
          <span class="switch-thumb"></span>
        </button>
      </div>
    </div>`;
}

document.getElementById('banners').addEventListener('click', async (e) => {
  if (e.target.closest('[data-dismiss-pause]')) {
    pauseNoticeDismissed = state.client.integrity_locked ? 'lock' : 'pause';
    renderBanners();
    return;
  }
  if (e.target.closest('[data-recheck]')) { diagnosticKey = ''; checkGameFiles(); }
  if (e.target.closest('[data-end-search]')) act('/api/end-search');
  if (e.target.closest('[data-swap]')) {
    const { id, found } = state.client.hunt;
    if (await act('/api/replace', { old: id, new: found })) act('/api/end-search');
  }
});

// A new version of SkinLabs: told once, when nothing else is open. It is put in place once the window is closed,
// and opens again by itself.
function offerUpdate() {
  if (tutorial.open) return;
  const update = state.update;
  if (!update || update.version === updateShown || dialog || localImporting || state.league_running || document.getElementById('risk').open) return;
  updateShown = update.version;
  document.getElementById('updateVersion').textContent = update.version;
  document.getElementById('updateCurrent').textContent = state.client.version;
  document.getElementById('updateNow').textContent = update.can_install ? 'Atualizar agora' : 'Abrir página da versão';
  document.getElementById('updateNews').hidden = !update.can_install;
  openDialog('updateOverlay', document.getElementById('updateNow'));
}
const openRelease = () => api('POST', '/api/open-release').catch(e => fail(e.message));
document.getElementById('updateNews').onclick = openRelease;
document.getElementById('updateNow').onclick = async (e) => {
  if (!state.update.can_install) { openRelease(); closeDialog(); return; }
  const button = e.currentTarget;
  const buttons = document.querySelectorAll('#updateOverlay button');
  updating = true;
  buttons.forEach(b => { b.disabled = true; });
  button.innerHTML = `${SPIN_SVG}Baixando…`;
  const done = await act('/api/update', undefined, 'updateError');
  updating = false;
  buttons.forEach(b => { b.disabled = false; });
  button.textContent = done ? 'Reiniciando…' : 'Tentar de novo';
  if (done) window.ipc?.postMessage('quit');
};
window.dismiss = (which) => {
  const job = state?.job || {};
  const texts = which === 'problems'
    ? [...localProblems, ...(job.problems || [])].map(p => p.text)
    : [state?.patch_notice, ...(job.notices || []), ...(job.warnings || [])];
  texts.filter(Boolean).forEach(t => dismissed.add(t));
  if (which === 'problems') localProblems = [];
  render();
};

// Ask for the category of the mods just imported, and what to do with other versions of them
// (`added`: { id, earlier }).
const findMod = (id) => state?.mods?.find(m => m.id === id);
function askCategories(added) {
  const rows = added.filter(a => findMod(a.id));
  if (!rows.length) return;
  document.getElementById('categoryTitle').textContent = rows.length > 1 ? 'Quais são os tipos?' : 'Qual é o tipo?';
  document.getElementById('newMods').innerHTML = rows.map(({ id, earlier }) => {
    const m = findMod(id);
    const other = findMod(earlier) ? `<div class="new-mod earlier"><span>Você já tem outra versão deste mod.</span><button class="btn btn-outline btn-xs" onclick="replaceEarlier('${esc(earlier)}', '${esc(id)}', this)">Trocar por esta</button></div>` : '';
    return `<div class="new-mod"><span title="${esc(m.name)}">${esc(m.name)}</span><select class="input" data-id="${esc(id)}" aria-label="Tipo de ${esc(m.name)}" onchange="setCategory(this)">${categoryOptions(m.category)}</select></div>${other}`;
  }).join('');
  openDialog('categoryOverlay');
}
window.setCategory = async (select) => {
  const id = select.dataset.id;
  await act('/api/mod', { id, category: select.value }, 'categoryError');
  select.value = findMod(id)?.category || 'misc';
};
window.replaceEarlier = async (old, id, button) => {
  button.disabled = true;
  const done = await act('/api/replace', { old, new: id }, 'categoryError');
  button.disabled = false;
  if (!done) return;
  button.closest('.new-mod').innerHTML = '<span>A outra versão foi trocada por esta.</span>';
  const select = document.querySelector(`#newMods select[data-id="${CSS.escape(id)}"]`);
  select.value = findMod(id)?.category || select.value;
};

// Settings of one mod: name and category.
const cover = document.getElementById('coverPreview');
const coverFile = document.getElementById('coverFile');
document.querySelectorAll('#coverPicker [data-source]').forEach(button => {
  button.onclick = async () => {
    try {
      await api('POST', '/api/find-cover', { source: button.dataset.source, name: document.getElementById('modName').value });
    } catch (e) { document.getElementById('modError').textContent = e.message; }
  };
});
coverFile.onchange = async () => {
  const file = coverFile.files[0];
  cover.hidden = true;
  const error = document.getElementById('modError');
  error.textContent = '';
  if (!file) return;
  try {
    if (!['image/png', 'image/jpeg', 'image/webp'].includes(file.type) || file.size > 10 * 1024 * 1024) throw Error();
    const bitmap = await createImageBitmap(file);
    if (coverFile.files[0] !== file) { bitmap.close(); return; }
    drawCover(bitmap, cover.getContext('2d'));
    cover.hidden = false;
  } catch {
    coverFile.value = '';
    error.textContent = 'Escolha uma imagem PNG, JPEG ou WebP de até 10 MB.';
  }
};
// The middle of a picture, as the square a cover is.
function drawCover(bitmap, ctx) {
  const size = Math.min(bitmap.width, bitmap.height);
  ctx.clearRect(0, 0, 240, 240);
  ctx.drawImage(bitmap, (bitmap.width - size) / 2, (bitmap.height - size) / 2, size, size, 0, 0, 240, 240);
  bitmap.close();
}
// The picture of its page becomes the cover of a mod. Without it, the one in the mod stays.
async function coverFromPage(id, url) {
  try {
    const { data } = await api('POST', '/api/page-image', { url });
    const ctx = new OffscreenCanvas(240, 240).getContext('2d');
    drawCover(await createImageBitmap(new Blob([Uint8Array.from(atob(data), c => c.charCodeAt(0))])), ctx);
    await ask('/api/mod', { id, cover: Array.from(ctx.getImageData(0, 0, 240, 240).data) });
    freshCovers();
  } catch (e) {
    logError(`cover from the page: ${e.message}`);
  }
}
let editTarget = null;
window.openModSettings = (id) => {
  const m = findMod(id);
  if (!m) return;
  editTarget = m;
  coverFile.value = '';
  cover.hidden = true;
  document.getElementById('modName').value = m.name;
  document.getElementById('modCategory').innerHTML = categoryOptions(m.category);
  const notes = modNotes(m);
  document.getElementById('modNotes').innerHTML = notes;
  document.getElementById('modNotesField').style.display = notes ? '' : 'none';
  openDialog('modOverlay', document.getElementById('modName'));
};
document.getElementById('modForm').onsubmit = async (e) => {
  e.preventDefault();
  const body = { id: editTarget.id, name: document.getElementById('modName').value, category: document.getElementById('modCategory').value };
  if (coverFile.files.length && cover.hidden) return;
  if (!cover.hidden) body.cover = Array.from(cover.getContext('2d').getImageData(0, 0, 240, 240).data);
  if (await act('/api/mod', body, 'modError')) {
    closeDialog();
    if (body.cover) { freshCovers(); render(); }
  }
};

window.toggleMod = async (id) => {
  const m = findMod(id);
  if (!m) return;
  if (cantTurnOn(m)) return toast(DISABLED);
  const enabled = !isOn(m);
  if (enabled && m.category !== 'skin' && !confirm('Este mod pode provocar um alerta de integridade do Vanguard. Isso também pode ocorrer com skins personalizadas. Habilitar para a próxima seleção?')) return;
  const seq = ++toggleSeq;
  pendingToggles.set(id, { enabled, seq });
  applyPendingToggles(state);
  render();
  await (m.is_skin ? act('/api/offer', { id, available: enabled }) : act('/api/toggle', { id, enabled }));
  if (pendingToggles.get(id)?.seq === seq) pendingToggles.delete(id);
  refresh();
};

// Look at mods again and mend them: `mending` is the id of one, or '' for all, until that is done.
let mending = null;
async function mend(id, errorId) {
  if (!await act('/api/mend', id ? { id } : {}, errorId)) return;
  mending = id;
  closeDialog();
  render();
}
function mended(id) {
  if (id) {
    const m = findMod(id);
    if (!m) return '';
    if (m.refused) return pt(m.refused.text);
    if (m.outdated) return m.outdated.repaired ? `${m.name}: consertada.` : `${m.name}: consertei o que dava. Busque uma versão nova para o resto.`;
    return `${m.name}: nenhum problema.`;
  }
  const count = (is) => state.mods.filter(is).length;
  return `Consertadas: ${count(m => !m.refused && m.outdated?.repaired)} · Precisam de versão nova: ${count(m => !m.refused && m.outdated && !m.outdated.repaired)} · Quebradas: ${count(m => m.refused)}`;
}
document.getElementById('mendAllBtn').onclick = () => mend('');
document.getElementById('modMend').onclick = () => mend(editTarget.id, 'modError');
document.getElementById('modNewer').onclick = async () => {
  if (await act('/api/find-newer', { id: editTarget.id }, 'modError')) closeDialog();
};

async function importPaths(paths, source = 'paths', url, image) {
  if (localImporting || (source === 'paths' && !paths?.length)) return;
  document.querySelector('#busyOverlay .busy-title').textContent = source === 'link' || source === 'page' ? 'Baixando e verificando com o Defender…' : 'Adicionando…';
  localImporting = true;
  localProblems = [];
  render();
  let imported = { new: [], already: [], problems: [] };
  try {
    imported = (await ask('/api/import-' + source, { paths, url })).imported;
  } catch (e) {
    imported.problems.push({ text: e.message, details: '' });
  }
  if (image && imported.new.length === 1) await coverFromPage(imported.new[0].id, image);
  localImporting = false;
  if (source === 'link' && imported.problems.length) {
    render();
    openDialog('importOverlay', sourceUrl);
    sourceUrl.setAttribute('aria-invalid', 'true');
    sourceError.textContent = imported.problems.map(p => pt(p.text)).join(' ');
    sourceSubmit.textContent = 'Tentar novamente';
    return;
  }
  localProblems = imported.problems;
  render();
  const n = imported.already.length;
  if (imported.new.length) toast(`${imported.new.length} mod(s) adicionado(s) à biblioteca.`);
  if (n === 1) toast(`Você já tem "${imported.already[0]}".`);
  if (n > 1) toast(`Você já tem ${n} destes mods.`);
  askCategories(imported.new);
}

const sourceUrl = document.getElementById('sourceUrl');
const sourceError = document.getElementById('sourceError');
const sourceSubmit = document.getElementById('sourceSubmit');
function clearSourceError() {
  sourceUrl.removeAttribute('aria-invalid');
  sourceError.textContent = '';
  sourceSubmit.textContent = 'Baixar e verificar';
}
sourceUrl.oninput = clearSourceError;
window.triggerImport = () => {
  clearSourceError();
  document.getElementById('sourceForm').reset();
  openDialog('importOverlay');
};
document.getElementById('sourceForm').onsubmit = e => {
  e.preventDefault();
  closeDialog();
  const url = sourceUrl.value.trim();
  if (window.ipc && /^https:\/\/(www\.)?(runeforge\.dev|divineskins\.gg)([/?#]|$)/i.test(url) && !/\.(fantome|modpkg|zip)([?#]|$)/i.test(url)) {
    window.ipc.postMessage(`browse:${url}`);
    toast('Clique em Download na página que abriu. O mod entra aqui sozinho.');
  } else importPaths([], 'link', url);
};
// What the window with the page of a mod got (mod_page.rs).
window.magnolia.fetched = ({ path, image }) => importPaths([], 'page', path, image);
window.magnolia.notFetched = () => fail('O arquivo não era um mod, ou o download não terminou. Tente de novo na página do mod.');
document.getElementById('fromFolder').onclick = () => {
  closeDialog();
  importPaths([], 'folder');
};
document.getElementById('fromFiles').onclick = async () => {
  closeDialog();
  if (localPicking || localImporting) return;
  localPicking = true;
  try {
    const { paths } = await api('POST', '/api/pick-mods');
    importPaths(paths);
  } catch (e) {
    fail(e.message);
  } finally {
    localPicking = false;
  }
};

window.askDelete = (id) => {
  deleteTarget = findMod(id);
  if (!deleteTarget) return;
  document.getElementById('delModName').textContent = deleteTarget.name;
  openDialog('deleteOverlay');
};
document.getElementById('delConfirm').onclick = () => {
  closeDialog();
  act('/api/delete', { id: deleteTarget.id });
};

// Buttons
const profileMenu = document.getElementById('profileMenu');
profileMenu.addEventListener('click', e => {
  if (e.target.closest('button')) profileMenu.hidePopover();
}, true);
const cloudNotice = document.getElementById('cloudNotice');
const profile = id => document.getElementById(id);
let transferring = false;
let incident = '', reportBusy = false, reportSeen = false;
const reportApi = data => api('POST','/api/report',data);
async function checkReport() {
  if (!state.report_pending) reportSeen = false;
  if (!state.report_pending || reportSeen || reportBusy || state.league_running || dialog || localImporting ||
      !document.hasFocus() || document.hidden || tutorial.open || profile('risk').open || profileMenu.matches(':popover-open')) return;
  await openReport(true);
}
async function openReport(auto) {
  if (reportBusy) return;
  reportBusy = true;
  try {
    const info = state?.report_pending ? await reportApi({action:'pending'}) : {};
    if (auto && (!info.id || !document.hasFocus() || state.league_running || dialog)) return;
    incident = info.id || '';
    reportSeen = !!incident;
    profile('reportTitle').textContent = incident ? 'Partida interrompida' : 'Relatar bug';
    profile('reportPrompt').textContent = incident ? 'O jogo fechou de forma inesperada com mods aplicados. Quer relatar isso?' : 'Descreva o que aconteceu. O SkinLabs incluirá os eventos disponíveis desta sessão.';
    profile('reportDetails').hidden = !incident;
    profile('reportDetails').open = !!incident;
    profile('reportSummary').textContent = info.summary || '';
    profile('reportPath').textContent = incident ? info.folder + '/' + incident + '.zip' : '';
    profile('reportFolder').hidden = !incident;
    profile('reportLater').textContent = incident ? 'Agora não' : 'Cancelar';
    for (const key of ['reportMinute','reportError','reportActivity']) profile(key).value = '';
    profile('reportRemove').onclick();
    openDialog('reportOverlay');
  } catch (err) { if (!auto) alert(err.message); }
  finally { reportBusy = false; }
}
profile('reportBtn').onclick = () => openReport(false);
profile('reportRemove').onclick = () => {
  profile('reportImage').hidden = profile('reportRemove').hidden = true;
  profile('reportImage').removeAttribute('src');
  profile('reportFile').value = '';
};
async function reportPicture(file) {
  if (!file) return;
  try {
    if (!['image/jpeg','image/png','image/webp'].includes(file.type) || file.size > 12*1024*1024) throw Error('Use PNG, JPEG ou WebP de até 12 MB.');
    const bitmap = await createImageBitmap(file);
    const canvas = document.createElement('canvas');
    const scale = Math.min(1,1200/Math.max(bitmap.width, bitmap.height));
    canvas.width = Math.max(1,Math.round(bitmap.width*scale));
    canvas.height = Math.max(1,Math.round(bitmap.height*scale));
    canvas.getContext('2d').drawImage(bitmap,0,0,canvas.width,canvas.height);
    bitmap.close();
    const data = canvas.toDataURL('image/jpeg',.76);
    if (data.length > 900000) throw Error('Recorte a imagem para reduzir o tamanho.');
    profile('reportImage').src = data;
    profile('reportImage').hidden = profile('reportRemove').hidden = false;
  } catch (err) { profile('reportPath').textContent = err.message; }
}
profile('reportFile').onchange = e => reportPicture(e.target.files[0]);
profile('reportOverlay').onpaste = e => {
  const file = e.clipboardData.files[0];
  if (file) { e.preventDefault(); reportPicture(file); }
};
profile('reportFolder').onclick = () => reportApi({action:'folder'});
async function finishReport(action) {
  if (reportBusy) return;
  if (action === 'dismiss' && (!incident || profile('reportLater').textContent === 'Fechar')) return closeDialog();
  const photo = profile('reportImage').hidden ? '' : profile('reportImage').src.split(',')[1];
  if (action !== 'dismiss' && photo && !confirm('Confira a captura. Ela será incluída no ZIP exatamente como aparece, sem ocultar dados visíveis. Continuar?')) return;
  if (action === 'github' && !confirm('Abrir o GitHub com o resumo e o relato na URL? Revise o rascunho público antes de publicar. O ZIP fica no PC.')) return;
  reportBusy = true;
  try {
    const result = await reportApi({action,id:incident,activity:profile('reportActivity').value,
      minute:profile('reportMinute').value,error:profile('reportError').value,photo});
    if (action === 'dismiss') return closeDialog();
    profile('reportPath').textContent = 'Salvo em ' + result.path;
    profile('reportFolder').hidden = false;
    profile('reportLater').textContent = 'Fechar';
    incident = result.id;
  } catch (err) { profile('reportPath').textContent = err.message; }
  finally { reportBusy = false; }
}
profile('reportLater').onclick = () => finishReport('dismiss');
profile('reportSave').onclick = () => finishReport('save');
profile('reportGit').onclick = () => finishReport('github');
let driveEmail = '';
async function showAccount(account) {
  driveEmail = account.email || '';
  profile('profileState').textContent = driveEmail ? 'Conectado:' : 'Perfil local';
  profile('profileEmail').textContent = driveEmail || 'Google desconectado';
  profile('accountName').textContent = driveEmail || 'Perfil local';
  for (const avatar of document.querySelectorAll('.avatar')) {
    avatar.hidden = !driveEmail && !!avatar.closest('#profileBtn');
    const initial = driveEmail ? driveEmail[0].toUpperCase() : 'SL';
    avatar.textContent = initial;
    if (account.photo && driveEmail) {
      const img = new Image();
      img.alt = '';
      img.referrerPolicy = 'no-referrer';
      img.onerror = () => img.replaceWith(initial);
      img.src = account.photo;
      avatar.replaceChildren(img);
    }
  }
  profile('accountStatus').textContent = driveEmail ? 'Drive conectado. Só enviamos arquivos quando você pedir.'
    : account.reconnect ? 'Não foi possível reconectar. Confira a internet ou entre novamente.' : 'Seu acervo fica neste computador. O backup é opcional.';
  profile('googleLogin').hidden = !!driveEmail;
  profile('googleLogin').disabled = !account.googleReady;
  profile('driveUnavailable').hidden = !!account.googleReady || !!driveEmail;
  profile('unlinkAccount').hidden = !account.saved && !driveEmail;
  profile('driveControls').hidden = !driveEmail;
  profile('accountFolder').hidden = !!account.googleReady;
  profile('scheduleControls').hidden = !driveEmail && !account.days;
  profile('backupDays').value = String(account.days || 0);
  profile('backupStatus').textContent = account.days
    ? (account.failed ? 'Falha no último envio. Nova tentativa em ' : 'Próxima cópia em ') + new Date(account.next * 1000).toLocaleString('pt-BR') + ', com o app aberto e fora de partida.'
    : 'Apenas backups manuais. Desativar não apaga cópias anteriores.';
  if (account.days && driveEmail) profile('accountStatus').textContent = 'Backup automático ativo nesta conta.';
  const versions = profile('driveVersions');
  versions.replaceChildren();
  profile('pullCloud').disabled = true;
  if (!driveEmail || profile('paneProfile').hidden) return;
  const {files} = await api('POST', '/api/cloud', {action:'list'});
  for (const f of files) versions.add(new Option(new Date(f.createdTime).toLocaleString('pt-BR') + ' · ' + (Number(f.size)/1048576).toFixed(1) + ' MB', f.id));
  if (!files.length) versions.add(new Option('Nenhuma cópia disponível', ''));
  profile('pullCloud').disabled = !files.length;
}
async function accountAction(action) {
  if (transferring) return;
  const days = Number(profile('backupDays').value);
  if (action === 'schedule' && days && !confirm('Enviar a biblioteca para o Drive de ' + driveEmail + ' a cada ' + days + ' dia(s)? Cada envio cria uma nova cópia.')) return;
  if (action === 'pull' && state?.patcher_active) {
    cloudNotice.textContent = 'Desligue os mods antes de restaurar a biblioteca.';
    return;
  }
  if (action === 'push' && (!driveEmail || !confirm('Criar uma nova cópia da biblioteca no Google Drive de ' + driveEmail + '?'))) return;
  if (action === 'pull' && !confirm('Adicionar os mods desta cópia e aplicar as capas e preferências salvas? Os outros mods locais serão mantidos.')) return;
  transferring = true;
  cloudNotice.textContent = ({google:'Autorize no navegador e volte ao SkinLabs.', push:'Enviando a biblioteca…', pull:'Baixando e verificando os arquivos…'})[action] || '';
  try {
    let result = await api('POST', '/api/cloud', {action, id:profile('driveVersions').value,
      days, email: ['push','pull','schedule'].includes(action) ? driveEmail : undefined});
    cloudNotice.textContent = '';
    if (result.done) {
      if (action === 'pull') {
        renderedGridKey = '';
        await refresh();
        showTheme(state.settings.look.dark);
      }
      result = await api('POST','/api/cloud',{action:'status'});
      cloudNotice.textContent = action === 'push' ? 'Backup verificado no Google Drive.' : 'Biblioteca restaurada. Confira os mods antes de ligar.';
    }
    await showAccount(result);
    if (action === 'schedule') cloudNotice.textContent = days ? 'Frequência salva.' : 'Backup automático desativado.';
  } catch (err) {
    cloudNotice.textContent = err.message;
  } finally { transferring = false; }
}
for (const [id, action] of Object.entries({ applySchedule:'schedule', googleLogin:'google', accountFolder:'folder', unlinkAccount:'unlink', pushCloud:'push', pullCloud:'pull' })) {
  profile(id).onclick = () => accountAction(action);
}
document.getElementById('importBtn').onclick = window.triggerImport;
document.getElementById('librarySearch').oninput = () => { activeChampion = null; render(); };
document.getElementById('reloadBtn').onclick = refresh;
document.getElementById('folderBtn').onclick = () => api('POST', '/api/open-folder').catch(() => {});
document.getElementById('disableAllBtn').onclick = () => {
  const total = state.mods.filter(isOn).length;
  document.getElementById('disableDescription').textContent =
    `${total} de ${state.mods.length} itens serão desabilitados, inclusive os que estão fora do filtro. As skins sairão da seleção. Os arquivos serão mantidos.`;
  openDialog('disableOverlay', document.getElementById('disableCancel'));
};
document.getElementById('disableConfirm').onclick = () => {
  closeDialog();
  if (!document.getElementById('disableAllBtn').disabled) act('/api/disable-all');
};
function canRestore() {
  return state.patcher_active || state.active_count > 0 || !!state.state_error;
}
document.getElementById('patcherBtn').onclick = () => {
  if (!state) return;
  if (canRestore()) return act('/api/patcher/stop');
  if (state.client.integrity_locked || state.client.quarantined) return;
  if (!state.client.stopped) return act('/api/patcher/stop');
  act('/api/patcher/start');
};

// Between cards and rows, each mod on the screen moves to its new place, one after the other: its picture flies
// ahead, its name follows, and the rest fades from one shape to the other. The card itself is drawn by the style
// sheet meanwhile: a picture of it would be stretched.
let lastMove = null;
function showAs(rows) {
  const content = document.getElementById('content');
  const change = () => content.classList.toggle('rows', rows);
  if (content.classList.contains('rows') === rows) return;
  if (!document.startViewTransition || matchMedia('(prefers-reduced-motion: reduce)').matches) return void change();
  const parts = { mod: '', rest: '.card-footer', pic: '.card-preview', name: '.card-title' };
  const each = (card, set) => Object.entries(parts).forEach(([kind, inside]) => set((inside ? card.querySelector(inside) : card).style, kind));
  const cards = [...content.querySelectorAll('.card')];
  const clear = () => cards.forEach(c => each(c, (style) => { style.viewTransitionName = style.viewTransitionClass = ''; }));
  const moving = new Set();
  const nameSeen = () => cards.forEach((c, i) => {
    const { top, bottom } = c.getBoundingClientRect();
    if (bottom < 0 || top > innerHeight) return;
    moving.add(i);
    each(c, (style, kind) => { style.viewTransitionName = `${kind}-${i}`; style.viewTransitionClass = kind; });
  });
  clear();
  nameSeen();
  // The header stays over the cards that move below it.
  document.documentElement.classList.add('moving');
  const move = lastMove = document.startViewTransition(() => { change(); nameSeen(); });
  move.ready.then(() => {
    const order = [...moving].sort((a, b) => rows ? a - b : b - a);
    const after = { mod: 0, pic: 20, name: 60, rest: 90 };
    for (const a of document.getAnimations()) {
      const [, kind, i] = /^::view-transition.*\((mod|rest|pic|name)-(\d+)\)$/.exec(a.effect.pseudoElement || '') || [];
      if (kind) a.effect.updateTiming({ delay: after[kind] + Math.min(order.indexOf(+i) * 28, 260) });
    }
  }).catch(() => {}); // the window was hidden, or the view changed again meanwhile
  move.finished.finally(() => {
    if (move !== lastMove) return;
    document.documentElement.classList.remove('moving');
    clear();
  });
}

// Category filters
for (const id of ['statusFilters', 'viewButtons']) {
  const group = document.getElementById(id);
  group.onclick = e => {
    const choice = e.target.closest('button');
    if (!choice) return;
    for (const item of group.children) {
      item.classList.toggle('active', item === choice);
      item.setAttribute('aria-pressed', String(item === choice));
    }
    if (choice.dataset.view) {
      showAs(choice.dataset.view === 'rows');
    } else {
      statusFilter = choice.dataset.status;
      activeChampion = null;
      render();
    }
  };
}
document.getElementById('moreCategories').onclick = e => {
  const button = e.currentTarget;
  button.setAttribute('aria-expanded', String(button.getAttribute('aria-expanded') !== 'true'));
  const group = document.getElementById('filterGroup');
  group.classList.add('unfolding');
  clearTimeout(group.folding);
  group.folding = setTimeout(() => group.classList.remove('unfolding'), 600);
  render();
};
document.getElementById('compactCategory').onchange = e => {
  activeFilter = e.target.value;
  activeChampion = null;
  render();
};
document.getElementById('filterGroup').onclick = (e) => {
  const btn = e.target.closest('.filter-btn');
  if (!btn) return;
  activeFilter = btn.dataset.cat;
  activeChampion = null;
  render();
};
document.getElementById('championGroup').onclick = (e) => {
  const btn = e.target.closest('.filter-btn');
  if (!btn) return;
  activeChampion = btn.dataset.champion ?? null;
  render();
};
document.getElementById('layoutGroup').onclick = (e) => {
  const btn = e.target.closest('.filter-btn');
  if (!btn) return;
  const skin_list = btn.dataset.layout === 'list';
  state.settings.look.skin_list = skin_list;
  activeChampion = null;
  render();
  ask('/api/look', { skin_list }).catch(e => fail(e.message));
};
// Open a champion, or go back to all of them.
document.getElementById('content').onclick = (e) => {
  const tile = e.target.closest('[data-champion]');
  if (!tile && !e.target.closest('[data-back]')) return;
  const page = document.querySelector('.page');
  if (tile) championsScroll = page.scrollTop;
  activeChampion = tile ? tile.dataset.champion : null;
  render();
  page.scrollTop = tile ? 0 : championsScroll;
};

// The tabs: the library, and the plugins of the League client.
const pluginPart = id => document.getElementById('plugins' + id);
document.getElementById('tabs').onclick = e => {
  const tab = e.target.closest('button')?.dataset.tab;
  if (!tab) return;
  showArea(tab);
};
function showArea(tab) {
  for (const b of document.querySelectorAll('[data-tab]')) {
    b.classList.toggle('active', b.dataset.tab === tab);
    b.setAttribute('aria-pressed', String(b.dataset.tab === tab));
  }
  const inPlugins = tab === 'plugins';
  document.getElementById('libraryTab').hidden = inPlugins;
  pluginPart('Tab').hidden = !inPlugins;
  for (const id of ['folderBtn', 'importBtn']) document.getElementById(id).hidden = inPlugins;
  document.querySelector('.page').scrollTop = 0;
  if (inPlugins) plugins('list');
}
let pluginState = null;
let pluginsBusy = false;
let railAsked = false; // the plugins, for the list beside the library
const railNames = new Set(); // what that list shows: once on, a plugin stays there to be turned on again
const setSwitch = (el, on) => el.setAttribute('aria-checked', String(on));
/** Ask for `what`, then show the plugins as they are. True when it was done. */
async function plugins(what, more) {
  if (pluginsBusy) return false;
  pluginsBusy = true;
  let done = true;
  pluginPart('Error').textContent = '';
  try {
    pluginState = await api('POST', '/api/plugins', { do: what, ...more });
  } catch (e) {
    pluginPart('Error').textContent = e.message;
    if (what === 'toggle' && pluginPart('Tab').hidden) toast(e.message);
    done = false;
  }
  pluginsBusy = false;
  if (pluginState) showPlugins(pluginState);
  return done;
}
function showPlugins(p) {
  setSwitch(pluginPart('Power'), p.active);
  pluginPart('Status').textContent = p.active ? 'Ligado pelo SkinLabs.'
    : p.other ? 'O Pengu Loader instalado está em uso, e esta aba já controla os plugins dele. Ligue para o SkinLabs assumir o lugar dele, com cópia dos plugins.'
      : 'Desligado. O Windows pede permissão de administrador para ligar.';
  document.querySelectorAll('[data-option]').forEach(b => setSwitch(b, p.options[b.dataset.option]));
  pluginPart('Restart').disabled = !p.running;
  const on = p.plugins.filter(x => x.enabled).length;
  pluginPart('Count').textContent = `${p.plugins.length} disponíveis · ${on} ligados · mudanças valem quando o cliente reinicia`;
  showRailPlugins(p.plugins, on);
  const focused = pluginPart('List').contains(document.activeElement) && document.activeElement.dataset.plugin;
  pluginPart('List').innerHTML = p.plugins.map(x => {
    const by = x.author ? (x.author.includes('#') ? x.author : '@' + x.author) : x.link ? 'Site' : '';
    return `<div class="plugin"><div>${esc(x.name)}</div>${x.link ? `<button class="plugin-by" data-link="${esc(x.name)}" title="Abrir o site do plugin">${esc(by)}</button>` : `<span class="plugin-by">${esc(by)}</span>`}
      <button class="switch" role="switch" aria-checked="${x.enabled}" aria-label="${esc(x.name)}" data-plugin="${esc(x.name)}"><span class="switch-thumb"></span></button></div>`;
  }).join('') || '<p>Nenhum plugin na pasta.</p>';
  if (focused) [...pluginPart('List').querySelectorAll('[data-plugin]')].find(b => b.dataset.plugin === focused)?.focus();
}
// Beside the library: the plugins that are on, only to turn off and on. All the rest is in their tab.
function showRailPlugins(all, on) {
  const list = document.getElementById('railList');
  const before = railNames.size;
  all.filter(x => x.enabled).forEach(x => railNames.add(x.name));
  const shown = all.filter(x => railNames.has(x.name));
  document.getElementById('railPlugins').hidden = !shown.length;
  document.getElementById('railCount').textContent = on;
  if (railNames.size !== before || shown.length !== list.children.length) {
    list.innerHTML = shown.map(x => `<div class="rail-plugin"><span title="${esc(x.name)}">${esc(x.name.replace(/\.js$/, ''))}</span><button class="switch" role="switch" aria-label="${esc(x.name)}" title="Vale quando o cliente do LoL reiniciar" data-plugin="${esc(x.name)}"><span class="switch-thumb"></span></button></div>`).join('');
  }
  shown.forEach((x, i) => setSwitch(list.children[i].lastElementChild, x.enabled));
}
document.getElementById('railManage').onclick = () => document.querySelector('[data-tab="plugins"]').click();
const isChecked = el => el.getAttribute('aria-checked') === 'true';
function restartClient(why) {
  if (pluginState?.running && confirm(`${why}Reiniciar o cliente do LoL agora? A janela dele fecha e abre de novo. Não faça isso durante a seleção de campeões.`)) plugins('restart');
}
pluginPart('Power').onclick = async () => {
  if (!pluginState || !await plugins('power', { on: !pluginState.active })) return;
  refresh();
  restartClient('Pronto. ');
};
pluginPart('Restart').onclick = () => restartClient('');
pluginPart('Folder').onclick = () => plugins('folder');
pluginPart('Reload').onclick = () => plugins('list');
pluginPart('About').onclick = () => plugins('about');
pluginPart('Options').onclick = e => {
  const b = e.target.closest('[data-option]');
  if (b) plugins('option', { name: b.dataset.option, on: !isChecked(b) });
};
document.getElementById('railList').onclick = pluginPart('List').onclick = e => {
  const b = e.target.closest('button');
  if (b?.dataset.link) plugins('link', { name: b.dataset.link });
  else if (b) plugins('toggle', { name: b.dataset.plugin, on: !isChecked(b) });
};

// Settings dialog
function fillSettings() {
  if (!state) return;
  document.getElementById('gameDirInput').value = state.settings.game_dir || '';
  document.getElementById('localeInput').value = state.settings.locale || '';
  document.getElementById('catalogNote').textContent = pt(state.catalog?.note);
  const modes = state.settings.modes || [];
  document.getElementById('modesList').innerHTML = modes.length
    ? modes.map(m => `<label><input type="checkbox" data-mode="${esc(m.key)}" ${m.played ? 'checked' : ''}/><span>${esc(m.key === 'map453' ? 'Eventos' : m.label)}</span></label>`).join('')
    : '<span class="hint">O jogo instalado não pôde ser lido.</span>';
  document.getElementById('reduceTextures').checked = !!state.settings.allow_reduced_textures;
  document.getElementById('hideLocked').checked = !!state.settings.look.hide_locked;
  document.getElementById('appVersion').textContent = state.client.version;
  document.getElementById('catalogRefresh').disabled = !!state.job?.running;
  showSettingsTab(settingsTabs[0]);
}
function openSettings() {
  fillSettings();
  openDialog('settingsOverlay');
}
// The tabs of the settings: with the mouse, or the arrows once one has the focus.
const settingsTabs = [...document.querySelectorAll('#settingsTabs [role=tab]')];
function showSettingsTab(tab) {
  if (tab.id === 'tabProfile') accountAction('status');
  for (const t of settingsTabs) {
    t.classList.toggle('active', t === tab);
    t.setAttribute('aria-selected', String(t === tab));
    t.tabIndex = t === tab ? 0 : -1;
    document.getElementById(t.getAttribute('aria-controls')).hidden = t !== tab;
  }
}
settingsTabs.forEach((tab, i) => {
  tab.onclick = () => showSettingsTab(tab);
  tab.onkeydown = (e) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    const next = settingsTabs[(i + step + settingsTabs.length) % settingsTabs.length];
    showSettingsTab(next);
    next.focus();
  };
});
document.getElementById('settingsBtn').onclick = openSettings;
document.getElementById('browseGameDir').onclick = async () => {
  try {
    const { dir } = await api('POST', '/api/browse-game-dir');
    if (dir) document.getElementById('gameDirInput').value = dir;
  } catch (e) {
    document.getElementById('settingsError').textContent = e.message;
  }
};
document.getElementById('openLog').onclick = () => api('POST', '/api/open-log').catch(() => {});
// Re-check the container catalog against the install (progress shows in the patcher button).
document.getElementById('catalogRefresh').onclick = async () => {
  if (!await act('/api/catalog/refresh', { deep: document.getElementById('catalogDeep').checked }, 'settingsError')) return;
  closeDialog();
  checkingContainers = true;
  render();
};
document.getElementById('checkUpdate').onclick = async (e) => {
  const button = e.currentTarget;
  button.disabled = true;
  if (await act('/api/check-update', undefined, 'settingsError')) {
    closeDialog();
    updateShown = '';
    if (state.update) offerUpdate();
    else toast(`Você já tem a versão mais nova (${state.client.version}).`);
  }
  button.disabled = false;
};
document.getElementById('settingsSave').onclick = async (e) => {
  const button = e.currentTarget;
  const game_dir = document.getElementById('gameDirInput').value.trim();
  const locale = document.getElementById('localeInput').value.trim();
  const body = {
    game_dir,
    locale,
    allow_reduced_textures: document.getElementById('reduceTextures').checked,
  };
  const boxes = [...document.querySelectorAll('#modesList input[data-mode]')];
  if (boxes.length) body.played_modes = boxes.filter(b => b.checked).map(b => b.dataset.mode);
  button.disabled = true;
  const hide_locked = document.getElementById('hideLocked').checked;
  if (await act('/api/look', { hide_locked }, 'settingsError') && await act('/api/settings', body, 'settingsError')) closeDialog();
  button.disabled = false;
};

// Files dragged over the window and dropped on it: the window says so, with their paths.
window.magnolia.dragging = (active) => {
  if (tutorial.open) return;
  document.getElementById('dragOverlay').classList.toggle('open', active && !localImporting);
};
window.magnolia.dropped = (paths) => {
  document.getElementById('dragOverlay').classList.remove('open');
  if (tutorial.open) return;
  importPaths(paths);
};

// A read-only tour. The native dialog keeps the highlighted controls inert.
const tutorial = document.getElementById('tutorial');
const tutorialCard = document.getElementById('tutorialCard');
const tutorialNext = document.getElementById('tutorialNext');
const tutorialBack = document.getElementById('tutorialBack');
let tutorialSteps = [
  ['Primeiros passos', '', 'Sua primeira skin no LoL',
    'Vamos conferir o jogo, importar uma skin da comunidade e encontrá-la na seleção de campeões. O destaque rosa mostra onde agir depois do tutorial.',
    'O guia não instala nada. Use as setas para navegar ou Esc para pular. Mods não autorizados podem resultar em banimento.'],
  ['Preparação', '#profileBtn', 'Abra as configurações',
    'Clique no ícone de perfil, no alto à direita, e escolha Configurações. A aba Jogo reúne a pasta do LoL e os modos que você joga.',
    'Faça a configuração fora de uma partida. Se o LoL estiver aberto, deixe apenas o cliente no saguão.'],
  ['Preparação', '#paneGame .input-row', 'Confira a pasta do jogo',
    'Em Jogo, use Procurar para apontar para a pasta Game da instalação do League of Legends. Ela deve conter a pasta DATA com a subpasta FINAL.',
    'Marque os modos que você joga e clique em Salvar. O SkinLabs só confere os mods para os modos marcados.'],
  ['Biblioteca', '#importBtn', 'Adicione uma skin',
    'Na aba Skins, clique em Adicionar skin. Escolha uma criação da comunidade de uma fonte em que confia.',
    'Você também pode arrastar arquivos .fantome ou .modpkg para a janela.'],
  ['Biblioteca', '#fromFiles', 'Importe arquivos ou uma pasta',
    'Use Escolher arquivos do computador para selecionar um ou mais mods. Para trazer uma coleção, use Importar pasta de outro app.',
    'Os originais ficam na pasta de origem. Se o app pedir o tipo do mod, escolha a categoria que corresponde ao conteúdo.'],
  ['Biblioteca', '#sourceUrl', 'Importe usando um link',
    'Cole a página do mod no RuneForge ou Divine Skins e clique em Baixar e verificar. Na página que abrir, clique em Download.',
    'Links diretos compatíveis do GitHub e Discord também funcionam. O limite é 256 MB. A verificação do Defender não elimina todos os riscos.'],
  ['Biblioteca', '#librarySearch', 'Encontre seus mods',
    'Digite o nome do campeão, do mod ou do autor. Use as categorias para separar skins, cromas, efeitos e outros tipos.',
    'Não encontrou? Limpe a busca, escolha Todos os mods e volte ao filtro Todos.'],
  ['Biblioteca', '#statusFilters', 'Confira o estado de cada mod',
    'Habilitados e Desabilitados filtram os cartões pela chave de cada mod. Com problemas reúne avisos, incompatibilidades e versões antigas.',
    'O contador “no jogo” indica quantos mods estão aplicados nos arquivos agora. Uma skin disponível no carrossel ainda pode estar fora do jogo.'],
  ['Biblioteca', '.card .switch', 'Escolha o que fica ativo',
    'Na skin ou no croma, ligue a chave do cartão para mostrar a opção no carrossel. Os demais mods habilitados também aguardam a seleção de campeões.',
    'Sem cartões? Importe um mod ao terminar o guia. A chave fica no rodapé de cada cartão.'],
  ['Cliente do LoL', '[data-tab="plugins"]', 'Abra a aba Plugins',
    'O plugin SkinLabs coloca suas skins na seleção de campeões do LoL. Abra Plugins para verificar o carregador e a lista de plugins.',
    'Plugins têm acesso à sua conta no cliente. Instale somente os de fontes confiáveis.'],
  ['Cliente do LoL', '#pluginsPower', 'Ative o carregador',
    'Confira se Carregar plugins no LoL está ligado. Se estiver desligado, leia o aviso antes de ativar. Confira também a chave do SkinLabs na lista.',
    'Se você já usa outro carregador, ativar o do SkinLabs pode substituí-lo. Só um carregador pode ficar ativo.'],
  ['Cliente do LoL', '#pluginsRestart', 'Reinicie o cliente',
    'Depois de mudar os plugins ou atualizar o SkinLabs, use Reiniciar cliente no saguão, antes de entrar na fila. Se o cliente estiver fechado, basta abri-lo.',
    'Atualizar apenas relê a lista de plugins. Para carregar as mudanças, o cliente precisa abrir de novo.'],
  ['Na seleção', '', 'Teste com seu campeão',
    'Deixe o SkinLabs aberto e entre na ferramenta de treino. Escolha o campeão da skin importada. Procure a capa da custom no carrossel do LoL.',
    'A cada nova seleção, o SkinLabs tenta reaplicar os mods habilitados. Se a escolha já estiver salva, você não precisa trocar de skin.'],
  ['Na seleção', '', 'Escolha a skin e o croma',
    'Selecione a capa da skin. Se houver um croma compatível, abra a roleta de cores abaixo da capa e clique na cor desejada. Aguarde a indicação de que a skin está pronta.',
    'Escolha com antecedência. As trocas param nos últimos segundos. Algumas customs exigem uma skin oficial que você já possui.'],
  ['Na partida', '#patcherBtn', 'Acompanhe a aplicação',
    'A biblioteca não aplica mods diretamente. Use Pausar mods para suspender a aplicação ou Retomar na seleção para permitir a próxima escolha no LoL.',
    'Deixe o SkinLabs aberto ou minimizado. Ao terminar a partida, ele restaura os arquivos automaticamente e mantém suas escolhas na biblioteca.'],
  ['Manutenção', '.card-gear', 'Ajuste um mod',
    'Na engrenagem do cartão, edite o nome, o tipo e a capa. Leia os avisos e use Consertar se houver incompatibilidade.',
    'Buscar versão nova abre a busca pelo mod. Confira o autor e a versão antes de baixar a substituição.'],
  ['Manutenção', '#mendAllBtn', 'Repare a biblioteca',
    'Após uma atualização do LoL, use Perfil → Reparar mods. Aguarde a verificação e revise o filtro Com problemas.',
    'Se o erro persistir, desabilite o mod afetado. Se o LoL indicar corrupção, interrompa o uso dos mods e repare o jogo.'],
  ['Conta e atualizações', '#tabProfile', 'Guarde uma cópia',
    'Abra Configurações e escolha a aba Perfil. A biblioteca fica no computador. Para o backup opcional, entre com Google e use Criar backup. Cada envio cria uma nova cópia no seu Drive.',
    'Em Cópias recentes, selecione a cópia desejada antes de usar Importar do backup. Confira a data e guarde uma cópia atual antes de prosseguir.'],
  ['Conta e atualizações', '#checkUpdate', 'Mantenha o app atualizado',
    'Abra Perfil → Configurações → Aplicativo e clique em Procurar atualização. Se houver uma nova versão, use Atualizar agora fora da partida.',
    'O X minimiza o app para a bandeja. Para encerrar de vez, escolha Sair do SkinLabs no menu do perfil.'],
  ['Conclusão', '#tutorialBtn', 'Tudo pronto para o treino',
    'Confira a pasta do jogo, importe uma skin e ative o plugin. No treino, verifique o carrossel e aguarde a aplicação antes de jogar.',
    'Para rever qualquer etapa, abra o menu do perfil e clique em Refazer tutorial, logo abaixo de Reparar mods.'],
];
let tutorialStarted = false;
let tutorialIndex = 0;
let previousArea, previousScroll;

function startTutorial() {
  if (!state || dialog || localImporting || tutorial.open || document.getElementById('risk').open) return;
  tutorialStarted = true;
  // The steps about turning mods on make no sense while that is disabled.
  if (state.client.disabled) tutorialSteps = tutorialSteps.filter(([chapter, selector]) => selector !== '.card .switch' && !/^(Na |Conclusão)/.test(chapter));
  previousArea = document.querySelector('#tabs .active').dataset.tab;
  previousScroll = document.querySelector('.page').scrollTop;
  tutorial.showModal();
  showStep(0);
}

function clearPreview() {
  const preview = document.querySelector('.tutorial-preview');
  if (!preview) return;
  preview.classList.remove('tutorial-preview');
  preview.style.removeProperty('--guide-shift');
}

function showStep(index) {
  if (!tutorialSteps[index]) return;
  tutorialIndex = index;
  const [chapter, selector, title, text, tip] = tutorialSteps[index];
  const total = tutorialSteps.length;
  const area = selector.startsWith('#plugins') ? 'plugins' : 'library';
  if (document.querySelector('#tabs .active').dataset.tab !== area) showArea(area);
  clearPreview();
  const target = selector && document.querySelector(selector);
  const preview = target && target.closest('#importOverlay, #settingsOverlay, #profileMenu');
  if (preview) {
    if (preview.id === 'settingsOverlay') {
      fillSettings();
      if (selector === '#checkUpdate') showSettingsTab(document.getElementById('tabApp'));
    }
    preview.classList.add('tutorial-preview');
  }
  document.getElementById('tutorialChapter').textContent = chapter;
  document.getElementById('tutorialCount').textContent = `Etapa ${index + 1} de ${total}`;
  const progress = document.getElementById('tutorialProgress');
  progress.max = total;
  progress.value = index + 1;
  document.getElementById('tutorialTitle').textContent = title;
  document.getElementById('tutorialText').textContent = text;
  document.getElementById('tutorialTip').textContent = (!index && state.client.disabled ? DISABLED + ' ' : '') + tip;
  tutorialBack.disabled = !index;
  tutorialNext.textContent = index === total - 1 ? 'Concluir tutorial' : 'Próxima etapa';
  document.getElementById('tutorialBody').scrollTop = 0;
  const demo = document.getElementById('tutorialDemo');
  demo.hidden = !!target || !selector.startsWith('.card');
  if (!demo.hidden) {
    demo.firstElementChild.innerHTML = GEAR_SVG;
    demo.dataset.focus = selector.split('.').pop();
  }
  if (target) target.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
  positionTutorial();
  if (document.activeElement === document.body || !tutorial.contains(document.activeElement)) tutorialNext.focus();
}

function positionTutorial() {
  if (!tutorial.open) return;
  const selector = tutorialSteps[tutorialIndex][1];
  const target = selector && document.querySelector(selector);
  const preview = target && target.closest('.tutorial-preview');
  if (preview) preview.style.removeProperty('--guide-shift');
  const r = target && target.getBoundingClientRect();
  const spot = document.getElementById('tutorialSpot');
  const body = document.getElementById('tutorialBody');
  const w = tutorialCard.offsetWidth, h = tutorialCard.offsetHeight + body.scrollHeight - body.clientHeight;
  let limit = innerHeight - 24;
  let x = (innerWidth - w) / 2, y = (innerHeight - h) / 2;
  const gap = 22;
  spot.hidden = true;
  if (r?.width && r.height && r.top >= 0 && r.bottom <= innerHeight) {
    const clamp = (value, max) => Math.max(12, Math.min(value, max - 12));
    const below = innerHeight - r.bottom;
    let top = r.top;
    const fitsBeside = Math.max(innerWidth - r.right, r.left) >= w + gap + 12;
    if (fitsBeside && (preview || Math.max(below, r.top) < h + gap + 12)) {
      x = r.left >= w + gap + 12 ? r.left - w - gap : r.right + gap;
      y = clamp(r.top + (r.height - h) / 2, innerHeight - h);
    } else {
      x = clamp(r.left + (r.width - w) / 2, innerWidth - w);
      if (preview && Math.max(below, r.top) < h + gap + 12) {
        top = Math.max(12, (innerHeight - h - gap - r.height) / 2);
        preview.style.setProperty('--guide-shift', (top - r.top) + 'px');
        y = top + r.height + gap;
        limit = innerHeight - y - 12;
      } else {
        limit = Math.max(below, r.top) - gap - 12;
        y = below >= r.top ? r.bottom + gap : Math.max(12, r.top - h - gap);
      }
    }
    spot.hidden = false;
    Object.assign(spot.style, { left: r.left - 5 + 'px', top: top - 5 + 'px',
      width: r.width + 10 + 'px', height: r.height + 10 + 'px' });
  }
  tutorialCard.style.maxHeight = limit + 'px';
  tutorialCard.style.left = Math.round(x) + 'px';
  tutorialCard.style.top = Math.round(y) + 'px';
}

document.getElementById('tutorialBtn').onclick = startTutorial;
document.getElementById('tutorialSkip').onclick = () => tutorial.close();
tutorialBack.onclick = () => showStep(tutorialIndex - 1);
tutorialNext.onclick = () => tutorialIndex === tutorialSteps.length - 1 ? tutorial.close() : showStep(tutorialIndex + 1);
tutorial.onkeydown = e => {
  if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
    e.preventDefault();
    showStep(tutorialIndex + (e.key === 'ArrowLeft' ? -1 : 1));
  }
};
tutorial.onclose = () => {
  clearPreview();
  showArea(previousArea);
  document.querySelector('.page').scrollTop = previousScroll;
  document.getElementById('profileBtn').focus({ preventScroll: true });
  if (!state.settings.tutorial_seen) ask('/api/look', { tutorial_seen: true }).catch(e => fail(e.message));
};
window.addEventListener('resize', positionTutorial);
new ResizeObserver(positionTutorial).observe(tutorialCard);

if (document.documentElement.dataset.riskPending === 'true') {
  const risk = document.getElementById('risk');
  const check = document.getElementById('riskCheck');
  const accept = document.getElementById('riskAccept');
  check.checked = false;
  risk.oncancel = e => e.preventDefault();
  check.onchange = () => { accept.disabled = !check.checked; };
  document.getElementById('riskForm').onsubmit = async e => {
    e.preventDefault();
    if (!check.checked || accept.disabled) return;
    check.disabled = accept.disabled = true;
    try {
      await api('POST', '/api/consent', { accepted: true });
      risk.close();
      accountAction('status');
      refresh();
    } catch (error) {
      document.getElementById('riskError').textContent = error.message;
      check.disabled = accept.disabled = false;
    }
  };
  risk.showModal();
} else {
  accountAction('status');
}

// League may have started or ended meanwhile.
window.addEventListener('focus', refresh);
refresh();
