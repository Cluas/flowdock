import { Clipboard, computed, effect, Scroll, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import type {
  ApiAuditRecord,
  ApiScope,
  FlowDockBridge,
  NewApiKeyResult,
  RemoteMode,
  Settings,
  WaitMode,
} from "../bridge";
import {
  ActionButton,
  Card,
  ChipGroup,
  Field,
  formatTimeAgo,
  ModalDialog,
  Pill,
  SectionHeader,
  TextInput,
  ToggleSwitch,
  type ChipOption,
} from "./primitives";

const WAIT_MODE_OPTIONS: readonly ChipOption<WaitMode>[] = [
  { value: "full", label: "Full (Keep Chrome Open)", testID: "settings-wait-full" },
  { value: "light", label: "LightWatch (HTTP Poll)", testID: "settings-wait-light" },
  { value: "closed", label: "Closed (Reclaim Chrome)", testID: "settings-wait-closed" },
];

const REMOTE_MODE_OPTIONS: readonly ChipOption<RemoteMode>[] = [
  { value: "off", label: "Off" },
  { value: "quick", label: "Quick Tunnel" },
  { value: "named", label: "Named Tunnel" },
];

const ALL_SCOPES: readonly ApiScope[] = ["read", "generate", "characters"];

export function SettingsScreen(props: { bridge: FlowDockBridge }) {
  const s0 = props.bridge.snapshot().settings;

  // Editable form signals synced from snapshot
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

  // Keep waitMode / port synced when snapshot changes externally
  effect(() => {
    const s = props.bridge.snapshot().settings;
    waitMode.set(s.waitMode);
    parkChrome.set(s.parkChrome);
    autoStartChrome.set(s.autoStartChrome);
    signInPlain.set(s.signInPlain);
    removeLogo.set(s.removeLogo);
    agreeImageRights.set(s.agreeImageRights);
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

  const saveGeneralSettings = async () => {
    const cur = props.bridge.snapshot().settings;
    const next: Settings = {
      ...cur,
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
      props.bridge.notify("ok", "Settings saved");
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
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        <SectionHeader
          title="Settings"
          subtitle="Configure Chrome runtime, LightWatch, credit safety caps, Local API / MCP, and Remote Access."
          actions={
            <ActionButton
              testID="settings-save-btn"
              label="Save Settings"
              size="sm"
              variant="primary"
              loading={props.bridge.busy() === "settings:save"}
              onPress={() => void saveGeneralSettings()}
            />
          }
        />

        {/* Chrome & Runtime */}
        <Card style={{ gap: 12 }}>
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
            <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
              Chrome & Runtime
            </Text>
            <Pill
              label={
                props.bridge.snapshot().env.chrome.found
                  ? `Detected ${props.bridge.snapshot().env.chrome.version ?? "Chrome"}`
                  : "Chrome Not Found"
              }
              tone={props.bridge.snapshot().env.chrome.found ? "success" : "warn"}
            />
          </View>

          <Field
            label="Chrome Executable Path (leave blank for auto-detect)"
            hint={props.bridge.snapshot().env.chrome.path ?? "Auto-detecting Google Chrome / Chromium"}
          >
            <TextInput
              testID="settings-chrome-path-input"
              value={chromePath()}
              onChange={(v) => chromePath.set(v)}
              placeholder="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
            />
          </Field>

          <View style={{ flexDirection: "row", gap: 12, flexWrap: "wrap" }}>
            <View style={{ width: 180 }}>
              <Field label="Idle Shutdown (min)" hint="0 disables auto-reap">
                <TextInput
                  testID="settings-idle-min-input"
                  value={chromeIdleMin()}
                  onChange={(v) => chromeIdleMin.set(v)}
                  placeholder="10"
                />
              </Field>
            </View>
            <View style={{ width: 180 }}>
              <Field label="Max Running Chrome">
                <TextInput
                  value={maxRunning()}
                  onChange={(v) => maxRunning.set(v)}
                  placeholder="6"
                />
              </Field>
            </View>
          </View>

          <View style={{ gap: 10 }}>
            <ToggleSwitch
              checked={parkChrome()}
              onChange={(v) => parkChrome.set(v)}
              label="Park Chrome off-screen while running automated jobs"
            />
            <ToggleSwitch
              checked={autoStartChrome()}
              onChange={(v) => autoStartChrome.set(v)}
              label="Auto-start Chrome when jobs are queued"
            />
            <ToggleSwitch
              checked={signInPlain()}
              onChange={(v) => signInPlain.set(v)}
              label="Use plain Chrome (without CDP flags) for Google sign-in"
            />
          </View>
        </Card>

        {/* LightWatch & Queue */}
        <Card style={{ gap: 12 }}>
          <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
            LightWatch & Queue Execution
          </Text>

          <Field
            label="Wait Mode"
            hint="LightWatch polls Flow HTTP endpoints after submit; Closed releases Chrome memory while waiting."
          >
            <ChipGroup
              options={WAIT_MODE_OPTIONS}
              value={waitMode()}
              onChange={(v) => waitMode.set(v)}
            />
          </Field>

          <View style={{ flexDirection: "row", gap: 12, flexWrap: "wrap" }}>
            <View style={{ width: 180 }}>
              <Field label="Max Concurrent Jobs">
                <TextInput
                  value={maxConcurrent()}
                  onChange={(v) => maxConcurrent.set(v)}
                  placeholder="3"
                />
              </Field>
            </View>
            <View style={{ width: 180 }}>
              <Field label="Pacing Interval (sec)">
                <TextInput
                  value={pacingSec()}
                  onChange={(v) => pacingSec.set(v)}
                  placeholder="2"
                />
              </Field>
            </View>
          </View>

          <View style={{ gap: 10 }}>
            <ToggleSwitch
              checked={removeLogo()}
              onChange={(v) => removeLogo.set(v)}
              label="Automatically remove Gemini watermark on downloaded outputs"
            />
            <ToggleSwitch
              checked={agreeImageRights()}
              onChange={(v) => agreeImageRights.set(v)}
              label="Confirm rights to uploaded reference images"
            />
          </View>
        </Card>

        {/* Credit Safety Caps */}
        <Card style={{ gap: 12 }}>
          <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
            Credit Safety Caps
          </Text>
          <View style={{ flexDirection: "row", gap: 12, flexWrap: "wrap" }}>
            <View style={{ width: 200 }}>
              <Field label="Per-Job Credit Cap" hint="0 = unlimited">
                <TextInput
                  testID="settings-job-cap-input"
                  value={jobCreditCap()}
                  onChange={(v) => jobCreditCap.set(v)}
                  placeholder="50"
                />
              </Field>
            </View>
            <View style={{ width: 200 }}>
              <Field label="Daily Credit Cap" hint="0 = unlimited">
                <TextInput
                  testID="settings-daily-cap-input"
                  value={dailyCreditCap()}
                  onChange={(v) => dailyCreditCap.set(v)}
                  placeholder="0"
                />
              </Field>
            </View>
          </View>
        </Card>

        {/* Local API & MCP Server */}
        <Card testID="settings-api-card" style={{ gap: 14 }}>
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
            <View style={{ gap: 2 }}>
              <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
                Local API & MCP Server
              </Text>
              <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                Expose FlowDock REST (/v1) and MCP (/mcp) endpoints for AI agents on 127.0.0.1.
              </Text>
            </View>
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
            />
          </View>

          <View style={{ flexDirection: "row", alignItems: "center", gap: 14, flexWrap: "wrap" }}>
            <ToggleSwitch
              testID="settings-api-toggle"
              checked={props.bridge.snapshot().api.enabled}
              onChange={(checked) => void toggleApiServer(checked)}
              label="Enable Local API & MCP"
            />
            <View style={{ width: 120 }}>
              <TextInput
                testID="settings-api-port-input"
                value={apiPort()}
                onChange={(v) => apiPort.set(v)}
                placeholder="47831"
              />
            </View>
            <ActionButton
              label="Apply Port"
              size="sm"
              variant="secondary"
              onPress={() => void toggleApiServer(props.bridge.snapshot().api.enabled)}
            />
            <ActionButton
              label="Audit Log"
              size="sm"
              variant="ghost"
              onPress={() => void openAudit()}
            />
            <ActionButton
              label="Agent Guide"
              size="sm"
              variant="ghost"
              onPress={() => void openGuide()}
            />
          </View>

          {/* Newly created key notice */}
          <If when={createdKey()}>
            {(ck) => (
              <View
                style={{
                  backgroundColor: "#34C7591A",
                  borderWidth: 1,
                  borderColor: "#34C75955",
                  borderRadius: 10,
                  padding: 12,
                  gap: 6,
                }}
              >
                <Text style={{ color: "#248A3D", fontSize: 12, fontWeight: "700" }}>
                  New API Key Created (copy now — shown only once):
                </Text>
                <Text class="text-foreground" style={{ fontSize: 12 }}>
                  {ck().key}
                </Text>
                <View style={{ flexDirection: "row", gap: 8 }}>
                  <ActionButton
                    label="Copy Key"
                    size="sm"
                    variant="primary"
                    onPress={() => void copyText(ck().key, "API key")}
                  />
                  <ActionButton
                    label="Dismiss"
                    size="sm"
                    variant="ghost"
                    onPress={() => createdKey.set(null)}
                  />
                </View>
              </View>
            )}
          </If>

          {/* API Keys Table */}
          <View style={{ gap: 8 }}>
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
              <Text class="text-foreground" style={{ fontSize: 13, fontWeight: "600" }}>
                API Keys ({props.bridge.snapshot().api.keys.length})
              </Text>
              <ActionButton
                testID="settings-create-key-btn"
                label="Create API Key"
                size="sm"
                variant="secondary"
                onPress={() => keyModalOpen.set(true)}
              />
            </View>

            <If
              when={props.bridge.snapshot().api.keys.length > 0}
              else={
                <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                  No API keys created yet.
                </Text>
              }
            >
              <View style={{ gap: 6 }}>
                <Each of={props.bridge.snapshot().api.keys} key={(k) => k.id}>
                  {(k) => (
                    <View
                      class="bg-muted rounded-lg px-3 py-2"
                      style={{
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 10,
                      }}
                    >
                      <View style={{ flex: 1, gap: 2 }}>
                        <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                          <Text class="text-foreground" style={{ fontSize: 13, fontWeight: "600" }}>
                            {k().name}
                          </Text>
                          <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                            {k().prefix}…
                          </Text>
                          <If when={k().revokedAt}>
                            <Pill label="Revoked" tone="danger" />
                          </If>
                          <If when={k().remote}>
                            <Pill label="Remote" tone="accent" />
                          </If>
                        </View>
                        <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                          Scopes: {k().scopes.join(", ")} · Spent today: {k().spentToday}
                          {k().dailyCap > 0 ? `/${k().dailyCap}` : ""} cr
                        </Text>
                      </View>
                      <If when={!k().revokedAt}>
                        <ActionButton
                          label="Revoke"
                          size="sm"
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

          {/* Copyable MCP Config */}
          <View style={{ gap: 6 }}>
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
              <Text class="text-foreground" style={{ fontSize: 13, fontWeight: "600" }}>
                MCP Client Config (JSON)
              </Text>
              <ActionButton
                testID="settings-copy-mcp-btn"
                label="Copy MCP JSON"
                size="sm"
                variant="secondary"
                onPress={() => void copyText(mcpConfigJson(), "MCP JSON config")}
              />
            </View>
            <View class="bg-muted border border-border rounded-lg p-3">
              <Text class="text-foreground" style={{ fontSize: 11 }}>
                {mcpConfigJson()}
              </Text>
            </View>
          </View>
        </Card>

        {/* Remote Access & OAuth Grants */}
        <Card testID="settings-remote-card" style={{ gap: 12 }}>
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
            <View style={{ gap: 2 }}>
              <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
                Remote Access (Cloudflare Tunnel)
              </Text>
              <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                Publish FlowDock MCP over HTTPS for remote agents. Requires Local API enabled.
              </Text>
            </View>
            <Pill
              label={`State: ${props.bridge.snapshot().api.remote.state}`}
              tone={
                props.bridge.snapshot().api.remote.state === "online"
                  ? "success"
                  : props.bridge.snapshot().api.remote.state === "error"
                    ? "danger"
                    : "neutral"
              }
            />
          </View>

          <ChipGroup
            options={REMOTE_MODE_OPTIONS}
            value={remoteMode()}
            onChange={(v) => remoteMode.set(v)}
          />

          <If when={remoteMode() !== "off"}>
            <View style={{ flexDirection: "row", gap: 10, flexWrap: "wrap" }}>
              <View style={{ width: 140 }}>
                <Field label="Remote Origin Port">
                  <TextInput
                    value={remotePort()}
                    onChange={(v) => remotePort.set(v)}
                    placeholder="47832"
                  />
                </Field>
              </View>
              <If when={remoteMode() === "named"}>
                <View style={{ flex: 1, minWidth: 200 }}>
                  <Field label="Hostname">
                    <TextInput
                      value={remoteHostname()}
                      onChange={(v) => remoteHostname.set(v)}
                      placeholder="flow.example.com"
                    />
                  </Field>
                </View>
                <View style={{ flex: 1, minWidth: 200 }}>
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
                </View>
              </If>
            </View>
          </If>

          <If when={props.bridge.snapshot().api.remote.url}>
            {(url) => (
              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Text class="text-foreground" style={{ fontSize: 12, flex: 1 }}>
                  Public URL: {url()}
                </Text>
                <ActionButton
                  label="Copy URL"
                  size="sm"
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
          <View class="border-t border-border" style={{ paddingTop: 10, gap: 6 }}>
            <Text class="text-foreground" style={{ fontSize: 13, fontWeight: "600" }}>
              OAuth Grants ({props.bridge.snapshot().api.grants.length})
            </Text>
            <If
              when={props.bridge.snapshot().api.grants.length > 0}
              else={
                <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                  No active remote OAuth grants.
                </Text>
              }
            >
              <Each of={props.bridge.snapshot().api.grants} key={(g) => g.id}>
                {(g) => (
                  <View class="bg-muted rounded-lg px-3 py-2" style={{ gap: 2 }}>
                    <Text class="text-foreground" style={{ fontSize: 12, fontWeight: "600" }}>
                      {g().clientName} ({g().redirectHost})
                    </Text>
                    <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                      Key: {g().keyName} · Scopes: {g().scopes.join(", ")} · Created{" "}
                      {formatTimeAgo(g().createdAt)}
                    </Text>
                  </View>
                )}
              </Each>
            </If>
          </View>
        </Card>
      </Scroll>

      {/* Create API Key Modal */}
      <ModalDialog
        testID="create-api-key-modal"
        open={keyModalOpen()}
        title="Create API Key"
        subtitle="Generate a bearer token for local or remote MCP / REST clients."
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
              variant="primary"
              loading={props.bridge.busy() === "api:key"}
              onPress={() => void submitCreateKey()}
            />
          </View>
        }
      >
        <View style={{ gap: 12 }}>
          <Field label="Key Name">
            <TextInput
              testID="api-key-name-input"
              value={keyName()}
              onChange={(v) => keyName.set(v)}
              placeholder="e.g. Claude Desktop"
            />
          </Field>
          <Field label="Scopes">
            <View style={{ flexDirection: "row", gap: 6 }}>
              <Each of={ALL_SCOPES} key={(sc) => sc}>
                {(sc) => {
                  const on = () => keyScopes().includes(sc());
                  return (
                    <Button
                      onPress={() => toggleScope(sc())}
                      class={`px-3 py-1.5 rounded-lg border ${
                        on() ? "bg-primary border-primary" : "bg-secondary border-border"
                      }`}
                    >
                      <Text
                        class={on() ? "text-primary-foreground" : "text-secondary-foreground"}
                        style={{ fontSize: 12, fontWeight: "600" }}
                      >
                        {sc()}
                      </Text>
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
          <ToggleSwitch
            checked={keyRemote()}
            onChange={(v) => keyRemote.set(v)}
            label="Allow use over Remote Access tunnel"
          />
        </View>
      </ModalDialog>

      {/* Audit Log Modal */}
      <ModalDialog
        open={auditOpen()}
        title="API Audit Log"
        subtitle={`${auditLogs().length} recent requests`}
        onClose={() => auditOpen.set(false)}
        width={620}
      >
        <Scroll style={{ maxHeight: 360 }} contentStyle={{ gap: 6 }}>
          <If
            when={auditLogs().length > 0}
            else={
              <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                No API requests recorded yet.
              </Text>
            }
          >
            <Each of={auditLogs()} key={(r, idx) => `${r.ts}-${idx}`}>
              {(r) => (
                <View class="bg-muted rounded-md px-3 py-2" style={{ flexDirection: "row", justifyContent: "space-between", gap: 8 }}>
                  <Text class="text-foreground" style={{ fontSize: 11, flex: 1 }}>
                    {r().method} {r().route} ({r().transport})
                  </Text>
                  <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                    {r().status} · {r().ms}ms · {formatTimeAgo(r().ts)}
                  </Text>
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
        onClose={() => guideMarkdown.set(null)}
        width={600}
        footer={
          <ActionButton
            label="Copy Markdown"
            variant="primary"
            onPress={() => {
              const md = guideMarkdown();
              if (md) void copyText(md, "Agent Guide");
            }}
          />
        }
      >
        <Scroll style={{ maxHeight: 340 }}>
          <View class="bg-muted rounded-lg p-3">
            <Text class="text-foreground" style={{ fontSize: 12 }}>
              {guideMarkdown() ?? ""}
            </Text>
          </View>
        </Scroll>
      </ModalDialog>
    </View>
  );
}
