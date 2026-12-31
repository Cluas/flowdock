import { cleanup, effect, ErrorBoundary, keymap, mount, signal, Text, View } from "nsh";
import {
  currentWindow,
  isAvailable as desktopAvailable,
  Menu,
  type WindowRef,
} from "nsh/desktop";
import { FlowDockBridge, type Profile } from "./src/bridge";
import { BrowsersScreen } from "./src/ui/BrowsersScreen";
import { CharactersScreen } from "./src/ui/CharactersScreen";
import { CommandPalette } from "./src/ui/CommandPalette";
import { LibraryScreen } from "./src/ui/LibraryScreen";
import {
  ActionButton,
  ToastBanner,
  type ScreenId,
  type StudioDraft,
} from "./src/ui/primitives";
import { ProfilesScreen } from "./src/ui/ProfilesScreen";
import { QueueScreen } from "./src/ui/QueueScreen";
import { SettingsScreen } from "./src/ui/SettingsScreen";
import { Sidebar } from "./src/ui/Sidebar";
import { StudioScreen } from "./src/ui/StudioScreen";
import { STUDIO } from "./src/ui/theme";
import { TopBar } from "./src/ui/TopBar";

function App() {
  const bridge = new FlowDockBridge();
  cleanup(() => bridge.dispose());

  let win: WindowRef | null = null;
  if (desktopAvailable) {
    try {
      win = currentWindow();
      win.set({
        title: "FlowDock — Google Flow Studio",
        minSize: { width: 1020, height: 660 },
        titleBar: { style: "hidden", height: 46 },
      });
    } catch {
      win = null;
    }
  }

  const screen = signal<ScreenId>("studio");
  const inspectedProfileId = signal<string | null>(null);
  const paletteOpen = signal(false);
  const studioDraft = signal<StudioDraft | null>(null);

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

  const openBrowserById = (profileId: string) => {
    inspectedProfileId.set(profileId);
    screen.set("browsers");
  };

  const reuseInStudio = (draft: Omit<StudioDraft, "id">) => {
    studioDraft.set({ ...draft, id: Date.now() });
    screen.set("studio");
  };

  // Reactive Dock / taskbar progress indicator while jobs are running
  effect(() => {
    const running = bridge.snapshot().jobs.some((j) => j.status === "running");
    if (desktopAvailable && win) {
      try {
        win.set({ progress: running ? { state: "indeterminate" } : null });
      } catch {
        // Ignore in headless or non-window environments.
      }
    }
  });

  // Global keyboard shortcuts
  try {
    const unbindKeys = keymap.bind({
      "mod+k": () => paletteOpen.update((v) => !v),
      "mod+1": () => navigate("studio"),
      "mod+2": () => navigate("queue"),
      "mod+3": () => navigate("library"),
      "mod+4": () => navigate("profiles"),
      "mod+5": () => navigate("browsers"),
      "mod+6": () => navigate("characters"),
      "mod+7": () => navigate("settings"),
      "mod+r": () => {
        void bridge.refresh();
      },
      "mod+,": () => navigate("settings"),
    });
    cleanup(unbindKeys);
  } catch {
    // Ignore in environments without keymap support.
  }

  // Native macOS application menu (kept in sync with active screen & queue state)
  if (desktopAvailable) {
    effect(() => {
      const current = screen();
      const paused = bridge.snapshot().queue.paused;
      try {
        Menu.setApplicationMenu([
          {
            label: "FlowDock",
            submenu: [
              { role: "about" },
              { type: "separator" },
              {
                label: "Settings…",
                shortcut: "mod+,",
                onSelect: () => navigate("settings"),
              },
              { type: "separator" },
              { role: "hide" },
              { role: "hideOthers" },
              { role: "showAll" },
              { type: "separator" },
              { role: "quit" },
            ],
          },
          {
            label: "Edit",
            submenu: [
              { role: "undo" },
              { role: "redo" },
              { type: "separator" },
              { role: "cut" },
              { role: "copy" },
              { role: "paste" },
              { role: "selectAll" },
            ],
          },
          {
            label: "Navigate",
            submenu: [
              {
                label: "Command Palette…",
                shortcut: "mod+k",
                onSelect: () => paletteOpen.update((v) => !v),
              },
              { type: "separator" },
              {
                label: "Studio",
                shortcut: "mod+1",
                checked: current === "studio",
                onSelect: () => navigate("studio"),
              },
              {
                label: "Queue",
                shortcut: "mod+2",
                checked: current === "queue",
                onSelect: () => navigate("queue"),
              },
              {
                label: "Library",
                shortcut: "mod+3",
                checked: current === "library",
                onSelect: () => navigate("library"),
              },
              {
                label: "Profiles",
                shortcut: "mod+4",
                checked: current === "profiles",
                onSelect: () => navigate("profiles"),
              },
              {
                label: "Browsers",
                shortcut: "mod+5",
                checked: current === "browsers",
                onSelect: () => navigate("browsers"),
              },
              {
                label: "Characters",
                shortcut: "mod+6",
                checked: current === "characters",
                onSelect: () => navigate("characters"),
              },
              {
                label: "Settings",
                shortcut: "mod+7",
                checked: current === "settings",
                onSelect: () => navigate("settings"),
              },
            ],
          },
          {
            label: "Workspace",
            submenu: [
              {
                label: "Refresh Snapshot",
                shortcut: "mod+r",
                onSelect: () => {
                  void bridge.refresh();
                },
              },
              {
                label: paused ? "Resume Generation Queue" : "Pause Generation Queue",
                onSelect: () => {
                  void bridge.setQueuePaused(!paused);
                },
              },
              { type: "separator" },
              {
                label: "Open Library in Finder",
                onSelect: () => {
                  void bridge.openInFinder(bridge.snapshot().env.libraryDir);
                },
              },
            ],
          },
          {
            label: "Window",
            submenu: [
              { role: "minimize" },
              { role: "zoom" },
              { role: "toggleFullScreen" },
              { type: "separator" },
              { role: "close" },
            ],
          },
        ]);
      } catch {
        // Ignore in headless or non-window environments.
      }
    });
  }

  return (
    <ErrorBoundary
      fallback={(err, reset) => (
        <View
          style={{
            flex: 1,
            backgroundColor: STUDIO.bg,
            alignItems: "center",
            justifyContent: "center",
            padding: 32,
            gap: 12,
          }}
        >
          <Text style={{ fontSize: 18, fontWeight: "700", color: STUDIO.textPrimary }}>
            FlowDock encountered a UI error
          </Text>
          <Text style={{ fontSize: 13, color: STUDIO.textSecondary }}>
            {err instanceof Error ? err.message : String(err)}
          </Text>
          <ActionButton label="Reload View" variant="primary" onPress={reset} />
        </View>
      )}
    >
      <View
        testID="app-root"
        style={{
          flex: 1,
          flexDirection: "row",
          position: "relative",
          backgroundColor: STUDIO.bg,
        }}
      >
        <Sidebar
          bridge={bridge}
          screen={screen}
          onNavigate={navigate}
          onOpenBrowser={openBrowser}
        />

        <View
          style={{
            flex: 1,
            minWidth: 0,
            flexDirection: "column",
            backgroundColor: STUDIO.bg,
          }}
        >
          <TopBar
            bridge={bridge}
            screen={screen}
            onNavigate={navigate}
            onOpenPalette={() => paletteOpen.set(true)}
          />

          <View style={{ flex: 1, minHeight: 0, backgroundColor: STUDIO.bg }}>
            <If when={screen() === "studio"}>
              <StudioScreen bridge={bridge} onNavigate={navigate} draft={studioDraft} />
            </If>
            <If when={screen() === "queue"}>
              <QueueScreen
                bridge={bridge}
                onNavigate={navigate}
                onInspectProfile={openBrowserById}
              />
            </If>
            <If when={screen() === "library"}>
              <LibraryScreen bridge={bridge} onReuseInStudio={reuseInStudio} />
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

        <CommandPalette
          open={paletteOpen}
          onClose={() => paletteOpen.set(false)}
          bridge={bridge}
          onNavigate={navigate}
          onOpenBrowser={openBrowser}
        />

        <ToastBanner toast={bridge.toast()} onDismiss={() => bridge.clearToast()} />
      </View>
    </ErrorBoundary>
  );
}

mount(App);
