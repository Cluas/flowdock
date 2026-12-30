import { computed, effect, Image, Scroll, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { FlowDockBridge, FrameSnapshot, Profile } from "../bridge";
import {
  ActionButton,
  AvatarBadge,
  Card,
  Pill,
  SectionHeader,
  TextInput,
  type ScreenId,
} from "./primitives";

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

  const runningProfiles = computed(() =>
    props.bridge
      .snapshot()
      .profiles.filter((p) => p.chrome.state === "running"),
  );

  const selectedProfile = computed<Profile | null>(() => {
    const id = props.selectedProfileId();
    if (!id) return null;
    return runningProfiles().find((p) => p.id === id) ?? null;
  });

  const activeTab = computed(() => {
    const prof = selectedProfile();
    if (!prof || prof.chrome.tabs.length === 0) return null;
    return prof.chrome.tabs.find((t) => t.active) ?? prof.chrome.tabs[0];
  });

  // Sync URL bar when active tab changes
  effect(() => {
    const tab = activeTab();
    if (tab?.url) {
      urlDraft.set(tab.url);
    }
  });

  // Poll live frames while on Browsers screen
  effect(() => {
    const focused = selectedProfile();
    const targets = focused
      ? [focused]
      : runningProfiles().filter((p) => p.chrome.mode === "control");
    if (targets.length === 0) return;

    let cancelled = false;
    const poll = async () => {
      for (const p of targets) {
        if (cancelled) return;
        const snap = await props.bridge.captureFrame(p.id);
        if (!cancelled && snap) {
          frames.update((prev) => ({ ...prev, [p.id]: snap }));
        }
      }
    };

    void poll();
    const intervalMs = focused ? 1000 : Math.max(2000, props.bridge.snapshot().settings.thumbIntervalSec * 1000);
    const timer = setInterval(() => {
      void poll();
    }, intervalMs);

    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  });

  const navigateUrl = async (newTab = false) => {
    const prof = selectedProfile();
    if (!prof) return;
    const raw = urlDraft().trim();
    if (!raw) return;
    const url = /^[a-z]+:\/\//i.test(raw) ? raw : `https://${raw}`;
    await props.bridge.openUrl(prof.id, url, newTab);
  };

  const forwardClick = async (x: number, y: number) => {
    const prof = selectedProfile();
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
    const prof = selectedProfile();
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
    const prof = selectedProfile();
    const frame = prof ? frames()[prof.id] : null;
    const tabId = frame?.tabId ?? activeTab()?.id;
    const text = textDraft();
    if (!prof || !tabId || !text) return;
    await props.bridge.sendInput(prof.id, { kind: "text", tab_id: tabId, text });
    textDraft.set("");
  };

  const sendKey = async (key: string) => {
    const prof = selectedProfile();
    const frame = prof ? frames()[prof.id] : null;
    const tabId = frame?.tabId ?? activeTab()?.id;
    if (!prof || !tabId) return;
    await props.bridge.sendInput(prof.id, { kind: "key", tab_id: tabId, key, modifiers: 0 });
  };

  return (
    <View testID="screen-browsers" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        <SectionHeader
          title={selectedProfile() ? `Live Viewer — ${selectedProfile()!.name}` : "Browsers"}
          subtitle={
            selectedProfile()
              ? "Click inside the viewport to forward mouse clicks, or send text & keys below."
              : `${runningProfiles().length} running Chrome browser${runningProfiles().length === 1 ? "" : "s"}`
          }
          actions={
            <View style={{ flexDirection: "row", gap: 8 }}>
              <If when={selectedProfile()}>
                <ActionButton
                  label="All Browsers"
                  size="sm"
                  variant="secondary"
                  onPress={() => props.onSelectProfile(null)}
                />
              </If>
              <ActionButton
                label="Manage Profiles"
                size="sm"
                variant="ghost"
                onPress={() => props.onNavigate("profiles")}
              />
            </View>
          }
        />

        <If
          when={selectedProfile()}
          else={
            /* Multi-browser Live Grid */
            <If
              when={runningProfiles().length > 0}
              else={
                <Card style={{ alignItems: "center", paddingVertical: 44, gap: 10 }}>
                  <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "600" }}>
                    No running browsers
                  </Text>
                  <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                    Start a profile in Chrome from the Profiles screen to monitor and interact with it live here.
                  </Text>
                  <ActionButton
                    label="Open Profiles"
                    variant="primary"
                    size="sm"
                    onPress={() => props.onNavigate("profiles")}
                  />
                </Card>
              }
            >
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 14 }}>
                <Each of={runningProfiles()} key={(p) => p.id}>
                  {(p) => {
                    const frame = () => frames()[p().id];
                    return (
                      <Card testID={`browser-tile-${p().id}`} style={{ width: 340, gap: 10 }}>
                        <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                          <AvatarBadge index={p().avatar} name={p().name} size={28} />
                          <View style={{ flex: 1 }}>
                            <Text class="text-foreground" style={{ fontSize: 14, fontWeight: "600" }}>
                              {p().name}
                            </Text>
                            <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                              {p().chrome.tabs.length} tab{p().chrome.tabs.length === 1 ? "" : "s"} ·{" "}
                              {p().chrome.mode ?? "control"}
                            </Text>
                          </View>
                          <If when={p().chrome.parked}>
                            <Pill label="Parked" tone="neutral" />
                          </If>
                        </View>

                        <Button
                          onPress={() => props.onSelectProfile(p().id)}
                          class="bg-muted border border-border rounded-lg overflow-hidden"
                          style={{ height: 184, alignItems: "center", justifyContent: "center" }}
                        >
                          <If
                            when={frame()?.src}
                            else={
                              <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                                {p().chrome.mode === "plain"
                                  ? "Sign-in (Plain) Window — Click Focus to view"
                                  : "Capturing live preview…"}
                              </Text>
                            }
                          >
                            {(src) => (
                              <Image
                                src={src()}
                                style={{ width: "100%", height: "100%" }}
                              />
                            )}
                          </If>
                        </Button>

                        <View style={{ flexDirection: "row", gap: 6, flexWrap: "wrap" }}>
                          <ActionButton
                            label="Open Live Viewer"
                            size="sm"
                            variant="primary"
                            onPress={() => props.onSelectProfile(p().id)}
                          />
                          <ActionButton
                            label="Focus"
                            size="sm"
                            variant="secondary"
                            onPress={() => void props.bridge.focusChrome(p().id)}
                          />
                          <ActionButton
                            label="Park"
                            size="sm"
                            variant="secondary"
                            onPress={() => void props.bridge.parkChrome(p().id)}
                          />
                          <ActionButton
                            label="Stop"
                            size="sm"
                            variant="ghost"
                            onPress={() => void props.bridge.stopChrome(p().id)}
                          />
                        </View>
                      </Card>
                    );
                  }}
                </Each>
              </View>
            </If>
          }
        >
          {(prof) => {
            const frame = () => frames()[prof().id];
            return (
              <Card testID="browser-live-viewer" style={{ gap: 12 }}>
                {/* Tab Bar */}
                <View style={{ flexDirection: "row", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                  <Each of={prof().chrome.tabs} key={(t) => t.id}>
                    {(tab) => (
                      <View
                        class={`flex-row items-center rounded-lg border px-2.5 py-1 gap-2 ${
                          tab().active
                            ? "bg-primary border-primary"
                            : "bg-secondary border-border"
                        }`}
                      >
                        <Button
                          onPress={() => void props.bridge.activateTab(prof().id, tab().id)}
                        >
                          <Text
                            class={
                              tab().active
                                ? "text-primary-foreground"
                                : "text-secondary-foreground"
                            }
                            style={{ fontSize: 12, fontWeight: "500", maxWidth: 160, numberOfLines: 1 }}
                          >
                            {tab().title || tab().url || "Tab"}
                          </Text>
                        </Button>
                        <Button
                          onPress={() => void props.bridge.closeTab(prof().id, tab().id)}
                        >
                          <Text
                            class={
                              tab().active
                                ? "text-primary-foreground"
                                : "text-muted-foreground"
                            }
                            style={{ fontSize: 11, fontWeight: "700" }}
                          >
                            ✕
                          </Text>
                        </Button>
                      </View>
                    )}
                  </Each>
                  <ActionButton
                    label="+ Tab"
                    size="sm"
                    variant="ghost"
                    onPress={() => void navigateUrl(true)}
                  />
                </View>

                {/* URL Bar & Window Actions */}
                <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <View style={{ flex: 1, minWidth: 240 }}>
                    <TextInput
                      testID="browser-url-input"
                      value={urlDraft()}
                      onChange={(v) => urlDraft.set(v)}
                      onSubmit={() => void navigateUrl(false)}
                      placeholder="https://labs.google/fx/tools/flow"
                    />
                  </View>
                  <ActionButton
                    label="Go"
                    size="sm"
                    variant="primary"
                    onPress={() => void navigateUrl(false)}
                  />
                  <ActionButton
                    label="Focus"
                    size="sm"
                    variant="secondary"
                    onPress={() => void props.bridge.focusChrome(prof().id)}
                  />
                  <ActionButton
                    label="Park"
                    size="sm"
                    variant="secondary"
                    onPress={() => void props.bridge.parkChrome(prof().id)}
                  />
                  <ActionButton
                    label="Refresh Frame"
                    size="sm"
                    variant="ghost"
                    onPress={() =>
                      void props.bridge.captureFrame(prof().id).then((snap) => {
                        if (snap) frames.update((prev) => ({ ...prev, [prof().id]: snap }));
                      })
                    }
                  />
                </View>

                {/* Interactive Live Viewport */}
                <View
                  testID="browser-viewport"
                  class="bg-muted border border-border rounded-xl overflow-hidden"
                  style={{
                    width: "100%",
                    height: 460,
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                  onLayout={(e) => {
                    viewportBox.set({
                      width: e.bounds.size.width,
                      height: e.bounds.size.height,
                    });
                  }}
                  onPress={(e) => void forwardClick(e.position.x, e.position.y)}
                  onWheel={(e) =>
                    void forwardWheel(e.position.x, e.position.y, e.delta.x, e.delta.y)
                  }
                >
                  <If
                    when={frame()?.src}
                    else={
                      <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                        Waiting for live frame from {prof().name}…
                      </Text>
                    }
                  >
                    {(src) => (
                      <Image src={src()} style={{ width: "100%", height: "100%" }} />
                    )}
                  </If>
                </View>

                {/* Keyboard / Text Forwarding Bar */}
                <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <View style={{ flex: 1, minWidth: 220 }}>
                    <TextInput
                      testID="browser-send-text-input"
                      value={textDraft()}
                      onChange={(v) => textDraft.set(v)}
                      onSubmit={() => void sendTypedText()}
                      placeholder="Type text to send to the focused browser input..."
                    />
                  </View>
                  <ActionButton
                    label="Send Text"
                    size="sm"
                    variant="primary"
                    onPress={() => void sendTypedText()}
                  />
                  <ActionButton
                    label="Enter"
                    size="sm"
                    variant="secondary"
                    onPress={() => void sendKey("Enter")}
                  />
                  <ActionButton
                    label="Backspace"
                    size="sm"
                    variant="secondary"
                    onPress={() => void sendKey("Backspace")}
                  />
                  <ActionButton
                    label="Tab"
                    size="sm"
                    variant="secondary"
                    onPress={() => void sendKey("Tab")}
                  />
                  <ActionButton
                    label="Esc"
                    size="sm"
                    variant="secondary"
                    onPress={() => void sendKey("Escape")}
                  />
                </View>
              </Card>
            );
          }}
        </If>
      </Scroll>
    </View>
  );
}
