import { signal, type Signal } from "nsh";
import { FlowDockEngine } from "flowdock/native";

// ============================================================================
// Domain & Bridge Types (mirroring crates/flowdock-domain & flowdock-service)
// ============================================================================

export type ChromeState = "stopped" | "starting" | "running" | "stopping" | "error";
export type ChromeMode = "control" | "plain";
export type BrowserEngine = "auto" | "cef" | "chrome";
export type Locale = "en" | "zh-CN" | "zh-TW" | "ja";
export type ControlMode = "agent_managed" | "human_takeover" | "needs_human";
export type SessionState = "signed_in" | "signed_out" | "unknown";
export type ProxyScheme = "http" | "https" | "socks5";
export type FollowMode = "proxy" | "system" | "fixed";
export type WaitMode = "full" | "light" | "closed";
export type FlowKind = "image" | "video";
export type JobMode =
  | "image"
  | "image_edit"
  | "image_upscale"
  | "image_segment"
  | "video_text"
  | "video_frames"
  | "video_ingredients"
  | "video_upscale"
  | "video_extend"
  | "video_edit"
  | "character_sync";
export type UpscaleTarget = "1080p" | "720p";
export type ImageUpscaleTarget = "2k" | "4k" | "8k";
export type ThinkingLevel = "low" | "medium" | "high" | "extra_thorough";
export type SegmentAction =
  | "edit"
  | "remove_background"
  | "extract_layer"
  | "recolor"
  | "remove_object"
  | "transform";
export type OutputVariant =
  | "original"
  | "1080p"
  | "720p"
  | "2k"
  | "4k"
  | "8k"
  | "extended"
  | "edited"
  | "transparent"
  | "layer"
  | "removed"
  | "recolored"
  | "transformed";
export type FollowUpKind = "extend" | "edit";
export type JobStatus = "queued" | "running" | "done" | "failed" | "cancelled";
export type JobStage =
  | "waiting"
  | "opening"
  | "project"
  | "settings"
  | "assets"
  | "images"
  | "prompt"
  | "price"
  | "submitting"
  | "generating"
  | "downloading";
export type JobOrigin = "studio" | "batch" | "api" | "mcp" | "sync";
export type LogoState = "pending" | "removed" | "none" | "failed";
export type ApiScope = "read" | "generate" | "characters";
export type RemoteMode = "off" | "quick" | "named";
export type RemoteState =
  | "off"
  | "waiting_api"
  | "downloading"
  | "starting"
  | "verifying"
  | "online"
  | "retrying"
  | "error";
export type VoiceGender = "female" | "male" | "neutral";

export interface TabInfo {
  id: string;
  title: string;
  url: string;
  active: boolean;
}

export interface ChromeView {
  state: ChromeState;
  mode: ChromeMode | null;
  startedAt: number | null;
  error: string | null;
  tabs: TabInfo[];
  parked: boolean;
  resting: boolean;
  engine?: BrowserEngine | null;
  controlMode?: ControlMode;
  takeoverReason?: string | null;
}

export interface ProxyCheck {
  ok: boolean;
  checkedAt: number;
  ip?: string | null;
  country?: string | null;
  countryCode?: string | null;
  city?: string | null;
  timezone?: string | null;
  latencyMs?: number | null;
  error?: string | null;
}

export interface ProxyView {
  scheme: ProxyScheme;
  host: string;
  port: number;
  username?: string | null;
  hasPassword: boolean;
  lastCheck: ProxyCheck | null;
}

export interface FollowPref {
  mode: FollowMode;
  value: string | null;
}

export interface NetworkPrefs {
  timezone: FollowPref;
  language: FollowPref;
}

export interface AppliedNetwork {
  timezone: string | null;
  languages: string[] | null;
  at: number;
  countryCode?: string | null;
  machineClock?: boolean | null;
  wantedTimezone?: string | null;
}

export interface NetworkView {
  prefs: NetworkPrefs;
  applied: AppliedNetwork | null;
}

export interface SessionView {
  state: SessionState;
  checkedAt: number | null;
}

export interface FlowAccountView {
  credits: number | null;
  creditsAt: number | null;
}

export interface Profile {
  id: string;
  name: string;
  avatar: number;
  note: string;
  createdAt: number;
  updatedAt: number;
  lastOpenedAt: number | null;
  proxy: ProxyView | null;
  chrome: ChromeView;
  session: SessionView;
  network: NetworkView;
  flow: FlowAccountView;
}

