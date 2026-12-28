/**
 * @name SkinLabs
 * @author Miyzuu
 * @description Escolhe skins customizadas na seleção de campeões e esconde as skins oficiais que você não tem.
 * Instalado e atualizado pelo SkinLabs: mudanças feitas aqui são trocadas na próxima abertura dele.
 */

const CHAMP_SELECT = '/lol-champ-select/v1';
const LAST_CALL_MS = 10_000; // nothing is changed this close to the end…
const LAST_CALL_PART = 0.4; // …or in this last part of a short final phase

let bridge = null; // { url, token } of the running SkinLabs
let screen = null; // the API of the champion select
let session = null;
let selectedSkin = 0;
let championId = 0;
let names = null; // champion id -> name of its archive (`monkeyking`)
let offer = null; // what SkinLabs has for the champion
let message = ''; // what went wrong here
let hideLocked = true;
let open = false;
let working = false;
let ticking = null;
let ui = null;

// --- Requests ---------------------------------------------------------------------------------------------

async function readBridge() {
  // Pengu marks JSON files as good for a year: another address each time.
  const res = await fetch(`https://plugins/SkinLabs/bridge.json?t=${Date.now()}`, { cache: 'no-store' });
  bridge = await res.json();
}

/** Ask SkinLabs. Its port and token change at every start. */
async function ask(method, path, body) {
  for (let attempt = 0; ; attempt += 1) {
    let res = null;
    try {
      if (!bridge || attempt) await readBridge();
      res = await fetch(`${bridge.url}/client/${path}`, {
        method,
        headers: { 'x-magnolia-token': bridge.token, ...(body && { 'content-type': 'application/json' }) },
        body: body && JSON.stringify(body),
      });
    } catch {
      if (attempt) throw new Error('Abra o SkinLabs para usar skins custom.');
      continue;
    }
    if (res.status === 403 && !attempt) continue;
    const data = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(inWords(data.error));
    return data;
  }
}

