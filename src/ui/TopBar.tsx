import { computed, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { FlowDockBridge } from "../bridge";
import { t } from "../i18n";
import { Icon } from "./icons";
import { Pill, type ScreenId } from "./primitives";
import { SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

function screenTitle(screen: ScreenId): string {
  switch (screen) {
    case "studio":
      return t("nav.studio");
    case "queue":
      return t("nav.queue");
    case "library":
      return t("nav.library");
    case "profiles":
      return t("nav.profilesFull");
    case "browsers":
      return t("nav.browsers");
    case "characters":
      return t("nav.characters");
    case "settings":
      return t("nav.settings");
  }
}

export function TopBar(props: {
  bridge: FlowDockBridge;
  screen: () => ScreenId;
  onNavigate: (s: ScreenId) => void;
  onOpenPalette?: () => void;
}) {
  const summary = computed(() => {
    const snap = props.bridge.snapshot();
    const runningProfiles = snap.profiles.filter((p) => p.chrome.state === "running").length;
    const runningJobs = snap.jobs.filter((j) => j.status === "running").length;
    const queuedJobs = snap.jobs.filter((j) => j.status === "queued").length;
    let totalCredits = 0;
    let knownCredits = 0;
    for (const p of snap.profiles) {
      if (typeof p.flow.credits === "number") {
        totalCredits += p.flow.credits;
        knownCredits++;
      }
    }
    const holdsCount = Object.keys(snap.queue.holds).length;
    const needsHumanCount = snap.profiles.filter(
      (p) => p.chrome.controlMode === "needs_human",
    ).length;
    const takeoverCount = snap.profiles.filter(
      (p) => p.chrome.controlMode === "human_takeover",
    ).length;
    return {
      chromeFound: snap.env.chrome.found,
      cefFound: snap.env.cef?.found ?? false,
      runningProfiles,
      totalProfiles: snap.profiles.length,
      runningJobs,
      queuedJobs,
      paused: snap.queue.paused,
      totalCredits,
      knownCredits,
      apiEnabled: snap.api.enabled,
      apiListening: snap.api.listening,
      apiPort: snap.api.port,
      holdsCount,
      needsHumanCount,
      takeoverCount,
    };
  });

  return (
    <View
      testID="top-bar"
      desktop={{ windowDrag: true }}
      style={{
        height: 48,
        paddingHorizontal: 18,
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 12,
        flexShrink: 0,
        backgroundColor: STUDIO.bgSubtle,
        borderBottomWidth: 1,
        borderBottomColor: STUDIO.borderSubtle,
      }}
    >
      {/* Left: Screen Title + Conditional Alert Pills */}
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: 8,
          flexShrink: 0,
        }}
      >
        <Text
          testID="topbar-screen-title"
          style={{
            fontSize: 15,
            fontWeight: "650",
            letterSpacing: -0.25,
            color: STUDIO.textPrimary,
          }}
        >
          {screenTitle(props.screen())}
        </Text>
        <If when={!summary().cefFound && !summary().chromeFound}>
          <Pill
            label={t("engine.unavailable")}
            tone="warn"
            dot
            onPress={() => props.onNavigate("settings")}
          />
        </If>
        <If when={summary().paused}>
          <Pill
            label={t("topbar.queuePaused")}
            tone="warn"
            dot
            onPress={() => props.onNavigate("queue")}
          />
        </If>
        <If when={summary().holdsCount > 0}>
          <Pill
            label={t("topbar.holds", { n: summary().holdsCount })}
            tone="danger"
            dot
            onPress={() => props.onNavigate("queue")}
          />
        </If>
        <If when={summary().needsHumanCount > 0}>
          <Pill
            label={t("topbar.verifySession", { n: summary().needsHumanCount })}
            tone="warn"
            dot
            pulse
            onPress={() => props.onNavigate("browsers")}
          />
        </If>
        <If when={summary().takeoverCount > 0}>
          <Pill
            label={t("topbar.manualControl", { n: summary().takeoverCount })}
            tone="accent"
            dot
            onPress={() => props.onNavigate("browsers")}
          />
        </If>
      </View>

      {/* Center: Command Palette Trigger */}
      <Button
        testID="topbar-command-btn"
        onPress={() => props.onOpenPalette?.()}
        style={{
          width: 240,
          height: 30,
          paddingHorizontal: 10,
          borderRadius: 9,
          borderCurve: "continuous",
          backgroundColor: STUDIO.inputBg,
          borderWidth: 1,
          borderColor: STUDIO.border,
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 8,
          cursor: "pointer",
          ...SMOOTH_TRANSITION,
        }}
        hoverStyle={{
          backgroundColor: STUDIO.surface,
          borderColor: STUDIO.borderStrong,
        }}
        activeStyle={{ opacity: 0.85 }}
      >
        <View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}>
          <Icon name="search" size={13} color={STUDIO.textTertiary} />
          <Text style={{ fontSize: 12, color: STUDIO.textTertiary }}>
            {t("topbar.searchPlaceholder")}
          </Text>
        </View>
        <View
          style={{
            paddingHorizontal: 5,
            paddingVertical: 1,
            borderRadius: 4,
            backgroundColor: "rgba(255, 255, 255, 0.06)",
            borderWidth: 1,
            borderColor: STUDIO.borderSubtle,
          }}
        >
          <Text
            style={{
              fontSize: 10.5,
              fontWeight: "600",
              color: STUDIO.textSecondary,
              ...TABULAR_NUMS,
            }}
          >
            ⌘K
          </Text>
        </View>
      </Button>

      {/* Right: Calm Unified Telemetry Strip & Compact Refresh */}
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: 6,
          flexShrink: 0,
        }}
      >
        <Button
          onPress={() => props.onNavigate("profiles")}
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: 5,
            paddingHorizontal: 6,
            paddingVertical: 4,
            borderRadius: 6,
            cursor: "pointer",
            ...SMOOTH_TRANSITION,
          }}
          hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.05)" }}
          activeStyle={{ opacity: 0.78 }}
        >
          <If when={summary().runningProfiles > 0}>
            <View
              style={{
                width: 6,
                height: 6,
                borderRadius: 3,
                backgroundColor: STUDIO.tones.success.dot,
              }}
            />
          </If>
          <Text
            style={{
              fontSize: 11.5,
              fontWeight: "500",
              color:
                summary().runningProfiles > 0
                  ? STUDIO.textPrimary
                  : STUDIO.textSecondary,
              ...TABULAR_NUMS,
            }}
          >
            {summary().runningProfiles > 0
              ? t("topbar.activeAccounts", {
                  running: summary().runningProfiles,
                  total: summary().totalProfiles,
                })
              : summary().totalProfiles === 1
                ? t("topbar.accountSingular", { n: 1 })
                : t("topbar.accountPlural", { n: summary().totalProfiles })}
          </Text>
        </Button>

        <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>·</Text>

        <Button
          onPress={() => props.onNavigate("queue")}
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: 5,
            paddingHorizontal: 6,
            paddingVertical: 4,
            borderRadius: 6,
            cursor: "pointer",
            ...SMOOTH_TRANSITION,
          }}
          hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.05)" }}
          activeStyle={{ opacity: 0.78 }}
        >
          <If when={summary().runningJobs > 0}>
            <View
              style={{
                width: 6,
                height: 6,
                borderRadius: 3,
                backgroundColor: STUDIO.tones.accent.dot,
                animationName: "pulse",
                animationDuration: "1600ms",
                animationIterationCount: "infinite",
              }}
            />
          </If>
          <Text
            style={{
              fontSize: 11.5,
              fontWeight: "500",
              color:
                summary().runningJobs > 0 ? STUDIO.accentSoftText : STUDIO.textSecondary,
              ...TABULAR_NUMS,
            }}
          >
            {summary().queuedJobs > 0
              ? t("topbar.runWait", {
                  run: summary().runningJobs,
                  wait: summary().queuedJobs,
                })
              : t("topbar.runOnly", { run: summary().runningJobs })}
          </Text>
        </Button>

        <If when={summary().knownCredits > 0}>
          <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>·</Text>
          <Text
            style={{
              fontSize: 11.5,
              fontWeight: "500",
              color: STUDIO.textSecondary,
              paddingHorizontal: 4,
              ...TABULAR_NUMS,
            }}
          >
            {summary().totalCredits.toLocaleString()} cr
          </Text>
        </If>

        <If when={summary().apiEnabled}>
          <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>·</Text>
          <Button
            onPress={() => props.onNavigate("settings")}
            style={{
              flexDirection: "row",
              alignItems: "center",
              gap: 5,
              paddingHorizontal: 6,
              paddingVertical: 4,
              borderRadius: 6,
              cursor: "pointer",
              ...SMOOTH_TRANSITION,
            }}
            hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.05)" }}
            activeStyle={{ opacity: 0.78 }}
          >
            <View
              style={{
                width: 6,
                height: 6,
                borderRadius: 3,
                backgroundColor: summary().apiListening
                  ? STUDIO.tones.success.dot
                  : STUDIO.tones.warn.dot,
              }}
            />
            <Text
              style={{
                fontSize: 11.5,
                fontWeight: "500",
                color: STUDIO.textSecondary,
                ...TABULAR_NUMS,
              }}
            >
              {summary().apiListening
                ? `API :${summary().apiPort}`
                : `API :${summary().apiPort}…`}
            </Text>
          </Button>
        </If>

        <Button
          testID="topbar-refresh-btn"
          onPress={() => {
            void props.bridge.refresh();
          }}
          style={{
            width: 28,
            height: 28,
            borderRadius: 7,
            borderCurve: "continuous",
            alignItems: "center",
            justifyContent: "center",
            marginLeft: 2,
            cursor: "pointer",
            ...SMOOTH_TRANSITION,
          }}
          hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.075)" }}
          activeStyle={{ opacity: 0.78, transform: "scale(0.96)" }}
        >
          <Icon name="refresh" size={13.5} color={STUDIO.textSecondary} />
        </Button>
      </View>
    </View>
  );
}
