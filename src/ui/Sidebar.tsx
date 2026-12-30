import { computed, Scroll, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { FlowDockBridge, Profile } from "../bridge";
import { AvatarBadge, type ScreenId } from "./primitives";

interface NavItem {
  id: ScreenId;
  label: string;
  glyph: string;
}

const NAV_ITEMS: readonly NavItem[] = [
  { id: "studio", label: "Studio", glyph: "✦" },
  { id: "queue", label: "Queue", glyph: "☰" },
  { id: "library", label: "Library", glyph: "▣" },
  { id: "profiles", label: "Profiles", glyph: "◉" },
  { id: "browsers", label: "Browsers", glyph: "◫" },
  { id: "characters", label: "Characters", glyph: "☺" },
  { id: "settings", label: "Settings", glyph: "⚙" },
];

export function Sidebar(props: {
  bridge: FlowDockBridge;
  screen: () => ScreenId;
  onNavigate: (screen: ScreenId) => void;
  onOpenBrowser: (profile: Profile) => void;
}) {
  const counts = computed(() => {
    const snap = props.bridge.snapshot();
    const activeJobs = snap.jobs.filter(
      (j) => j.status === "running" || j.status === "queued",
    ).length;
    const totalOutputs = snap.jobs.reduce((acc, j) => acc + j.outputs.length, 0);
    const liveBrowsers = snap.profiles.filter((p) => p.chrome.state === "running").length;
    return {
      queue: activeJobs,
      library: totalOutputs,
      profiles: snap.profiles.length,
      browsers: liveBrowsers,
      characters: snap.characters.length,
    } as Partial<Record<ScreenId, number>>;
  });

  const sortedProfiles = computed(() => {
    const list = props.bridge.snapshot().profiles;
    const running = list.filter((p) => p.chrome.state === "running");
    const rest = list.filter((p) => p.chrome.state !== "running");
    return [...running, ...rest].slice(0, 6);
  });

  return (
    <View
      testID="sidebar"
      class="bg-sidebar border-r border-sidebar-border"
      style={{
        width: 224,
        flexShrink: 0,
        paddingHorizontal: 12,
        paddingVertical: 14,
        gap: 14,
      }}
    >
      {/* App Identity */}
      <View style={{ flexDirection: "row", alignItems: "center", gap: 10, paddingHorizontal: 6 }}>
        <View
          style={{
            width: 30,
            height: 30,
            borderRadius: 8,
            backgroundColor: "#007AFF",
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <Text style={{ color: "#FFFFFF", fontSize: 15, fontWeight: "800" }}>F</Text>
        </View>
        <View style={{ flex: 1 }}>
          <Text class="text-sidebar-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
            FlowDock
          </Text>
          <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
            Google Flow Studio
          </Text>
        </View>
      </View>

      {/* Primary Navigation */}
      <View style={{ gap: 3 }}>
        <Each of={NAV_ITEMS} key={(item) => item.id}>
          {(item) => {
            const active = () => props.screen() === item().id;
            const badge = () => counts()[item().id];
            return (
              <Button
                testID={`nav-${item().id}`}
                selected={active()}
                onPress={() => props.onNavigate(item().id)}
                class={`flex-row items-center justify-between px-3 py-2 rounded-lg ${
                  active()
                    ? "bg-sidebar-primary"
                    : "bg-transparent hover:bg-sidebar-accent"
                }`}
              >
                <View style={{ flexDirection: "row", alignItems: "center", gap: 9 }}>
                  <Text
                    class={active() ? "text-sidebar-primary-foreground" : "text-muted-foreground"}
                    style={{ fontSize: 13, width: 16, textAlign: "center" }}
                  >
                    {item().glyph}
                  </Text>
                  <Text
                    class={active() ? "text-sidebar-primary-foreground" : "text-sidebar-foreground"}
                    style={{ fontSize: 13, fontWeight: active() ? "600" : "500" }}
                  >
                    {item().label}
                  </Text>
                </View>
                <If when={(badge() ?? 0) > 0}>
                  <View
                    style={{
                      paddingHorizontal: 6,
                      paddingVertical: 1,
                      borderRadius: 999,
                      backgroundColor: active() ? "#FFFFFF2A" : "#8E8E9322",
                    }}
                  >
                    <Text
                      class={
                        active() ? "text-sidebar-primary-foreground" : "text-muted-foreground"
                      }
                      style={{ fontSize: 11, fontWeight: "600" }}
                    >
                      {String(badge())}
                    </Text>
                  </View>
                </If>
              </Button>
            );
          }}
        </Each>
      </View>

      {/* Divider */}
      <View class="bg-sidebar-border" style={{ height: 1, marginHorizontal: 4 }} />

      {/* Quick Profile Strip */}
      <View style={{ flex: 1, minHeight: 0, gap: 6 }}>
        <Text
          class="text-muted-foreground"
          style={{ fontSize: 11, fontWeight: "600", paddingHorizontal: 6 }}
        >
          PROFILES
        </Text>
        <Scroll style={{ flex: 1 }}>
          <View style={{ gap: 4 }}>
            <If
              when={sortedProfiles().length > 0}
              else={
                <Text
                  class="text-muted-foreground"
                  style={{ fontSize: 12, paddingHorizontal: 6, paddingVertical: 4 }}
                >
                  No profiles yet
                </Text>
              }
            >
              <Each of={sortedProfiles()} key={(p) => p.id}>
                {(p) => (
                  <Button
                    onPress={() => {
                      if (p().chrome.state === "running") {
                        props.onOpenBrowser(p());
                      } else {
                        props.onNavigate("profiles");
                      }
                    }}
                    class="flex-row items-center gap-2.5 px-2 py-1.5 rounded-lg hover:bg-sidebar-accent"
                  >
                    <AvatarBadge index={p().avatar} name={p().name} size={26} />
                    <View style={{ flex: 1, minWidth: 0 }}>
                      <Text
                        class="text-sidebar-foreground"
                        style={{ fontSize: 12, fontWeight: "600", numberOfLines: 1 }}
                      >
                        {p().name}
                      </Text>
                      <Text class="text-muted-foreground" style={{ fontSize: 10, numberOfLines: 1 }}>
                        {p().chrome.state === "running"
                          ? p().chrome.parked
                            ? "Running · Parked"
                            : "Running"
                          : p().session.state === "signed_in"
                            ? "Signed in"
                            : "Stopped"}
                      </Text>
                    </View>
                    <View
                      style={{
                        width: 7,
                        height: 7,
                        borderRadius: 4,
                        backgroundColor:
                          p().chrome.state === "running"
                            ? "#34C759"
                            : p().chrome.state === "error"
                              ? "#FF3B30"
                              : "#8E8E9366",
                      }}
                    />
                  </Button>
                )}
              </Each>
            </If>
          </View>
        </Scroll>
      </View>

      {/* Version footer */}
      <Text class="text-muted-foreground" style={{ fontSize: 11, paddingHorizontal: 6 }}>
        v{props.bridge.snapshot().env.version} · {props.bridge.snapshot().env.platform}
      </Text>
    </View>
  );
}