async function lcu(method, url, body) {
  const res = await fetch(url, {
    method,
    headers: body && { 'content-type': 'application/json' },
    body: body && JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`${url}: ${res.status}`);
  return res.status === 204 ? null : res.json().catch(() => null);
}

function inWords(error) {
  if (/is running/i.test(error || '')) return 'A partida já abriu: não dá mais para trocar.';
  if (/already open/i.test(error || '')) return 'A janela de arquivos já está aberta.';
  return error || 'O SkinLabs não respondeu.';
}

// --- The champion select ----------------------------------------------------------------------------------

export const me = (s) => s?.myTeam?.find((p) => p.cellId === s.localPlayerCellId);

/** Whether it is too late to change anything. */
export function tooLate(timer, now = Date.now()) {
  if (timer?.phase === 'GAME_STARTING') return true;
  if (timer?.phase !== 'FINALIZATION' || timer.isInfinite) return false;
  const left = timer.adjustedTimeLeftInPhase - (now - timer.internalNowInEpochMs);
  return left < Math.min(LAST_CALL_MS, timer.totalTimeInPhase * LAST_CALL_PART);
}

/** The official skins the player has, chromas included. */
export function owned(carousel) {
  const ids = new Set();
  for (const s of carousel || []) {
    if (s.unlocked || s.isBase) ids.add(s.id);
    for (const c of s.childSkins || []) if (c.unlocked) ids.add(c.id);
  }
  return ids;
}

/** The official skin a mod for the skins `numbers` needs: the selected one (`null`: any will do) when it
 * shows on it, else the first the player has. 0: none. */
export function officialFor(numbers, champion, selected, has) {
  if (!numbers?.length) return null;
  if (Math.floor(selected / 1000) === champion && numbers.includes(selected % 1000)) return selected;
  return [...numbers].sort((a, b) => a - b).map((n) => champion * 1000 + n).find((id) => has.has(id)) ?? 0;
}

const showsOnSelected = (mod) => !mod.skins?.length || !selectedSkin
  || Math.floor(selectedSkin / 1000) !== championId || mod.skins.includes(selectedSkin % 1000);

const alias = () => names?.get(championId) || '';

function onSession(next) {
  session = next;
  const id = me(next)?.championId || 0;
  if (!next) {
    clearInterval(ticking);
    ticking = null;
  } else if (!ticking) {
    ticking = setInterval(render, 250);
  }
  if (id !== championId) {
    championId = id;
    offer = null;
    message = '';
    if (id > 0) load();
  }
  render();
}

async function load() {
  const forChampion = championId;
  try {
    if (!names) {
      const all = await lcu('GET', '/lol-game-data/assets/v1/champion-summary.json');
      names = new Map(all.filter((c) => c.id > 0).map((c) => [c.id, String(c.alias).toLowerCase()]));
    }
    if (!alias()) return;
    accept(await ask('GET', `mods/${encodeURIComponent(alias())}`), forChampion);
  } catch (e) {
    if (forChampion === championId) message = e.message;
  }
  render();
}

function accept(answer, forChampion) {
  if (forChampion !== championId) return false;
  offer = answer;
  message = '';
  if (hideLocked !== answer.hide_locked) {
    hideLocked = answer.hide_locked;
    window.DataStore?.set('skinlabs-hide-locked', hideLocked);
  }
  return true;
}

/** Follow the work of SkinLabs until it is done. */
async function follow(forChampion) {
  while (offer?.busy && forChampion === championId && session) {
    await new Promise((done) => setTimeout(done, 600));
    if (!accept(await ask('GET', `mods/${encodeURIComponent(alias())}`), forChampion)) return;
    render();
  }
}

async function putOfficialSkin(mod) {
  const carousel = await lcu('GET', `${CHAMP_SELECT}/skin-carousel-skins`);
  const skin = officialFor(mod.skins, championId, selectedSkin, owned(carousel));
  if (skin === 0) throw new Error('Ela só aparece em skins oficiais que você não tem.');
  if (skin && skin !== selectedSkin) await lcu('PATCH', `${CHAMP_SELECT}/session/my-selection`, { selectedSkinId: skin });
}

/** Run one change at a time, with its error in the panel. */
async function change(work) {
  if (working || tooLate(session?.timer)) return;
  working = true;
  message = '';
  render();
  try {
    await work(championId);
  } catch (e) {
    message = e.message;
  }
  working = false;
  render();
}

const choose = (mod) => change(async (forChampion) => {
  if (mod) await putOfficialSkin(mod);
  if (accept(await ask('POST', 'select', { champion: alias(), id: mod?.id ?? null }), forChampion)) {
    render();
    await follow(forChampion);
  }
});

const add = () => change(async (forChampion) => {
  const answer = await ask('POST', 'add', { champion: alias() });
  if (!accept(answer, forChampion)) return;
  const { problems = [], already = [], new: added = [] } = answer.imported || {};
  const here = added.filter((a) => offer.mods.some((m) => m.id === a.id)).length;
  if (problems.length) message = 'Um arquivo não pôde ser lido: não é um mod .fantome ou .modpkg.';
  else if (already.length) message = 'Você já tem esta skin.';
  else if (added.length > here) message = 'Adicionada à biblioteca, mas não é uma skin deste campeão.';
});

// --- Leaving out the skins the player does not have ---------------------------------------------------------

export const withoutLocked = (skins) => (hideLocked && Array.isArray(skins)
  ? skins.filter((s) => s.unlocked || s.isBase) : skins);

/** The carousel gets its skins from `getDataBinding` of the client's own library: it gets fewer of them. */
export function filterCarousel(libs) {
  const original = libs.getDataBinding;
  if (typeof original !== 'function') return;
  libs.getDataBinding = function getDataBinding(plugin, ...rest) {
    const bind = original.call(this, plugin, ...rest);
    if (plugin !== 'rcp-fe-lol-champ-select') return bind;
    const filtered = function (path, ...others) {
      const binding = bind.call(this, path, ...others);
      if (path !== '/lol-champ-select' || binding.skinlabs) return binding;
      const observe = binding.observe;
      binding.skinlabs = true;
      binding.observe = function (what, context, callback, ...more) {
        const given = what === '/v1/skin-carousel-skins' && typeof callback === 'function'
          ? function (skins, ...args) { return callback.call(this, withoutLocked(skins), ...args); } : callback;
        return observe.call(this, what, context, given, ...more);
      };
      return binding;
    };
    return Object.assign(filtered, bind);
  };
}

// --- What the player sees -----------------------------------------------------------------------------------

const CSS = `
.skinlabs-open { position: absolute; left: 50%; bottom: -34px; transform: translateX(-50%); z-index: 5; }
.skinlabs-btn { font-family: var(--font-body, 'Spiegel', sans-serif); font-size: 12px; font-weight: 700; line-height: 1;
  padding: 7px 14px; color: #cdbe91; background: #1e2328; border: 1px solid #785a28; border-radius: 2px;
  cursor: pointer; white-space: nowrap; pointer-events: auto; }
.skinlabs-btn:hover:not(:disabled), .skinlabs-btn:focus-visible { color: #f0e6d2; border-color: #c8aa6e; background: #2a2f36; outline: none; }
.skinlabs-btn:disabled { color: #7e7b70; border-color: #3c3c41; cursor: default; }
.skinlabs-panel { position: absolute; left: 50%; bottom: 190px; transform: translateX(-50%); z-index: 50; box-sizing: border-box;
  width: 460px; padding: 14px; color: #f0e6d2; background: #010a13; border: 1px solid #785a28; pointer-events: auto;
  font-family: var(--font-body, 'Spiegel', sans-serif); font-size: 12px; }
.skinlabs-list { display: flex; flex-wrap: wrap; gap: 8px; max-height: 250px; margin: 0 0 12px; padding: 0; overflow-y: auto; list-style: none; }
.skinlabs-mod { display: block; box-sizing: border-box; width: 100px; padding: 0; text-align: center; color: #cdbe91; background: #1e2328;
  border: 2px solid #3c3c41; font: inherit; cursor: pointer; }
.skinlabs-mod:hover:not(:disabled), .skinlabs-mod:focus-visible { border-color: #785a28; color: #f0e6d2; outline: none; }
.skinlabs-mod[aria-pressed="true"] { border-color: #c8aa6e; color: #f0e6d2; }
.skinlabs-mod:disabled { cursor: default; opacity: .55; }
.skinlabs-mod[aria-pressed="true"]:disabled { opacity: 1; }
.skinlabs-pic { display: flex; align-items: center; justify-content: center; height: 72px; overflow: hidden; background: #0a1428; font-size: 22px; }
.skinlabs-pic img { width: 100%; height: 100%; object-fit: cover; }
.skinlabs-name { display: block; padding: 5px 4px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.skinlabs-foot { display: flex; align-items: center; gap: 10px; }
.skinlabs-said { flex: 1; min-width: 0; line-height: 1.35; color: #cdbe91; }
.skinlabs-said[data-kind="good"] { color: #0acbe6; }
.skinlabs-said[data-kind="bad"] { color: #ff8f8f; }
`;

function el(tag, className, text) {
  const e = document.createElement(tag);
  e.className = className;
  if (text !== undefined) e.textContent = text;
  if (tag === 'button') e.type = 'button';
  return e;
}

function build() {
  const style = el('style', 'skinlabs-style', CSS);
  document.head.append(style);
  const button = el('button', 'skinlabs-btn skinlabs-open', 'Skins custom');
  button.onclick = () => {
    open = !open;
    render();
    if (open && !working) load();
  };
  const panel = el('div', 'skinlabs-panel');
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-label', 'Skins custom');
  const list = el('ul', 'skinlabs-list');
  const foot = el('div', 'skinlabs-foot');
  const more = el('button', 'skinlabs-btn', '+ Adicionar');
  more.onclick = add;
  const said = el('span', 'skinlabs-said');
  said.setAttribute('role', 'status');
  const back = el('button', 'skinlabs-btn', 'Voltar à skin certa');
  back.onclick = () => change(() => putOfficialSkin(offer.mods.find((m) => m.enabled)));
  foot.append(more, said, back);
  panel.append(list, foot);
  document.addEventListener('mousedown', (e) => {
    if (open && !panel.contains(e.target) && !button.contains(e.target)) {
      open = false;
      render();
    }
  });
  return { button, panel, list, more, said, back, shown: '' };
}

/** What the panel says, and how it is meant. */
export function status({ offer: o, message: m, working: w, late, shows }) {
  if (m) return [m, 'bad'];
  if (!o) return ['Procurando suas skins…', ''];
  if (o.stopped) return ['Os mods estão desligados desde a última partida. Religue-os na janela do SkinLabs.', 'bad'];
  const on = o.mods.find((x) => x.enabled);
  if (w || o.busy) return [/download/i.test(o.step || '') ? 'Preparando… (baixando arquivos)' : 'Aplicando…', ''];
  if (on?.applied && !shows) return ['A custom não aparece na skin oficial escolhida.', 'bad'];
  if (on?.applied && !o.notice) return ['Pronta.', 'good'];
  if (on) return ['Escolhida, mas ainda fora do jogo. Clique nela de novo para aplicar.', 'bad'];
  if (o.problem) return ['Esta skin não pôde ser aplicada. Veja o motivo no SkinLabs.', 'bad'];
  if (late) return ['Tarde demais para trocar nesta partida.', ''];
  return [o.mods.length ? '' : 'Nenhuma skin habilitada para este campeão.', ''];
}

function render() {
  const home = screen?.getElement('skin-carousel');
  const visible = !!home && !!session && championId > 0 && !!alias();
  if (!visible) {
    open = false;
    ui?.button.remove();
    ui?.panel.remove();
    return;
  }
  ui ||= build();
  if (ui.button.parentNode !== home) {
    if (getComputedStyle(home).position === 'static') home.style.position = 'relative';
    home.append(ui.button);
  }
  ui.button.setAttribute('aria-expanded', String(open));
  if (!open) {
    ui.panel.remove();
    return;
  }
  const around = screen.getElement('main-container') || document.body;
  if (ui.panel.parentNode !== around) around.append(ui.panel);

  const late = tooLate(session.timer);
  const mods = offer?.mods || [];
  const on = mods.find((m) => m.enabled);
  const blocked = late || working || !offer || offer.stopped;
  // Built again only when it changes, or a click would miss its button.
  const key = JSON.stringify([bridge?.url, mods.map((m) => [m.id, m.name, m.has_thumb, m.enabled, m.others]), !!offer]);
  if (key !== ui.shown) {
    ui.shown = key;
    ui.list.replaceChildren(...(offer ? [null, ...mods] : []).map((mod) => {
      const tile = el('button', 'skinlabs-mod');
      const picture = el('span', 'skinlabs-pic', mod ? (mod.has_thumb ? '' : mod.name.slice(0, 2)) : '∅');
      if (mod?.has_thumb) {
        const img = el('img', '');
        img.alt = '';
        img.src = `${bridge.url}/api/thumb/${encodeURIComponent(mod.id)}`;
        img.onerror = () => { picture.textContent = mod.name.slice(0, 2); };
        picture.append(img);
      }
      tile.append(picture, el('span', 'skinlabs-name', mod ? mod.name : 'Sem custom'));
      tile.title = !mod ? 'Usar a skin oficial' : mod.name + (mod.others?.length ? ` (também muda: ${mod.others.join(', ')})` : '');
      tile.setAttribute('aria-pressed', String(mod ? !!mod.enabled : !on));
      tile.onclick = () => choose(mod);
      const item = el('li', '');
      item.append(tile);
      return item;
    }));
  }
  ui.list.querySelectorAll('button').forEach((b) => { b.disabled = blocked; });
  ui.more.disabled = late || working || !offer;
  const [text, kind] = status({ offer, message, working, late, shows: !on || showsOnSelected(on) });
  if (ui.said.textContent !== text) ui.said.textContent = text;
  ui.said.dataset.kind = kind;
  ui.back.hidden = !on || showsOnSelected(on) || late || working;
}

// --- Start --------------------------------------------------------------------------------------------------

/** Called by Pengu Loader, which holds the client back until this returns: nothing is waited for here. */
export function init(context) {
  const rcp = context?.rcp || window.rcp;
  const socket = context?.socket;
  hideLocked = window.DataStore?.get('skinlabs-hide-locked') ?? true;
  rcp.postInit('rcp-fe-common-libs', (libs) => {
    try {
      filterCarousel(libs);
    } catch (e) {
      console.warn('[SkinLabs] the carousel stays as it is:', e);
    }
  });
  rcp.postInit('rcp-fe-lol-champ-select', (api) => {
    screen = api;
    api.addEventListener('show', render);
    api.addEventListener('hide', render);
  });
  socket.observe(`${CHAMP_SELECT}/session`, (e) => onSession(e.eventType === 'Delete' ? null : e.data));
  socket.observe(`${CHAMP_SELECT}/skin-selector-info`, (e) => {
    selectedSkin = e.data?.selectedSkinId || 0;
    render();
  });
  // The client was reloaded during a champion select.
  lcu('GET', `${CHAMP_SELECT}/session`).then(async (s) => {
    selectedSkin = (await lcu('GET', `${CHAMP_SELECT}/skin-selector-info`))?.selectedSkinId || 0;
    if (!session) onSession(s);
  }).catch(() => {});
}