export type ProxyChange =
  | { mode: "keep" }
  | { mode: "none" }
  | { mode: "set"; raw: string };

export interface ProfileInput {
  name: string;
  avatar: number;
  note: string;
  proxy: ProxyChange;
  network?: NetworkPrefs | null;
}

export interface UpscaleSource {
  jobId: string;
  index: number;
  mediaId: string;
  itemId: string;
  projectId: string;
  sceneId?: string | null;
}

export interface ImageSegmentBox {
  id: string;
  label: string;
  xPm: number;
  yPm: number;
  wPm: number;
  hPm: number;
}

export interface SpatialTransform {
  dxPm: number;
  dyPm: number;
  scalePct: number;
  rotationDeg: number;
}

export interface SegmentEditSpec {
  action: SegmentAction;
  targetLabel: string;
  targetBox?: ImageSegmentBox | null;
  colorHex?: string | null;
  transform?: SpatialTransform | null;
}

export interface JobSpec {
  mode: JobMode;
  prompt: string;
  model: string;
  aspect: string;
  count: number;
  resolution?: string | null;
  durationSec?: number | null;
  startImage?: string | null;
  endImage?: string | null;
  refImages?: string[] | null;
  characters?: string[] | null;
  source?: UpscaleSource | null;
  upscaleTo?: UpscaleTarget | null;
  editVideo?: string | null;
  thinkingLevel?: ThinkingLevel | null;
  imageUpscaleTo?: ImageUpscaleTarget | null;
  transparentBg?: boolean | null;
  segmentEdit?: SegmentEditSpec | null;
}

export interface FollowUps {
  extend: boolean;
  edit: boolean;
  upscale: UpscaleTarget | null;
}

export interface OutputLogoInfo {
  state: LogoState;
  note: string | null;
  hasOriginal: boolean;
}

export interface Output {
  id: string;
  index: number;
  kind: FlowKind;
  name: string;
  bytes: number;
  url: string;
  favorite: boolean;
  variant?: OutputVariant | null;
  width?: number | null;
  height?: number | null;
  durationMs?: number | null;
  followUps?: FollowUps | null;
  inFlow: boolean;
  logo?: OutputLogoInfo | null;
  hasAlpha?: boolean;
  segments?: ImageSegmentBox[] | null;
}

export interface Job {
  id: string;
  batchId: string;
  profileId: string | null;
  pool: string[];
  pinned: boolean;
  spec: JobSpec;
  status: JobStatus;
  stage: JobStage | null;
  note: string | null;
  error: string | null;
  errorCode: string | null;
  estimate: number;
  price: number | null;
  charged: number | null;
  creditsAfter: number | null;
  attempts: number;
  createdAt: number;
  startedAt: number | null;
  submittedAt: number | null;
  finishedAt: number | null;
  outputs: Output[];
  expected: number;
  resumable: boolean;
  uncertain: boolean;
  paidRetry?: boolean | null;
  parentOutputId?: string | null;
  origin?: JobOrigin | null;
  ownerLabel?: string | null;
  characterIds?: string[] | null;
}

export interface BatchJobInput {
  mode: JobMode;
  model: string;
  aspect: string;
  count: number;
  resolution?: string | null;
  durationSec?: number | null;
  startImage?: string | null;
  endImage?: string | null;
  refImages?: string[] | null;
  characters?: string[] | null;
  editVideo?: string | null;
  thinkingLevel?: ThinkingLevel | null;
  transparentBg?: boolean | null;
  prompts: string[];
  profileIds: string[];
  distribute: "pool" | "each";
  origin?: JobOrigin | null;
}

export interface AssetRecord {
  token: string;
  name: string;
  localPath: string;
  bytes: number;
  kind: FlowKind;
  mime?: string | null;
  durationMs?: number | null;
  rightsConfirmedAt?: number | null;
  source: string;
  createdAt: number;
}

export type VoiceChoice =
  | { kind: "auto" }
  | { kind: "preset"; preset: string }
  | { kind: "custom"; base: string; description: string; sample: string };

export interface Character {
  id: string;
  name: string;
  personality: string;
  portraitToken: string;
  portraitPath?: string | null;
  bodyToken: string | null;
  voice: VoiceChoice;
  contentHash: string;
  createdAt: number;
  updatedAt: number;
}

