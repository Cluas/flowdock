import { cleanup, effect, ErrorBoundary, keymap, mount, signal, Text, View } from "nsh";
import {
  currentWindow,
  isAvailable as desktopAvailable,
  Menu,
  type WindowRef,
} from "nsh/desktop";
import { FlowDockBridge, type Profile } from "./src/bridge";
import { localeSignal, normalizeLocale, t } from "./src/i18n";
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

  // Keep reactive i18n locale synced with persisted settings
  localeSignal.set(normalizeLocale(bridge.snapshot().settings.language));
  effect(() => {
    const lang = normalizeLocale(bridge.snapshot().settings.language);
    if (localeSignal() !== lang) {
      localeSignal.set(lang);
    }
  });

  let win: WindowRef | null = null;
  if (desktopAvailable) {
    try {
      win = currentWindow();
      win.set({
        title: "FlowDock — AI Visual Studio",
        minSize: { width: 1020, height: 660 },
        titleBar: { style: "hidden", height: 46 },
      });
    } catch {
      win = null;
    }
  }

  const screen = signal<ScreenId>("studio");
  const inspectedProfileId = signal<string | null>(null);
  const inspectedOutputId = signal<string | null>(null);
  const openEditOnInspect = signal<boolean>(false);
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

  const openOutputInspector = (outputId: string, startEdit = false) => {
    inspectedOutputId.set(outputId);
    openEditOnInspect.set(startEdit);
    screen.set("library");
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
      "mod+5": () => navigate("characters"),
      "mod+6": () => navigate("settings"),
      "mod+7": () => navigate("browsers"),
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
      const _loc = localeSignal();
      void _loc;
      try {
        Menu.setApplicationMenu([
          {
            label: "FlowDock",
            submenu: [
              { role: "about" },
              { type: "separator" },
              {
                label: t("menu.settingsEllipsis"),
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
            label: t("menu.edit"),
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
            label: t("menu.navigate"),
            submenu: [
              {
                label: t("menu.commandPaletteEllipsis"),
                shortcut: "mod+k",
                onSelect: () => paletteOpen.update((v) => !v),
              },
              { type: "separator" },
              {
                label: t("nav.studio"),
                shortcut: "mod+1",
                checked: current === "studio",
                onSelect: () => navigate("studio"),
              },
              {
                label: t("nav.queue"),
                shortcut: "mod+2",
                checked: current === "queue",
                onSelect: () => navigate("queue"),
              },
              {
                label: t("nav.library"),
                shortcut: "mod+3",
                checked: current === "library",
                onSelect: () => navigate("library"),
              },
              {
                label: t("nav.profilesFull"),
                shortcut: "mod+4",
                checked: current === "profiles",
                onSelect: () => navigate("profiles"),
              },
              {
                label: t("nav.characters"),
                shortcut: "mod+5",
                checked: current === "characters",
                onSelect: () => navigate("characters"),
              },
              {
                label: t("nav.settings"),
                shortcut: "mod+6",
                checked: current === "settings",
                onSelect: () => navigate("settings"),
              },
              { type: "separator" },
              {
                label: t("nav.browsers"),
                shortcut: "mod+7",
                checked: current === "browsers",
                onSelect: () => navigate("browsers"),
              },
            ],
          },
          {
            label: t("menu.workspace"),
            submenu: [
              {
                label: t("menu.refreshSnapshot"),
                shortcut: "mod+r",
                onSelect: () => {
                  void bridge.refresh();
                },
              },
              {
                label: paused ? t("menu.resumeQueue") : t("menu.pauseQueue"),
                onSelect: () => {
                  void bridge.setQueuePaused(!paused);
                },
              },
              { type: "separator" },
              {
                label: t("menu.openLibraryFinder"),
                onSelect: () => {
                  void bridge.openInFinder(bridge.snapshot().env.libraryDir);
                },
              },
            ],
          },
          {
            label: t("menu.window"),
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
            {t("app.uiError")}
          </Text>
          <Text style={{ fontSize: 13, color: STUDIO.textSecondary }}>
            {err instanceof Error ? err.message : String(err)}
          </Text>
          <ActionButton label={t("app.reloadView")} variant="primary" onPress={reset} />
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
              <StudioScreen
                bridge={bridge}
                onNavigate={navigate}
                draft={studioDraft}
                onInspectOutput={openOutputInspector}
              />
            </If>
            <If when={screen() === "queue"}>
              <QueueScreen
                bridge={bridge}
                onNavigate={navigate}
                onInspectProfile={openBrowserById}
              />
            </If>
            <If when={screen() === "library"}>
              <LibraryScreen
                bridge={bridge}
                onReuseInStudio={reuseInStudio}
                initialOutputId={inspectedOutputId}
                initialEditOpen={openEditOnInspect}
                onConsumeInitialInspect={() => {
                  inspectedOutputId.set(null);
                  openEditOnInspect.set(false);
                }}
              />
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
