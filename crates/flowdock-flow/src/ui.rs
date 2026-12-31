use std::sync::LazyLock;

use flowdock_domain::{ImageUpscaleTarget, ThinkingLevel, UpscaleTarget};
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoxRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub in_view: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ctl {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub in_view: bool,
    pub text: String,
    pub icons: Vec<String>,
    pub disabled: bool,
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chip {
    #[serde(flatten)]
    pub ctl: Ctl,
    pub img: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionState {
    pub id: String,
    pub invalid: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerState {
    pub agent: Option<Ctl>,
    #[serde(default)]
    pub agent_settings: Option<Ctl>,
    #[serde(default)]
    pub direct_command: bool,
    #[serde(default)]
    pub direct_command_remove: Option<Ctl>,
    pub textbox: Option<Ctl>,
    pub text: String,
    #[serde(default)]
    pub mentions: Vec<MentionState>,
    #[serde(default)]
    pub invalid: Vec<usize>,
    #[serde(default)]
    pub extend: bool,
    pub trigger: Option<Ctl>,
    pub generate: Option<Ctl>,
    pub clear: Option<Ctl>,
    pub add: Option<Ctl>,
    #[serde(default)]
    pub empty: Vec<Ctl>,
    #[serde(default)]
    pub chips: Vec<Chip>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    #[serde(flatten)]
    pub ctl: Ctl,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageState {
    pub url: String,
    pub title: Option<Field>,
    pub lang: String,
    pub ready: String,
    pub composer: Option<ComposerState>,
    pub new_project: Option<Ctl>,
    #[serde(default)]
    pub home: bool,
    #[serde(default)]
    pub projects_tab: Option<Ctl>,
    pub snack: Option<String>,
    pub picker: bool,
    pub overlay: bool,
    pub account: bool,
    pub sign_in: bool,
    pub challenge: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Radio {
    #[serde(flatten)]
    pub ctl: Ctl,
    pub group: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DurationSlider {
    #[serde(flatten)]
    pub ctl: Ctl,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub value: f64,
    pub seconds: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsState {
    #[serde(default)]
    pub radios: Vec<Radio>,
    pub model: Option<Ctl>,
    #[serde(default)]
    pub aspect: Option<Ctl>,
    pub cost: Option<i64>,
    #[serde(default)]
    pub duration: Option<DurationSlider>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuItemState {
    #[serde(flatten)]
    pub ctl: Ctl,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickerOption {
    #[serde(flatten)]
    pub rect: BoxRect,
    pub title: String,
    pub full: String,
    pub selected: bool,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickerState {
    pub open: bool,
    pub project: Option<Field>,
    pub upload: Option<Ctl>,
    pub add: Option<Ctl>,
    pub search: Option<BoxRect>,
    pub close: Option<Ctl>,
    #[serde(default)]
    pub options: Vec<PickerOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditViewState {
    pub url: String,
    pub download: Option<Ctl>,
    pub download_any: Option<Ctl>,
    #[serde(default)]
    pub stage_edit_pill: Option<Ctl>,
    #[serde(default)]
    pub stage_animate_pill: Option<Ctl>,
    #[serde(default)]
    pub image_editor: bool,
    #[serde(default)]
    pub video_editor: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterPageState {
    pub url: String,
    pub character_id: Option<String>,
    pub upload: Option<Ctl>,
    pub name: Option<Field>,
    pub edit_name: Option<Ctl>,
    pub voice_empty: Option<Ctl>,
    pub voice: Option<String>,
    pub voice_remove: Option<Ctl>,
    pub personality: Option<Field>,
    pub done: Option<Ctl>,
    pub portrait: bool,
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceItem {
    #[serde(flatten)]
    pub rect: BoxRect,
    pub title: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDialogState {
    pub open: bool,
    pub search: Option<BoxRect>,
    #[serde(default)]
    pub items: Vec<VoiceItem>,
    pub sample: Option<Field>,
    pub performance: Option<Field>,
    pub add: Option<Ctl>,
    pub close: Option<Ctl>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineClip {
    #[serde(flatten)]
    pub rect: BoxRect,
    pub last: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineState {
    #[serde(default)]
    pub clips: Vec<TimelineClip>,
    pub add: Option<Ctl>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceState {
    #[serde(default)]
    pub media_ids: Vec<String>,
    #[serde(default)]
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryTile {
    #[serde(flatten)]
    pub rect: BoxRect,
    pub selected: bool,
    #[serde(default)]
    pub img: Option<String>,
    #[serde(default)]
    pub media_id: Option<String>,
    #[serde(default)]
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryState {
    pub toggle: Option<Ctl>,
    #[serde(default)]
    pub tiles: Vec<HistoryTile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogButton {
    #[serde(flatten)]
    pub ctl: Ctl,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogState {
    pub open: bool,
    pub text: String,
    #[serde(default)]
    pub buttons: Vec<DialogButton>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusState {
    pub editable: bool,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomMediaItem {
    pub media_id: String,
    pub url: String,
    pub kind: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub is_video_tile: bool,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentStageRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentItemState {
    pub id: String,
    pub label: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub x_pm: u16,
    pub y_pm: u16,
    pub w_pm: u16,
    pub h_pm: u16,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformerHandles {
    pub center: BoxRect,
    #[serde(default)]
    pub corners: Vec<BoxRect>,
    pub rotate: Option<BoxRect>,
    pub done: Option<Ctl>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentOverlayState {
    pub select_tool: Option<Ctl>,
    pub stage: Option<SegmentStageRect>,
    #[serde(default)]
    pub segments: Vec<SegmentItemState>,
    #[serde(default)]
    pub modes: Vec<Ctl>,
    pub transformer: Option<TransformerHandles>,
    #[serde(default)]
    pub action_buttons: Vec<Ctl>,
    pub hex_input: Option<Field>,
    pub prompt_box: Option<Ctl>,
    pub generate: Option<Ctl>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Query {
    Page,
    Edit,
    Segments,
    Settings,
    Menu,
    Picker,
    Option { title: String },
    Tooltip,
    Images,
    Media,
    ProjectOption { title: String },
    NewProject,
    DirectCommand { command: String },
    Character,
    Voice,
    Timeline,
    Source,
    History { #[serde(skip_serializing_if = "Option::is_none")] index: Option<usize> },
    Dialog,
    Focus,
}

pub const PROBE_JS: &str = r#"(q) => {
  const ICON_FONT = /symbols|material|icons/i;
  const shown = (e) => { if (!e) return false; const r = e.getBoundingClientRect(); if (r.width < 2 || r.height < 2) return false; const s = getComputedStyle(e); return s.visibility !== 'hidden' && s.display !== 'none' && Number(s.opacity) > 0.05; };
  const box = (e) => { const r = e.getBoundingClientRect(); return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2), w: Math.round(r.width), h: Math.round(r.height), inView: r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth }; };
  const icons = (e) => { const out = []; for (const c of e.querySelectorAll('*')) { if (c.children.length) continue; const t = (c.textContent || '').trim(); if (t && /^[a-z0-9_]+$/.test(t) && ICON_FONT.test(getComputedStyle(c).fontFamily)) out.push(t); } return out; };
  const text = (e) => { let t = ' ' + (e.innerText || e.textContent || '').replace(/\s+/g, ' ') + ' '; for (const i of icons(e)) t = t.replace(' ' + i + ' ', ' '); return t.replace(/\s+/g, ' ').trim(); };
  const ctl = (e) => shown(e) ? Object.assign(box(e), { text: text(e).slice(0, 200), icons: icons(e), disabled: !!(e.disabled || e.getAttribute('aria-disabled') === 'true'), checked: e.getAttribute('aria-checked') === 'true' || e.getAttribute('aria-selected') === 'true' }) : null;
  const num = (s) => { const m = /(\d[\d.,]*)/.exec(s || ''); return m ? Number(m[1].replace(/[.,]/g, '')) : null; };
  const overlay = () => document.querySelector('.cdk-overlay-container') || document.body || document.documentElement;
  const HOME = 'flow-home-page, .home-page-container';
  const MEDIA_IMG = /^https:\/\/(?:flow-content\.google\/image\/|flow\.google\.com\/asb\/|lh3\.googleusercontent\.com\/asb\/)/;
  const NEW_PROJECT = 'button.projects-grid-new-project-button, button.mdc-fab, button.mat-mdc-fab';
  const composer = () => { const t = [...document.querySelectorAll('div.ProseMirror[role=textbox], flow-edit-video-prompt-box div.ProseMirror, flow-edit-image-prompt-box div.ProseMirror')].find((e) => !e.closest(HOME) && shown(e)); if (!t) return null; const up = (sel) => { let p = t; while (p && !p.querySelector(sel)) p = p.parentElement; return p; }; const p = up('.settings-trigger-button') || up('.generate-icon-button'); return p ? { root: p, textbox: t } : null; };
  const field = (e) => { const v = ctl(e); return v ? Object.assign(v, { value: (e.value !== undefined ? e.value : e.textContent) || '' }) : null; };
  switch (q.kind) {
    case 'page': {
      const c = composer();
      const tf = [...document.querySelectorAll('input.editable-text-input')].find(shown);
      const res = { url: location.href, title: tf ? field(tf) : null, lang: (document.documentElement && document.documentElement.lang) || '', ready: document.readyState, composer: null, newProject: null, snack: null, picker: shown(document.querySelector('.sidebar-upload-btn')), overlay: !!(overlay() && overlay().querySelector('.cdk-overlay-pane *')),
        account: !!document.querySelector('a[href^="https://accounts.google.com/SignOutOptions"]'),
        signIn: location.hostname === 'accounts.google.com' || [...document.querySelectorAll('a[href*="accounts.google.com/ServiceLogin"], a[href*="accounts.google.com/v3/signin"], a[href*="accounts.google.com/AccountChooser"]')].some(shown),
        challenge: [...document.querySelectorAll('iframe[src*="/recaptcha/"][src*="bframe"]')].some(shown) };
      if (c) {
        const buttons = [...c.root.querySelectorAll('button')];
        const agent = c.root.querySelector('.agent-mode-chip, flow-agent-mode-switch button[aria-pressed]');
        res.composer = {
          agent: agent && agent.getAttribute('aria-pressed') === 'true' ? ctl(agent) : null,
          agentSettings: ctl(c.root.querySelector('.agent-settings-button')),
          directCommand: !!c.root.querySelector('button.direct-command-chip-remove'),
          directCommandRemove: ctl(c.root.querySelector('button.direct-command-chip-remove')),
          textbox: ctl(c.textbox),
          text: (c.textbox.innerText || '').trim().slice(0, 400),
          mentions: [...c.textbox.querySelectorAll('.mention-chip[data-entity-id]')].map((m) => ({ id: m.getAttribute('data-entity-id') || '', invalid: m.classList.contains('mention-chip-invalid') })),
          invalid: [...c.root.querySelectorAll('button.chip-container')].map((b, i) => (b.querySelector('.disabled-error-icon') || (b.closest('flow-ingredient-chip') || b).querySelector('.disabled-error-icon') ? i : -1)).filter((i) => i >= 0),
          extend: !!c.root.querySelector('.extend-mode-chip'),
          trigger: ctl(c.root.querySelector('.settings-trigger-button')),
          generate: ctl(c.root.querySelector('.generate-icon-button')),
          clear: ctl(buttons.find((b) => { const i = icons(b); return i.length === 1 && i[0] === 'close' && !b.classList.contains('extend-mode-chip') && !b.classList.contains('close-button'); }) || null),
          add: ctl(buttons.find((b) => b.getAttribute('aria-haspopup') === 'true' && icons(b).includes('add')) || null),
          empty: [...c.root.querySelectorAll('button.empty-chip')].map(ctl).filter(Boolean),
          chips: [...c.root.querySelectorAll('button.chip-container')].map((b) => { const v = ctl(b); return v ? Object.assign(v, { img: (b.querySelector('img') || {}).src || null }) : null; }).filter(Boolean),
        };
      }
      const fab = [...document.querySelectorAll(NEW_PROJECT)].find((b) => shown(b) && icons(b).includes('add'));
      res.newProject = ctl(fab || null);
      res.home = !!document.querySelector(HOME);
      res.projectsTab = ctl([...document.querySelectorAll('button.home-tab-pill[role=tab]')].find((b) => icons(b).includes('grid_view')) || null);
      const sn = [...document.querySelectorAll('.mat-mdc-snack-bar-label, .mdc-snackbar__label, mat-snack-bar-container, [role=alert]')].find(shown);
      res.snack = sn ? text(sn).slice(0, 300) : null;
      return res;
    }
    case 'settings': {
      const root = overlay();
      if (!root) return { radios: [], model: null, aspect: null, cost: null, duration: null };
      const radios = [...root.querySelectorAll('button[role=radio], [role=radiogroup] button[role=radio]')].filter((e, i, a) => a.indexOf(e) === i).map((b) => { const v = ctl(b); return v ? Object.assign(v, { group: b.getAttribute('name') || (b.closest('[role=radiogroup]') && b.closest('[role=radiogroup]').getAttribute('aria-label')) || '' }) : null; }).filter(Boolean);
      const aspectBtn = root.querySelector('button.aspect-ratio-menu-trigger, button[aria-label^="Aspect ratio:"]');
      const trig = root.querySelector('button[aria-label="Select model family"]') || [...root.querySelectorAll('button[aria-haspopup=menu]')].find((b) => b !== aspectBtn && !b.classList.contains('aspect-ratio-menu-trigger') && icons(b).includes('arrow_drop_down'));
      const cost = root.querySelector('.credit-cost-link');
      const range = root.querySelector('input[type=range]');
      const duration = range && shown(range.parentElement) ? Object.assign(ctl(range.parentElement), { min: Number(range.min), max: Number(range.max), step: Number(range.step), value: Number(range.value), seconds: (() => { const label = range.parentElement.parentElement.innerText; const m = label.match(/\d+/g); return m ? Number(m[m.length - 1]) : null; })() }) : null;
      return { radios, model: ctl(trig || null), aspect: ctl(aspectBtn || null), cost: cost ? num(cost.textContent) : null, duration };
    }
    case 'segments': {
      const clampPm = (v) => Math.max(0, Math.min(1000, Math.round(v)));
      const inLayout = (e) => { if (!e) return false; const r = e.getBoundingClientRect(); if (r.width < 4 || r.height < 4) return false; const s = getComputedStyle(e); return s.visibility !== 'hidden' && s.display !== 'none'; };
      const inHeader = (e) => !!e.closest('header, flow-editor-header, .header-right-container, .header-base') || e.getBoundingClientRect().top < 90;
      const selectTool = [...document.querySelectorAll('button[aria-label="Select"], flow-stage-tool-rail button')].find((b) => shown(b) && (b.getAttribute('aria-label') === 'Select' || icons(b).includes('web_traffic'))) || null;
      const stageEl = [...document.querySelectorAll('flow-image-stage-editor canvas, flow-image-stage-editor img, ko-stage canvas, ko-stage, flow-image-stage-editor')].find((e) => { if (!shown(e)) return false; const r = e.getBoundingClientRect(); return r.width > 80 && r.height > 80; }) || null;
      const sr = stageEl ? stageEl.getBoundingClientRect() : null;
      const stage = sr ? { x: Math.round(sr.left), y: Math.round(sr.top), w: Math.round(sr.width), h: Math.round(sr.height) } : null;
      const segments = [...document.querySelectorAll('button.segment-box')].filter(inLayout).map((b, idx) => {
        const r = b.getBoundingClientRect();
        const xPm = sr && sr.width > 0 ? clampPm(((r.left - sr.left) / sr.width) * 1000) : 0;
        const yPm = sr && sr.height > 0 ? clampPm(((r.top - sr.top) / sr.height) * 1000) : 0;
        const wPm = sr && sr.width > 0 ? clampPm((r.width / sr.width) * 1000) : 0;
        const hPm = sr && sr.height > 0 ? clampPm((r.height / sr.height) * 1000) : 0;
        const label = (b.getAttribute('aria-label') || text(b) || ('Object ' + (idx + 1))).trim();
        return {
          id: 'seg-' + idx,
          label,
          x: Math.round(r.left + r.width / 2),
          y: Math.round(r.top + r.height / 2),
          w: Math.round(r.width),
          h: Math.round(r.height),
          xPm, yPm, wPm, hPm,
          selected: b.classList.contains('is-selected') || b.getAttribute('aria-pressed') === 'true',
        };
      });
      const modes = [...document.querySelectorAll('button.mode-pill')].filter(shown).map((b) => {
        const c = ctl(b);
        if (!c) return null;
        const aria = (b.getAttribute('aria-label') || '').trim();
        if (aria && !c.text) c.text = aria;
        return c;
      }).filter(Boolean);
      const tfEl = [...document.querySelectorAll('flow-segment-transformer')].find(shown) || null;
      let transformer = null;
      if (tfEl) {
        const center = box(tfEl);
        const tfRect = tfEl.getBoundingClientRect();
        const handleEls = [...tfEl.querySelectorAll('button, [role=button], [class*="handle"], [class*="corner"], [class*="rotate"]')].filter(shown);
        let rotate = null;
        const corners = [];
        for (const h of handleEls) {
          const hr = h.getBoundingClientRect();
          const cls = String(h.className || '') + ' ' + String(h.getAttribute('aria-label') || '');
          if (/rotat/i.test(cls) || hr.top > tfRect.bottom - 4) {
            if (!rotate) rotate = box(h);
          } else if (hr.width <= 40 && hr.height <= 40) {
            corners.push(box(h));
          }
        }
        const doneBtn = [...document.querySelectorAll('button')].find((b) => shown(b) && !inHeader(b) && /^done$/i.test(text(b))) || null;
        transformer = { center, corners, rotate, done: ctl(doneBtn) };
      }
      const actionScope = [document.querySelector('flow-segment-prompt-box'), document.querySelector('flow-image-stage-editor'), overlay()].filter(Boolean);
      const actionSeen = new Set();
      const actionButtons = [];
      for (const sc of actionScope) {
        for (const b of sc.querySelectorAll('button')) {
          if (actionSeen.has(b) || !shown(b) || inHeader(b) || b.classList.contains('segment-box') || b.classList.contains('mode-pill')) continue;
          const c = ctl(b);
          if (!c) continue;
          const aria = (b.getAttribute('aria-label') || '').trim();
          if (aria && !c.text) c.text = aria;
          if (/remove background|extract|done|apply|remove|confirm|recolor/i.test(c.text)) {
            actionSeen.add(b);
            actionButtons.push(c);
          }
        }
      }
      const hexEl = [...document.querySelectorAll('input')].find((i) => shown(i) && (/^#[0-9a-f]{3,8}$/i.test((i.value || '').trim()) || /hex|color|#/i.test((i.placeholder || '') + ' ' + (i.getAttribute('aria-label') || '')))) || null;
      const segPromptRoot = document.querySelector('flow-segment-prompt-box');
      const promptBox = segPromptRoot ? ctl(segPromptRoot.querySelector('div.ProseMirror')) : null;
      const generate = segPromptRoot ? ctl(segPromptRoot.querySelector('.generate-icon-button')) : null;
      return { selectTool: ctl(selectTool), stage, segments, modes, transformer, actionButtons, hexInput: hexEl ? field(hexEl) : null, promptBox, generate };
    }
    case 'edit': {
      const dl = [...document.querySelectorAll('button[aria-haspopup=menu]')].filter((b) => icons(b).includes('download') && shown(b));
      const head = dl.find((b) => b.closest('.cta-buttons, .header-right-container, .header-base')) || dl.filter((b) => b.getBoundingClientRect().top < 120)[0] || null;
      const any = [...document.querySelectorAll('button')].filter((b) => shown(b) && b.getBoundingClientRect().top < 120 && icons(b).includes('download'));
      const pills = [...document.querySelectorAll('button.stage-action-pill')].filter(shown);
      const editPill = pills.find((b) => icons(b).includes('edit') || /^edit$/i.test(text(b))) || null;
      const animPill = pills.find((b) => icons(b).includes('motion_blur') || /^animate$/i.test(text(b))) || null;
      const imageEditor = !!document.querySelector('flow-image-stage-editor, flow-edit-image-prompt-box');
      const videoEditor = !!document.querySelector('flow-scene-builder, flow-edit-video-prompt-box');
      return { url: location.href, download: ctl(head), downloadAny: ctl(any[0] || null), stageEditPill: ctl(editPill), stageAnimatePill: ctl(animPill), imageEditor, videoEditor };
    }
    case 'menu': {
      const root = overlay();
      return root ? [...root.querySelectorAll('[role=menuitem], [role=menuitemradio]')].map((b) => { const v = ctl(b); return v ? Object.assign(v, { label: v.text.replace(/^\p{Extended_Pictographic}\s*/u, '').trim() }) : null; }).filter(Boolean) : [];
    }
    case 'picker': {
      const up = document.querySelector('.sidebar-upload-btn');
      const scope = (up && (up.closest('.cdk-overlay-pane') || up.closest('[role=dialog]'))) || overlay();
      const options = [...scope.querySelectorAll('button.asset-item[role=option]')].filter(shown).map((b) => { const t = b.querySelector('.asset-title'); const img = b.querySelector('img'); return Object.assign(box(b), { title: ((t && t.textContent) || '').trim(), full: text(b), selected: b.getAttribute('aria-selected') === 'true', thumb: (img && img.src) || null }); });
      const search = [...scope.querySelectorAll('input.search-input')].find(shown);
      const close = [...scope.querySelectorAll('button')].find((b) => { const i = icons(b); return i.length === 1 && i[0] === 'close'; });
      const ps = scope.querySelector('mat-select.sidebar-project-selector');
      return { open: shown(up), project: ps ? Object.assign(ctl(ps) || box(ps), { value: text(ps) }) : null, upload: ctl(up), add: ctl(scope.querySelector('.detail-add-to-prompt-btn')), search: search ? box(search) : null, close: ctl(close || null), options };
    }
    case 'newProject': {
      const b = [...document.querySelectorAll(NEW_PROJECT)].find((e) => shown(e) && icons(e).includes('add'));
      if (!b) return null;
      b.scrollIntoView({ block: 'center' });
      return ctl(b);
    }
    case 'directCommand': {
      const b = [...document.querySelectorAll('button.direct-command-option, [role=option].direct-command-option')].find((e) => shown(e) && (e.textContent || '').includes(q.command));
      return ctl(b || null);
    }
    case 'projectOption': {
      const o = [...overlay().querySelectorAll('mat-option')].find((e) => text(e) === q.title);
      if (!o) return null;
      o.scrollIntoView({ block: 'center' });
      return box(o);
    }
    case 'character': {
      const m = /\/character\/([0-9a-f-]{36})/.exec(location.pathname);
      const main = document.querySelector('main') || document.body;
      const up = [...main.querySelectorAll('button')].find((b) => shown(b) && !b.classList.contains('sidebar-upload-btn') && icons(b).includes('upload'));
      const name = document.querySelector('input.name-input');
      const nameRow = name && name.parentElement;
      const editName = nameRow ? [...nameRow.parentElement.querySelectorAll('button')].find((b) => icons(b).includes('edit')) : null;
      const card = document.querySelector('button.voice-card-start-btn');
      const head = [...document.querySelectorAll('button')].filter((b) => shown(b) && b.getBoundingClientRect().top < 80 && !icons(b).length && text(b));
      const done = head.find((b) => /tonal/.test(b.className)) || head[head.length - 1] || null;
      const pers = document.querySelector('textarea.personality-textarea');
      return {
        url: location.href,
        characterId: m ? m[1] : null,
        upload: ctl(up || null),
        name: name ? field(name) : null,
        editName: ctl(editName || null),
        voiceEmpty: ctl(document.querySelector('button.voice-selector-empty-btn, button.voice-selector-empty')),
        voice: card ? text(card) : null,
        voiceRemove: ctl(document.querySelector('button.voice-remove-btn')),
        personality: pers ? field(pers) : null,
        done: ctl(done),
        portrait: [...main.querySelectorAll('img')].some((i) => shown(i) && MEDIA_IMG.test(i.src || '')),
        busy: [...main.querySelectorAll('*')].some((e) => !e.children.length && /^\d{1,3}%$/.test((e.textContent || '').trim()) && shown(e)),
      };
    }
    case 'voice': {
      const sample = document.querySelector('textarea.sample-dialogue-input');
      const dlg = (sample && (sample.closest('mat-dialog-container') || sample.closest('.cdk-overlay-pane'))) || null;
      if (!dlg || !shown(sample)) return { open: false, search: null, items: [], sample: null, performance: null, add: null, close: null };
      const search = [...dlg.querySelectorAll('input.search-input')].find(shown);
      const items = [...dlg.querySelectorAll('button.asset-item')].filter(shown).map((b) => { const t = b.querySelector('.asset-title'); const full = text(b); return Object.assign(box(b), { title: ((t && t.textContent) || full.split(' ')[0] || '').trim(), selected: b.classList.contains('asset-item-active') || b.getAttribute('aria-selected') === 'true' }); });
      const perf = dlg.querySelector('textarea.performance-input');
      const close = [...dlg.querySelectorAll('button')].find((b) => { const i = icons(b); return i.length === 1 && i[0] === 'close'; });
      return { open: true, search: search ? box(search) : null, items, sample: field(sample), performance: perf ? field(perf) : null, add: ctl(dlg.querySelector('.detail-add-to-prompt-btn')), close: ctl(close || null) };
    }
    case 'source': {
      const idOf = (u) => { const m = (u || '').match(/\/(?:image|video)\/([0-9a-f-]{36})(?:[/?#]|$)/); return m ? m[1] : null; };
      const ids = [...document.querySelectorAll('.chip-image[src]')].map(e => idOf(e.getAttribute('src')));
      for (const v of document.querySelectorAll('video.video-element, video.video-canvas')) if (shown(v)) ids.push(idOf(v.currentSrc || v.getAttribute('src')));
      const model = [...document.querySelectorAll('.model-chip, button')].filter(shown).map(text).find(t => t.includes('Omni 1.2 Flash')) || '';
      return { mediaIds: [...new Set(ids.filter(Boolean))], model };
    }
    case 'history': {
      const tiles = [...document.querySelectorAll('flow-editor-history-step-image flow-tile-container, flow-editor-history-step-video flow-tile-container, flow-editor-history-panel flow-tile-container')].filter((e, i, a) => a.indexOf(e) === i);
      if (typeof q.index === 'number' && tiles[q.index]) tiles[q.index].scrollIntoView({ block: 'center' });
      const toggle = [...document.querySelectorAll('header button, flow-editor-header button')].find((b) => shown(b) && icons(b).includes('history'));
      return { toggle: ctl(toggle || null), tiles: tiles.map((t) => { const img = t.querySelector('img'); const txt = (t.innerText || ''); const busy = /\b\d{1,3}%\b/.test(txt) || !!t.querySelector('mat-spinner, mat-progress-bar, [role=progressbar]'); return Object.assign(box(t), { selected: t.classList.contains('selected'), img: (img && img.src) || null, mediaId: (img && img.getAttribute('data-media-id')) || null, busy }); }) };
    }
    case 'timeline': {
      const clips = [...document.querySelectorAll('.timeline-contents .clip')].filter(shown).map((c) => Object.assign(box(c), { last: c.classList.contains('is-last'), selected: c.classList.contains('selected') }));
      const add = [...document.querySelectorAll('.add-clip-button-container button')].find(shown);
      return { clips, add: ctl(add || null) };
    }
    case 'focus': {
      const e = document.activeElement;
      const editable = !!e && (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA' || e.isContentEditable);
      return { editable, value: editable ? (e.isContentEditable ? (e.innerText || '') : (e.value || '')) : '' };
    }
    case 'dialog': {
      const d = [...document.querySelectorAll('mat-dialog-container, [role=alertdialog]')].find(shown);
      if (!d) return { open: false, text: '', buttons: [] };
      const bs = [...d.querySelectorAll('mat-dialog-actions button, .mat-mdc-dialog-actions button, [role=alertdialog] button')].filter(shown);
      return { open: true, text: text(d).slice(0, 500), buttons: (bs.length ? bs : [...d.querySelectorAll('button')]).map((b) => { const c = ctl(b); return c && Object.assign(c, { primary: /primary|filled|unelevated|flat-button/.test(String(b.className)) && !/secondary|tonal|transparent|text-button/.test(String(b.className)) }); }).filter(Boolean) };
    }
    case 'option': {
      const b = [...document.querySelectorAll('button.asset-item[role=option]')].find((e) => (((e.querySelector('.asset-title') || {}).textContent) || '').trim() === q.title);
      if (!b) return null;
      b.scrollIntoView({ block: 'center' });
      const selected = b.getAttribute('aria-selected') === 'true';
      const img = b.querySelector('img') || (selected ? [...document.querySelectorAll('flow-add-menu-detail-pane img')].find(shown) : null);
      return Object.assign(box(b), { title: q.title, full: text(b), selected, thumb: (img && img.src) || null });
    }
    case 'tooltip':
      return num([...document.querySelectorAll('.credit-cost-tooltip')].filter(shown).map((e) => e.textContent || '').join(' '));
    case 'images': {
      const out = {};
      for (const img of document.querySelectorAll('img')) { const m = /^https:\/\/flow-content\.google\/image\/([0-9a-f-]{36})\?/.exec(img.src || ''); if (m) out[m[1]] = img.src; }
      for (const img of document.querySelectorAll('img[data-media-id]')) { const id = img.getAttribute('data-media-id'); if (id && !out[id] && /^https:\/\/(?:flow\.google\.com|lh3\.googleusercontent\.com)\/asb\//.test(img.src || '')) out[id] = img.src; }
      return out;
    }
    case 'media': {
      const out = [];
      const seen = new Set();
      for (const v of document.querySelectorAll('video')) {
        const src = v.currentSrc || v.src || (v.querySelector('source') && v.querySelector('source').src) || '';
        const m = /^https:\/\/flow-content\.google\/video\/([0-9a-f-]{36})\?/.exec(src);
        const id = (m && m[1]) || v.getAttribute('data-media-id') || (v.closest('[data-media-id]') && v.closest('[data-media-id]').getAttribute('data-media-id')) || '';
        if (id && src && !seen.has('v:' + id)) {
          seen.add('v:' + id);
          out.push({ mediaId: id, url: src, kind: 'video', ready: true, isVideoTile: true });
        }
      }
      for (const vt of document.querySelectorAll('flow-video-tile')) {
        const img = vt.querySelector('img');
        const src = (img && img.src) || '';
        if (src && /^https:\/\/(?:flow-content\.google\/|flow\.google\.com\/asb\/|lh3\.googleusercontent\.com\/asb\/)/.test(src)) {
          const key = 'vt:' + src.split('?')[0];
          if (!seen.has(key)) {
            seen.add(key);
            const r = vt.getBoundingClientRect();
            out.push({
              mediaId: key,
              url: src,
              kind: 'video_tile',
              ready: !!(img && img.complete && img.naturalWidth > 0 && r.width > 10 && r.height > 10),
              isVideoTile: true,
              x: Math.round(r.left + r.width / 2),
              y: Math.round(r.top + r.height / 2),
            });
          }
        }
      }
      for (const img of document.querySelectorAll('img[data-media-id]')) {
        const id = img.getAttribute('data-media-id');
        const src = img.src || '';
        if (id && !seen.has(id) && /^https:\/\/(?:flow-content\.google\/|flow\.google\.com\/asb\/|lh3\.googleusercontent\.com\/asb\/)/.test(src)) {
          seen.add(id);
          const tile = img.closest('flow-tile-container, [role=listitem], .tile-container') || img.parentElement;
          const tileTxt = tile ? (tile.innerText || '') : '';
          const isVid = !!(tile && (tile.querySelector('video') || /\b0:\d\d\b/.test(tileTxt) || icons(tile).includes('play_arrow') || icons(tile).includes('videocam')));
          const r = img.getBoundingClientRect();
          out.push({ mediaId: id, url: src, kind: 'image', ready: !!(img.complete && img.naturalWidth > 0), isVideoTile: isVid, x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) });
        }
      }
      for (const img of document.querySelectorAll('img')) {
        const m = /^https:\/\/flow-content\.google\/image\/([0-9a-f-]{36})\?/.exec(img.src || '');
        if (m && !seen.has(m[1])) {
          seen.add(m[1]);
          out.push({ mediaId: m[1], url: img.src, kind: 'image', ready: !!(img.complete && img.naturalWidth > 0), isVideoTile: false });
        }
      }
      let failIdx = 0;
      for (const tile of document.querySelectorAll('flow-tile-container, flow-grid-tile-container')) {
        const t = (tile.innerText || '').replace(/\s+/g, ' ').trim();
        if (/failed to generate|you will be refunded/i.test(t)) {
          const row = tile.closest('.batch-container');
          const rowTxt = row ? (row.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 80) : String(failIdx);
          const key = 'fail:' + rowTxt;
          failIdx++;
          if (!seen.has(key)) {
            seen.add(key);
            out.push({ mediaId: key, url: t.slice(0, 160), kind: 'failed', ready: true, isVideoTile: false });
          }
        }
      }
      return out;
    }
  }
  return null;
}"#;

pub fn probe_expression(q: &Query) -> String {
    let encoded = serde_json::to_string(q).unwrap_or_else(|_| "{}".to_string());
    format!("({PROBE_JS})({encoded})")
}

static SIZE_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(?\b\d+\s?[pPkK]\b\)?").unwrap());
static PRICE_NUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d[\d.,]*)\s*\p{L}{2,}").unwrap());

pub fn menu_item_upscale<'a>(
    items: &'a [MenuItemState],
    to: UpscaleTarget,
) -> Option<&'a MenuItemState> {
    let prefix = match to {
        UpscaleTarget::P1080 => "1080p",
        UpscaleTarget::P720 => "720p",
    };
    items.iter().find(|i| {
        i.label == prefix
            || i.label
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    })
}

pub fn menu_item_1080(items: &[MenuItemState]) -> Option<&MenuItemState> {
    menu_item_upscale(items, UpscaleTarget::P1080)
}

pub fn menu_item_price(label: &str, text: &str) -> Option<i64> {
    let combined = format!("{label} {text}");
    let stripped = SIZE_TOKEN_RE.replace_all(&combined, " ");
    let cap = PRICE_NUM_RE.captures(&stripped)?;
    let digits = cap[1].replace(['.', ','], "");
    digits.parse::<i64>().ok()
}

pub fn menu_item_image_upscale<'a>(
    items: &'a [MenuItemState],
    to: ImageUpscaleTarget,
) -> Option<&'a MenuItemState> {
    let prefix = match to {
        ImageUpscaleTarget::K2 => "2k",
        ImageUpscaleTarget::K4 => "4k",
        ImageUpscaleTarget::K8 => "8k",
    };
    items.iter().find(|i| {
        let low = i.label.to_ascii_lowercase();
        low == prefix
            || low
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with('('))
    })
}

pub fn menu_item_aspect<'a>(
    items: &'a [MenuItemState],
    aspect: &str,
) -> Option<&'a MenuItemState> {
    let low_aspect = aspect.to_ascii_lowercase();
    let prefix = format!("{low_aspect} ");
    items.iter().find(|i| {
        let low = i.label.to_ascii_lowercase();
        low == low_aspect || low.starts_with(&prefix)
    })
}

pub fn radio_by_thinking_level<'a>(
    s: &'a SettingsState,
    level: ThinkingLevel,
) -> Option<&'a Radio> {
    let want = match level {
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::ExtraThorough => "extra thorough",
    };
    s.radios
        .iter()
        .find(|r| r.ctl.text.trim().eq_ignore_ascii_case(want))
}

pub fn radio_by_icon<'a>(s: &'a SettingsState, icon: &str) -> Option<&'a Radio> {
    s.radios
        .iter()
        .find(|r| r.ctl.icons.iter().any(|ic| ic == icon))
}

pub fn radio_by_label<'a>(s: &'a SettingsState, label: &str) -> Option<&'a Radio> {
    s.radios.iter().find(|r| r.ctl.text == label)
}

pub fn radio_by_duration<'a>(s: &'a SettingsState, sec: u8) -> Option<&'a Radio> {
    let sec_str = sec.to_string();
    s.radios.iter().find(|r| {
        let Some(rest) = r.ctl.text.strip_prefix(&sec_str) else {
            return false;
        };
        let unit = rest.trim_start();
        unit.chars().count() <= 8 && unit.chars().all(char::is_alphabetic)
    })
}

pub fn menu_item_extend(items: &[MenuItemState]) -> Option<&MenuItemState> {
    items
        .iter()
        .find(|i| i.ctl.icons.iter().any(|ic| ic == "keyboard_double_arrow_right"))
}

pub fn voice_shown(card: Option<&str>, preset: &str) -> bool {
    let Some(card) = card else {
        return false;
    };
    let want = preset.to_ascii_lowercase();
    card.to_ascii_lowercase()
        .split_whitespace()
        .any(|w| w == want)
}

pub fn aspect_icon(aspect: &str) -> Option<&'static str> {
    Some(match aspect {
        "16:9" => "crop_16_9",
        "9:16" => "crop_9_16",
        "4:3" => "crop_landscape",
        "1:1" => "crop_square",
        "3:4" => "crop_portrait",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ctl(text: &str, icons: &[&str]) -> Ctl {
        Ctl {
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 24.0,
            in_view: true,
            text: text.into(),
            icons: icons.iter().map(|s| s.to_string()).collect(),
            disabled: false,
            checked: false,
        }
    }

    #[test]
    fn matches_ui_controls_and_prices_language_independently() {
        assert_eq!(menu_item_price("4K · 50 credits", ""), Some(50));
        assert_eq!(menu_item_price("1080p Original", ""), None);
        assert_eq!(menu_item_price("720p Upscaled", "20 tín dụng"), Some(20));

        let settings = SettingsState {
            radios: vec![
                Radio {
                    ctl: mk_ctl("Video", &["videocam"]),
                    group: "kind".into(),
                },
                Radio {
                    ctl: mk_ctl("4 giây", &[]),
                    group: "dur".into(),
                },
                Radio {
                    ctl: mk_ctl("720p", &[]),
                    group: "res".into(),
                },
            ],
            model: None,
            aspect: None,
            cost: Some(10),
            duration: None,
        };
        assert!(radio_by_icon(&settings, "videocam").is_some());
        assert!(radio_by_duration(&settings, 4).is_some());
        assert!(radio_by_label(&settings, "720p").is_some());
        assert_eq!(aspect_icon("16:9"), Some("crop_16_9"));
        assert!(voice_shown(Some("sulafat custom"), "Sulafat"));
        assert!(probe_expression(&Query::Page).contains(r#"{"kind":"page"}"#));
        assert!(probe_expression(&Query::Segments).contains(r#"{"kind":"segments"}"#));

        // NB3 image upscale, 15 aspects (including Original), and ThinkingLevel matching
        let dl_menu = vec![
            MenuItemState { ctl: mk_ctl("1K Original size (1K)", &[]), label: "1K Original size (1K)".into() },
            MenuItemState { ctl: mk_ctl("2K Upscaled", &[]), label: "2K Upscaled".into() },
            MenuItemState { ctl: mk_ctl("4K Upscaled", &[]), label: "4K Upscaled".into() },
            MenuItemState { ctl: mk_ctl("8K Upscaled", &[]), label: "8K Upscaled".into() },
        ];
        assert_eq!(menu_item_image_upscale(&dl_menu, ImageUpscaleTarget::K2).unwrap().label, "2K Upscaled");
        assert_eq!(menu_item_image_upscale(&dl_menu, ImageUpscaleTarget::K4).unwrap().label, "4K Upscaled");
        assert_eq!(menu_item_image_upscale(&dl_menu, ImageUpscaleTarget::K8).unwrap().label, "8K Upscaled");

        let aspect_menu = vec![
            MenuItemState { ctl: mk_ctl("Original", &[]), label: "Original".into() },
            MenuItemState { ctl: mk_ctl("21:9 Cinematic", &[]), label: "21:9 Cinematic".into() },
            MenuItemState { ctl: mk_ctl("8:1 Wide banner", &[]), label: "8:1 Wide banner".into() },
        ];
        assert_eq!(menu_item_aspect(&aspect_menu, "original").unwrap().label, "Original");
        assert_eq!(menu_item_aspect(&aspect_menu, "21:9").unwrap().label, "21:9 Cinematic");
        assert_eq!(menu_item_aspect(&aspect_menu, "8:1").unwrap().label, "8:1 Wide banner");

        let nb3_settings = SettingsState {
            radios: vec![
                Radio { ctl: mk_ctl("1k", &[]), group: "res".into() },
                Radio { ctl: mk_ctl("2k", &[]), group: "res".into() },
                Radio { ctl: mk_ctl("Low", &[]), group: "thinking".into() },
                Radio { ctl: mk_ctl("Medium", &[]), group: "thinking".into() },
                Radio { ctl: mk_ctl("High", &[]), group: "thinking".into() },
            ],
            model: None,
            aspect: None,
            cost: Some(0),
            duration: None,
        };
        assert!(radio_by_thinking_level(&nb3_settings, ThinkingLevel::High).is_some());
        assert!(radio_by_label(&nb3_settings, "2k").is_some());
    }
}
