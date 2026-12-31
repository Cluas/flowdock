import { computed, Image, Scroll, Text, View } from "nsh";
import { Button } from "nsh/base";
import { isAvailable as desktopAvailable, titleBar } from "nsh/desktop";
import appIcon from "../../assets/icon.png";
import type { FlowDockBridge, Profile } from "../bridge";
import { Icon } from "./icons";
import { AvatarBadge, type ScreenId } from "./primitives";
import { MICRO_LABEL, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

interface NavItem {
  id: ScreenId;
  label: string;
  shortcut: string;
}

const NAV_ITEMS: readonly NavItem[] = [
  { id: "studio", label: "Studio", shortcut: "⌘1" },
  { id: "queue", label: "Queue", shortcut: "⌘2" },
  { id: "library", label: "Library", shortcut: "⌘3" },
  { id: "profiles", label: "Profiles", shortcut: "⌘4" },
  { id: "browsers", label: "Browsers", shortcut: "⌘5" },
  { id: "characters", label: "Characters", shortcut: "⌘6" },
  { id: "settings", label: "Settings", shortcut: "⌘7" },
];

function workerSubtitle(p: Profile): string {
  if (p.chrome.state === "running") {
    if (p.chrome.controlMode === "needs_human") return "Needs human";
    if (p.chrome.controlMode === "human_takeover") return "Human control";
    return p.chrome.parked ? "Running · Parked" : "Running · Live";
  }
  if (p.chrome.state === "starting") return "Starting…";
  if (p.chrome.state === "error") return "Engine error";
  return p.session.state === "signed_in" ? "Signed in" : "Stopped";
}

function workerDotColor(p: Profile): string {
  if (p.chrome.state === "running") {
    if (p.chrome.controlMode === "needs_human") return STUDIO.tones.warn.dot;
    return STUDIO.tones.success.dot;
  }
  if (p.chrome.state === "starting") return STUDIO.tones.warn.dot;
  if (p.chrome.state === "error") return STUDIO.tones.danger.dot;
  return "rgba(255, 255, 255, 0.18)";
}

export function Sidebar(props: {
  bridge: FlowDockBridge;
  screen: () => ScreenId;
  onNavigate: (screen: ScreenId) => void;
  onOpenBrowser: (profile: Profile) => void;
}) {
  const topSafeHeight = computed(() => {
    if (!desktopAvailable) return 14;
    try {
      return Math.max(36, titleBar().height);
    } catch {
      return 36;
    }
  });

  const badges = computed(() => {
    const snap = props.bridge.snapshot();
    const activeJobs = snap.jobs.filter(
      (j) => j.status === "running" || j.status === "queued",
    ).length;
    const needsHuman = snap.profiles.filter(
      (p) => p.chrome.controlMode === "needs_human",
    ).length;
    const liveBrowsers = snap.profiles.filter((p) => p.chrome.state === "running").length;
    return {
      queue: activeJobs > 0 ? { count: activeJobs, tone: "accent" as const } : null,
      browsers:
        needsHuman > 0
          ? { count: needsHuman, tone: "warn" as const }
          : liveBrowsers > 0
            ? { count: liveBrowsers, tone: "success" as const }
            : null,
    };
  });

  const liveProfilesCount = computed(
    () => props.bridge.snapshot().profiles.filter((p) => p.chrome.state === "running").length,
  );

  const sortedProfiles = computed(() => {
    const list = props.bridge.snapshot().profiles;
    const running = list.filter((p) => p.chrome.state === "running");
    const rest = list.filter((p) => p.chrome.state !== "running");
    return [...running, ...rest].slice(0, 6);
  });

  return (
    <View
      testID="sidebar"
      style={{
        width: 228,
        flexShrink: 0,
        backgroundColor: STUDIO.sidebar,
        borderRightWidth: 1,
        borderRightColor: STUDIO.borderSubtle,
        flexDirection: "column",
      }}
    >
      {/* Hidden macOS traffic-light safe drag strip */}
      <View
        desktop={{ windowDrag: true }}
        style={{ height: topSafeHeight(), flexShrink: 0 }}
      />

      <View
        style={{
          flex: 1,
          minHeight: 0,
          paddingHorizontal: 12,
          paddingBottom: 12,
          gap: 14,
        }}
      >
        {/* App Identity */}
        <View
          desktop={{ windowDrag: true }}
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: 10,
            paddingHorizontal: 6,
            paddingVertical: 2,
          }}
        >
          <Image
            src={appIcon}
            style={{
              width: 28,
              height: 28,
              borderRadius: 7,
              borderCurve: "continuous",
              flexShrink: 0,
            }}
          />
          <View style={{ flex: 1, minWidth: 0, gap: 1 }}>
            <Text
              style={{
                fontSize: 14.5,
                fontWeight: "700",
                letterSpacing: -0.25,
                color: STUDIO.textPrimary,
                numberOfLines: 1,
              }}
            >
              FlowDock
            </Text>
            <Text
              style={{
                fontSize: 11,
                color: STUDIO.textTertiary,
                numberOfLines: 1,
              }}
            >
              Google Flow Studio
            </Text>
          </View>
        </View>

        {/* Primary Navigation */}
        <View style={{ gap: 2 }}>
          <Each of={NAV_ITEMS} key={(item) => item.id}>
            {(item) => {
              const active = () => props.screen() === item().id;
              const badge = () => {
                const id = item().id;
                if (id === "queue") return badges().queue;
                if (id === "browsers") return badges().browsers;
                return null;
              };
              return (
                <Button
                  testID={`nav-${item().id}`}
                  selected={active()}
                  onPress={() => props.onNavigate(item().id)}
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    paddingHorizontal: 10,
                    paddingVertical: 7.5,
                    borderRadius: 9,
                    borderCurve: "continuous",
                    borderWidth: 1,
                    cursor: "pointer",
                    backgroundColor: active() ? STUDIO.surfaceRaised : "transparent",
                    borderColor: active() ? STUDIO.borderStrong : "transparent",
                    ...SMOOTH_TRANSITION,
                  }}
                  hoverStyle={{
                    backgroundColor: active()
                      ? STUDIO.surfaceRaisedHover
                      : "rgba(255, 255, 255, 0.04)",
                  }}
                  activeStyle={{ opacity: 0.85 }}
                >
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 9 }}>
                    <Icon
                      name={item().id}
                      size={15}
                      color={active() ? STUDIO.accentBright : STUDIO.textSecondary}
                    />
                    <Text
                      style={{
                        fontSize: 13,
                        fontWeight: active() ? "600" : "500",
                        color: active() ? STUDIO.textPrimary : STUDIO.textSecondary,
                      }}
                    >
                      {item().label}
                    </Text>
                  </View>

                  <View
                    style={{
                      minWidth: 26,
                      alignItems: "flex-end",
                      justifyContent: "center",
                    }}
                  >
                    <If
                      when={badge()}
                      else={
                        <Text
                          style={{
                            fontSize: 10.5,
                            fontWeight: "500",
                            color: STUDIO.textTertiary,
                            opacity: active() ? 0.78 : 0.56,
                            ...TABULAR_NUMS,
                          }}
                        >
                          {item().shortcut}
                        </Text>
                      }
                    >
                      {(b) => {
                        const tone = STUDIO.tones[b().tone];
                        return (
                          <View
                            style={{
                              paddingHorizontal: 6,
                              paddingVertical: 1.5,
                              borderRadius: 999,
                              backgroundColor: tone.bg,
                              borderWidth: 1,
                              borderColor: tone.border,
                            }}
                          >
                            <Text
                              style={{
                                fontSize: 10.5,
                                fontWeight: "600",
                                color: tone.fg,
                                ...TABULAR_NUMS,
                              }}
                            >
                              {String(b().count)}
                            </Text>
                          </View>
                        );
                      }}
                    </If>
                  </View>
                </Button>
              );
            }}
          </Each>
        </View>

        {/* Hairline Divider */}
        <View
          style={{
            height: 1,
            backgroundColor: STUDIO.borderSubtle,
            marginHorizontal: 4,
          }}
        />

        {/* Profiles Strip */}
        <View style={{ flex: 1, minHeight: 0, gap: 6 }}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              paddingHorizontal: 6,
            }}
          >
            <Text style={MICRO_LABEL}>PROFILES</Text>
            <If when={props.bridge.snapshot().profiles.length > 0}>
              <Text
                style={{
                  fontSize: 10.5,
                  fontWeight: "600",
                  color:
                    liveProfilesCount() > 0 ? STUDIO.tones.success.fg : STUDIO.textTertiary,
                  ...TABULAR_NUMS,
                }}
              >
                {liveProfilesCount()}/{props.bridge.snapshot().profiles.length}
              </Text>
            </If>
          </View>

          <Scroll style={{ flex: 1 }}>
            <View style={{ gap: 2 }}>
              <If
                when={sortedProfiles().length > 0}
                else={
                  <Text
                    style={{
                      fontSize: 12,
                      color: STUDIO.textTertiary,
                      paddingHorizontal: 6,
                      paddingVertical: 4,
                    }}
                  >
                    No profiles yet
                  </Text>
                }
              >
                <Each of={sortedProfiles()} key={(p) => p.id}>
                  {(p) => {
                    const isRunning = () => p().chrome.state === "running";
                    const dotColor = () => workerDotColor(p());
                    return (
                      <Button
                        onPress={() => {
                          if (isRunning()) {
                            props.onOpenBrowser(p());
                          } else {
                            props.onNavigate("profiles");
                          }
                        }}
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 9,
                          paddingHorizontal: 7,
                          paddingVertical: 6,
                          borderRadius: 8,
                          borderCurve: "continuous",
                          cursor: "pointer",
                          ...SMOOTH_TRANSITION,
                        }}
                        hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.045)" }}
                        activeStyle={{ opacity: 0.84 }}
                      >
                        <AvatarBadge index={p().avatar} name={p().name} size={24} />
                        <View style={{ flex: 1, minWidth: 0, gap: 1 }}>
                          <Text
                            style={{
                              fontSize: 12,
                              fontWeight: "600",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                            }}
                          >
                            {p().name}
                          </Text>
                          <Text
                            style={{
                              fontSize: 10.5,
                              color:
                                p().chrome.controlMode === "needs_human"
                                  ? STUDIO.tones.warn.fg
                                  : STUDIO.textTertiary,
                              numberOfLines: 1,
                            }}
                          >
                            {workerSubtitle(p())}
                          </Text>
                        </View>
                        <View
                          style={{
                            width: 7,
                            height: 7,
                            borderRadius: 4,
                            flexShrink: 0,
                            backgroundColor: dotColor(),
                            ...(isRunning()
                              ? {
                                  animationName: "pulse",
                                  animationDuration: "2000ms",
                                  animationIterationCount: "infinite",
                                }
                              : {}),
                          }}
                        />
                      </Button>
                    );
                  }}
                </Each>
              </If>
            </View>
          </Scroll>
        </View>

        {/* Bottom Footer */}
        <View
          style={{
            paddingTop: 10,
            paddingHorizontal: 6,
            borderTopWidth: 1,
            borderTopColor: STUDIO.borderSubtle,
            flexDirection: "row",
            alignItems: "center",
          }}
        >
          <Text
            style={{
              fontSize: 11,
              color: STUDIO.textTertiary,
              ...TABULAR_NUMS,
            }}
          >
            v{props.bridge.snapshot().env.version} · {props.bridge.snapshot().env.platform}
          </Text>
        </View>
      </View>
    </View>
  );
}
