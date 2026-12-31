import { Clipboard, computed, effect, Image, keymap, Scroll, signal, Text, Video, View } from "nsh";
import { Button } from "nsh/base";
import { MODELS, type FlowDockBridge, type Job, type Output } from "../bridge";
import { Icon } from "./icons";
import {
  ActionButton,
  Card,
  ChipGroup,
  EmptyState,
  fileUrl,
  formatBytes,
  formatDuration,
  formatTimeAgo,
  ModalDialog,
  TextInput,
  type ChipOption,
  type StudioDraft,
} from "./primitives";
import { MICRO_LABEL, MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

type LibraryFilter = "all" | "favorites" | "image" | "video";

interface LibraryEntry {
  job: Job;
  output: Output;
}

const MODEL_LABELS = new Map<string, string>(MODELS.map((m) => [m.id, m.label]));

function modelLabel(id: string): string {
  return MODEL_LABELS.get(id) ?? id;
}

function studioModeFromJob(
  mode: Job["spec"]["mode"],
  outputKind: Output["kind"],
): NonNullable<StudioDraft["mode"]> {
  if (
    mode === "image" ||
    mode === "video_text" ||
    mode === "video_frames" ||
    mode === "video_ingredients"
  ) {
    return mode;
  }
  return outputKind === "image" ? "image" : "video_text";
}

function mediaBadgeText(output: Output): string {
  const size = formatBytes(output.bytes);
  if (output.kind === "video") {
    const dur = formatDuration(output.durationMs);
    return dur ? `VIDEO · ${dur} · ${size}` : `VIDEO · ${size}`;
  }
  return `IMAGE · ${size}`;
}

function formatLabel(output: Output): string {
  const match = /\.([a-z0-9]+)$/i.exec(output.name.trim());
  const ext = match ? match[1].toUpperCase() : null;
  const kind = output.kind === "video" ? "Video" : "Image";
  return ext ? `${kind} · ${ext}` : kind;
}

function dimensionsLabel(output: Output, fallbackAspect: string): string {
  if (output.width && output.height) {
    return `${output.width} × ${output.height}`;
  }
  return fallbackAspect || "—";
}

export function LibraryScreen(props: {
  bridge: FlowDockBridge;
  onReuseInStudio?: (draft: Omit<StudioDraft, "id">) => void;
}) {
  const filter = signal<LibraryFilter>("all");
  const query = signal<string>("");
  const inspectedId = signal<string | null>(null);

  const allEntries = computed<LibraryEntry[]>(() => {
    const list: LibraryEntry[] = [];
    for (const job of props.bridge.snapshot().jobs) {
      for (const output of job.outputs) {
        list.push({ job, output });
      }
    }
    return list;
  });

  const inspectedEntry = computed<LibraryEntry | null>(() => {
    const id = inspectedId();
    if (!id) return null;
    return allEntries().find((e) => e.output.id === id) ?? null;
  });

  const inspectorOpen = computed(() => inspectedEntry() !== null);

  const filterOptions = computed<ChipOption<LibraryFilter>[]>(() => {
    const all = allEntries();
    return [
      { value: "all", label: "All", badge: String(all.length) },
      {
        value: "favorites",
        label: "Favorites",
        icon: "star",
        badge: String(all.filter((e) => e.output.favorite).length),
      },
      {
        value: "image",
        label: "Images",
        icon: "image",
        badge: String(all.filter((e) => e.output.kind === "image").length),
      },
      {
        value: "video",
        label: "Videos",
        icon: "video",
        badge: String(all.filter((e) => e.output.kind === "video").length),
      },
    ];
  });

  const visibleEntries = computed(() => {
    const f = filter();
    const q = query().trim().toLowerCase();
    return allEntries().filter(({ job, output }) => {
      if (f === "favorites" && !output.favorite) return false;
      if (f === "image" && output.kind !== "image") return false;
      if (f === "video" && output.kind !== "video") return false;
      if (
        q &&
        !output.name.toLowerCase().includes(q) &&
        !job.spec.prompt.toLowerCase().includes(q) &&
        !job.spec.model.toLowerCase().includes(q) &&
        !modelLabel(job.spec.model).toLowerCase().includes(q)
      ) {
        return false;
      }
      return true;
    });
  });

  const inspectedIndex = computed(() => {
    const id = inspectedId();
    if (!id) return -1;
    return visibleEntries().findIndex((e) => e.output.id === id);
  });

  const stepInspected = (delta: -1 | 1) => {
    const list = visibleEntries();
    if (list.length <= 1) return;
    const idx = inspectedIndex();
    if (idx < 0) return;
    const next = (idx + delta + list.length) % list.length;
    inspectedId.set(list[next].output.id);
  };

  effect(() => {
    if (!inspectorOpen()) return;
    try {
      return keymap.bind({
        left: () => stepInspected(-1),
        right: () => stepInspected(1),
        f: () => {
          const current = inspectedEntry();
          if (current) {
            void props.bridge.setOutputFavorite(current.output.id, !current.output.favorite);
          }
        },
      });
    } catch {
      return;
    }
  });

  const copyPrompt = async (text: string) => {
    try {
      await Clipboard.writeText(text);
      props.bridge.notify("ok", "Prompt copied to clipboard");
    } catch {
      props.bridge.notify("error", "Could not copy prompt to clipboard");
    }
  };

  const reuseInStudio = (entry: LibraryEntry) => {
    inspectedId.set(null);
    if (props.onReuseInStudio) {
      props.onReuseInStudio({
        prompt: entry.job.spec.prompt,
        mode: studioModeFromJob(entry.job.spec.mode, entry.output.kind),
        model: entry.job.spec.model,
        aspect: entry.job.spec.aspect,
      });
    } else {
      void copyPrompt(entry.job.spec.prompt);
    }
  };

  const useLastFrameInStudio = async (entry: LibraryEntry) => {
    try {
      const asset = await props.bridge.extractLastFrame(entry.output.id);
      if (props.onReuseInStudio) {
        inspectedId.set(null);
        props.onReuseInStudio({
          prompt: entry.job.spec.prompt,
          mode: "video_frames",
          model: entry.job.spec.model,
          aspect: entry.job.spec.aspect,
          startAsset: asset,
        });
      } else {
        props.bridge.notify("ok", `Extracted last frame: ${asset.name} (${asset.token})`);
      }
    } catch {
      // handled by bridge
    }
  };

  const cleanLogo = async (output: Output) => {
    try {
      await props.bridge.cleanOutputLogo(output.id);
      props.bridge.notify("ok", `Logo cleanup finished for ${output.name}`);
    } catch {
      // handled by bridge
    }
  };

  return (
    <View testID="screen-library" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        {/* Filter, Search & Folder Toolbar */}
        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            flexWrap: "wrap",
            gap: 12,
          }}
        >
          <ChipGroup
            variant="segmented"
            options={filterOptions()}
            value={filter()}
            onChange={(v) => filter.set(v)}
          />
          <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
            <View style={{ width: 250, position: "relative", justifyContent: "center" }}>
              <View
                style={{
                  position: "absolute",
                  left: 11,
                  zIndex: 1,
                  pointerEvents: "none",
                }}
              >
                <Icon name="search" size={14} color={STUDIO.textTertiary} />
              </View>
              <TextInput
                testID="library-search-input"
                value={query()}
                onChange={(v) => query.set(v)}
                placeholder="Search prompts, models, files..."
                style={{ paddingLeft: 32, paddingRight: query().length > 0 ? 30 : 12 }}
              />
              <If when={query().length > 0}>
                <Button
                  onPress={() => query.set("")}
                  style={{
                    position: "absolute",
                    right: 7,
                    width: 22,
                    height: 22,
                    borderRadius: 11,
                    alignItems: "center",
                    justifyContent: "center",
                    cursor: "pointer",
                    ...SMOOTH_TRANSITION,
                  }}
                  hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.08)" }}
                >
                  <Icon name="close" size={12} color={STUDIO.textSecondary} />
                </Button>
              </If>
            </View>
            <ActionButton
              icon="folder"
              label="Open Folder"
              size="sm"
              variant="secondary"
              onPress={() => props.bridge.openInFinder(props.bridge.snapshot().env.libraryDir)}
            />
          </View>
        </View>

        {/* Gallery-First Minimal Media Grid */}
        <If
          when={visibleEntries().length > 0}
          else={
            <EmptyState
              icon="library"
              title={allEntries().length === 0 ? "No outputs yet" : "No matching outputs"}
              description={
                allEntries().length === 0
                  ? "Completed images and videos downloaded from Google Flow are collected here."
                  : "Try a different filter or clear your search query to browse all saved media."
              }
              action={
                allEntries().length > 0 ? (
                  <ActionButton
                    label="Clear Filters"
                    size="sm"
                    variant="secondary"
                    onPress={() => {
                      filter.set("all");
                      query.set("");
                    }}
                  />
                ) : undefined
              }
            />
          }
        >
          <View
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fill, minmax(310px, 1fr))",
              gap: 16,
            }}
          >
            <Each of={visibleEntries()} key={(e) => e.output.id}>
              {(entry) => {
                const out = () => entry().output;
                const job = () => entry().job;
                const metaLine = () => {
                  const dims =
                    out().width && out().height ? `${out().width}×${out().height} · ` : "";
                  return `${modelLabel(job().spec.model)} · ${dims}${formatTimeAgo(job().finishedAt ?? job().createdAt)}`;
                };

                return (
                  <Card
                    testID={`library-item-${out().id}`}
                    padding={0}
                    style={{ overflow: "hidden" }}
                  >
                    {/* Full-bleed 16:9 Media Stage */}
                    <View
                      style={{
                        width: "100%",
                        aspectRatio: "16 / 9",
                        backgroundColor: STUDIO.mediaMat,
                        position: "relative",
                        overflow: "hidden",
                        borderBottomWidth: 1,
                        borderBottomColor: STUDIO.borderSubtle,
                      }}
                    >
                      <Button
                        accessibilityLabel={
                          out().kind === "video" ? "Inspect video" : "Inspect image"
                        }
                        onPress={() => inspectedId.set(out().id)}
                        style={{
                          width: "100%",
                          height: "100%",
                          cursor: "pointer",
                          ...SMOOTH_TRANSITION,
                        }}
                        hoverStyle={{ opacity: 0.92 }}
                        activeStyle={{ opacity: 0.85 }}
                      >
                        <If
                          when={out().kind === "video"}
                          else={
                            <Image
                              src={fileUrl(out().url)}
                              style={{
                                width: "100%",
                                height: "100%",
                                objectFit: "cover",
                              }}
                            />
                          }
                        >
                          <Video
                            src={fileUrl(out().url)}
                            paused
                            style={{
                              width: "100%",
                              height: "100%",
                              objectFit: "cover",
                              backgroundColor: "#000000",
                              pointerEvents: "none",
                            }}
                          />
                        </If>
                      </Button>

                      {/* Floating Top-Left Dark-Glass Media Badge */}
                      <View
                        style={{
                          position: "absolute",
                          top: 10,
                          left: 10,
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 5,
                          backgroundColor: "rgba(9, 11, 16, 0.78)",
                          backdropFilter: "blur(8px)",
                          borderWidth: 1,
                          borderColor: "rgba(255, 255, 255, 0.12)",
                          borderRadius: 999,
                          paddingHorizontal: 8,
                          paddingVertical: 3,
                          pointerEvents: "none",
                        }}
                      >
                        <Icon
                          name={out().kind === "video" ? "video" : "image"}
                          size={11}
                          color={STUDIO.accentBright}
                        />
                        <Text
                          style={{
                            fontSize: 10.5,
                            fontWeight: "600",
                            letterSpacing: 0.25,
                            color: STUDIO.textPrimary,
                            ...TABULAR_NUMS,
                          }}
                        >
                          {mediaBadgeText(out())}
                        </Text>
                      </View>

                      {/* Subtle Dark-Glass Play Indicator on Video Cards */}
                      <If when={out().kind === "video"}>
                        <View
                          style={{
                            position: "absolute",
                            top: 0,
                            right: 0,
                            bottom: 0,
                            left: 0,
                            alignItems: "center",
                            justifyContent: "center",
                            pointerEvents: "none",
                          }}
                        >
                          <View
                            style={{
                              flexDirection: "row",
                              alignItems: "center",
                              gap: 5,
                              backgroundColor: "rgba(9, 11, 16, 0.68)",
                              backdropFilter: "blur(8px)",
                              borderWidth: 1,
                              borderColor: "rgba(255, 255, 255, 0.16)",
                              borderRadius: 999,
                              paddingHorizontal: 10,
                              paddingVertical: 5,
                            }}
                          >
                            <Icon name="play" size={11} color={STUDIO.textPrimary} />
                            <Text
                              style={{
                                fontSize: 10.5,
                                fontWeight: "600",
                                color: STUDIO.textPrimary,
                                ...TABULAR_NUMS,
                              }}
                            >
                              {formatDuration(out().durationMs) || "Video"}
                            </Text>
                          </View>
                        </View>
                      </If>

                      {/* Floating Top-Right Favorite Action */}
                      <View
                        style={{
                          position: "absolute",
                          top: 8,
                          right: 8,
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 6,
                        }}
                      >
                        <Button
                          accessibilityLabel={
                            out().favorite ? "Remove from favorites" : "Add to favorites"
                          }
                          onPress={() =>
                            void props.bridge.setOutputFavorite(out().id, !out().favorite)
                          }
                          style={{
                            width: 28,
                            height: 28,
                            borderRadius: 14,
                            backgroundColor: "rgba(9, 11, 16, 0.78)",
                            backdropFilter: "blur(8px)",
                            borderWidth: 1,
                            borderColor: out().favorite
                              ? "rgba(251, 191, 36, 0.45)"
                              : "rgba(255, 255, 255, 0.14)",
                            alignItems: "center",
                            justifyContent: "center",
                            cursor: "pointer",
                            ...SMOOTH_TRANSITION,
                          }}
                          hoverStyle={{
                            backgroundColor: "rgba(18, 22, 32, 0.92)",
                            borderColor: out().favorite
                              ? "rgba(251, 191, 36, 0.7)"
                              : "rgba(255, 255, 255, 0.28)",
                          }}
                          activeStyle={{ transform: "scale(0.94)" }}
                        >
                          <Icon
                            name={out().favorite ? "star-filled" : "star"}
                            size={14}
                            color={out().favorite ? "#FBBF24" : STUDIO.textSecondary}
                          />
                        </Button>
                      </View>
                    </View>

                    {/* Clean Quiet Card Body */}
                    <View style={{ padding: 13, gap: 6 }}>
                      <Button
                        onPress={() => inspectedId.set(out().id)}
                        style={{
                          alignItems: "flex-start",
                          gap: 4,
                          cursor: "pointer",
                          ...SMOOTH_TRANSITION,
                        }}
                        hoverStyle={{ opacity: 0.86 }}
                      >
                        <Text
                          style={{
                            fontSize: 13.5,
                            fontWeight: "600",
                            color: STUDIO.textPrimary,
                            numberOfLines: 2,
                            lineHeight: 19,
                          }}
                        >
                          {job().spec.prompt || out().name}
                        </Text>
                        <Text
                          style={{
                            fontSize: 11.5,
                            color: STUDIO.textTertiary,
                            numberOfLines: 1,
                            ...TABULAR_NUMS,
                          }}
                        >
                          {metaLine()}
                        </Text>
                      </Button>

                      {/* Minimal Single Footer Row (no border-top wall) */}
                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 4,
                          marginTop: 4,
                        }}
                      >
                        <ActionButton
                          icon="expand"
                          label="Inspect"
                          size="xs"
                          variant="subtle"
                          onPress={() => inspectedId.set(out().id)}
                        />
                        <ActionButton
                          icon="wand"
                          label="Reuse"
                          size="xs"
                          variant="ghost"
                          onPress={() => reuseInStudio(entry())}
                        />
                        <ActionButton
                          icon="folder"
                          label="Finder"
                          size="xs"
                          variant="ghost"
                          onPress={() => props.bridge.openInFinder(out().url)}
                        />
                      </View>
                    </View>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>
      </Scroll>

      {/* Borderless Cinema Lightbox / Inspector Modal */}
      <ModalDialog
        open={inspectorOpen()}
        width={1040}
        title={
          inspectedEntry()?.output.kind === "video" ? "Video Inspector" : "Image Inspector"
        }
        subtitle={
          inspectedEntry()
            ? `${modelLabel(inspectedEntry()!.job.spec.model)} · ${formatTimeAgo(inspectedEntry()!.job.finishedAt ?? inspectedEntry()!.job.createdAt)}`
            : undefined
        }
        onClose={() => inspectedId.set(null)}
      >
        <If when={inspectedEntry()}>
          {(entry) => {
            const out = () => entry().output;
            const job = () => entry().job;
            const totalVisible = () => visibleEntries().length;
            const currentPos = () => inspectedIndex() + 1;

            return (
              <View style={{ gap: 14 }}>
                {/* Prev / Next Navigation Header Bar */}
                <If when={totalVisible() > 1 && currentPos() > 0}>
                  <View
                    style={{
                      flexDirection: "row",
                      alignItems: "center",
                      justifyContent: "space-between",
                      marginTop: -6,
                    }}
                  >
                    <Text
                      style={{
                        fontSize: 11.5,
                        color: STUDIO.textTertiary,
                        ...TABULAR_NUMS,
                      }}
                    >
                      ← / → Navigate · F Favorite
                    </Text>
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                      <ActionButton
                        label="←"
                        size="xs"
                        variant="subtle"
                        onPress={() => stepInspected(-1)}
                      />
                      <Text
                        style={{
                          fontSize: 12,
                          fontWeight: "600",
                          color: STUDIO.textSecondary,
                          minWidth: 42,
                          textAlign: "center",
                          ...TABULAR_NUMS,
                        }}
                      >
                        {currentPos()} / {totalVisible()}
                      </Text>
                      <ActionButton
                        label="→"
                        size="xs"
                        variant="subtle"
                        onPress={() => stepInspected(1)}
                      />
                    </View>
                  </View>
                </If>

                <View style={{ flexDirection: "row", gap: 22, alignItems: "center" }}>
                  {/* Left: Borderless Cinema Media Viewport (aspect-fitted, zero letterbox void) */}
                  <View
                    style={{
                      flex: 1.55,
                      minWidth: 0,
                      height:
                        out().width && out().height && out().height! > out().width!
                          ? 460
                          : 356,
                      backgroundColor: STUDIO.mediaMat,
                      borderRadius: 12,
                      borderCurve: "continuous",
                      overflow: "hidden",
                      position: "relative",
                      alignItems: "center",
                      justifyContent: "center",
                    }}
                  >
                    <If
                      when={out().kind === "video"}
                      else={
                        <Image
                          src={fileUrl(out().url)}
                          style={{
                            width: "100%",
                            height: "100%",
                            objectFit: "contain",
                          }}
                        />
                      }
                    >
                      <Video
                        src={fileUrl(out().url)}
                        controls
                        style={{
                          width: "100%",
                          height: "100%",
                          objectFit: "contain",
                          backgroundColor: "#000000",
                        }}
                      />
                    </If>

                    <Button
                      accessibilityLabel={
                        out().favorite ? "Remove from favorites" : "Add to favorites"
                      }
                      onPress={() =>
                        void props.bridge.setOutputFavorite(out().id, !out().favorite)
                      }
                      style={{
                        position: "absolute",
                        top: 12,
                        right: 12,
                        width: 32,
                        height: 32,
                        borderRadius: 16,
                        backgroundColor: "rgba(9, 11, 16, 0.78)",
                        backdropFilter: "blur(8px)",
                        borderWidth: 1,
                        borderColor: out().favorite
                          ? "rgba(251, 191, 36, 0.45)"
                          : "rgba(255, 255, 255, 0.14)",
                        alignItems: "center",
                        justifyContent: "center",
                        cursor: "pointer",
                        ...SMOOTH_TRANSITION,
                      }}
                      hoverStyle={{ backgroundColor: "rgba(18, 22, 32, 0.92)" }}
                    >
                      <Icon
                        name={out().favorite ? "star-filled" : "star"}
                        size={15}
                        color={out().favorite ? "#FBBF24" : STUDIO.textSecondary}
                      />
                    </Button>
                  </View>

                  {/* Right Rail: Clean Surface Prompt, Borderless Metadata & Actions */}
                  <View
                    style={{
                      flex: 1,
                      minWidth: 290,
                      maxWidth: 360,
                      justifyContent: "space-between",
                      gap: 16,
                    }}
                  >
                    <View style={{ gap: 16 }}>
                      {/* Clean Prompt on Card Surface */}
                      <View style={{ gap: 8 }}>
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 8,
                          }}
                        >
                          <Text style={MICRO_LABEL}>PROMPT</Text>
                          <ActionButton
                            icon="copy"
                            label="Copy"
                            size="xs"
                            variant="ghost"
                            onPress={() => void copyPrompt(job().spec.prompt)}
                          />
                        </View>
                        <Scroll style={{ maxHeight: 140 }}>
                          <Text
                            style={{
                              fontSize: 13.5,
                              lineHeight: 21,
                              color: STUDIO.textPrimary,
                              userSelect: "text",
                            }}
                          >
                            {job().spec.prompt || "—"}
                          </Text>
                        </Scroll>
                      </View>

                      {/* Single Hairline Divider */}
                      <View style={{ height: 1, backgroundColor: STUDIO.borderSubtle }} />

                      {/* Borderless 2-Column Key-Value Metadata Grid */}
                      <View
                        style={{
                          display: "grid",
                          gridTemplateColumns: "1fr 1fr",
                          columnGap: 14,
                          rowGap: 12,
                        }}
                      >
                        <View style={{ gap: 3 }}>
                          <Text style={MICRO_LABEL}>MODEL</Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              fontWeight: "500",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                            }}
                          >
                            {modelLabel(job().spec.model)}
                          </Text>
                        </View>

                        <View style={{ gap: 3 }}>
                          <Text style={MICRO_LABEL}>RESOLUTION</Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              fontWeight: "500",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                              ...TABULAR_NUMS,
                            }}
                          >
                            {dimensionsLabel(out(), job().spec.aspect)}
                          </Text>
                        </View>

                        <View style={{ gap: 3 }}>
                          <Text style={MICRO_LABEL}>DURATION</Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              fontWeight: "500",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                              ...TABULAR_NUMS,
                            }}
                          >
                            {out().kind === "video"
                              ? formatDuration(out().durationMs) || "—"
                              : "Still"}
                          </Text>
                        </View>

                        <View style={{ gap: 3 }}>
                          <Text style={MICRO_LABEL}>SIZE</Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              fontWeight: "500",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                              ...TABULAR_NUMS,
                            }}
                          >
                            {formatBytes(out().bytes)}
                          </Text>
                        </View>

                        <View style={{ gap: 3 }}>
                          <Text style={MICRO_LABEL}>FORMAT</Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              fontWeight: "500",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                            }}
                          >
                            {formatLabel(out())}
                          </Text>
                        </View>

                        <View style={{ gap: 3 }}>
                          <Text style={MICRO_LABEL}>CREATED</Text>
                          <Text
                            style={{
                              fontSize: 12.5,
                              fontWeight: "500",
                              color: STUDIO.textPrimary,
                              numberOfLines: 1,
                              ...TABULAR_NUMS,
                            }}
                          >
                            {formatTimeAgo(job().finishedAt ?? job().createdAt)}
                          </Text>
                        </View>
                      </View>

                      {/* Clickable Monochrome Filename Row */}
                      <Button
                        onPress={() => props.bridge.openInFinder(out().url)}
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 7,
                          paddingVertical: 5,
                          paddingHorizontal: 6,
                          marginHorizontal: -6,
                          borderRadius: 7,
                          cursor: "pointer",
                          ...SMOOTH_TRANSITION,
                        }}
                        hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.05)" }}
                      >
                        <Icon name="folder" size={13} color={STUDIO.textTertiary} />
                        <Text
                          style={{
                            ...MONO_TEXT,
                            fontSize: 11.5,
                            color: STUDIO.textSecondary,
                            numberOfLines: 1,
                            flex: 1,
                          }}
                        >
                          {out().name}
                        </Text>
                      </Button>
                    </View>

                    {/* Action Bar */}
                    <View
                      style={{
                        borderTopWidth: 1,
                        borderTopColor: STUDIO.borderSubtle,
                        paddingTop: 14,
                        gap: 8,
                      }}
                    >
                      <ActionButton
                        icon="wand"
                        label="Reuse in Studio"
                        size="md"
                        variant="primary"
                        style={{ width: "100%" }}
                        onPress={() => reuseInStudio(entry())}
                      />

                      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                        <ActionButton
                          icon="folder"
                          label="Show in Finder"
                          size="sm"
                          variant="secondary"
                          onPress={() => props.bridge.openInFinder(out().url)}
                        />
                        <If when={out().kind === "video"}>
                          <ActionButton
                            icon="frames"
                            label="Use Last Frame"
                            size="sm"
                            variant="secondary"
                            loading={props.bridge.busy() === `frame:${out().id}`}
                            onPress={() => void useLastFrameInStudio(entry())}
                          />
                          <ActionButton
                            icon="sparkles"
                            label="Upscale 1080p"
                            size="sm"
                            variant="secondary"
                            onPress={() =>
                              void props.bridge.upscaleOutput(job().id, out().index)
                            }
                          />
                        </If>
                        <If when={props.bridge.snapshot().env.logoEngine}>
                          <ActionButton
                            icon="wand"
                            label="Clean Logo"
                            size="sm"
                            variant="ghost"
                            loading={props.bridge.busy() === `logo:${out().id}`}
                            onPress={() => void cleanLogo(out())}
                          />
                        </If>
                      </View>
                    </View>
                  </View>
                </View>
              </View>
            );
          }}
        </If>
      </ModalDialog>
    </View>
  );
}
