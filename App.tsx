import { cleanup, ErrorBoundary, mount, signal, Text, View } from "nsh";
import { currentWindow, isAvailable as desktopAvailable } from "nsh/desktop";
import { FlowDockBridge, type Profile } from "./src/bridge";
import { BrowsersScreen } from "./src/ui/BrowsersScreen";
import { CharactersScreen } from "./src/ui/CharactersScreen";
import { LibraryScreen } from "./src/ui/LibraryScreen";
import { ActionButton, ToastBanner, type ScreenId } from "./src/ui/primitives";
import { ProfilesScreen } from "./src/ui/ProfilesScreen";
import { QueueScreen } from "./src/ui/QueueScreen";
import { SettingsScreen } from "./src/ui/SettingsScreen";
import { Sidebar } from "./src/ui/Sidebar";
import { StudioScreen } from "./src/ui/StudioScreen";
import { TopBar } from "./src/ui/TopBar";

function App() {
  const bridge = new FlowDockBridge();
  cleanup(() => bridge.dispose());

  if (desktopAvailable) {
    try {
      const win = currentWindow();
      win.set({
        title: "FlowDock — Google Flow Studio",
        minSize: { width: 960, height: 640 },
      });
    } catch {
      // Ignore in headless or non-window environments.
    }
  }

  const screen = signal<ScreenId>("studio");
  const inspectedProfileId = signal<string | null>(null);

  const navigate = (next: ScreenId) => {
    if (next !== "browsers") {
      inspectedProfileId.set(null);
    }
    screen.set(next);
  };

  const openBrowser = (profile: Profile) => {
    inspectedProfileId.set(profile.id);
    screen.set("browsers");
  };

  return (
    <ErrorBoundary
      fallback={(err, reset) => (
        <View
          class="bg-background"
          style={{ flex: 1, alignItems: "center", justifyContent: "center", padding: 32, gap: 12 }}
        >
          <Text class="text-foreground" style={{ fontSize: 18, fontWeight: "700" }}>
            FlowDock encountered a UI error
          </Text>
          <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
            {err instanceof Error ? err.message : String(err)}
          </Text>
          <ActionButton label="Reload View" variant="primary" onPress={reset} />
        </View>
      )}
    >
      <View
        testID="app-root"
        class="bg-background"
        style={{ flex: 1, flexDirection: "row", position: "relative" }}
      >
        <Sidebar
          bridge={bridge}
          screen={screen}
          onNavigate={navigate}
          onOpenBrowser={openBrowser}
        />

        <View style={{ flex: 1, minWidth: 0, flexDirection: "column" }}>
          <TopBar bridge={bridge} screen={screen} onNavigate={navigate} />

          <View style={{ flex: 1, minHeight: 0 }}>
            <If when={screen() === "studio"}>
              <StudioScreen bridge={bridge} onNavigate={navigate} />
            </If>
            <If when={screen() === "queue"}>
              <QueueScreen bridge={bridge} onNavigate={navigate} />
            </If>
            <If when={screen() === "library"}>
              <LibraryScreen bridge={bridge} />
            </If>
            <If when={screen() === "profiles"}>
              <ProfilesScreen bridge={bridge} onInspectBrowser={openBrowser} />
            </If>
            <If when={screen() === "browsers"}>
              <BrowsersScreen
                bridge={bridge}
                selectedProfileId={inspectedProfileId}
                onSelectProfile={(id) => inspectedProfileId.set(id)}
                onNavigate={navigate}
              />
            </If>
            <If when={screen() === "characters"}>
              <CharactersScreen bridge={bridge} />
            </If>
            <If when={screen() === "settings"}>
              <SettingsScreen bridge={bridge} />
            </If>
          </View>
        </View>

        <ToastBanner toast={bridge.toast()} onDismiss={() => bridge.clearToast()} />
      </View>
    </ErrorBoundary>
  );
}

mount(App);