export interface CharacterInput {
  name: string;
  personality: string;
  portrait: string | null;
  body: string | null;
  voice: VoiceChoice;
}

export interface RemoteView {
  mode: RemoteMode;
  state: RemoteState;
  progress: number | null;
  url: string | null;
  error: string | null;
  attempt: number;
  since: number | null;
  hostname: string | null;
  hasToken: boolean;
  tokenHint: string | null;
  port: number;
  vaultAvailable: boolean;
  tunnelVersion: string;
}

export interface OAuthGrantView {
  id: string;
  clientName: string;
  redirectHost: string;
  keyId: string;
  keyName: string;
  scopes: ApiScope[];
  createdAt: number;
  lastUsedAt: number | null;
  expiresAt: number;
}

export interface ApiKeyDraft {
  name: string;
  scopes: ApiScope[];
  dailyCap: number;
  remote: boolean;
}

export interface ApiKeyView {
  id: string;
  name: string;
  prefix: string;
  scopes: ApiScope[];
  dailyCap: number;
  spentToday: number;
  createdAt: number;
  lastUsedAt: number | null;
  revokedAt: number | null;
  remote: boolean;
}

export interface NewApiKeyResult {
  key: string;
  view: ApiKeyView;
}

export interface ApiAuditRecord {
  ts: number;
  keyId: string | null;
  transport: string;
  method: string;
  route: string;
  status: number;
  ms: number;
  remote: boolean;
  ip: string | null;
}

export interface ApiView {
  enabled: boolean;
  port: number;
  listening: boolean;
  error: string | null;
  keys: ApiKeyView[];
  remote: RemoteView;
  grants: OAuthGrantView[];
}

export interface Settings {
  thumbIntervalSec: number;
  maxRunning: number;
  chromePath: string | null;
  signInPlain: boolean;
  jobCreditCap: number;
  dailyCreditCap: number;
  autoStartChrome: boolean;
  pacingSec: number;
  maxConcurrent: number;
  jobsPerProfile: number;
  workItemsLimit: number;
  libraryDir: string | null;
  parkChrome: boolean;
  waitMode: WaitMode;
  agreeImageRights: boolean;
  chromeHoldSec: number;
  chromeIdleMin: number;
  removeLogo: boolean;
  apiEnabled: boolean;
  apiPort: number;
  remoteMode: RemoteMode;
  remoteHostname: string | null;
  remotePort: number;
  browserEngine?: BrowserEngine;
  language?: Locale;
}

export interface ChromeEnvInfo {
  found: boolean;
  path: string | null;
  version: string | null;
}

export interface Environment {
  version: string;
  platform: string;
  chrome: ChromeEnvInfo;
  cef?: ChromeEnvInfo;
  vaultAvailable: boolean;
  dataDir: string;
  libraryDir: string;
  logoEngine: boolean;
}

export interface QueueView {
  paused: boolean;
  active: Record<string, string>;
  holds: Record<string, string>;
  waiting: Record<string, string>;
}

export interface StudioSnapshot {
  profiles: Profile[];
  settings: Settings;
  env: Environment;
  jobs: Job[];
  jobsMore: boolean;
  queue: QueueView;
  characters: Character[];
  api: ApiView;
}

export type LiveButton = "left" | "middle" | "right";
export type MouseAction = "move" | "down" | "up";

export type LiveInput =
  | {
      kind: "mouse";
      tab_id: string;
      action: MouseAction;
      x: number;
      y: number;
      button: LiveButton;
      buttons: number;
      clicks: number;
      modifiers: number;
    }
  | {
      kind: "wheel";
      tab_id: string;
      x: number;
      y: number;
      dx: number;
      dy: number;
      modifiers: number;
    }
  | {
      kind: "key";
      tab_id: string;
      key: string;
      modifiers: number;
    }
  | {
      kind: "text";
      tab_id: string;
      text: string;
    };

export interface FrameSnapshot {
  profileId: string;
  tabId: string | null;
  src: string;
  at: number;
  width: number;
  height: number;
}

// ============================================================================
// Domain Constants (Models, Voices, Pricing)
// ============================================================================

