import { computed, Text, View } from "nsh";
import { Command, Dialog, type CommandItem } from "nsh/base";
import type { FlowDockBridge, Profile } from "../bridge";
import { Icon, type IconName } from "./icons";
import type { ScreenId } from "./primitives";
import { STUDIO, TABULAR_NUMS } from "./theme";

const ITEM_ICONS: Record<string, IconName> = {
  "nav:studio": "studio",
  "nav:queue": "queue",
  "nav:library": "library",
  "nav:profiles": "profiles",
  "nav:browsers": "browsers",
  "nav:characters": "characters",
  "nav:settings": "settings",
  "action:refresh": "refresh",
  "action:toggle-queue": "pause",
  "action:open-library": "folder",
};

export function CommandPalette(props: {
  open: () => boolean;
  onClose: () => void;
  bridge: FlowDockBridge;
  onNavigate: (s: ScreenId) => void;
  onOpenBrowser: (p: Profile) => void;
}) {
  const items = computed<CommandItem[]>(() => {
    const snap = props.bridge.snapshot();
    const list: CommandItem[] = [
      { id: "nav:studio", label: "Go to Studio", group: "Navigation", shortcut: "mod+1", keywords: ["compose", "prompt", "generate", "image", "video"] },
      { id: "nav:queue", label: "Go to Queue", group: "Navigation", shortcut: "mod+2", keywords: ["jobs", "running", "tasks"] },
      { id: "nav:library", label: "Go to Library", group: "Navigation", shortcut: "mod+3", keywords: ["outputs", "gallery", "media", "videos", "images"] },
      { id: "nav:profiles", label: "Go to Profiles", group: "Navigation", shortcut: "mod+4", keywords: ["accounts", "workers", "proxy", "google"] },
      { id: "nav:browsers", label: "Go to Browsers", group: "Navigation", shortcut: "mod+5", keywords: ["live", "viewer", "cef", "chrome", "takeover"] },
      { id: "nav:characters", label: "Go to Characters", group: "Navigation", shortcut: "mod+6", keywords: ["cast", "voice", "portrait"] },
      { id: "nav:settings", label: "Go to Settings", group: "Navigation", shortcut: "mod+7", keywords: ["preferences", "api", "mcp", "tunnel"] },
      {
        id: "action:refresh",
        label: "Refresh Workspace Snapshot",
        group: "Actions",
        shortcut: "mod+r",
        keywords: ["sync", "reload"],
      },
      {
        id: "action:toggle-queue",
        label: snap.queue.paused ? "Resume Generation Queue" : "Pause Generation Queue",
        group: "Actions",
        keywords: ["pause", "resume", "queue", "stop"],
      },
      {
        id: "action:open-library",
        label: "Open Library Folder in Finder",
        group: "Actions",
        keywords: ["finder", "files", "movies", "exports"],
      },
    ];

    for (const p of snap.profiles) {
      if (p.chrome.state === "running") {
        list.push({
          id: `browser:${p.id}`,
          label: `Open Live Viewer — ${p.name}`,
          group: "Running Profiles",
          keywords: ["browser", "live", p.name],
        });
      }
    }
    return list;
  });

  const handleSelect = (id: string) => {
    props.onClose();
    if (id.startsWith("nav:")) {
      props.onNavigate(id.slice(4) as ScreenId);
      return;
    }
    if (id === "action:refresh") {
      void props.bridge.refresh();
      return;
    }
    if (id === "action:toggle-queue") {
      const next = !props.bridge.snapshot().queue.paused;
      void props.bridge.setQueuePaused(next);
      return;
    }
    if (id === "action:open-library") {
      void props.bridge.openInFinder(props.bridge.snapshot().env.libraryDir);
      return;
    }
    if (id.startsWith("browser:")) {
      const pid = id.slice(8);
      const prof = props.bridge.snapshot().profiles.find((p) => p.id === pid);
      if (prof) props.onOpenBrowser(prof);
    }
  };

  return (
    <Dialog
      testID="command-palette-dialog"
      open={props.open()}
      animation="fade"
      accessibilityLabel="Command Palette"
      onOpenChange={(e) => {
        if (!e.open) props.onClose();
      }}
      backdropStyle={{
        backgroundColor: STUDIO.modalBackdrop,
        backdropFilter: "blur(14px)",
      }}
      style={{
        flex: 1,
        alignItems: "center",
        justifyContent: "flex-start",
        paddingTop: 88,
        paddingHorizontal: 24,
      }}
    >
      <View
        style={{
          width: 560,
          maxWidth: "100%",
          backgroundColor: STUDIO.surface,
          backgroundImage: STUDIO.cardGradient,
          borderWidth: 1,
          borderColor: STUDIO.borderStrong,
          borderRadius: 16,
          borderCurve: "continuous",
          overflow: "hidden",
          boxShadow: STUDIO.modalShadow,
        }}
      >
        <Command
          testID="command-palette"
          items={items()}
          autoFocus
          placeholder="Jump to screen, open live viewer, or run an action…"
          onSelect={(e) => handleSelect(e.id)}
          searchBarStyle={{
            flexDirection: "row",
            alignItems: "center",
            gap: 10,
            paddingHorizontal: 14,
            paddingVertical: 12,
            borderBottomWidth: 1,
            borderBottomColor: STUDIO.border,
          }}
          searchPrefix={<Icon name="search" size={15} color={STUDIO.textSecondary} />}
          searchStyle={{
            flex: 1,
            fontSize: 14,
            color: STUDIO.textPrimary,
            placeholderColor: STUDIO.textTertiary,
            caretColor: STUDIO.accentBright,
            backgroundColor: "transparent",
          }}
          listStyle={{
            maxHeight: 430,
            padding: 6,
          }}
          groupStyle={{
            paddingHorizontal: 10,
            paddingTop: 8,
            paddingBottom: 4,
          }}
          itemClass="w-full focus:bg-white/10 hover:bg-white/5"
          itemStyle={{
            width: "100%",
            alignSelf: "stretch",
            flexDirection: "row",
            alignItems: "center",
            paddingHorizontal: 10,
            paddingVertical: 8,
            borderRadius: 8,
            borderCurve: "continuous",
          }}
          renderGroup={(g) => (
            <Text
              style={{
                fontSize: 10,
                fontWeight: "600",
                letterSpacing: 0.75,
                textTransform: "uppercase",
                color: STUDIO.textTertiary,
              }}
            >
              {g.heading}
            </Text>
          )}
          renderItem={(entry) => {
            const iconName: IconName = entry.id.startsWith("browser:")
              ? "browsers"
              : (ITEM_ICONS[entry.id] ?? "command");
            return (
              <View
                style={{
                  width: 524,
                  maxWidth: "100%",
                  flex: 1,
                  flexDirection: "row",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 12,
                }}
              >
                <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1, minWidth: 0 }}>
                  <Icon name={iconName} size={14} color={STUDIO.textSecondary} />
                  <Text
                    style={{
                      flex: 1,
                      fontSize: 13,
                      fontWeight: "500",
                      color: STUDIO.textPrimary,
                      numberOfLines: 1,
                    }}
                  >
                    {entry.label}
                  </Text>
                </View>
                <If when={entry.shortcutLabel}>
                  {(sc) => (
                    <View
                      style={{
                        marginLeft: "auto",
                        paddingHorizontal: 6,
                        paddingVertical: 2,
                        borderRadius: 5,
                        backgroundColor: "rgba(255, 255, 255, 0.055)",
                        borderWidth: 1,
                        borderColor: STUDIO.borderSubtle,
                      }}
                    >
                      <Text
                        style={{
                          fontSize: 11,
                          fontWeight: "600",
                          color: STUDIO.textSecondary,
                          ...TABULAR_NUMS,
                        }}
                      >
                        {sc()}
                      </Text>
                    </View>
                  )}
                </If>
              </View>
            );
          }}
          empty={
            <View style={{ paddingVertical: 28, alignItems: "center" }}>
              <Text style={{ fontSize: 13, color: STUDIO.textTertiary }}>
                No matching commands
              </Text>
            </View>
          }
        />
      </View>
    </Dialog>
  );
}
