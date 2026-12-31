import { computed, Text, View } from "nsh";
import { Command, Dialog, type CommandItem } from "nsh/base";
import type { FlowDockBridge, Locale, Profile } from "../bridge";
import { LOCALE_OPTIONS, localeSignal, t } from "../i18n";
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
      { id: "nav:studio", label: t("cmd.goStudio"), group: t("cmd.groupNav"), shortcut: "mod+1", keywords: ["compose", "prompt", "generate", "image", "video", "studio", "创作台", "スタジオ"] },
      { id: "nav:queue", label: t("cmd.goQueue"), group: t("cmd.groupNav"), shortcut: "mod+2", keywords: ["jobs", "running", "tasks", "queue", "队列", "佇列", "キュー"] },
      { id: "nav:library", label: t("cmd.goLibrary"), group: t("cmd.groupNav"), shortcut: "mod+3", keywords: ["outputs", "gallery", "media", "library", "作品库", "作品庫", "ライブラリ"] },
      { id: "nav:profiles", label: t("cmd.goProfiles"), group: t("cmd.groupNav"), shortcut: "mod+4", keywords: ["accounts", "quota", "credits", "proxy", "账号", "帳號", "アカウント"] },
      { id: "nav:characters", label: t("cmd.goCharacters"), group: t("cmd.groupNav"), shortcut: "mod+5", keywords: ["cast", "voice", "portrait", "角色", "キャラクター"] },
      { id: "nav:settings", label: t("cmd.goSettings"), group: t("cmd.groupNav"), shortcut: "mod+6", keywords: ["preferences", "api", "mcp", "tunnel", "设置", "設定"] },
      { id: "nav:browsers", label: t("cmd.openDiagnostics"), group: t("cmd.groupDiag"), shortcut: "mod+7", keywords: ["engine", "session", "rescue", "verify", "诊断", "診斷", "診断"] },
      {
        id: "action:refresh",
        label: t("cmd.refresh"),
        group: t("cmd.groupActions"),
        shortcut: "mod+r",
        keywords: ["sync", "reload", "refresh"],
      },
      {
        id: "action:toggle-queue",
        label: snap.queue.paused ? t("menu.resumeQueue") : t("menu.pauseQueue"),
        group: t("cmd.groupActions"),
        keywords: ["pause", "resume", "queue", "stop"],
      },
      {
        id: "action:open-library",
        label: t("cmd.openLibrary"),
        group: t("cmd.groupActions"),
        keywords: ["finder", "files", "movies", "exports"],
      },
    ];

    for (const opt of LOCALE_OPTIONS) {
      list.push({
        id: `lang:${opt.value}`,
        label: t("cmd.switchLang", { label: opt.label }),
        group: t("cmd.groupLang"),
        keywords: ["language", "i18n", "语言", "語言", "言語", opt.value, opt.label],
      });
    }

    for (const p of snap.profiles) {
      if (p.chrome.state === "running") {
        list.push({
          id: `browser:${p.id}`,
          label: t("cmd.inspectSession", { name: p.name }),
          group: t("cmd.groupSessions"),
          keywords: ["engine", "session", "live", p.name],
        });
      }
    }
    return list;
  });

  const handleSelect = (id: string) => {
    props.onClose();
    if (id.startsWith("lang:")) {
      const next = id.slice(5) as Locale;
      localeSignal.set(next);
      const cur = props.bridge.snapshot().settings;
      void props.bridge.updateSettings({ ...cur, language: next });
      return;
    }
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
          placeholder={t("cmd.placeholder")}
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
                {t("cmd.empty")}
              </Text>
            </View>
          }
        />
      </View>
    </Dialog>
  );
}