export interface ModelInfo {
  id: string;
  label: string;
  kind: FlowKind;
  blurb: string;
  resolutions: readonly string[];
  durations: readonly number[];
  defaultDuration: number | null;
}

export const MODELS: readonly ModelInfo[] = [
  {
    id: "nano-banana-2.1",
    label: "Nano Banana 2.1",
    kind: "image",
    blurb: "Fast, crisp, 0 credits",
    resolutions: [],
    durations: [],
    defaultDuration: null,
  },
  {
    id: "nano-banana-3",
    label: "Nano Banana 3",
    kind: "image",
    blurb: "1K/2K · Alpha · Layer & Spatial Control · 0 cr",
    resolutions: ["1k", "2k"],
    durations: [],
    defaultDuration: null,
  },
  {
    id: "nano-banana-pro",
    label: "Nano Banana Pro",
    kind: "image",
    blurb: "Highest detail image, 0 credits",
    resolutions: [],
    durations: [],
    defaultDuration: null,
  },
  {
    id: "nano-banana-2-lite",
    label: "Nano Banana 2 Lite",
    kind: "image",
    blurb: "Lightest image model, 0 credits",
    resolutions: [],
    durations: [],
    defaultDuration: null,
  },
  {
    id: "omni-1.2-flash",
    label: "Omni 1.2 Flash",
    kind: "video",
    blurb: "3-15s video; >10s requires paid plan",
    resolutions: ["360p", "720p"],
    durations: [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    defaultDuration: 10,
  },
  {
    id: "omni-1.1-flash",
    label: "Omni 1.1 Flash",
    kind: "video",
    blurb: "Budget 360p/720p, 4-10s",
    resolutions: ["360p", "720p"],
    durations: [4, 6, 8, 10],
    defaultDuration: 4,
  },
  {
    id: "veo-3.1-lite",
    label: "Veo 3.1 Lite",
    kind: "video",
    blurb: "8s 720p, extendable",
    resolutions: [],
    durations: [],
    defaultDuration: null,
  },
  {
    id: "veo-3.1-fast",
    label: "Veo 3.1 Fast",
    kind: "video",
    blurb: "8s 720p, higher quality",
    resolutions: [],
    durations: [],
    defaultDuration: null,
  },
  {
    id: "veo-3.1-quality",
    label: "Veo 3.1 Quality",
    kind: "video",
    blurb: "8s 720p, highest quality",
    resolutions: [],
    durations: [],
    defaultDuration: null,
  },
];

export const IMAGE_ASPECTS = ["16:9", "4:3", "1:1", "3:4", "9:16"] as const;
export const IMAGE_ASPECTS_EXTRA = [
  "21:9",
  "3:2",
  "5:4",
  "4:1",
  "8:1",
  "4:5",
  "2:3",
  "1:4",
  "1:8",
] as const;
export const IMAGE_ASPECTS_ALL = [
  "original",
  "8:1",
  "4:1",
  "21:9",
  "16:9",
  "3:2",
  "4:3",
  "5:4",
  "1:1",
  "4:5",
  "3:4",
  "2:3",
  "9:16",
  "1:4",
  "1:8",
] as const;
export const IMAGE_ASPECT_LABELS: Record<string, string> = {
  original: "Original",
  "8:1": "8:1 Wide banner",
  "4:1": "4:1 Panoramic",
  "21:9": "21:9 Cinematic",
  "16:9": "16:9 Widescreen",
  "3:2": "3:2 Photo",
  "4:3": "4:3 TV",
  "5:4": "5:4 Print",
  "1:1": "1:1 Square",
  "4:5": "4:5 Social",
  "3:4": "3:4 Portrait",
  "2:3": "2:3 Poster",
  "9:16": "9:16 Stories",
  "1:4": "1:4 Tall banner",
  "1:8": "1:8 Skyscraper",
};
export const THINKING_LEVELS: readonly { id: ThinkingLevel; label: string }[] = [
  { id: "low", label: "Low" },
  { id: "medium", label: "Medium" },
  { id: "high", label: "High" },
  { id: "extra_thorough", label: "Extra" },
];
export const VIDEO_ASPECTS = ["16:9", "9:16"] as const;

export interface VoicePreset {
  id: string;
  gender: VoiceGender;
  description: string;
}

export const VOICES: readonly VoicePreset[] = [
  { id: "Achernar", gender: "female", description: "Female, soft, high pitch" },
  { id: "Achird", gender: "male", description: "Male, friendly, mid pitch" },
  { id: "Algenib", gender: "male", description: "Male, gravelly, low pitch" },
  { id: "Algieba", gender: "male", description: "Male, easy-going, mid-low pitch" },
  { id: "Alnilam", gender: "male", description: "Male, firm, mid-low pitch" },
  { id: "Aoede", gender: "female", description: "Female, breezy, mid pitch" },
  { id: "Autonoe", gender: "female", description: "Female, bright, mid pitch" },
  { id: "Callirrhoe", gender: "female", description: "Female, easy-going, mid pitch" },
  { id: "Charon", gender: "male", description: "Male, informative, lower pitch" },
  { id: "Despina", gender: "female", description: "Female, smooth, mid pitch" },
  { id: "Enceladus", gender: "male", description: "Male, breathy, lower pitch" },
  { id: "Erinome", gender: "female", description: "Female, clear, mid pitch" },
  { id: "Fenrir", gender: "male", description: "Male, excitable, younger pitch" },
  { id: "Gacrux", gender: "female", description: "Female, mature, mid pitch" },
  { id: "Iapetus", gender: "male", description: "Male, clear, mid-low pitch" },
  { id: "Kore", gender: "female", description: "Female, firm, mid pitch" },
  { id: "Laomedeia", gender: "female", description: "Female, upbeat, mid-high pitch" },
  { id: "Leda", gender: "female", description: "Female, youthful, mid-high pitch" },
  { id: "Orus", gender: "male", description: "Male, firm, mid-low pitch" },
  { id: "Puck", gender: "male", description: "Male, upbeat, mid pitch" },
  { id: "Pulcherrima", gender: "neutral", description: "Ungendered, forward, mid-high pitch" },
  { id: "Rasalgethi", gender: "male", description: "Male, informative, mid pitch" },
  { id: "Sadachbia", gender: "male", description: "Male, lively, low pitch" },
  { id: "Sadaltager", gender: "male", description: "Male, knowledgeable, mid pitch" },
  { id: "Schedar", gender: "male", description: "Male, even, mid-low pitch" },
  { id: "Sulafat", gender: "female", description: "Female, warm, mid pitch" },
  { id: "Umbriel", gender: "male", description: "Male, smooth, lower pitch" },
  { id: "Vindemiatrix", gender: "female", description: "Female, gentle, mid pitch" },
  { id: "Zephyr", gender: "female", description: "Female, bright, mid-high pitch" },
  { id: "Zubenelgenubi", gender: "male", description: "Male, casual, mid-low pitch" },
];

export function kindOfMode(mode: JobMode): FlowKind {
  return mode === "image" ||
    mode === "image_edit" ||
    mode === "image_upscale" ||
    mode === "image_segment" ||
    mode === "character_sync"
    ? "image"
    : "video";
}

export function estimateJobCredits(spec: {
  mode: JobMode;
  model: string;
  count: number;
  resolution?: string | null;
  durationSec?: number | null;
}): number {
  if (kindOfMode(spec.mode) === "image") return 0;
  let unit = 0;
  if (spec.mode === "video_upscale") {
    unit = spec.model === "omni-1.2-flash" ? 5 : 0;
  } else if (spec.mode === "video_extend" && spec.model !== "omni-1.2-flash") {
    unit = 10;
  } else if (spec.model === "omni-1.2-flash") {
    const d = spec.durationSec ?? 10;
    const mult = spec.resolution === "720p" ? 3 : 1;
    unit = (Math.min(d, 10) + Math.max(d - 10, 0) * 2) * mult;
  } else if (spec.model === "omni-1.1-flash") {
    const d = spec.durationSec ?? 4;
    const r = spec.resolution ?? "360p";
    const table: Record<string, number> = {
      "360p:4": 4,
      "360p:6": 5,
      "360p:8": 6,
      "360p:10": 7,
      "720p:4": 7,
      "720p:6": 10,
      "720p:8": 12,
      "720p:10": 15,
    };
    unit = table[`${r}:${d}`] ?? 0;
  } else if (spec.model === "veo-3.1-lite") {
    unit = 10;
  } else if (spec.model === "veo-3.1-fast") {
    unit = 20;
  } else if (spec.model === "veo-3.1-quality") {
    unit = 100;
  }
  return unit * spec.count;
}

// ============================================================================
// Toast & Bridge Wrapper
// ============================================================================

export interface ToastNotice {
  id: number;
  tone: "info" | "ok" | "error";
  message: string;
}

function errorMessage(err: unknown): string {
  if (err instanceof Error) return err.message;
  if (typeof err === "string") return err;
  try {
    return JSON.stringify(err);
  } catch {
    return "Unexpected error";
  }
}

export class FlowDockBridge {
  private readonly engine: FlowDockEngine;
  private lastSeq = 0;
  private pollTimer: number | undefined;
  private toastTimer: number | undefined;
  private disposed = false;
  private toastSeq = 0;
  private readonly busyKeys = new Set<string>();

  readonly snapshot: Signal<StudioSnapshot>;
  readonly busy: Signal<string | null>;
  readonly toast: Signal<ToastNotice | null>;

  constructor(pollMs = 500) {
    this.engine = new FlowDockEngine();
    this.lastSeq = this.engine.changeSeq;
    const initial = JSON.parse(this.engine.snapshotJson()) as StudioSnapshot;
    this.snapshot = signal<StudioSnapshot>(initial);
    this.busy = signal<string | null>(null);
    this.toast = signal<ToastNotice | null>(null);

    this.pollTimer = setInterval(() => {
      if (this.disposed) return;
      try {
        const seq = this.engine.changeSeq;
        if (seq !== this.lastSeq) {
          this.lastSeq = seq;
          this.refresh();
        }
      } catch {
        // Engine may already be disposed during teardown.
      }
    }, pollMs);
  }

  notify(tone: ToastNotice["tone"], message: string, durationMs = 4000): void {
    if (this.toastTimer !== undefined) {
      clearTimeout(this.toastTimer);
    }
    const id = ++this.toastSeq;
    this.toast.set({ id, tone, message });
    this.toastTimer = setTimeout(() => {
      if (!this.disposed && this.toast()?.id === id) {
        this.toast.set(null);
      }
    }, durationMs);
  }

  clearToast(): void {
    if (this.toastTimer !== undefined) {
      clearTimeout(this.toastTimer);
      this.toastTimer = undefined;
    }
    this.toast.set(null);
  }

  refresh(): StudioSnapshot {
    if (this.disposed) return this.snapshot();
    const seq = this.engine.changeSeq;
    const raw = this.engine.snapshotJson();
    const next = JSON.parse(raw) as StudioSnapshot;
    this.lastSeq = seq;
    this.snapshot.set(next);
    return next;
  }

  async invoke<T>(action: string, payload: unknown = {}, busyKey?: string): Promise<T> {
    if (this.disposed) {
      throw new Error("FlowDock engine has been disposed");
    }
    if (busyKey) {
      this.busyKeys.add(busyKey);
      this.busy.set(busyKey);
    }
    try {
      const resJson = await this.engine.invokeJson(action, JSON.stringify(payload ?? {}));
      const parsed = JSON.parse(resJson) as T;
      this.refresh();
      return parsed;
    } catch (err) {
      const msg = errorMessage(err);
      this.notify("error", msg, 5500);
      throw err;
    } finally {
      if (busyKey) {
        this.busyKeys.delete(busyKey);
        const remaining = Array.from(this.busyKeys);
        this.busy.set(remaining.length > 0 ? remaining[remaining.length - 1] : null);
      }
    }
  }

  // ---- Profiles ----

  createProfile(input: ProfileInput): Promise<Profile> {
    return this.invoke<Profile>("createProfile", input, "profile:save");
  }

  updateProfile(id: string, input: ProfileInput): Promise<Profile> {
    return this.invoke<Profile>("updateProfile", { id, input }, `profile:save:${id}`);
  }

  deleteProfile(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("deleteProfile", { id }, `profile:del:${id}`);
  }

  bulkAddProfiles(raw: string, prefix: string): Promise<Profile[]> {
    return this.invoke<Profile[]>("bulkAddProfiles", { raw, prefix }, "profile:bulk");
  }

  checkProxy(args: { profileId: string } | { raw: string }): Promise<ProxyCheck> {
    const key = "profileId" in args ? `proxy:${args.profileId}` : "proxy:raw";
    return this.invoke<ProxyCheck>("checkProxy", args, key);
  }

  startChrome(id: string, mode: ChromeMode = "control", url?: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>(
      "startChrome",
      url ? { id, mode, url } : { id, mode },
      `chrome:${id}`,
    );
  }

  stopChrome(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("stopChrome", { id }, `chrome:${id}`);
  }

  focusChrome(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("focusChrome", { id }, `focus:${id}`);
  }

  parkChrome(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("parkChrome", { id }, `park:${id}`);
  }

  takeOverBrowser(id: string, reason?: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>(
      "takeOverBrowser",
      reason ? { id, reason } : { id },
      `takeover:${id}`,
    );
  }

  handBackBrowser(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("handBackBrowser", { id }, `handback:${id}`);
  }

  openUrl(id: string, url: string, newTab = false): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("openUrl", { id, url, newTab }, `nav:${id}`);
  }

  activateTab(id: string, tabId: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("activateTab", { id, tabId });
  }

  closeTab(id: string, tabId: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("closeTab", { id, tabId });
  }

  refreshSession(id: string): Promise<SessionState> {
    return this.invoke<SessionState>("refreshSession", { id }, `session:${id}`);
  }

  sendInput(id: string, input: LiveInput): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("sendInput", { id, input });
  }

  async captureFrame(profileId: string): Promise<FrameSnapshot | null> {
    if (this.disposed) return null;
    try {
      const raw = await this.engine.captureFrameJson(profileId);
      return JSON.parse(raw) as FrameSnapshot | null;
    } catch {
      return null;
    }
  }

  // ---- Jobs & Library ----

  addJobs(input: BatchJobInput): Promise<Job[]> {
    return this.invoke<Job[]>("addJobs", input, "jobs:add");
  }

  cancelJob(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("cancelJob", { id }, `job:cancel:${id}`);
  }

  retryJob(id: string, force = false): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("retryJob", { id, force }, `job:retry:${id}`);
  }

  removeJobs(ids: string[]): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("removeJobs", { ids }, "jobs:remove");
  }

  setQueuePaused(paused: boolean): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("setQueuePaused", { paused }, "queue:pause");
  }

  releaseHold(profileId: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("releaseHold", { profileId }, `hold:${profileId}`);
  }

  setOutputFavorite(outputId: string, favorite: boolean): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("setOutputFavorite", { outputId, favorite });
  }

  followUpOutput(
    jobId: string,
    index: number,
    kind: FollowUpKind,
    prompt: string,
    opts?: {
      model?: string;
      durationSec?: number;
      aspect?: string;
      resolution?: string;
      thinkingLevel?: ThinkingLevel;
      transparentBg?: boolean;
    },
  ): Promise<Job> {
    return this.invoke<Job>(
      "followUpOutput",
      {
        jobId,
        index,
        kind,
        prompt,
        ...(opts?.model ? { model: opts.model } : {}),
        ...(opts?.durationSec != null ? { durationSec: opts.durationSec } : {}),
        ...(opts?.aspect ? { aspect: opts.aspect } : {}),
        ...(opts?.resolution ? { resolution: opts.resolution } : {}),
        ...(opts?.thinkingLevel ? { thinkingLevel: opts.thinkingLevel } : {}),
        ...(opts?.transparentBg != null ? { transparentBg: opts.transparentBg } : {}),
      },
      `followup:${jobId}:${index}`,
    );
  }

  upscaleOutput(jobId: string, index: number): Promise<Job> {
    return this.invoke<Job>("upscaleOutput", { jobId, index }, `upscale:${jobId}:${index}`);
  }

  upscaleImageOutput(jobId: string, index: number, target: ImageUpscaleTarget): Promise<Job> {
    return this.invoke<Job>(
      "upscaleImageOutput",
      { jobId, index, target },
      `imgupscale:${jobId}:${index}:${target}`,
    );
  }

  segmentEditOutput(
    jobId: string,
    index: number,
    segmentEdit: SegmentEditSpec,
    opts?: {
      prompt?: string;
      model?: string;
      resolution?: string;
      thinkingLevel?: ThinkingLevel;
    },
  ): Promise<Job> {
    return this.invoke<Job>(
      "segmentEditOutput",
      {
        jobId,
        index,
        prompt: opts?.prompt ?? "",
        segmentEdit,
        ...(opts?.model ? { model: opts.model } : {}),
        ...(opts?.resolution ? { resolution: opts.resolution } : {}),
        ...(opts?.thinkingLevel ? { thinkingLevel: opts.thinkingLevel } : {}),
      },
      `segment:${jobId}:${index}:${segmentEdit.action}`,
    );
  }

  inspectImageSegments(outputId: string): Promise<ImageSegmentBox[]> {
    return this.invoke<ImageSegmentBox[]>(
      "inspectImageSegments",
      { outputId },
      `inspect:${outputId}`,
    );
  }

  extractLastFrame(outputId: string): Promise<AssetRecord> {
    return this.invoke<AssetRecord>("extractLastFrame", { outputId }, `frame:${outputId}`);
  }

  cleanOutputLogo(outputId: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("cleanOutputLogo", { outputId }, `logo:${outputId}`);
  }

  stageFile(path: string): Promise<AssetRecord> {
    return this.invoke<AssetRecord>("stageFile", { path }, "stage:file");
  }

  async stagePickedFile(file: File): Promise<AssetRecord> {
    const buf = new Uint8Array(await file.arrayBuffer());
    const chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let b64 = "";
    for (let i = 0; i < buf.length; i += 3) {
      const a = buf[i];
      const b = i + 1 < buf.length ? buf[i + 1] : 0;
      const c = i + 2 < buf.length ? buf[i + 2] : 0;
      const trip = (a << 16) | (b << 8) | c;
      b64 += chars[(trip >> 18) & 63];
      b64 += chars[(trip >> 12) & 63];
      b64 += i + 1 < buf.length ? chars[(trip >> 6) & 63] : "=";
      b64 += i + 2 < buf.length ? chars[trip & 63] : "=";
    }
    return this.invoke<AssetRecord>(
      "stageBytes",
      { name: file.name || "image.png", dataBase64: b64 },
      "stage:file",
    );
  }

  // ---- Characters ----

  saveCharacter(input: CharacterInput, id?: string): Promise<Character> {
    return this.invoke<Character>("saveCharacter", id ? { id, input } : { input }, "char:save");
  }

  deleteCharacter(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("deleteCharacter", { id }, `char:del:${id}`);
  }

  syncCharacters(characterIds: string[], profileIds: string[]): Promise<Job[]> {
    return this.invoke<Job[]>(
      "syncCharacters",
      { characterIds, profileIds },
      "char:sync",
    );
  }

  // ---- Settings & API ----

  updateSettings(next: Settings): Promise<Settings> {
    return this.invoke<Settings>("updateSettings", next, "settings:save");
  }

  setApiServer(enabled: boolean, port: number): Promise<ApiView> {
    return this.invoke<ApiView>("setApiServer", { enabled, port }, "api:server");
  }

  createApiKey(draft: ApiKeyDraft): Promise<NewApiKeyResult> {
    return this.invoke<NewApiKeyResult>("createApiKey", draft, "api:key");
  }

  revokeApiKey(id: string): Promise<{ ok: boolean }> {
    return this.invoke<{ ok: boolean }>("revokeApiKey", { id }, `api:revoke:${id}`);
  }

  listApiAudit(): Promise<ApiAuditRecord[]> {
    return this.invoke<ApiAuditRecord[]>("listApiAudit", {}, "api:audit");
  }

  setRemoteAccess(args: {
    mode: RemoteMode;
    hostname?: string | null;
    token?: string | null;
    port?: number | null;
  }): Promise<ApiView> {
    return this.invoke<ApiView>("setRemoteAccess", args, "api:remote");
  }

  agentGuide(): Promise<{ markdown: string }> {
    return this.invoke<{ markdown: string }>("agentGuide", {}, "api:guide");
  }

  openInFinder(targetPath: string): void {
    if (this.disposed) return;
    try {
      this.engine.openInFinder(targetPath);
    } catch (err) {
      this.notify("error", errorMessage(err));
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (this.pollTimer !== undefined) {
      clearInterval(this.pollTimer);
      this.pollTimer = undefined;
    }
    if (this.toastTimer !== undefined) {
      clearTimeout(this.toastTimer);
      this.toastTimer = undefined;
    }
    try {
      this.engine.shutdown();
    } catch {
      // ignore
    }
    try {
      this.engine.dispose();
    } catch {
      // ignore
    }
  }
}
