import { Clipboard, computed, effect, Scroll, signal, Text, View, type JSX } from "nsh";
import { Button } from "nsh/base";
import type {
  ApiAuditRecord,
  ApiScope,
  BrowserEngine,
  FlowDockBridge,
  Locale,
  NewApiKeyResult,
  RemoteMode,
  Settings,
  WaitMode,
} from "../bridge";
import { LOCALE_OPTIONS, localeSignal, t } from "../i18n";
import { Icon, type IconName } from "./icons";
import {
  ActionButton,
  Card,
  ChipGroup,
  Field,
  formatTimeAgo,
  ModalDialog,
  Pill,
  TextInput,
  ToggleSwitch,
  type ChipOption,
} from "./primitives";
import { MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

function browserEngineOptions(): ChipOption<BrowserEngine>[] {
  return [
    { value: "auto", label: t("settings.engineAuto"), testID: "settings-engine-auto" },
    { value: "cef", label: t("settings.engineCef"), testID: "settings-engine-cef" },
    { value: "chrome", label: t("settings.engineChrome"), testID: "settings-engine-chrome" },
  ];
}

function waitModeOptions(): ChipOption<WaitMode>[] {
  return [
    { value: "full", label: t("settings.waitFull"), testID: "settings-wait-full" },
    { value: "light", label: t("settings.waitLight"), testID: "settings-wait-light" },
    { value: "closed", label: t("settings.waitClosed"), testID: "settings-wait-closed" },
  ];
}

function remoteModeOptions(): ChipOption<RemoteMode>[] {
  return [
    { value: "off", label: t("settings.remoteOff") },
    { value: "quick", label: t("settings.remoteQuick") },
    { value: "named", label: t("settings.remoteNamed") },
  ];
}

const ALL_SCOPES: readonly ApiScope[] = ["read", "generate", "characters"];

function SettingsSectionHeader(props: {
  icon: IconName;
  title: string;
  description: string;
  right?: JSX.Element;
}) {
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        flexWrap: "wrap",
        gap: 10,
      }}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1, minWidth: 240 }}>
        <View
          style={{
            width: 30,
            height: 30,
            borderRadius: 8,
            borderCurve: "continuous",
            backgroundColor: STUDIO.accentTintBg,
            borderWidth: 1,
            borderColor: STUDIO.borderAccent,
            alignItems: "center",
            justifyContent: "center",
            flexShrink: 0,
          }}
        >
          <Icon name={props.icon} size={14} color={STUDIO.accentBright} />
        </View>
        <View style={{ flex: 1, gap: 1 }}>
          <Text
            style={{
              fontSize: 14.5,
              fontWeight: "650",
              letterSpacing: -0.2,
              color: STUDIO.textPrimary,
            }}
          >
            {props.title}
          </Text>
          <Text style={{ fontSize: 12, color: STUDIO.textSecondary }}>
            {props.description}
          </Text>
        </View>
      </View>
      <If when={props.right}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
          {props.right}
        </View>
      </If>
    </View>
  );
}

/** macOS System Settings style borderless toggle row: text left, switch right, subtle hairline dividers */
function ToggleRow(props: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  description?: string;
  testID?: string;
  first?: boolean;
}) {
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 16,
        paddingVertical: 11,
        borderTopWidth: props.first ? 0 : 1,
        borderTopColor: STUDIO.borderSubtle,
      }}
    >
      <View style={{ flex: 1, gap: 2 }}>
        <Text style={{ fontSize: 13, fontWeight: "500", color: STUDIO.textPrimary }}>
          {props.label}
        </Text>
        <If when={props.description}>
          <Text style={{ fontSize: 11.5, color: STUDIO.textTertiary, lineHeight: 16 }}>
            {props.description}
          </Text>
        </If>
      </View>
      <ToggleSwitch
        testID={props.testID}
        checked={props.checked}
        onChange={props.onChange}
      />
    </View>
  );
}

