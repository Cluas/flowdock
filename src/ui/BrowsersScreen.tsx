import { computed, effect, Image, Scroll, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { FlowDockBridge, FrameSnapshot, Profile } from "../bridge";
import { t } from "../i18n";
import { Icon } from "./icons";
import {
  ActionButton,
  AvatarBadge,
  Card,
  EmptyState,
  Pill,
  TextInput,
  type PillTone,
  type ScreenId,
} from "./primitives";
import { MICRO_LABEL, MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

function controlModeLabel(mode: Profile["chrome"]["controlMode"]): string {
  switch (mode) {
    case "needs_human":
      return "Needs Human";
    case "human_takeover":
      return "Human";
    default:
      return "Agent";
  }
}

function controlModeBannerLabel(mode: Profile["chrome"]["controlMode"]): string {
  switch (mode) {
    case "needs_human":
      return t("browsers.needsHuman");
    case "human_takeover":
      return t("browsers.humanTakeover");
    default:
      return t("browsers.agentManaged");
  }
}

function controlModeTone(mode: Profile["chrome"]["controlMode"]): PillTone {
  switch (mode) {
    case "needs_human":
      return "danger";
    case "human_takeover":
      return "warn";
    default:
      return "accent";
  }
}

function sessionTone(state: Profile["session"]["state"]): PillTone {
  switch (state) {
    case "signed_in":
      return "success";
    case "signed_out":
      return "warn";
    default:
      return "neutral";
  }
}

function sessionLabel(state: Profile["session"]["state"]): string {
  switch (state) {
    case "signed_in":
      return t("profiles.signedIn");
    case "signed_out":
      return t("profiles.signedOut");
    default:
      return t("profiles.unchecked");
  }
}

function engineBadgeLabel(p: Profile): string {
  if (p.chrome.mode === "plain") return "Sign-In";
  return p.chrome.engine === "cef" ? "Embedded" : "Headless";
}

export function BrowsersScreen(props: {
  bridge: FlowDockBridge;
  selectedProfileId: () => string | null;
  onSelectProfile: (id: string | null) => void;
  onNavigate: (s: ScreenId) => void;
}) {
  const frames = signal<Record<string, FrameSnapshot | null>>({});
  const urlDraft = signal<string>("https://labs.google/fx/tools/flow");
  const textDraft = signal<string>("");
  const viewportBox = signal<{ width: number; height: number }>({ width: 960, height: 540 });

  const allProfiles = computed(() => props.bridge.snapshot().profiles);

  const runningProfiles = computed(() =>
    allProfiles().filter((p) => p.chrome.state === "running"),
  );

  const showSessionRail = computed(() => runningProfiles().length >= 2);

  const selectedProfile = computed<Profile | null>(() => {
    const id = props.selectedProfileId();
    if (!id) return null;
    return runningProfiles().find((p) => p.id === id) ?? null;
  });

  // Master-Detail: default immediately to the first running profile when none explicitly selected
  const activeProfile = computed<Profile | null>(() => {
    return selectedProfile() ?? runningProfiles()[0] ?? null;
  });

  const activeTab = computed(() => {
    const prof = activeProfile();
    if (!prof || prof.chrome.tabs.length === 0) return null;
    return prof.chrome.tabs.find((t) => t.active) ?? prof.chrome.tabs[0];
  });

  // Sync URL bar when active tab or active profile changes
  effect(() => {
    const tab = activeTab();
    if (tab?.url) {
      urlDraft.set(tab.url);
    }
  });

  // Fast live frame poller for the active profile
  effect(() => {
    const focused = activeProfile();
    if (!focused || focused.chrome.mode === "plain") return;

    let cancelled = false;
    const pollActive = async () => {
      const snap = await props.bridge.captureFrame(focused.id);
      if (!cancelled && snap) {
        frames.update((prev) => ({ ...prev, [focused.id]: snap }));
      }
    };

    void pollActive();
    const intervalMs = focused.chrome.engine === "cef" ? 350 : 1000;
    const timer = setInterval(() => {
      void pollActive();
    }, intervalMs);

    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  });

  // Slower thumbnail poller for background profiles in the left Session Rail
  effect(() => {
    const activeId = activeProfile()?.id ?? null;
    const others = runningProfiles().filter(
      (p) => p.id !== activeId && p.chrome.mode !== "plain",
    );
    if (others.length === 0) return;

    let cancelled = false;
    const pollRail = async () => {
      for (const p of others) {
        if (cancelled) return;
        const snap = await props.bridge.captureFrame(p.id);
        if (!cancelled && snap) {
          frames.update((prev) => ({ ...prev, [p.id]: snap }));
        }
      }
    };

    void pollRail();
    const intervalMs = Math.max(
      2000,
      props.bridge.snapshot().settings.thumbIntervalSec * 1000,
    );
    const timer = setInterval(() => {
      void pollRail();
    }, intervalMs);

    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  });

  const navigateUrl = async (newTab = false) => {
    const prof = activeProfile();
    if (!prof) return;
    const raw = urlDraft().trim();
    if (!raw) return;
    const url = /^[a-z]+:\/\//i.test(raw) ? raw : `https://${raw}`;
    await props.bridge.openUrl(prof.id, url, newTab);
  };

  const forwardClick = async (x: number, y: number) => {
    const prof = activeProfile();
    const frame = prof ? frames()[prof.id] : null;
    const tabId = frame?.tabId ?? activeTab()?.id;
    if (!prof || !tabId) return;
    const box = viewportBox();
    const nx = Math.min(1, Math.max(0, x / Math.max(1, box.width)));
    const ny = Math.min(1, Math.max(0, y / Math.max(1, box.height)));
    await props.bridge.sendInput(prof.id, {
      kind: "mouse",
      tab_id: tabId,
      action: "down",
      x: nx,
      y: ny,
      button: "left",
      buttons: 1,
      clicks: 1,
      modifiers: 0,
    });
    await props.bridge.sendInput(prof.id, {
      kind: "mouse",
      tab_id: tabId,
      action: "up",
      x: nx,
      y: ny,
      button: "left",
      buttons: 0,
      clicks: 1,
      modifiers: 0,
    });
    const next = await props.bridge.captureFrame(prof.id);
    if (next) frames.update((prev) => ({ ...prev, [prof.id]: next }));
  };

  const forwardWheel = async (x: number, y: number, dx: number, dy: number) => {
    const prof = activeProfile();
    const frame = prof ? frames()[prof.id] : null;
    const tabId = frame?.tabId ?? activeTab()?.id;
    if (!prof || !tabId) return;
    const box = viewportBox();
    const nx = Math.min(1, Math.max(0, x / Math.max(1, box.width)));
    const ny = Math.min(1, Math.max(0, y / Math.max(1, box.height)));
    await props.bridge.sendInput(prof.id, {
      kind: "wheel",
      tab_id: tabId,
      x: nx,
      y: ny,
      dx,
      dy,
      modifiers: 0,
    });
  };

  const sendTypedText = async () => {
    const prof = activeProfile();
    const frame = prof ? frames()[prof.id] : null;
    const tabId = frame?.tabId ?? activeTab()?.id;
    const text = textDraft();
    if (!prof || !tabId || !text) return;
    await props.bridge.sendInput(prof.id, { kind: "text", tab_id: tabId, text });
    textDraft.set("");
  };

  const sendKey = async (key: string) => {
    const prof = activeProfile();
    const frame = prof ? frames()[prof.id] : null;
    const tabId = frame?.tabId ?? activeTab()?.id;
    if (!prof || !tabId) return;
    await props.bridge.sendInput(prof.id, { kind: "key", tab_id: tabId, key, modifiers: 0 });
  };

  const switchToPlainSignIn = async (profileId: string) => {
    await props.bridge.stopChrome(profileId);
    await props.bridge.startChrome(profileId, "plain", "https://flow.google.com/");
    props.bridge.notify(
      "ok",
      "Opened interactive sign-in window. Complete verification there, then close it or click Check Session.",
    );
  };

  const launchFromPad = async (p: Profile) => {
    const mode = p.session.state === "signed_in" ? "control" : "plain";
    props.onSelectProfile(p.id);
    await props.bridge.startChrome(p.id, mode);
  };

  return (
    <View testID="screen-browsers" style={{ flex: 1, minHeight: 0 }}>
      <If
        when={runningProfiles().length > 0}
        else={
          <Scroll
            style={{ flex: 1 }}
            contentStyle={{
              padding: 24,
              flexGrow: 1,
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            <If
              when={allProfiles().length > 0}
              else={
                <View style={{ width: "100%", maxWidth: 520 }}>
                  <EmptyState
                    icon="browsers"
                    title={t("browsers.noAccountsTitle")}
                    description={t("browsers.noAccountsDesc")}
                    action={
                      <ActionButton
                        label={t("browsers.addAccount")}
                        icon="plus"
                        variant="primary"
                        size="sm"
                        onPress={() => props.onNavigate("profiles")}
                      />
                    }
                  />
                </View>
              }
            >
              <Card
                testID="browser-launchpad"
                padding={20}
                style={{ width: "100%", maxWidth: 620, gap: 14 }}
              >
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 12,
                  }}
                >
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1 }}>
                    <View
                      style={{
                        width: 34,
                        height: 34,
                        borderRadius: 9,
                        borderCurve: "continuous",
                        backgroundColor: "rgba(255, 255, 255, 0.04)",
                        borderWidth: 1,
                        borderColor: STUDIO.border,
                        alignItems: "center",
                        justifyContent: "center",
                        flexShrink: 0,
                      }}
                    >
                      <Icon name="browsers" size={16} color={STUDIO.textSecondary} />
                    </View>
                    <View style={{ flex: 1, gap: 2 }}>
                      <Text
                        style={{
                          fontSize: 15,
                          fontWeight: "650",
                          letterSpacing: -0.2,
                          color: STUDIO.textPrimary,
                        }}
                      >
                        Engine Diagnostics
                      </Text>
                      <Text style={{ fontSize: 12, color: STUDIO.textSecondary }}>
                        Normally invisible during studio creation. Open a session here only to sign in, resolve verification challenges, or troubleshoot.
                      </Text>
                    </View>
                  </View>
                  <ActionButton
                    label="Manage Accounts"
                    size="xs"
                    variant="ghost"
                    onPress={() => props.onNavigate("profiles")}
                  />
                </View>

                <View
                  style={{
                    borderTopWidth: 1,
                    borderTopColor: STUDIO.borderSubtle,
                  }}
                >
                  <Each of={allProfiles()} key={(p) => p.id}>
                    {(p, idx) => {
                      const signedIn = () => p().session.state === "signed_in";
                      const starting = () => p().chrome.state === "starting";
                      return (
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 12,
                            paddingVertical: 11,
                            borderTopWidth: idx() === 0 ? 0 : 1,
                            borderTopColor: STUDIO.borderSubtle,
                          }}
                        >
                          <View
                            style={{
                              flexDirection: "row",
                              alignItems: "center",
                              gap: 10,
                              flex: 1,
                              minWidth: 0,
                            }}
                          >
                            <AvatarBadge index={p().avatar} name={p().name} size={34} />
                            <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
                              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                                <Text
                                  style={{
                                    fontSize: 13.5,
                                    fontWeight: "600",
                                    color: STUDIO.textPrimary,
                                    numberOfLines: 1,
                                  }}
                                >
                                  {p().name}
                                </Text>
                                <Pill
                                  label={sessionLabel(p().session.state)}
                                  tone={sessionTone(p().session.state)}
                                  dot
                                />
                              </View>
                              <Text
                                style={{
                                  fontSize: 11.5,
                                  color: STUDIO.textTertiary,
                                  numberOfLines: 1,
                                  ...MONO_TEXT,
                                }}
                              >
                                {p().proxy ? p().proxy!.host : "Direct"}
                                {p().flow.credits != null
                                  ? ` · ${p().flow.credits!.toLocaleString()} cr`
                                  : ""}
                                {p().note ? ` · ${p().note}` : ""}
                              </Text>
                            </View>
                          </View>

                          <View style={{ flexDirection: "row", alignItems: "center", gap: 6, flexShrink: 0 }}>
                            <ActionButton
                              label={signedIn() ? "Inspect Session" : "Sign In"}
                              icon={signedIn() ? "play" : "user"}
                              size="sm"
                              variant={signedIn() ? "secondary" : "primary"}
                              loading={starting() || props.bridge.busy() === `chrome:${p().id}`}
                              onPress={() => void launchFromPad(p())}
                            />
                          </View>
                        </View>
                      );
                    }}
                  </Each>
                </View>
              </Card>
            </If>
          </Scroll>
        }
      >
        {/* Master-Detail Split Control Room (auto-hides rail for single running session) */}
        <View style={{ flex: 1, minHeight: 0, flexDirection: "row" }}>
          {/* Left Session Rail: shown only when 2+ profiles are running */}
          <If when={showSessionRail()}>
            <View
              style={{
                width: 224,
                flexShrink: 0,
                backgroundColor: STUDIO.bgSubtle,
                borderRightWidth: 1,
                borderRightColor: STUDIO.borderSubtle,
                minHeight: 0,
              }}
            >
              <View
                style={{
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "space-between",
                  paddingHorizontal: 14,
                  paddingVertical: 11,
                  borderBottomWidth: 1,
                  borderBottomColor: STUDIO.borderSubtle,
                }}
              >
                <View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}>
                  <Text style={MICRO_LABEL}>RUNNING PROFILES</Text>
                  <View
                    style={{
                      paddingHorizontal: 6,
                      paddingVertical: 1,
                      borderRadius: 999,
                      backgroundColor: STUDIO.tones.success.bg,
                      borderWidth: 1,
                      borderColor: STUDIO.tones.success.border,
                    }}
                  >
                    <Text
                      style={{
                        fontSize: 10.5,
                        fontWeight: "700",
                        color: STUDIO.tones.success.fg,
                        ...TABULAR_NUMS,
                      }}
                    >
                      {runningProfiles().length}
                    </Text>
                  </View>
                </View>
                <Button
                  onPress={() => props.onNavigate("profiles")}
                  style={{
                    paddingHorizontal: 6,
                    paddingVertical: 3,
                    borderRadius: 6,
                    cursor: "pointer",
                    ...SMOOTH_TRANSITION,
                  }}
                  hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.06)" }}
                >
                  <Text style={{ fontSize: 11, fontWeight: "500", color: STUDIO.textSecondary }}>
                    Profiles
                  </Text>
                </Button>
              </View>

              <Scroll style={{ flex: 1 }} contentStyle={{ padding: 10, gap: 10 }}>
                <Each of={runningProfiles()} key={(p) => p.id}>
                  {(p) => {
                    const frame = () => frames()[p().id];
                    const isActive = () => activeProfile()?.id === p().id;
                    const tone = () => controlModeTone(p().chrome.controlMode);

                    return (
                      <View
                        testID={`browser-tile-${p().id}`}
                        style={{
                          borderRadius: 12,
                          borderCurve: "continuous",
                          backgroundColor: isActive() ? STUDIO.surfaceRaised : STUDIO.surface,
                          backgroundImage: STUDIO.cardGradient,
                          borderWidth: 1,
                          borderColor: isActive() ? STUDIO.borderAccent : STUDIO.border,
                          padding: 9,
                          gap: 8,
                          boxShadow: isActive()
                            ? "0 0 0 1px rgba(110, 114, 243, 0.18), 0 8px 20px rgba(0, 0, 0, 0.34)"
                            : undefined,
                          ...SMOOTH_TRANSITION,
                        }}
                      >
                        <Button
                          onPress={() => props.onSelectProfile(p().id)}
                          style={{ gap: 8, cursor: "pointer", alignItems: "stretch" }}
                        >
                          <View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}>
                            <AvatarBadge index={p().avatar} name={p().name} size={24} />
                            <View style={{ flex: 1, minWidth: 0 }}>
                              <Text
                                style={{
                                  fontSize: 12.5,
                                  fontWeight: "600",
                                  color: isActive() ? STUDIO.textPrimary : STUDIO.textSecondary,
                                  numberOfLines: 1,
                                }}
                              >
                                {p().name}
                              </Text>
                            </View>
                            <View
                              style={{
                                paddingHorizontal: 5,
                                paddingVertical: 1.5,
                                borderRadius: 5,
                                backgroundColor: "rgba(255, 255, 255, 0.055)",
                                borderWidth: 1,
                                borderColor: STUDIO.borderSubtle,
                              }}
                            >
                              <Text
                                style={{
                                  fontSize: 9.5,
                                  fontWeight: "700",
                                  color: STUDIO.textSecondary,
                                  letterSpacing: 0.3,
                                }}
                              >
                                {engineBadgeLabel(p())}
                              </Text>
                            </View>
                          </View>

                          {/* 104px Live Thumbnail Preview */}
                          <View
                            style={{
                              height: 104,
                              width: "100%",
                              borderRadius: 8,
                              borderCurve: "continuous",
                              backgroundColor: STUDIO.mediaMat,
                              borderWidth: 1,
                              borderColor: isActive()
                                ? "rgba(110, 114, 243, 0.25)"
                                : STUDIO.borderSubtle,
                              overflow: "hidden",
                              alignItems: "center",
                              justifyContent: "center",
                            }}
                          >
                            <If
                              when={frame()?.src}
                              else={
                                <View style={{ alignItems: "center", gap: 5, paddingHorizontal: 10 }}>
                                  <Icon
                                    name={p().chrome.mode === "plain" ? "external" : "browsers"}
                                    size={15}
                                    color={STUDIO.textTertiary}
                                  />
                                  <Text
                                    style={{
                                      fontSize: 10.5,
                                      color: STUDIO.textTertiary,
                                      textAlign: "center",
                                    }}
                                  >
                                    {p().chrome.mode === "plain"
                                      ? "External Sign-In Window"
                                      : "Streaming preview…"}
                                  </Text>
                                </View>
                              }
                            >
                              {(src) => (
                                <Image
                                  src={src()}
                                  style={{ width: "100%", height: "100%", objectFit: "cover" }}
                                />
                              )}
                            </If>
                          </View>
                        </Button>

                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 6,
                          }}
                        >
                          <Pill
                            label={controlModeLabel(p().chrome.controlMode)}
                            tone={tone()}
                            dot
                            pulse={p().chrome.controlMode === "needs_human"}
                          />
                          <ActionButton
                            label="Stop"
                            size="xs"
                            variant="ghost"
                            loading={props.bridge.busy() === `chrome:${p().id}`}
                            onPress={() => void props.bridge.stopChrome(p().id)}
                          />
                        </View>
                      </View>
                    );
                  }}
                </Each>
              </Scroll>
            </View>
          </If>

          {/* Right Live Viewer Workspace — flex-fills full remaining height with zero outer Scroll */}
          <View style={{ flex: 1, minWidth: 0, minHeight: 0, padding: 16 }}>
            <If when={activeProfile()}>
              {(prof) => {
                const frame = () => frames()[prof().id];
                const isHuman = () => prof().chrome.controlMode !== "agent_managed";
                const modeTone = () => controlModeTone(prof().chrome.controlMode);
                const modeColors = () => STUDIO.tones[modeTone()];
                const isGoogleAuthUrl = () => {
                  const u = (activeTab()?.url ?? urlDraft() ?? "").toLowerCase();
                  return (
                    prof().chrome.mode !== "plain" &&
                    (u.includes("accounts.google.com") || u.includes("signin/rejected"))
                  );
                };

                return (
                  <View
                    testID="browser-live-viewer"
                    style={{ flex: 1, minHeight: 0, gap: 10 }}
                  >
                    {/* Compact Workspace Header Bar */}
                    <View
                      style={{
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                        flexWrap: "wrap",
                        gap: 10,
                        flexShrink: 0,
                      }}
                    >
                      <View style={{ flexDirection: "row", alignItems: "center", gap: 10, minWidth: 0 }}>
                        <AvatarBadge index={prof().avatar} name={prof().name} size={30} />
                        <View style={{ gap: 1, minWidth: 0 }}>
                          <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                            <Text
                              style={{
                                fontSize: 15,
                                fontWeight: "700",
                                letterSpacing: -0.25,
                                color: STUDIO.textPrimary,
                                numberOfLines: 1,
                              }}
                            >
                              {prof().name}
                            </Text>
                            <Pill
                              label={
                                prof().chrome.engine === "cef"
                                  ? "Embedded Engine"
                                  : prof().chrome.mode === "plain"
                                    ? "Interactive Sign-In"
                                    : "Headless Engine"
                              }
                              tone="neutral"
                            />
                            <If when={!showSessionRail()}>
                              <Pill label="Live Session" tone="success" dot />
                            </If>
                          </View>
                          <Text
                            style={{
                              fontSize: 11.5,
                              color: STUDIO.textSecondary,
                              ...TABULAR_NUMS,
                            }}
                          >
                            {prof().chrome.tabs.length} tab
                            {prof().chrome.tabs.length === 1 ? "" : "s"}
                            {prof().flow.credits != null
                              ? ` · ${prof().flow.credits!.toLocaleString()} cr`
                              : ""}
                            {prof().proxy ? ` · ${prof().proxy!.host}` : " · Direct"}
                          </Text>
                        </View>
                      </View>

                      <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                        <If when={!showSessionRail()}>
                          <ActionButton
                            label="Profiles"
                            size="xs"
                            variant="ghost"
                            onPress={() => props.onNavigate("profiles")}
                          />
                        </If>
                        <ActionButton
                          label="Check Session"
                          icon="shield"
                          size="xs"
                          variant="subtle"
                          loading={props.bridge.busy() === `session:${prof().id}`}
                          onPress={() => void props.bridge.refreshSession(prof().id)}
                        />
                        <ActionButton
                          label="Stop"
                          icon="close"
                          size="xs"
                          variant="danger"
                          loading={props.bridge.busy() === `chrome:${prof().id}`}
                          onPress={() => void props.bridge.stopChrome(prof().id)}
                        />
                      </View>
                    </View>

                    {/* Google Sign-In Amber Warning Banner */}
                    <If when={isGoogleAuthUrl()}>
                      <View
                        testID="browser-google-signin-banner"
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          justifyContent: "space-between",
                          flexWrap: "wrap",
                          gap: 12,
                          paddingHorizontal: 14,
                          paddingVertical: 10,
                          borderRadius: 11,
                          borderCurve: "continuous",
                          backgroundColor: STUDIO.tones.warn.bg,
                          borderWidth: 1,
                          borderColor: STUDIO.tones.warn.border,
                          flexShrink: 0,
                        }}
                      >
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            gap: 10,
                            flex: 1,
                            minWidth: 260,
                          }}
                        >
                          <Icon name="alert" size={16} color={STUDIO.tones.warn.dot} />
                          <View style={{ flex: 1, gap: 2 }}>
                            <Text
                              style={{
                                fontSize: 12.5,
                                fontWeight: "600",
                                color: STUDIO.tones.warn.fg,
                              }}
                            >
                              Google blocks sign-in inside embedded / CDP-controlled browsers
                            </Text>
                            <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary }}>
                              Switch to an interactive sign-in window to complete account verification safely, then close it or check session.
                            </Text>
                          </View>
                        </View>
                        <ActionButton
                          testID="browser-switch-plain-signin-btn"
                          label="Switch to Plain Sign-In"
                          icon="external"
                          size="sm"
                          variant="primary"
                          loading={props.bridge.busy() === `chrome:${prof().id}`}
                          onPress={() => void switchToPlainSignIn(prof().id)}
                        />
                      </View>
                    </If>

                    {/* Agent Managed <-> Human Takeover Status Banner */}
                    <View
                      style={{
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                        flexWrap: "wrap",
                        gap: 10,
                        paddingHorizontal: 13,
                        paddingVertical: 8,
                        borderRadius: 11,
                        borderCurve: "continuous",
                        backgroundColor: modeColors().bg,
                        borderWidth: 1,
                        borderColor: modeColors().border,
                        flexShrink: 0,
                      }}
                    >
                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 9,
                          flex: 1,
                          minWidth: 240,
                        }}
                      >
                        <Icon
                          name={
                            prof().chrome.controlMode === "needs_human"
                              ? "alert"
                              : isHuman()
                                ? "user"
                                : "bolt"
                          }
                          size={14}
                          color={modeColors().dot}
                        />
                        <Pill
                          label={controlModeBannerLabel(prof().chrome.controlMode)}
                          tone={modeTone()}
                          dot
                          pulse={prof().chrome.controlMode === "needs_human"}
                        />
                        <Text
                          style={{
                            fontSize: 12,
                            color: STUDIO.textPrimary,
                            flex: 1,
                            numberOfLines: 1,
                          }}
                        >
                          {prof().chrome.takeoverReason
                            ? prof().chrome.takeoverReason
                            : isHuman()
                              ? "Automated queue paused on this profile. Interact directly, then hand back."
                              : "Agent can execute queued jobs on this profile."}
                        </Text>
                      </View>
                      <If
                        when={isHuman()}
                        else={
                          <ActionButton
                            testID="browser-takeover-btn"
                            label="Take Over"
                            icon="user"
                            size="xs"
                            variant="secondary"
                            loading={props.bridge.busy() === `takeover:${prof().id}`}
                            onPress={() => void props.bridge.takeOverBrowser(prof().id)}
                          />
                        }
                      >
                        <ActionButton
                          testID="browser-handback-btn"
                          label="Hand Back to Agent"
                          icon="bolt"
                          size="xs"
                          variant="primary"
                          loading={props.bridge.busy() === `handback:${prof().id}`}
                          onPress={() => void props.bridge.handBackBrowser(prof().id)}
                        />
                      </If>
                    </View>

                    {/* Browser Deck: Tabs + URL Bar + Flex-Fill Viewport + Keyboard Forward Bar */}
                    <Card padding={12} style={{ flex: 1, minHeight: 0, gap: 9 }}>
                      <If when={prof().chrome.mode !== "plain"}>
                        {/* Tab Strip */}
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 8,
                            flexWrap: "wrap",
                            flexShrink: 0,
                          }}
                        >
                          <View
                            style={{
                              flexDirection: "row",
                              alignItems: "center",
                              gap: 6,
                              flexWrap: "wrap",
                              flex: 1,
                            }}
                          >
                            <Each of={prof().chrome.tabs} key={(t) => t.id}>
                              {(tab) => (
                                <View
                                  style={{
                                    flexDirection: "row",
                                    alignItems: "center",
                                    gap: 6,
                                    paddingLeft: 10,
                                    paddingRight: 6,
                                    paddingVertical: 4.5,
                                    borderRadius: 8,
                                    borderCurve: "continuous",
                                    backgroundColor: tab().active
                                      ? STUDIO.surfaceRaisedHover
                                      : "rgba(255, 255, 255, 0.03)",
                                    borderWidth: 1,
                                    borderColor: tab().active
                                      ? STUDIO.borderStrong
                                      : STUDIO.borderSubtle,
                                    ...SMOOTH_TRANSITION,
                                  }}
                                >
                                  <Button
                                    onPress={() =>
                                      void props.bridge.activateTab(prof().id, tab().id)
                                    }
                                    style={{ cursor: "pointer" }}
                                  >
                                    <Text
                                      style={{
                                        fontSize: 11.5,
                                        fontWeight: tab().active ? "600" : "500",
                                        color: tab().active
                                          ? STUDIO.textPrimary
                                          : STUDIO.textSecondary,
                                        maxWidth: 168,
                                        numberOfLines: 1,
                                      }}
                                    >
                                      {tab().title || tab().url || "New Tab"}
                                    </Text>
                                  </Button>
                                  <Button
                                    onPress={() =>
                                      void props.bridge.closeTab(prof().id, tab().id)
                                    }
                                    style={{
                                      padding: 3,
                                      borderRadius: 5,
                                      cursor: "pointer",
                                    }}
                                    hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.1)" }}
                                  >
                                    <Icon
                                      name="close"
                                      size={10}
                                      color={
                                        tab().active
                                          ? STUDIO.textSecondary
                                          : STUDIO.textTertiary
                                      }
                                    />
                                  </Button>
                                </View>
                              )}
                            </Each>
                            <ActionButton
                              label="+ Tab"
                              size="xs"
                              variant="ghost"
                              onPress={() => void navigateUrl(true)}
                            />
                          </View>

                          {/* Subtle non-blocking interaction hint pill */}
                          <If
                            when={isHuman()}
                            else={
                              <Pill
                                label="Read-only · Click Take Over to interact"
                                tone="neutral"
                              />
                            }
                          >
                            <Pill
                              label="Interactive · Human Takeover active"
                              tone="warn"
                              dot
                            />
                          </If>
                        </View>

                        {/* Unified URL Bar */}
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            gap: 8,
                            flexShrink: 0,
                          }}
                        >
                          <View style={{ flex: 1, minWidth: 200 }}>
                            <TextInput
                              testID="browser-url-input"
                              value={urlDraft()}
                              onChange={(v) => urlDraft.set(v)}
                              onSubmit={() => void navigateUrl(false)}
                              placeholder="https://labs.google/fx/tools/flow"
                              fontSize={12.5}
                              minHeight={34}
                            />
                          </View>
                          <ActionButton
                            label="Go"
                            size="sm"
                            variant="primary"
                            onPress={() => void navigateUrl(false)}
                          />
                          <ActionButton
                            label="Refresh"
                            icon="refresh"
                            size="sm"
                            variant="secondary"
                            onPress={() =>
                              void props.bridge.captureFrame(prof().id).then((snap) => {
                                if (snap)
                                  frames.update((prev) => ({
                                    ...prev,
                                    [prof().id]: snap,
                                  }));
                              })
                            }
                          />
                        </View>
                      </If>

                      {/* Flex-Fill Interactive Live Viewport or Plain Sign-In Handoff Panel */}
                      <If
                        when={prof().chrome.mode === "plain"}
                        else={
                          <>
                            <View
                              testID="browser-viewport"
                              style={{
                                width: "100%",
                                flex: 1,
                                minHeight: 340,
                                backgroundColor: STUDIO.mediaMat,
                                borderWidth: 1,
                                borderColor: isHuman()
                                  ? STUDIO.tones.warn.border
                                  : STUDIO.borderStrong,
                                boxShadow: isHuman()
                                  ? "0 0 0 1px rgba(251, 191, 36, 0.22)"
                                  : undefined,
                                borderRadius: 11,
                                borderCurve: "continuous",
                                overflow: "hidden",
                                alignItems: "center",
                                justifyContent: "center",
                                cursor: "pointer",
                              }}
                              onLayout={(e) => {
                                viewportBox.set({
                                  width: e.bounds.size.width,
                                  height: e.bounds.size.height,
                                });
                              }}
                              onPress={(e) =>
                                void forwardClick(e.position.x, e.position.y)
                              }
                              onWheel={(e) =>
                                void forwardWheel(
                                  e.position.x,
                                  e.position.y,
                                  e.delta.x,
                                  e.delta.y,
                                )
                              }
                            >
                              <If
                                when={frame()?.src}
                                else={
                                  <View style={{ alignItems: "center", gap: 8 }}>
                                    <Icon
                                      name="browsers"
                                      size={22}
                                      color={STUDIO.textTertiary}
                                    />
                                    <Text
                                      style={{
                                        fontSize: 12.5,
                                        color: STUDIO.textTertiary,
                                      }}
                                    >
                                      Waiting for live frame from {prof().name}…
                                    </Text>
                                  </View>
                                }
                              >
                                {(src) => (
                                  <Image
                                    src={src()}
                                    style={{
                                      width: "100%",
                                      height: "100%",
                                      objectFit: "contain",
                                    }}
                                  />
                                )}
                              </If>
                            </View>

                            {/* Sleek Bottom Keyboard Forward Bar */}
                            <View
                              style={{
                                flexDirection: "row",
                                alignItems: "center",
                                gap: 8,
                                flexWrap: "wrap",
                                padding: 7,
                                borderRadius: 10,
                                borderCurve: "continuous",
                                backgroundColor: STUDIO.inputBg,
                                borderWidth: 1,
                                borderColor: STUDIO.borderSubtle,
                                flexShrink: 0,
                              }}
                            >
                              <View style={{ flex: 1, minWidth: 200 }}>
                                <TextInput
                                  testID="browser-send-text-input"
                                  value={textDraft()}
                                  onChange={(v) => textDraft.set(v)}
                                  onSubmit={() => void sendTypedText()}
                                  placeholder="Type text to forward into the active browser input…"
                                  fontSize={12.5}
                                  minHeight={32}
                                />
                              </View>
                              <ActionButton
                                label="Send"
                                size="sm"
                                variant="primary"
                                onPress={() => void sendTypedText()}
                              />
                              <View
                                style={{
                                  width: 1,
                                  height: 18,
                                  backgroundColor: STUDIO.borderSubtle,
                                }}
                              />
                              <View style={{ flexDirection: "row", alignItems: "center", gap: 5 }}>
                                <ActionButton
                                  label="Enter"
                                  size="xs"
                                  variant="secondary"
                                  onPress={() => void sendKey("Enter")}
                                />
                                <ActionButton
                                  label="Backspace"
                                  size="xs"
                                  variant="secondary"
                                  onPress={() => void sendKey("Backspace")}
                                />
                                <ActionButton
                                  label="Tab"
                                  size="xs"
                                  variant="secondary"
                                  onPress={() => void sendKey("Tab")}
                                />
                                <ActionButton
                                  label="Esc"
                                  size="xs"
                                  variant="secondary"
                                  onPress={() => void sendKey("Escape")}
                                />
                              </View>
                            </View>
                          </>
                        }
                      >
                        <View
                          testID="browser-plain-signin-panel"
                          style={{
                            width: "100%",
                            flex: 1,
                            minHeight: 340,
                            paddingVertical: 40,
                            paddingHorizontal: 28,
                            borderRadius: 11,
                            borderCurve: "continuous",
                            backgroundColor: STUDIO.mediaMat,
                            borderWidth: 1,
                            borderColor: STUDIO.borderStrong,
                            alignItems: "center",
                            justifyContent: "center",
                            gap: 12,
                          }}
                        >
                          <View
                            style={{
                              width: 46,
                              height: 46,
                              borderRadius: 12,
                              borderCurve: "continuous",
                              backgroundColor: STUDIO.tones.warn.bg,
                              borderWidth: 1,
                              borderColor: STUDIO.tones.warn.border,
                              alignItems: "center",
                              justifyContent: "center",
                            }}
                          >
                            <Icon name="external" size={20} color={STUDIO.tones.warn.dot} />
                          </View>
                          <Text
                            style={{
                              fontSize: 16,
                              fontWeight: "700",
                              color: STUDIO.textPrimary,
                            }}
                          >
                            Interactive Sign-In Window Open
                          </Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              color: STUDIO.textSecondary,
                              textAlign: "center",
                              maxWidth: 480,
                              lineHeight: 19,
                            }}
                          >
                            Complete account sign-in in the interactive window. When finished, close it below to verify your session and resume studio rendering.
                          </Text>
                          <View style={{ flexDirection: "row", gap: 10, marginTop: 4 }}>
                            <ActionButton
                              label="Focus Sign-In Window"
                              icon="external"
                              size="sm"
                              variant="secondary"
                              onPress={() => void props.bridge.focusChrome(prof().id)}
                            />
                            <ActionButton
                              testID="browser-plain-done-btn"
                              label="Done — Close & Check Session"
                              icon="check"
                              size="sm"
                              variant="primary"
                              loading={props.bridge.busy() === `chrome:${prof().id}`}
                              onPress={() =>
                                void props.bridge
                                  .stopChrome(prof().id)
                                  .then(() => props.bridge.refreshSession(prof().id))
                              }
                            />
                          </View>
                        </View>
                      </If>
                    </Card>
                  </View>
                );
              }}
            </If>
          </View>
        </View>
      </If>
    </View>
  );
}
