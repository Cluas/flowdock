import { computed, Text, View } from "nsh";
import type { FlowDockBridge } from "../bridge";
import { ActionButton, Pill, type ScreenId } from "./primitives";

const SCREEN_TITLES: Record<ScreenId, string> = {
  studio: "Studio",
  queue: "Queue",
  library: "Library",
  profiles: "Profiles",
  browsers: "Browsers",
  characters: "Characters",
  settings: "Settings",
};

export function TopBar(props: {
  bridge: FlowDockBridge;
  screen: () => ScreenId;
  onNavigate: (s: ScreenId) => void;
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
    return {
      chromeFound: snap.env.chrome.found,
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
    };
  });

  return (
    <View
      testID="top-bar"
      class="bg-card border-b border-border"
      style={{
        height: 52,
        paddingHorizontal: 18,
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 12,
        flexShrink: 0,
      }}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
        <Text
          testID="topbar-screen-title"
          class="text-foreground"
          style={{ fontSize: 15, fontWeight: "700" }}
        >
          {SCREEN_TITLES[props.screen()]}
        </Text>
        <If when={summary().paused}>
          <Pill label="Queue Paused" tone="warn" />
        </If>
        <If when={summary().holdsCount > 0}>
          <Pill label={`${summary().holdsCount} Hold`} tone="danger" />
        </If>
      </View>

      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <Pill
          label={summary().chromeFound ? "Chrome Ready" : "Chrome Missing"}
          tone={summary().chromeFound ? "success" : "warn"}
        />
        <Pill
          label={`${summary().runningProfiles}/${summary().totalProfiles} Live`}
          tone={summary().runningProfiles > 0 ? "accent" : "neutral"}
        />
        <Pill
          label={`${summary().runningJobs} Run · ${summary().queuedJobs} Wait`}
          tone={summary().runningJobs > 0 ? "accent" : "neutral"}
        />
        <If when={summary().knownCredits > 0}>
          <Pill label={`${summary().totalCredits} Credits`} tone="neutral" />
        </If>
        <If when={summary().apiEnabled}>
          <Pill
            label={
              summary().apiListening
                ? `API :${summary().apiPort}`
                : `API Starting :${summary().apiPort}`
            }
            tone={summary().apiListening ? "success" : "warn"}
          />
        </If>
        <ActionButton
          testID="topbar-refresh-btn"
          label="Refresh"
          size="sm"
          variant="ghost"
          onPress={() => props.bridge.refresh()}
        />
      </View>
    </View>
  );
}