export function SettingsScreen(props: { bridge: FlowDockBridge }) {
  const s0 = props.bridge.snapshot().settings;
  let lastSyncedJson = JSON.stringify(s0);

  // Editable form signals synced from backend snapshot only when settings actually change
  const browserEngine = signal<BrowserEngine>(s0.browserEngine ?? "auto");
  const chromePath = signal<string>(s0.chromePath ?? "");
  const chromeIdleMin = signal<string>(String(s0.chromeIdleMin));
  const maxRunning = signal<string>(String(s0.maxRunning));
  const parkChrome = signal<boolean>(s0.parkChrome);
  const autoStartChrome = signal<boolean>(s0.autoStartChrome);
  const signInPlain = signal<boolean>(s0.signInPlain);

  const waitMode = signal<WaitMode>(s0.waitMode);
  const maxConcurrent = signal<string>(String(s0.maxConcurrent));
  const pacingSec = signal<string>(String(s0.pacingSec));
  const removeLogo = signal<boolean>(s0.removeLogo);
  const agreeImageRights = signal<boolean>(s0.agreeImageRights);

  const jobCreditCap = signal<string>(String(s0.jobCreditCap));
  const dailyCreditCap = signal<string>(String(s0.dailyCreditCap));

  const apiPort = signal<string>(String(s0.apiPort));
  const remoteMode = signal<RemoteMode>(s0.remoteMode);
  const remoteHostname = signal<string>(s0.remoteHostname ?? "");
  const remoteToken = signal<string>("");
  const remotePort = signal<string>(String(s0.remotePort));

  // Progressive disclosure toggles
  const showMcpJson = signal<boolean>(false);

  // API key creation & audit & guide modals
  const keyModalOpen = signal<boolean>(false);
  const keyName = signal<string>("Local Agent");
  const keyDailyCap = signal<string>("200");
  const keyRemote = signal<boolean>(false);
  const keyScopes = signal<ApiScope[]>(["read", "generate", "characters"]);
  const createdKey = signal<NewApiKeyResult | null>(null);

  const auditLogs = signal<ApiAuditRecord[]>([]);
  const auditOpen = signal<boolean>(false);
  const guideMarkdown = signal<string | null>(null);

  // Sync only when backend settings JSON genuinely changes (never wipe in-progress edits on 500ms polls)
  effect(() => {
    const s = props.bridge.snapshot().settings;
    const nextJson = JSON.stringify(s);
    if (nextJson === lastSyncedJson) return;
    lastSyncedJson = nextJson;

    browserEngine.set(s.browserEngine ?? "auto");
    chromePath.set(s.chromePath ?? "");
    chromeIdleMin.set(String(s.chromeIdleMin));
    maxRunning.set(String(s.maxRunning));
    parkChrome.set(s.parkChrome);
    autoStartChrome.set(s.autoStartChrome);
    signInPlain.set(s.signInPlain);

    waitMode.set(s.waitMode);
    maxConcurrent.set(String(s.maxConcurrent));
    pacingSec.set(String(s.pacingSec));
    removeLogo.set(s.removeLogo);
    agreeImageRights.set(s.agreeImageRights);

    jobCreditCap.set(String(s.jobCreditCap));
    dailyCreditCap.set(String(s.dailyCreditCap));

    apiPort.set(String(s.apiPort));
    remoteMode.set(s.remoteMode);
    remoteHostname.set(s.remoteHostname ?? "");
    remotePort.set(String(s.remotePort));
  });

  const isDirty = computed(() => {
    const s = props.bridge.snapshot().settings;
    const nextChromePath = chromePath().trim() || null;
    const nextIdle = Math.max(0, Number.parseInt(chromeIdleMin(), 10) || 0);
    const nextMaxRunning = Math.max(
      1,
      Math.min(24, Number.parseInt(maxRunning(), 10) || s.maxRunning),
    );
    const nextMaxConcurrent = Math.max(
      1,
      Number.parseInt(maxConcurrent(), 10) || s.maxConcurrent,
    );
    const nextPacing = Math.max(0, Number.parseInt(pacingSec(), 10) || 0);
    const nextJobCap = Math.max(0, Number.parseInt(jobCreditCap(), 10) || 0);
    const nextDailyCap = Math.max(0, Number.parseInt(dailyCreditCap(), 10) || 0);

    return (
      browserEngine() !== (s.browserEngine ?? "auto") ||
      nextChromePath !== (s.chromePath ?? null) ||
      nextIdle !== s.chromeIdleMin ||
      nextMaxRunning !== s.maxRunning ||
      parkChrome() !== s.parkChrome ||
      autoStartChrome() !== s.autoStartChrome ||
      signInPlain() !== s.signInPlain ||
      waitMode() !== s.waitMode ||
      nextMaxConcurrent !== s.maxConcurrent ||
      nextPacing !== s.pacingSec ||
      removeLogo() !== s.removeLogo ||
      agreeImageRights() !== s.agreeImageRights ||
      nextJobCap !== s.jobCreditCap ||
      nextDailyCap !== s.dailyCreditCap
    );
  });

  const mcpConfigJson = computed(() => {
    const api = props.bridge.snapshot().api;
    const baseUrl = api.remote.url
      ? `${api.remote.url}/mcp`
      : `http://127.0.0.1:${api.port}/mcp`;
    return JSON.stringify(
      {
        mcpServers: {
          flowdock: {
            url: baseUrl,
            headers: {
              Authorization: "Bearer fsk_YOUR_API_KEY",
            },
          },
        },
      },
      null,
      2,
    );
  });

  const changeLanguage = async (nextLang: Locale) => {
    localeSignal.set(nextLang);
    const cur = props.bridge.snapshot().settings;
    try {
      await props.bridge.updateSettings({ ...cur, language: nextLang });
      props.bridge.notify("ok", t("settings.langSaved"));
    } catch {
      // handled
    }
  };

  const saveGeneralSettings = async () => {
    const cur = props.bridge.snapshot().settings;
    const next: Settings = {
      ...cur,
      language: localeSignal(),
      browserEngine: browserEngine(),
      chromePath: chromePath().trim() || null,
      chromeIdleMin: Math.max(0, Number.parseInt(chromeIdleMin(), 10) || 0),
      maxRunning: Math.max(1, Math.min(24, Number.parseInt(maxRunning(), 10) || cur.maxRunning)),
      parkChrome: parkChrome(),
      autoStartChrome: autoStartChrome(),
      signInPlain: signInPlain(),
      waitMode: waitMode(),
      maxConcurrent: Math.max(1, Number.parseInt(maxConcurrent(), 10) || cur.maxConcurrent),
      pacingSec: Math.max(0, Number.parseInt(pacingSec(), 10) || 0),
      removeLogo: removeLogo(),
      agreeImageRights: agreeImageRights(),
      jobCreditCap: Math.max(0, Number.parseInt(jobCreditCap(), 10) || 0),
      dailyCreditCap: Math.max(0, Number.parseInt(dailyCreditCap(), 10) || 0),
    };
    try {
      await props.bridge.updateSettings(next);
      props.bridge.notify("ok", t("settings.saved"));
    } catch {
      // handled
    }
  };

  const toggleApiServer = async (enabled: boolean) => {
    const port = Math.max(1024, Math.min(65535, Number.parseInt(apiPort(), 10) || 47831));
    try {
      await props.bridge.setApiServer(enabled, port);
      props.bridge.notify(
        "ok",
        enabled ? `Local API & MCP listening on :${port}` : "Local API server stopped",
      );
    } catch {
      // handled
    }
  };

  const applyRemoteAccess = async () => {
    const port = Math.max(1024, Math.min(65535, Number.parseInt(remotePort(), 10) || 47832));
    try {
      await props.bridge.setRemoteAccess({
        mode: remoteMode(),
        hostname: remoteHostname().trim() || null,
        token: remoteToken().trim() || null,
        port,
      });
      remoteToken.set("");
      props.bridge.notify("ok", `Remote access mode set to ${remoteMode()}`);
    } catch {
      // handled
    }
  };

  const toggleScope = (scope: ApiScope) => {
    keyScopes.update((prev) =>
      prev.includes(scope) ? prev.filter((s) => s !== scope) : [...prev, scope],
    );
  };

  const submitCreateKey = async () => {
    const cleanName = keyName().trim();
    if (!cleanName) {
      props.bridge.notify("error", "API key name is required.");
      return;
    }
    if (keyScopes().length === 0) {
      props.bridge.notify("error", "Select at least one API scope.");
      return;
    }
    try {
      const res = await props.bridge.createApiKey({
        name: cleanName,
        scopes: keyScopes(),
        dailyCap: Math.max(0, Number.parseInt(keyDailyCap(), 10) || 0),
        remote: keyRemote(),
      });
      createdKey.set(res);
      keyModalOpen.set(false);
      props.bridge.notify("ok", `Created API key "${res.view.name}"`);
    } catch {
      // handled
    }
  };

  const copyText = async (text: string, label: string) => {
    try {
      await Clipboard.writeText(text);
      props.bridge.notify("ok", `Copied ${label} to clipboard`);
    } catch {
      props.bridge.notify("error", "Failed to access clipboard");
    }
  };

  const openAudit = async () => {
    try {
      const logs = await props.bridge.listApiAudit();
      auditLogs.set(logs);
      auditOpen.set(true);
    } catch {
      // handled
    }
  };

  const openGuide = async () => {
    try {
      const res = await props.bridge.agentGuide();
      guideMarkdown.set(res.markdown);
    } catch {
      // handled
    }
  };

  return (
    <View testID="screen-settings" style={{ flex: 1, minHeight: 0 }}>
      {/* Sleek Compact Sticky Bar (no duplicate giant Settings title) */}
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 12,
          paddingHorizontal: 20,
          paddingVertical: 10,
          backgroundColor: STUDIO.bgSubtle,
          borderBottomWidth: 1,
          borderBottomColor: STUDIO.borderSubtle,
          flexShrink: 0,
        }}
      >
        <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1, minWidth: 0 }}>
          <Text style={{ fontSize: 12.5, color: STUDIO.textSecondary, numberOfLines: 1 }}>
            Background render engine, LightWatch polling, credit safety caps, and Local API / MCP access.
          </Text>
          <If when={isDirty()}>
            <Pill label="Unsaved changes" tone="warn" dot />
          </If>
        </View>
        <ActionButton
          testID="settings-save-btn"
          label={t("settings.saveChanges")}
          icon="check"
          size="sm"
          variant={isDirty() ? "primary" : "secondary"}
          loading={props.bridge.busy() === "settings:save"}
          onPress={() => void saveGeneralSettings()}
        />
      </View>

      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        {/* 0. Display Language (EN / 简体中文 / 繁體中文 / 日本語) */}
        <Card testID="settings-language-card" style={{ gap: 12 }}>
          <SettingsSectionHeader
            icon="globe"
            title={t("settings.langTitle")}
            description={t("settings.langDesc")}
          />
          <ChipGroup
            variant="segmented"
            options={LOCALE_OPTIONS}
            value={localeSignal()}
            onChange={(v) => void changeLanguage(v)}
          />
        </Card>

        {/* 1. Browser Engine & Runtime */}
        <Card style={{ gap: 14 }}>
          <SettingsSectionHeader
            icon="browsers"
            title={t("settings.runtimeTitle")}
            description={t("settings.runtimeDesc")}
            right={
              <>
                <Pill
                  label={
                    props.bridge.snapshot().env.cef?.found
                      ? "Embedded Ready"
                      : "Embedded Optional"
                  }
                  tone={props.bridge.snapshot().env.cef?.found ? "success" : "neutral"}
                  dot
                />
                <Pill
                  label={
                    props.bridge.snapshot().env.chrome.found
                      ? "System Engine Ready"
                      : "System Engine Missing"
                  }
                  tone={props.bridge.snapshot().env.chrome.found ? "success" : "warn"}
                  dot
                />
              </>
            }
          />

          <Field
            label="Engine Mode"
            hint="Auto selects the fastest silent headless runtime available on your Mac."
          >
            <ChipGroup
              variant="segmented"
              options={browserEngineOptions()}
              value={browserEngine()}
              onChange={(v) => browserEngine.set(v)}
            />
          </Field>

          <View
            style={{
              display: "grid",
              gridTemplateColumns: "1fr 1fr",
              gap: 12,
            }}
          >
            <Field label="Idle Shutdown (min)" hint="0 disables automatic idle reaping">
              <TextInput
                testID="settings-idle-min-input"
                value={chromeIdleMin()}
                onChange={(v) => chromeIdleMin.set(v)}
                placeholder="10"
              />
            </Field>
            <Field label="Max Active Sessions" hint="Concurrent background account slots (1–24)">
              <TextInput
                value={maxRunning()}
                onChange={(v) => maxRunning.set(v)}
                placeholder="6"
              />
            </Field>
          </View>

          <Field
            label="Advanced · Custom Runtime Binary"
            right={
              <If when={!chromePath().trim()}>
                <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>
                  Auto-detected
                </Text>
              </If>
            }
            hint={props.bridge.snapshot().env.chrome.path ?? "Leave blank to use the automatically detected runtime"}
          >
            <TextInput
              testID="settings-chrome-path-input"
              value={chromePath()}
              onChange={(v) => chromePath.set(v)}
              placeholder="Auto-detected system runtime path"
              fontSize={12.5}
              minHeight={34}
            />
          </Field>

          {/* Borderless macOS-style Toggle List */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              marginTop: 2,
            }}
          >
            <ToggleRow
              first
              checked={parkChrome()}
              onChange={(v) => parkChrome.set(v)}
              label="Run generation engine silently in the background"
              description="Keeps all automation off-screen with zero foreground window popups."
            />
            <ToggleRow
              checked={autoStartChrome()}
              onChange={(v) => autoStartChrome.set(v)}
              label="Auto-wake engine when jobs are queued"
              description="Automatically activates standby accounts as soon as new work enters the queue."
            />
            <ToggleRow
              checked={signInPlain()}
              onChange={(v) => signInPlain.set(v)}
              label="Use interactive sign-in window for account authentication"
              description="Prevents anti-automation sign-in rejection when authenticating new accounts."
            />
          </View>
        </Card>

        {/* 2. LightWatch & Queue Execution */}
        <Card style={{ gap: 14 }}>
          <SettingsSectionHeader
            icon="bolt"
            title={t("settings.generationTitle")}
            description={t("settings.generationDesc")}
          />

          <Field
            label="Wait Mode"
            hint="LightWatch polls render status with minimal overhead; Eco reclaims background engine memory while waiting."
          >
            <ChipGroup
              variant="segmented"
              options={waitModeOptions()}
              value={waitMode()}
              onChange={(v) => waitMode.set(v)}
            />
          </Field>

          <View
            style={{
              display: "grid",
              gridTemplateColumns: "1fr 1fr",
              gap: 12,
            }}
          >
            <Field label="Max Concurrent Jobs" hint="Simultaneous active jobs across all profiles">
              <TextInput
                value={maxConcurrent()}
                onChange={(v) => maxConcurrent.set(v)}
                placeholder="3"
              />
            </Field>
            <Field label="Pacing Interval (sec)" hint="Minimum delay between consecutive submissions">
              <TextInput
                value={pacingSec()}
                onChange={(v) => pacingSec.set(v)}
                placeholder="2"
              />
            </Field>
          </View>

          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              marginTop: 2,
            }}
          >
            <ToggleRow
              first
              checked={removeLogo()}
              onChange={(v) => removeLogo.set(v)}
              label="Automatically remove Gemini watermark on downloaded outputs"
              description="Runs local logo removal on downloaded media while preserving originals."
            />
            <ToggleRow
              checked={agreeImageRights()}
              onChange={(v) => agreeImageRights.set(v)}
              label="Confirm rights to uploaded reference images"
              description="Auto-acknowledges Flow's image upload rights confirmation dialog."
            />
          </View>
        </Card>

        {/* 3. Credit Safety Caps */}
        <Card style={{ gap: 14 }}>
          <SettingsSectionHeader
            icon="shield"
            title="Credit Safety Caps"
            description="Guard against runaway generation spend with hard per-job and daily limits."
          />

          <View
            style={{
              display: "grid",
              gridTemplateColumns: "1fr 1fr",
              gap: 12,
            }}
          >
            <Field label="Per-Job Credit Cap" hint="0 = unlimited">
              <TextInput
                testID="settings-job-cap-input"
                value={jobCreditCap()}
                onChange={(v) => jobCreditCap.set(v)}
                placeholder="50"
              />
            </Field>
            <Field label="Daily Credit Cap" hint="0 = unlimited">
              <TextInput
                testID="settings-daily-cap-input"
                value={dailyCreditCap()}
                onChange={(v) => dailyCreditCap.set(v)}
                placeholder="0"
              />
            </Field>
          </View>
        </Card>

        {/* 4. Local API & MCP Server */}
        <Card testID="settings-api-card" style={{ gap: 14 }}>
          <SettingsSectionHeader
            icon="terminal"
            title="Local API & MCP Server"
            description="Expose FlowDock REST (/v1) and MCP (/mcp) endpoints for AI agents on 127.0.0.1."
            right={
              <Pill
                testID="settings-api-status"
                label={
                  props.bridge.snapshot().api.enabled
                    ? props.bridge.snapshot().api.listening
                      ? `Listening :${props.bridge.snapshot().api.port}`
                      : `Enabled :${props.bridge.snapshot().api.port}`
                    : "Disabled"
                }
                tone={
                  props.bridge.snapshot().api.listening
                    ? "success"
                    : props.bridge.snapshot().api.enabled
                      ? "warn"
                      : "neutral"
                }
                dot
                pulse={props.bridge.snapshot().api.listening}
              />
            }
          />

          {/* Clean Borderless Toggle Row + Compact Port Controls */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
            }}
          >
            <ToggleRow
              first
              testID="settings-api-toggle"
              checked={props.bridge.snapshot().api.enabled}
              onChange={(checked) => void toggleApiServer(checked)}
              label="Enable Local API & MCP"
              description="Bind loopback HTTP server for Claude Desktop, Cursor, and local scripts."
            />
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                flexWrap: "wrap",
                gap: 10,
                paddingTop: 11,
                borderTopWidth: 1,
                borderTopColor: STUDIO.borderSubtle,
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textSecondary }}>
                  Port
                </Text>
                <View style={{ width: 96 }}>
                  <TextInput
                    testID="settings-api-port-input"
                    value={apiPort()}
                    onChange={(v) => apiPort.set(v)}
                    placeholder="47831"
                    fontSize={12.5}
                    minHeight={32}
                  />
                </View>
                <ActionButton
                  label="Apply Port"
                  size="xs"
                  variant="secondary"
                  onPress={() => void toggleApiServer(props.bridge.snapshot().api.enabled)}
                />
              </View>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                <ActionButton
                  label="Audit Log"
                  size="xs"
                  variant="ghost"
                  onPress={() => void openAudit()}
                />
                <ActionButton
                  label="Agent Guide"
                  size="xs"
                  variant="ghost"
                  onPress={() => void openGuide()}
                />
              </View>
            </View>
          </View>

          {/* Newly created key notice */}
          <If when={createdKey()}>
            {(ck) => (
              <View
                style={{
                  backgroundColor: STUDIO.tones.success.bg,
                  borderWidth: 1,
                  borderColor: STUDIO.tones.success.border,
                  borderRadius: 10,
                  borderCurve: "continuous",
                  padding: 12,
                  gap: 8,
                }}
              >
                <Text
                  style={{
                    color: STUDIO.tones.success.fg,
                    fontSize: 12,
                    fontWeight: "700",
                  }}
                >
                  New API Key Created (copy now — shown only once):
                </Text>
                <View
                  style={{
                    backgroundColor: STUDIO.mediaMat,
                    borderRadius: 8,
                    paddingHorizontal: 10,
                    paddingVertical: 8,
                    borderWidth: 1,
                    borderColor: STUDIO.border,
                  }}
                >
                  <Text style={{ color: STUDIO.textPrimary, fontSize: 12, ...MONO_TEXT }}>
                    {ck().key}
                  </Text>
                </View>
                <View style={{ flexDirection: "row", gap: 8 }}>
                  <ActionButton
                    label="Copy Key"
                    icon="copy"
                    size="xs"
                    variant="primary"
                    onPress={() => void copyText(ck().key, "API key")}
                  />
                  <ActionButton
                    label="Dismiss"
                    size="xs"
                    variant="ghost"
                    onPress={() => createdKey.set(null)}
                  />
                </View>
              </View>
            )}
          </If>

          {/* API Keys Section */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              paddingTop: 12,
              gap: 8,
            }}
          >
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
              }}
            >
              <Text
                style={{
                  fontSize: 13,
                  fontWeight: "600",
                  color: STUDIO.textPrimary,
                  ...TABULAR_NUMS,
                }}
              >
                API Keys ({props.bridge.snapshot().api.keys.length})
              </Text>
              <ActionButton
                testID="settings-create-key-btn"
                label="Create API Key"
                icon="plus"
                size="xs"
                variant="secondary"
                onPress={() => keyModalOpen.set(true)}
              />
            </View>

            <If
              when={props.bridge.snapshot().api.keys.length > 0}
              else={
                <Text style={{ fontSize: 12, color: STUDIO.textTertiary }}>
                  No API keys created yet. Generate a bearer token to authenticate local or remote MCP clients.
                </Text>
              }
            >
              <View style={{ gap: 0 }}>
                <Each of={props.bridge.snapshot().api.keys} key={(k) => k.id}>
                  {(k, idx) => (
                    <View
                      style={{
                        paddingVertical: 9,
                        borderTopWidth: idx() === 0 ? 0 : 1,
                        borderTopColor: STUDIO.borderSubtle,
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 10,
                      }}
                    >
                      <View style={{ flex: 1, gap: 2 }}>
                        <View style={{ flexDirection: "row", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
                          <Text
                            style={{
                              fontSize: 13,
                              fontWeight: "600",
                              color: STUDIO.textPrimary,
                            }}
                          >
                            {k().name}
                          </Text>
                          <Text
                            style={{
                              fontSize: 11,
                              color: STUDIO.textTertiary,
                              ...MONO_TEXT,
                            }}
                          >
                            {k().prefix}…
                          </Text>
                          <If when={k().revokedAt}>
                            <Pill label="Revoked" tone="danger" />
                          </If>
                          <If when={k().remote}>
                            <Pill label="Remote" tone="accent" />
                          </If>
                        </View>
                        <Text
                          style={{
                            fontSize: 11.5,
                            color: STUDIO.textSecondary,
                            ...TABULAR_NUMS,
                          }}
                        >
                          Scopes: {k().scopes.join(", ")} · Spent today: {k().spentToday}
                          {k().dailyCap > 0 ? `/${k().dailyCap}` : ""} cr
                        </Text>
                      </View>
                      <If when={!k().revokedAt}>
                        <ActionButton
                          label="Revoke"
                          size="xs"
                          variant="danger"
                          onPress={() => void props.bridge.revokeApiKey(k().id)}
                        />
                      </If>
                    </View>
                  )}
                </Each>
              </View>
            </If>
          </View>

          {/* Collapsible MCP Client Config (JSON) */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              paddingTop: 12,
              gap: 8,
            }}
          >
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 8,
                flexWrap: "wrap",
              }}
            >
              <View style={{ gap: 1 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: STUDIO.textPrimary }}>
                  MCP Client Config (JSON)
                </Text>
                <Text style={{ fontSize: 11.5, color: STUDIO.textTertiary }}>
                  Paste into Claude Desktop, Cursor, or any MCP-compatible agent.
                </Text>
              </View>
              <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                <ActionButton
                  testID="settings-copy-mcp-btn"
                  label="Copy MCP JSON"
                  icon="copy"
                  size="xs"
                  variant="secondary"
                  onPress={() => void copyText(mcpConfigJson(), "MCP JSON config")}
                />
                <ActionButton
                  label={showMcpJson() ? "Hide Config" : "Show Config"}
                  icon={showMcpJson() ? "chevron-down" : "chevron-right"}
                  size="xs"
                  variant="ghost"
                  onPress={() => showMcpJson.update((v) => !v)}
                />
              </View>
            </View>
            <If when={showMcpJson()}>
              <View
                style={{
                  backgroundColor: STUDIO.mediaMat,
                  borderWidth: 1,
                  borderColor: STUDIO.border,
                  borderRadius: 10,
                  borderCurve: "continuous",
                  padding: 12,
                }}
              >
                <Text
                  style={{
                    fontSize: 11.5,
                    lineHeight: 17,
                    color: STUDIO.accentSoftText,
                    ...MONO_TEXT,
                  }}
                >
                  {mcpConfigJson()}
                </Text>
              </View>
            </If>
          </View>
        </Card>

        {/* 5. Remote Access & OAuth Grants */}
        <Card testID="settings-remote-card" style={{ gap: 14 }}>
          <SettingsSectionHeader
            icon="globe"
            title="Remote Access (Cloudflare Tunnel)"
            description="Publish FlowDock MCP over HTTPS for remote agents. Requires Local API enabled."
            right={
              <Pill
                label={`State: ${props.bridge.snapshot().api.remote.state}`}
                tone={
                  props.bridge.snapshot().api.remote.state === "online"
                    ? "success"
                    : props.bridge.snapshot().api.remote.state === "error"
                      ? "danger"
                      : "neutral"
                }
                dot
                pulse={props.bridge.snapshot().api.remote.state === "online"}
              />
            }
          />

          <ChipGroup
            variant="segmented"
            options={remoteModeOptions()}
            value={remoteMode()}
            onChange={(v) => remoteMode.set(v)}
          />

          <If when={remoteMode() !== "off"}>
            <View
              style={{
                display: "grid",
                gridTemplateColumns: remoteMode() === "named" ? "1fr 1fr" : "1fr",
                gap: 12,
              }}
            >
              <Field label="Remote Origin Port">
                <TextInput
                  value={remotePort()}
                  onChange={(v) => remotePort.set(v)}
                  placeholder="47832"
                />
              </Field>
              <If when={remoteMode() === "named"}>
                <Field label="Hostname">
                  <TextInput
                    value={remoteHostname()}
                    onChange={(v) => remoteHostname.set(v)}
                    placeholder="flow.example.com"
                  />
                </Field>
              </If>
            </View>
            <If when={remoteMode() === "named"}>
              <Field
                label="Tunnel Token"
                hint={
                  props.bridge.snapshot().api.remote.hasToken
                    ? `Stored (${props.bridge.snapshot().api.remote.tokenHint ?? "saved"})`
                    : "Stored securely in Keychain"
                }
              >
                <TextInput
                  value={remoteToken()}
                  onChange={(v) => remoteToken.set(v)}
                  placeholder="Cloudflare tunnel token"
                  masked
                />
              </Field>
            </If>
          </If>

          <If when={props.bridge.snapshot().api.remote.url}>
            {(url) => (
              <View
                style={{
                  flexDirection: "row",
                  alignItems: "center",
                  gap: 10,
                  backgroundColor: STUDIO.inputBg,
                  borderRadius: 10,
                  paddingHorizontal: 12,
                  paddingVertical: 9,
                  borderWidth: 1,
                  borderColor: STUDIO.tones.success.border,
                }}
              >
                <Text
                  style={{
                    fontSize: 12,
                    color: STUDIO.tones.success.fg,
                    flex: 1,
                    ...MONO_TEXT,
                  }}
                >
                  {url()}
                </Text>
                <ActionButton
                  label="Copy URL"
                  icon="copy"
                  size="xs"
                  variant="secondary"
                  onPress={() => void copyText(url(), "Remote URL")}
                />
              </View>
            )}
          </If>

          <View style={{ flexDirection: "row", justifyContent: "flex-end" }}>
            <ActionButton
              label="Apply Remote Access"
              size="sm"
              variant="secondary"
              loading={props.bridge.busy() === "api:remote"}
              onPress={() => void applyRemoteAccess()}
            />
          </View>

          {/* OAuth Grants */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              paddingTop: 12,
              gap: 8,
            }}
          >
            <Text
              style={{
                fontSize: 13,
                fontWeight: "600",
                color: STUDIO.textPrimary,
                ...TABULAR_NUMS,
              }}
            >
              OAuth Grants ({props.bridge.snapshot().api.grants.length})
            </Text>
            <If
              when={props.bridge.snapshot().api.grants.length > 0}
              else={
                <Text style={{ fontSize: 12, color: STUDIO.textTertiary }}>
                  No active remote OAuth grants.
                </Text>
              }
            >
              <View style={{ gap: 0 }}>
                <Each of={props.bridge.snapshot().api.grants} key={(g) => g.id}>
                  {(g, idx) => (
                    <View
                      style={{
                        paddingVertical: 9,
                        borderTopWidth: idx() === 0 ? 0 : 1,
                        borderTopColor: STUDIO.borderSubtle,
                        gap: 2,
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 12.5,
                          fontWeight: "600",
                          color: STUDIO.textPrimary,
                        }}
                      >
                        {g().clientName} ({g().redirectHost})
                      </Text>
                      <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary }}>
                        Key: {g().keyName} · Scopes: {g().scopes.join(", ")} · Created{" "}
                        {formatTimeAgo(g().createdAt)}
                      </Text>
                    </View>
                  )}
                </Each>
              </View>
            </If>
          </View>
        </Card>
      </Scroll>

      {/* Create API Key Modal */}
      <ModalDialog
        testID="create-api-key-modal"
        open={keyModalOpen()}
        title="Create API Key"
        subtitle="Generate a scoped bearer token for local or remote MCP / REST clients."
        onClose={() => keyModalOpen.set(false)}
        footer={
          <View style={{ flexDirection: "row", gap: 8 }}>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => keyModalOpen.set(false)}
            />
            <ActionButton
              testID="create-api-key-submit-btn"
              label="Create Key"
              icon="plus"
              variant="primary"
              loading={props.bridge.busy() === "api:key"}
              onPress={() => void submitCreateKey()}
            />
          </View>
        }
      >
        <View style={{ gap: 14 }}>
          <Field label="Key Name">
            <TextInput
              testID="api-key-name-input"
              value={keyName()}
              onChange={(v) => keyName.set(v)}
              placeholder="e.g. Claude Desktop"
            />
          </Field>
          <Field label="Scopes">
            <View style={{ flexDirection: "row", gap: 8, flexWrap: "wrap" }}>
              <Each of={ALL_SCOPES} key={(sc) => sc}>
                {(sc) => {
                  const on = () => keyScopes().includes(sc());
                  return (
                    <Button
                      onPress={() => toggleScope(sc())}
                      style={{
                        flexDirection: "row",
                        alignItems: "center",
                        gap: 6,
                        paddingHorizontal: 11,
                        paddingVertical: 6,
                        borderRadius: 8,
                        borderCurve: "continuous",
                        backgroundColor: on() ? STUDIO.accentTintBg : STUDIO.inputBg,
                        borderWidth: 1,
                        borderColor: on() ? STUDIO.borderAccent : STUDIO.border,
                        cursor: "pointer",
                        ...SMOOTH_TRANSITION,
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 12,
                          fontWeight: "600",
                          color: on() ? STUDIO.accentSoftText : STUDIO.textSecondary,
                        }}
                      >
                        {sc()}
                      </Text>
                      <If when={on()}>
                        <Icon name="check" size={11} color={STUDIO.accentBright} />
                      </If>
                    </Button>
                  );
                }}
              </Each>
            </View>
          </Field>
          <Field label="Daily Credit Cap" hint="0 = unlimited">
            <TextInput
              value={keyDailyCap()}
              onChange={(v) => keyDailyCap.set(v)}
              placeholder="200"
            />
          </Field>
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
            }}
          >
            <ToggleRow
              first
              checked={keyRemote()}
              onChange={(v) => keyRemote.set(v)}
              label="Allow use over Remote Access tunnel"
            />
          </View>
        </View>
      </ModalDialog>

      {/* Audit Log Modal */}
      <ModalDialog
        open={auditOpen()}
        title="API Audit Log"
        subtitle={`${auditLogs().length} recent requests`}
        onClose={() => auditOpen.set(false)}
        width={640}
      >
        <Scroll style={{ maxHeight: 380 }} contentStyle={{ gap: 6 }}>
          <If
            when={auditLogs().length > 0}
            else={
              <View
                style={{
                  padding: 20,
                  borderRadius: 10,
                  backgroundColor: STUDIO.inputBg,
                  borderWidth: 1,
                  borderColor: STUDIO.borderSubtle,
                  alignItems: "center",
                }}
              >
                <Text style={{ fontSize: 12.5, color: STUDIO.textTertiary }}>
                  No API requests recorded yet.
                </Text>
              </View>
            }
          >
            <Each of={auditLogs()} key={(r, idx) => `${r.ts}-${idx}`}>
              {(r) => (
                <View
                  style={{
                    backgroundColor: STUDIO.inputBg,
                    borderRadius: 9,
                    borderWidth: 1,
                    borderColor: STUDIO.borderSubtle,
                    paddingHorizontal: 11,
                    paddingVertical: 8,
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 10,
                  }}
                >
                  <Text
                    style={{
                      fontSize: 11.5,
                      color: STUDIO.textPrimary,
                      flex: 1,
                      numberOfLines: 1,
                      ...MONO_TEXT,
                    }}
                  >
                    {r().method} {r().route} ({r().transport})
                  </Text>
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                    <Pill
                      label={String(r().status)}
                      tone={
                        r().status >= 500
                          ? "danger"
                          : r().status >= 400
                            ? "warn"
                            : "success"
                      }
                    />
                    <Text
                      style={{
                        fontSize: 11,
                        color: STUDIO.textSecondary,
                        ...TABULAR_NUMS,
                      }}
                    >
                      {r().ms}ms · {formatTimeAgo(r().ts)}
                    </Text>
                  </View>
                </View>
              )}
            </Each>
          </If>
        </Scroll>
      </ModalDialog>

      {/* Agent Guide Modal */}
      <ModalDialog
        open={guideMarkdown() !== null}
        title="FlowDock Agent Guide"
        subtitle="Quickstart instructions for connecting external AI agents to FlowDock MCP & REST."
        onClose={() => guideMarkdown.set(null)}
        width={620}
        footer={
          <ActionButton
            label="Copy Markdown"
            icon="copy"
            variant="primary"
            onPress={() => {
              const md = guideMarkdown();
              if (md) void copyText(md, "Agent Guide");
            }}
          />
        }
      >
        <Scroll style={{ maxHeight: 360 }}>
          <View
            style={{
              backgroundColor: STUDIO.mediaMat,
              borderRadius: 10,
              borderWidth: 1,
              borderColor: STUDIO.border,
              padding: 14,
            }}
          >
            <Text
              style={{
                fontSize: 11.5,
                lineHeight: 18,
                color: STUDIO.textPrimary,
                ...MONO_TEXT,
              }}
            >
              {guideMarkdown() ?? ""}
            </Text>
          </View>
        </Scroll>
      </ModalDialog>
    </View>
  );
}
