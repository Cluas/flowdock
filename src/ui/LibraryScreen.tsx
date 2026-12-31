import { Clipboard, computed, effect, Image, keymap, Scroll, signal, Text, Video, View } from "nsh";
import { Button } from "nsh/base";
import {
  estimateJobCredits,
  IMAGE_ASPECTS,
  IMAGE_ASPECTS_EXTRA,
  MODELS,
  THINKING_LEVELS,
  type FlowDockBridge,
  type ImageSegmentBox,
  type ImageUpscaleTarget,
  type Job,
  type Output,
  type SegmentAction,
  type ThinkingLevel,
} from "../bridge";
import { t, type I18nKey } from "../i18n";
import { Icon } from "./icons";
import {
  ActionButton,
  Card,
  ChipGroup,
  EmptyState,
  Field,
  fileUrl,
  formatBytes,
  formatDuration,
  formatTimeAgo,
  ModalDialog,
  Pill,
  stageLabel,
  TextInput,
  type ChipOption,
  type StudioDraft,
} from "./primitives";
import { MICRO_LABEL, MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

type LibraryFilter = "all" | "favorites" | "image" | "video";
type CompareMode = "current" | "before" | "split";
type InspectorTab = "edit" | "layers" | "details";
type VideoWorkbenchMode = "edit" | "extend";

const RECOLOR_SWATCHES: readonly { label: string; hex: string }[] = [
  { label: "Emerald", hex: "#10B981" },
  { label: "Cobalt", hex: "#3B82F6" },
  { label: "Crimson", hex: "#EF4444" },
  { label: "Amber", hex: "#F59E0B" },
  { label: "Violet", hex: "#8B5CF6" },
  { label: "Pearl", hex: "#F8FAFC" },
  { label: "Obsidian", hex: "#18181B" },
];

function segmentActionOptions(): ChipOption<SegmentAction>[] {
  return [
    { value: "edit", label: t("library.segEdit"), testID: "seg-act-edit" },
    { value: "remove_background", label: t("library.segRemoveBg"), testID: "seg-act-remove-bg" },
    { value: "extract_layer", label: t("library.segExtract"), testID: "seg-act-extract" },
    { value: "recolor", label: t("library.segRecolor"), testID: "seg-act-recolor" },
    { value: "remove_object", label: t("library.segRemove"), testID: "seg-act-remove" },
    { value: "transform", label: t("library.segSpatial"), testID: "seg-act-transform" },
  ];
}

const CHECKER_CELLS = Array.from({ length: 12 * 8 }, (_, idx) => {
  const row = Math.floor(idx / 12);
  const col = idx % 12;
  return (row + col) % 2 === 0;
});

function AlphaCheckerBackdrop() {
  return (
    <View
      testID="alpha-checker-backdrop"
      style={{
        position: "absolute",
        top: 0,
        right: 0,
        bottom: 0,
        left: 0,
        display: "grid",
        gridTemplateColumns: "repeat(12, 1fr)",
        gridTemplateRows: "repeat(8, 1fr)",
        pointerEvents: "none",
      }}
    >
      {CHECKER_CELLS.map((dark) => (
        <View
          style={{
            backgroundColor: dark ? "#141720" : "#212636",
          }}
        />
      ))}
    </View>
  );
}

function isAlphaOutput(output: Output): boolean {
  return (
    Boolean(output.hasAlpha) ||
    output.variant === "transparent" ||
    output.variant === "layer"
  );
}

interface LibraryEntry {
  job: Job;
  output: Output;
}

interface VersionNode {
  entry: LibraryEntry;
  version: number;
  label: string;
}

const MODEL_LABELS = new Map<string, string>(MODELS.map((m) => [m.id, m.label]));
const IMAGE_MODELS = MODELS.filter((m) => m.kind === "image");
const EXTEND_DURATIONS = [4, 6, 8, 10] as const;

const IMAGE_EDIT_PRESETS: readonly { label: string; prompt: string }[] = [
  { label: "Golden hour", prompt: "Bathe the scene in warm golden hour sunlight with long soft shadows" },
  { label: "Night glow", prompt: "Shift the lighting to atmospheric blue-hour twilight with warm interior glow" },
  { label: "Soft snow", prompt: "Add gentle falling snow and crisp winter atmosphere across the scene" },
  { label: "Film grain", prompt: "Enhance with rich 35mm cinema color grading and natural film contrast" },
];

const VIDEO_EDIT_PRESETS: readonly { label: string; prompt: string }[] = [
  { label: "Winter snow", prompt: "Transform the scene into a snowy winter morning with gentle falling snow" },
  { label: "Golden dusk", prompt: "Shift the lighting to dramatic golden sunset with glowing mist" },
  { label: "Rainy mood", prompt: "Add atmospheric rainfall with wet reflective surfaces and soft overcast light" },
];

function modelLabel(id: string): string {
  return MODEL_LABELS.get(id) ?? id;
}

function variantBadgeLabel(variant: Output["variant"]): string | null {
  switch (variant) {
    case "edited":
      return t("variant.edited");
    case "extended":
      return t("variant.extended");
    case "1080p":
      return "1080p";
    case "720p":
      return "720p";
    case "2k":
      return "2K";
    case "4k":
      return "4K";
    case "8k":
      return "8K";
    case "transparent":
      return t("variant.transparent");
    case "layer":
      return t("variant.layer");
    case "removed":
      return t("variant.removed");
    case "recolored":
      return t("variant.recolored");
    case "transformed":
      return t("variant.transformed");
    default:
      return null;
  }
}

function studioModeFromJob(
  mode: Job["spec"]["mode"],
  outputKind: Output["kind"],
): NonNullable<StudioDraft["mode"]> {
  if (
    mode === "image" ||
    mode === "image_edit" ||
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
  initialOutputId?: () => string | null;
  initialEditOpen?: () => boolean;
  onConsumeInitialInspect?: () => void;
}) {
  const filter = signal<LibraryFilter>("all");
  const query = signal<string>("");
  const inspectedId = signal<string | null>(null);
  const inspectorTab = signal<InspectorTab>("edit");
  const compareMode = signal<CompareMode>("current");

  // Native Edit Workbench state
  const editPrompt = signal<string>("");
  const editImageModel = signal<string>("nano-banana-3");
  const editImageAspect = signal<string>("original");
  const showAllEditAspects = signal<boolean>(false);
  const editImageRes = signal<string>("1k");
  const editThinking = signal<ThinkingLevel>("medium");
  const editTransparentBg = signal<boolean>(false);
  const videoEditMode = signal<VideoWorkbenchMode>("edit");
  const extendDuration = signal<number>(4);

  // NB3 Layers & Spatial Control state
  const selectedSegId = signal<string | null>(null);
  const manualSegLabel = signal<string>("");
  const segAction = signal<SegmentAction>("remove_background");
  const segEditPrompt = signal<string>("");
  const segColorHex = signal<string>("#10B981");
  const tfDxPct = signal<number>(0);
  const tfDyPct = signal<number>(0);
  const tfScalePct = signal<number>(100);
  const tfRotateDeg = signal<number>(0);

  // Handle cross-screen "Edit in Inspector" handoffs (e.g. from Studio turn cards)
  effect(() => {
    const targetId = props.initialOutputId?.();
    if (!targetId) return;
    inspectedId.set(targetId);
    inspectorTab.set(props.initialEditOpen?.() ? "edit" : "details");
    compareMode.set("current");
    editPrompt.set("");
    props.onConsumeInitialInspect?.();
  });

  const allEntries = computed<LibraryEntry[]>(() => {
    const list: LibraryEntry[] = [];
    for (const job of props.bridge.snapshot().jobs) {
      for (const output of job.outputs) {
        list.push({ job, output });
      }
    }
    return list;
  });

  const entryById = computed(() => {
    const map = new Map<string, LibraryEntry>();
    for (const e of allEntries()) {
      map.set(e.output.id, e);
    }
    return map;
  });

  const inspectedEntry = computed<LibraryEntry | null>(() => {
    const id = inspectedId();
    if (!id) return null;
    return entryById().get(id) ?? null;
  });

  // Compute full version lineage (v1 -> v2 -> v3...) linked via job.parentOutputId
  const versionChain = computed<VersionNode[]>(() => {
    const cur = inspectedEntry();
    if (!cur) return [];
    const byId = entryById();

    // Walk up to root v1 (with cycle guard)
    let root = cur;
    const seenUp = new Set<string>([root.output.id]);
    while (root.job.parentOutputId) {
      const parent = byId.get(root.job.parentOutputId);
      if (!parent || seenUp.has(parent.output.id)) break;
      seenUp.add(parent.output.id);
      root = parent;
    }

    // BFS down from root sorted chronologically to build clean v1..vN chain
    const childrenMap = new Map<string, LibraryEntry[]>();
    for (const e of allEntries()) {
      const pid = e.job.parentOutputId;
      if (!pid) continue;
      const arr = childrenMap.get(pid) ?? [];
      arr.push(e);
      childrenMap.set(pid, arr);
    }

    const ordered: LibraryEntry[] = [];
    const queue: LibraryEntry[] = [root];
    const visited = new Set<string>([root.output.id]);
    while (queue.length > 0) {
      const node = queue.shift()!;
      ordered.push(node);
      const kids = (childrenMap.get(node.output.id) ?? []).sort(
        (a, b) => a.job.createdAt - b.job.createdAt,
      );
      for (const kid of kids) {
        if (!visited.has(kid.output.id)) {
          visited.add(kid.output.id);
          queue.push(kid);
        }
      }
    }

    return ordered.map((entry, idx) => {
      const vBadge = variantBadgeLabel(entry.output.variant);
      const tag = `v${idx + 1}`;
      return {
        entry,
        version: idx + 1,
        label: idx === 0 ? `${tag} · Original` : vBadge ? `${tag} · ${vBadge}` : tag,
      };
    });
  });

  const parentEntry = computed<LibraryEntry | null>(() => {
    const cur = inspectedEntry();
    if (!cur?.job.parentOutputId) return null;
    return entryById().get(cur.job.parentOutputId) ?? null;
  });

  const activeChildJobs = computed<Job[]>(() => {
    const cur = inspectedEntry();
    if (!cur) return [];
    const chainIds = new Set(versionChain().map((v) => v.entry.output.id));
    chainIds.add(cur.output.id);
    return props.bridge
      .snapshot()
      .jobs.filter(
        (j) =>
          j.parentOutputId != null &&
          chainIds.has(j.parentOutputId) &&
          (j.status === "queued" || j.status === "running"),
      );
  });

  // Reset compare mode if switching to an output without a parent
  effect(() => {
    if (!parentEntry() && compareMode() !== "current") {
      compareMode.set("current");
    }
  });

  const inspectorOpen = computed(() => inspectedEntry() !== null);

  const filterOptions = computed<ChipOption<LibraryFilter>[]>(() => {
    const all = allEntries();
    return [
      { value: "all", label: t("common.all"), badge: String(all.length) },
      {
        value: "favorites",
        label: t("library.favorites"),
        icon: "star",
        badge: String(all.filter((e) => e.output.favorite).length),
      },
      {
        value: "image",
        label: t("library.images"),
        icon: "image",
        badge: String(all.filter((e) => e.output.kind === "image").length),
      },
      {
        value: "video",
        label: t("library.videos"),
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

  const openInspector = (id: string, tab: InspectorTab = "edit") => {
    inspectedId.set(id);
    inspectorTab.set(tab);
    compareMode.set("current");
    editPrompt.set("");
    editImageAspect.set("original");
    showAllEditAspects.set(false);
    editTransparentBg.set(false);
    const hit = entryById().get(id);
    const firstSeg = hit?.output.segments?.[0] ?? null;
    selectedSegId.set(firstSeg?.id ?? null);
    manualSegLabel.set(firstSeg?.label ?? "");
    tfDxPct.set(0);
    tfDyPct.set(0);
    tfScalePct.set(100);
    tfRotateDeg.set(0);
  };

  const selectedSegment = computed<ImageSegmentBox | null>(() => {
    const entry = inspectedEntry();
    const list = entry?.output.segments ?? [];
    if (list.length === 0) return null;
    const id = selectedSegId();
    return list.find((s) => s.id === id) ?? list[0];
  });

  const editAspectOptions = computed<ChipOption<string>[]>(() => {
    const base: readonly string[] = showAllEditAspects()
      ? ["original", ...IMAGE_ASPECTS, ...IMAGE_ASPECTS_EXTRA]
      : ["original", ...IMAGE_ASPECTS];
    const list = base.includes(editImageAspect()) ? base : [...base, editImageAspect()];
    return list.map((a) => ({
      value: a,
      label: a === "original" ? t("library.original") : a,
      testID: `wb-aspect-${a.replace(":", "x")}`,
    }));
  });

  const detectSegments = async (output: Output) => {
    try {
      const segs = await props.bridge.inspectImageSegments(output.id);
      if (segs.length > 0) {
        selectedSegId.set(segs[0].id);
        manualSegLabel.set(segs[0].label);
        props.bridge.notify("ok", `Detected ${segs.length} selectable object${segs.length === 1 ? "" : "s"}`);
      } else {
        props.bridge.notify("info", "No selectable segments reported for this image.");
      }
    } catch {
      // handled by bridge toast
    }
  };

  const submitSegmentAction = async (entry: LibraryEntry) => {
    const seg = selectedSegment();
    const label = (seg?.label ?? manualSegLabel()).trim() || "Subject";
    const act = segAction();
    if (act === "edit" && !segEditPrompt().trim()) {
      props.bridge.notify("error", "Enter an edit instruction for the selected object.");
      return;
    }
    if (act === "recolor" && !/^#[0-9a-fA-F]{6}$/.test(segColorHex().trim())) {
      props.bridge.notify("error", "Enter a valid #RRGGBB hex color (e.g. #10B981).");
      return;
    }
    try {
      await props.bridge.segmentEditOutput(
        entry.job.id,
        entry.output.index,
        {
          action: act,
          targetLabel: label,
          targetBox: seg ?? null,
          colorHex: act === "recolor" ? segColorHex().trim().toUpperCase() : null,
          transform:
            act === "transform"
              ? {
                  dxPm: Math.round(tfDxPct() * 10),
                  dyPm: Math.round(tfDyPct() * 10),
                  scalePct: tfScalePct(),
                  rotationDeg: tfRotateDeg(),
                }
              : null,
        },
        {
          prompt: act === "edit" ? segEditPrompt().trim() : "",
          model: "nano-banana-3",
          resolution: editImageRes(),
          thinkingLevel: editThinking(),
        },
      );
      if (act === "edit") segEditPrompt.set("");
      props.bridge.notify("ok", `Queued NB3 ${act.replace("_", " ")} on "${label}"`);
    } catch {
      // handled by bridge toast
    }
  };

  const triggerImageUpscale = async (entry: LibraryEntry, target: ImageUpscaleTarget) => {
    try {
      await props.bridge.upscaleImageOutput(entry.job.id, entry.output.index, target);
      props.bridge.notify("ok", `Queued ${target.toUpperCase()} image upscale`);
    } catch {
      // handled by bridge toast
    }
  };

  const stepInspected = (delta: -1 | 1) => {
    const list = visibleEntries();
    if (list.length <= 1) return;
    const idx = inspectedIndex();
    if (idx < 0) return;
    const next = (idx + delta + list.length) % list.length;
    inspectedId.set(list[next].output.id);
    compareMode.set("current");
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

  const animateImageInStudio = async (entry: LibraryEntry) => {
    try {
      const asset = await props.bridge.stageFile(entry.output.url);
      inspectedId.set(null);
      if (props.onReuseInStudio) {
        props.onReuseInStudio({
          prompt: entry.job.spec.prompt,
          mode: "video_frames",
          model: "veo-3.1-lite",
          aspect: entry.job.spec.aspect === "9:16" ? "9:16" : "16:9",
          startAsset: asset,
        });
      }
    } catch {
      // handled by bridge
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
        props.bridge.notify("ok", `Extracted last frame: ${asset.name}`);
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

  const workbenchCreditEstimate = computed(() => {
    const entry = inspectedEntry();
    if (!entry) return 0;
    if (entry.output.kind === "image") return 0;
    if (videoEditMode() === "extend") {
      return estimateJobCredits({
        mode: "video_extend",
        model: "omni-1.2-flash",
        count: 1,
        resolution: "720p",
        durationSec: extendDuration(),
      });
    }
    const dur = entry.output.durationMs
      ? Math.max(3, Math.min(15, Math.round(entry.output.durationMs / 1000)))
      : (entry.job.spec.durationSec ?? 8);
    return estimateJobCredits({
      mode: "video_edit",
      model: "omni-1.2-flash",
      count: 1,
      resolution: entry.job.spec.resolution ?? "720p",
      durationSec: dur,
    });
  });

  const submitWorkbenchEdit = async (entry: LibraryEntry) => {
    const instruction = editPrompt().trim();
    if (!instruction) {
      props.bridge.notify("error", "Describe the edit or continuation first.");
      return;
    }
    try {
      if (entry.output.kind === "image") {
        await props.bridge.followUpOutput(entry.job.id, entry.output.index, "edit", instruction, {
          model: editImageModel(),
          aspect: editImageAspect(),
          resolution: editImageModel() === "nano-banana-3" ? editImageRes() : undefined,
          thinkingLevel: editImageModel() === "nano-banana-3" ? editThinking() : undefined,
          transparentBg: editTransparentBg() ? true : undefined,
        });
        editPrompt.set("");
        props.bridge.notify("ok", "Queued Image Edit — new version will appear here once rendered");
      } else if (videoEditMode() === "extend") {
        const dur = extendDuration();
        await props.bridge.followUpOutput(entry.job.id, entry.output.index, "extend", instruction, {
          durationSec: dur,
        });
        editPrompt.set("");
        props.bridge.notify(
          "ok",
          `Queued +${dur}s Video Extend — new version will appear here once rendered`,
        );
      } else {
        await props.bridge.followUpOutput(entry.job.id, entry.output.index, "edit", instruction);
        editPrompt.set("");
        props.bridge.notify("ok", "Queued Video Edit — new version will appear here once rendered");
      }
    } catch {
      // handled by bridge toast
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
                placeholder={t("library.searchPlaceholder")}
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
              label={t("common.openFolder")}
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
              title={allEntries().length === 0 ? t("library.emptyTitle") : t("library.noMatchTitle")}
              description={
                allEntries().length === 0 ? t("library.emptyDesc") : t("library.noMatchDesc")
              }
              action={
                allEntries().length > 0 ? (
                  <ActionButton
                    label={t("common.clearFilters")}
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
                const vBadge = () => variantBadgeLabel(out().variant);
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
                        onPress={() => openInspector(out().id, "edit")}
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

                      {/* Floating Top-Left Dark-Glass Media Badge + Variant Tag */}
                      <View
                        style={{
                          position: "absolute",
                          top: 10,
                          left: 10,
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 6,
                          pointerEvents: "none",
                        }}
                      >
                        <View
                          style={{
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
                        <If when={isAlphaOutput(out())}>
                          <View
                            style={{
                              backgroundColor: "rgba(16, 185, 129, 0.24)",
                              backdropFilter: "blur(8px)",
                              borderWidth: 1,
                              borderColor: "rgba(52, 211, 153, 0.45)",
                              borderRadius: 999,
                              paddingHorizontal: 7,
                              paddingVertical: 2.5,
                            }}
                          >
                            <Text style={{ fontSize: 10, fontWeight: "700", color: "#A7F3D0" }}>
                              RGBA
                            </Text>
                          </View>
                        </If>
                        <If when={vBadge()}>
                          {(lbl) => (
                            <View
                              style={{
                                backgroundColor: "rgba(110, 114, 243, 0.26)",
                                backdropFilter: "blur(8px)",
                                borderWidth: 1,
                                borderColor: "rgba(165, 180, 252, 0.35)",
                                borderRadius: 999,
                                paddingHorizontal: 7,
                                paddingVertical: 2.5,
                              }}
                            >
                              <Text
                                style={{
                                  fontSize: 10,
                                  fontWeight: "700",
                                  color: "#E0E7FF",
                                }}
                              >
                                {lbl()}
                              </Text>
                            </View>
                          )}
                        </If>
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
                        onPress={() => openInspector(out().id, "edit")}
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

                      {/* Minimal Single Footer Row with Native Edit Entry */}
                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 4,
                          marginTop: 4,
                        }}
                      >
                        <ActionButton
                          testID={`library-edit-${out().id}`}
                          icon="edit"
                          label={out().kind === "video" ? t("library.editExtend") : t("library.editImage")}
                          size="xs"
                          variant="subtle"
                          onPress={() => openInspector(out().id, "edit")}
                        />
                        <ActionButton
                          icon="wand"
                          label={t("common.reuse")}
                          size="xs"
                          variant="ghost"
                          onPress={() => reuseInStudio(entry())}
                        />
                        <ActionButton
                          icon="folder"
                          label={t("common.finder")}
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

      {/* Borderless Cinema Lightbox + Native Edit Workbench & Version Chain */}
      <ModalDialog
        testID="library-inspector-modal"
        open={inspectorOpen()}
        width={1080}
        title={
          inspectedEntry()?.output.kind === "video"
            ? t("library.videoWorkbench")
            : t("library.imageWorkbench")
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
            const parent = () => parentEntry();
            const chain = () => versionChain();
            const activeEdits = () => activeChildJobs();
            const totalVisible = () => visibleEntries().length;
            const currentPos = () => inspectedIndex() + 1;
            const stageHeight = () =>
              out().width && out().height && out().height! > out().width! ? 440 : 356;

            return (
              <View style={{ gap: 14 }}>
                {/* Top Header Strip: Before/After Switcher + Active Render Pill + Prev/Next */}
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    flexWrap: "wrap",
                    gap: 10,
                    marginTop: -6,
                  }}
                >
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                    <If
                      when={parent()}
                      else={
                        <Text
                          style={{
                            fontSize: 11.5,
                            color: STUDIO.textTertiary,
                            ...TABULAR_NUMS,
                          }}
                        >
                          {t("library.navHint")}
                        </Text>
                      }
                    >
                      <ChipGroup
                        variant="segmented"
                        options={[
                          { value: "current", label: t("library.current"), testID: "compare-current" },
                          { value: "before", label: t("library.before"), testID: "compare-before" },
                          { value: "split", label: t("library.sideBySide"), testID: "compare-split" },
                        ]}
                        value={compareMode()}
                        onChange={(v) => compareMode.set(v)}
                      />
                    </If>

                    <If when={activeEdits().length > 0}>
                      <Pill
                        dot
                        pulse
                        tone="accent"
                        label={t("library.renderingStage", { stage: stageLabel(activeEdits()[0].stage) })}
                      />
                    </If>
                  </View>

                  <If when={totalVisible() > 1 && currentPos() > 0}>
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
                  </If>
                </View>

                <View style={{ flexDirection: "row", gap: 22, alignItems: "stretch" }}>
                  {/* Left: Borderless Cinema Media Viewport + Version Strip */}
                  <View style={{ flex: 1.55, minWidth: 0, gap: 10 }}>
                    <View
                      style={{
                        width: "100%",
                        height: stageHeight(),
                        backgroundColor: STUDIO.mediaMat,
                        borderRadius: 12,
                        borderCurve: "continuous",
                        overflow: "hidden",
                        position: "relative",
                        alignItems: "center",
                        justifyContent: "center",
                      }}
                    >
                      <If when={out().kind === "image" && isAlphaOutput(out())}>
                        <AlphaCheckerBackdrop />
                      </If>
                      <If
                        when={compareMode() === "split" && parent() != null}
                        else={(() => {
                          const shownOut = () =>
                            compareMode() === "before" && parent() ? parent()!.output : out();
                          return (
                            <>
                              <If
                                when={shownOut().kind === "video"}
                                else={
                                  <Image
                                    src={fileUrl(shownOut().url)}
                                    style={{
                                      width: "100%",
                                      height: "100%",
                                      objectFit: "contain",
                                    }}
                                  />
                                }
                              >
                                <Video
                                  src={fileUrl(shownOut().url)}
                                  controls
                                  style={{
                                    width: "100%",
                                    height: "100%",
                                    objectFit: "contain",
                                    backgroundColor: "#000000",
                                  }}
                                />
                              </If>
                              <If when={compareMode() === "before" && parent() != null}>
                                <View
                                  style={{
                                    position: "absolute",
                                    top: 12,
                                    left: 12,
                                    paddingHorizontal: 9,
                                    paddingVertical: 3.5,
                                    borderRadius: 999,
                                    backgroundColor: "rgba(9, 11, 16, 0.82)",
                                    borderWidth: 1,
                                    borderColor: "rgba(255, 255, 255, 0.16)",
                                  }}
                                >
                                  <Text
                                    style={{
                                      fontSize: 10.5,
                                      fontWeight: "700",
                                      letterSpacing: 0.5,
                                      color: STUDIO.textPrimary,
                                    }}
                                  >
                                    BEFORE
                                  </Text>
                                </View>
                              </If>
                            </>
                          );
                        })()}
                      >
                        {/* Side-by-Side Before / After Split Viewport */}
                        <View style={{ flexDirection: "row", width: "100%", height: "100%", gap: 2 }}>
                          <View style={{ flex: 1, height: "100%", position: "relative" }}>
                            <If
                              when={parent()!.output.kind === "video"}
                              else={
                                <Image
                                  src={fileUrl(parent()!.output.url)}
                                  style={{ width: "100%", height: "100%", objectFit: "contain" }}
                                />
                              }
                            >
                              <Video
                                src={fileUrl(parent()!.output.url)}
                                controls
                                style={{ width: "100%", height: "100%", objectFit: "contain", backgroundColor: "#000000" }}
                              />
                            </If>
                            <View
                              style={{
                                position: "absolute",
                                top: 10,
                                left: 10,
                                paddingHorizontal: 8,
                                paddingVertical: 3,
                                borderRadius: 999,
                                backgroundColor: "rgba(9, 11, 16, 0.82)",
                                borderWidth: 1,
                                borderColor: "rgba(255, 255, 255, 0.16)",
                              }}
                            >
                              <Text style={{ fontSize: 10, fontWeight: "700", color: STUDIO.textSecondary }}>
                                BEFORE
                              </Text>
                            </View>
                          </View>

                          <View style={{ flex: 1, height: "100%", position: "relative" }}>
                            <If
                              when={out().kind === "video"}
                              else={
                                <Image
                                  src={fileUrl(out().url)}
                                  style={{ width: "100%", height: "100%", objectFit: "contain" }}
                                />
                              }
                            >
                              <Video
                                src={fileUrl(out().url)}
                                controls
                                style={{ width: "100%", height: "100%", objectFit: "contain", backgroundColor: "#000000" }}
                              />
                            </If>
                            <View
                              style={{
                                position: "absolute",
                                top: 10,
                                left: 10,
                                paddingHorizontal: 8,
                                paddingVertical: 3,
                                borderRadius: 999,
                                backgroundColor: "rgba(110, 114, 243, 0.34)",
                                borderWidth: 1,
                                borderColor: "rgba(165, 180, 252, 0.45)",
                              }}
                            >
                              <Text style={{ fontSize: 10, fontWeight: "700", color: "#E0E7FF" }}>
                                AFTER
                              </Text>
                            </View>
                          </View>
                        </View>
                      </If>

                      {/* Interactive NB3 Segment Bounding Boxes & Spatial Transform Preview */}
                      <If
                        when={
                          out().kind === "image" &&
                          inspectorTab() === "layers" &&
                          compareMode() === "current" &&
                          (out().segments?.length ?? 0) > 0
                        }
                      >
                        <View
                          testID="nb3-segments-overlay"
                          style={{
                            position: "absolute",
                            top: 0,
                            right: 0,
                            bottom: 0,
                            left: 0,
                          }}
                        >
                          <Each of={out().segments ?? []} key={(s) => s.id}>
                            {(seg) => {
                              const isSel = () => selectedSegment()?.id === seg().id;
                              return (
                                <Button
                                  testID={`stage-seg-${seg().id}`}
                                  onPress={() => {
                                    selectedSegId.set(seg().id);
                                    manualSegLabel.set(seg().label);
                                  }}
                                  style={{
                                    position: "absolute",
                                    left: `${Math.round(seg().xPm) / 10}%`,
                                    top: `${Math.round(seg().yPm) / 10}%`,
                                    width: `${Math.round(seg().wPm) / 10}%`,
                                    height: `${Math.round(seg().hPm) / 10}%`,
                                    borderRadius: 6,
                                    borderWidth: isSel() ? 2 : 1,
                                    borderColor: isSel()
                                      ? "#818CF8"
                                      : "rgba(255, 255, 255, 0.42)",
                                    backgroundColor: isSel()
                                      ? "rgba(99, 102, 241, 0.16)"
                                      : "rgba(15, 23, 42, 0.08)",
                                    cursor: "pointer",
                                    alignItems: "flex-start",
                                    justifyContent: "flex-start",
                                    padding: 4,
                                  }}
                                  hoverStyle={{
                                    borderColor: "#A5B4FC",
                                    backgroundColor: "rgba(99, 102, 241, 0.22)",
                                  }}
                                >
                                  <View
                                    style={{
                                      paddingHorizontal: 6,
                                      paddingVertical: 2,
                                      borderRadius: 4,
                                      backgroundColor: isSel()
                                        ? "rgba(99, 102, 241, 0.92)"
                                        : "rgba(9, 11, 16, 0.78)",
                                    }}
                                  >
                                    <Text
                                      style={{
                                        fontSize: 10,
                                        fontWeight: "700",
                                        color: "#FFFFFF",
                                      }}
                                    >
                                      {seg().label}
                                    </Text>
                                  </View>
                                </Button>
                              );
                            }}
                          </Each>

                          {/* Live Spatial Transform Preview Ghost Box */}
                          <If
                            when={
                              segAction() === "transform" &&
                              selectedSegment() != null &&
                              (tfDxPct() !== 0 ||
                                tfDyPct() !== 0 ||
                                tfScalePct() !== 100 ||
                                tfRotateDeg() !== 0)
                            }
                          >
                            {(() => {
                              const s = selectedSegment()!;
                              const scale = tfScalePct() / 100;
                              const newW = (s.wPm / 10) * scale;
                              const newH = (s.hPm / 10) * scale;
                              const cx = s.xPm / 10 + s.wPm / 20 + tfDxPct();
                              const cy = s.yPm / 10 + s.hPm / 20 + tfDyPct();
                              return (
                                <View
                                  testID="nb3-spatial-preview-box"
                                  style={{
                                    position: "absolute",
                                    left: `${Math.round((cx - newW / 2) * 10) / 10}%`,
                                    top: `${Math.round((cy - newH / 2) * 10) / 10}%`,
                                    width: `${Math.round(newW * 10) / 10}%`,
                                    height: `${Math.round(newH * 10) / 10}%`,
                                    borderRadius: 6,
                                    borderWidth: 2,
                                    borderStyle: "dashed",
                                    borderColor: "#34D399",
                                    backgroundColor: "rgba(16, 185, 129, 0.14)",
                                    transform: `rotate(${tfRotateDeg()}deg)`,
                                    pointerEvents: "none",
                                    alignItems: "center",
                                    justifyContent: "center",
                                  }}
                                >
                                  <View
                                    style={{
                                      paddingHorizontal: 6,
                                      paddingVertical: 2,
                                      borderRadius: 4,
                                      backgroundColor: "rgba(6, 78, 59, 0.88)",
                                    }}
                                  >
                                    <Text style={{ fontSize: 9.5, fontWeight: "700", color: "#A7F3D0" }}>
                                      Target · {tfScalePct()}% · {tfRotateDeg()}°
                                    </Text>
                                  </View>
                                </View>
                              );
                            })()}
                          </If>
                        </View>
                      </If>

                      {/* RGBA Alpha Indicator Pill inside Stage */}
                      <If when={out().kind === "image" && isAlphaOutput(out())}>
                        <View
                          style={{
                            position: "absolute",
                            bottom: 12,
                            left: 12,
                            paddingHorizontal: 8,
                            paddingVertical: 3,
                            borderRadius: 999,
                            backgroundColor: "rgba(6, 78, 59, 0.82)",
                            borderWidth: 1,
                            borderColor: "rgba(52, 211, 153, 0.45)",
                            pointerEvents: "none",
                          }}
                        >
                          <Text style={{ fontSize: 10, fontWeight: "700", color: "#A7F3D0" }}>
                            {t("library.rgbaAlpha")}
                          </Text>
                        </View>
                      </If>

                      {/* Favorite Toggle */}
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

                    {/* Version Chain Strip (v1 -> v2 -> v3...) */}
                    <If when={chain().length > 1}>
                      <View style={{ gap: 6 }}>
                        <Text style={MICRO_LABEL}>{t("library.versionHistory", { n: chain().length })}</Text>
                        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                          <Each of={chain()} key={(v) => v.entry.output.id}>
                            {(v) => {
                              const active = () => v().entry.output.id === out().id;
                              return (
                                <Button
                                  testID={`version-chip-v${v().version}`}
                                  onPress={() => {
                                    inspectedId.set(v().entry.output.id);
                                    compareMode.set("current");
                                  }}
                                  style={{
                                    flexDirection: "row",
                                    alignItems: "center",
                                    gap: 7,
                                    paddingRight: 10,
                                    paddingLeft: 4,
                                    paddingVertical: 4,
                                    borderRadius: 9,
                                    borderCurve: "continuous",
                                    backgroundColor: active()
                                      ? STUDIO.accentTintBg
                                      : STUDIO.inputBg,
                                    borderWidth: 1,
                                    borderColor: active()
                                      ? STUDIO.borderAccent
                                      : STUDIO.border,
                                    cursor: "pointer",
                                    ...SMOOTH_TRANSITION,
                                  }}
                                  hoverStyle={{
                                    borderColor: active()
                                      ? STUDIO.borderAccent
                                      : STUDIO.borderStrong,
                                  }}
                                >
                                  <View
                                    style={{
                                      width: 34,
                                      height: 22,
                                      borderRadius: 5,
                                      overflow: "hidden",
                                      backgroundColor: STUDIO.mediaMat,
                                    }}
                                  >
                                    <If
                                      when={v().entry.output.kind === "video"}
                                      else={
                                        <Image
                                          src={fileUrl(v().entry.output.url)}
                                          style={{ width: 34, height: 22, objectFit: "cover" }}
                                        />
                                      }
                                    >
                                      <Video
                                        src={fileUrl(v().entry.output.url)}
                                        paused
                                        style={{ width: 34, height: 22, objectFit: "cover", pointerEvents: "none" }}
                                      />
                                    </If>
                                  </View>
                                  <Text
                                    style={{
                                      fontSize: 11.5,
                                      fontWeight: active() ? "650" : "500",
                                      color: active()
                                        ? STUDIO.accentSoftText
                                        : STUDIO.textSecondary,
                                      ...TABULAR_NUMS,
                                    }}
                                  >
                                    {v().label}
                                  </Text>
                                </Button>
                              );
                            }}
                          </Each>
                        </View>
                      </View>
                    </If>
                  </View>

                  {/* Right Rail: Native Edit Workbench & Details Switcher */}
                  <View
                    style={{
                      flex: 1,
                      minWidth: 310,
                      maxWidth: 380,
                      justifyContent: "space-between",
                      gap: 14,
                    }}
                  >
                    <View style={{ gap: 14 }}>
                      <ChipGroup
                        variant="segmented"
                        options={
                          out().kind === "image"
                            ? [
                                {
                                  value: "edit",
                                  label: t("library.tabEdit"),
                                  icon: "edit",
                                  testID: "inspector-tab-edit",
                                },
                                {
                                  value: "layers",
                                  label: t("library.tabLayers"),
                                  icon: "layers",
                                  testID: "inspector-tab-layers",
                                },
                                {
                                  value: "details",
                                  label: t("library.tabDetails"),
                                  icon: "info",
                                  testID: "inspector-tab-details",
                                },
                              ]
                            : [
                                {
                                  value: "edit",
                                  label: t("library.editExtend"),
                                  icon: "edit",
                                  testID: "inspector-tab-edit",
                                },
                                {
                                  value: "details",
                                  label: t("library.tabDetails"),
                                  icon: "info",
                                  testID: "inspector-tab-details",
                                },
                              ]
                        }
                        value={
                          out().kind === "video" && inspectorTab() === "layers"
                            ? "edit"
                            : inspectorTab()
                        }
                        onChange={(v) => inspectorTab.set(v)}
                      />

                      {/* NB3 Layers, Alpha & Spatial Control Tab */}
                      <If when={out().kind === "image" && inspectorTab() === "layers"}>
                        <View testID="nb3-layers-panel" style={{ gap: 11 }}>
                          {/* Object Segmentation Header */}
                          <View
                            style={{
                              flexDirection: "row",
                              alignItems: "center",
                              justifyContent: "space-between",
                              gap: 8,
                            }}
                          >
                            <Text style={MICRO_LABEL}>
                              {t("library.detectedObjects", { n: out().segments?.length ?? 0 })}
                            </Text>
                            <ActionButton
                              testID="nb3-detect-segments-btn"
                              icon="sparkles"
                              label={
                                (out().segments?.length ?? 0) > 0
                                  ? t("library.reDetect")
                                  : t("library.detectObjects")
                              }
                              size="xs"
                              variant="secondary"
                              loading={props.bridge.busy() === `inspect:${out().id}`}
                              onPress={() => void detectSegments(out())}
                            />
                          </View>

                          {/* Detected Object Chips or Manual Target */}
                          <If
                            when={(out().segments?.length ?? 0) > 0}
                            else={
                              <TextInput
                                testID="nb3-manual-target-input"
                                value={manualSegLabel()}
                                onChange={(v) => manualSegLabel.set(v)}
                                placeholder={t("library.manualTargetPlaceholder")}
                                minHeight={34}
                                fontSize={12}
                              />
                            }
                          >
                            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                              <Each of={out().segments ?? []} key={(s) => s.id}>
                                {(seg) => {
                                  const active = () => selectedSegment()?.id === seg().id;
                                  return (
                                    <Button
                                      testID={`seg-chip-${seg().id}`}
                                      onPress={() => {
                                        selectedSegId.set(seg().id);
                                        manualSegLabel.set(seg().label);
                                      }}
                                      style={{
                                        paddingHorizontal: 9,
                                        paddingVertical: 4,
                                        borderRadius: 8,
                                        backgroundColor: active()
                                          ? STUDIO.accentTintBg
                                          : STUDIO.inputBg,
                                        borderWidth: 1,
                                        borderColor: active()
                                          ? STUDIO.borderAccent
                                          : STUDIO.border,
                                        cursor: "pointer",
                                      }}
                                    >
                                      <Text
                                        style={{
                                          fontSize: 11.5,
                                          fontWeight: active() ? "650" : "500",
                                          color: active()
                                            ? STUDIO.accentSoftText
                                            : STUDIO.textSecondary,
                                        }}
                                      >
                                        {seg().label}
                                      </Text>
                                    </Button>
                                  );
                                }}
                              </Each>
                            </View>
                          </If>

                          {/* 6 Native NB3 Layer Operations */}
                          <Field label={t("library.nb3LayerAction")}>
                            <ChipGroup
                              options={segmentActionOptions()}
                              value={segAction()}
                              onChange={(v) => segAction.set(v)}
                            />
                          </Field>

                          {/* Contextual Controls per Action */}
                          <If when={segAction() === "edit"}>
                            <Field label={t("library.segPromptLabel")}>
                              <TextInput
                                testID="nb3-seg-edit-input"
                                value={segEditPrompt()}
                                onChange={(v) => segEditPrompt.set(v)}
                                placeholder={t("library.segPromptPlaceholder")}
                                multiline
                                minHeight={64}
                                fontSize={12.5}
                              />
                            </Field>
                          </If>

                          <If when={segAction() === "remove_background"}>
                            <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary, lineHeight: 17 }}>
                              {t("library.segRemoveBgDesc")}
                            </Text>
                          </If>

                          <If when={segAction() === "extract_layer"}>
                            <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary, lineHeight: 17 }}>
                              {t("library.segExtractDesc")}
                            </Text>
                          </If>

                          <If when={segAction() === "remove_object"}>
                            <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary, lineHeight: 17 }}>
                              {t("library.segRemoveDesc")}
                            </Text>
                          </If>

                          <If when={segAction() === "recolor"}>
                            <Field label={t("library.segColorLabel")}>
                              <View style={{ gap: 8 }}>
                                <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                                  <Each of={RECOLOR_SWATCHES} key={(sw) => sw.hex}>
                                    {(sw) => (
                                      <Button
                                        onPress={() => segColorHex.set(sw().hex)}
                                        style={{
                                          width: 24,
                                          height: 24,
                                          borderRadius: 12,
                                          backgroundColor: sw().hex,
                                          borderWidth:
                                            segColorHex().toUpperCase() === sw().hex ? 2.5 : 1,
                                          borderColor:
                                            segColorHex().toUpperCase() === sw().hex
                                              ? "#FFFFFF"
                                              : "rgba(255,255,255,0.22)",
                                          cursor: "pointer",
                                        }}
                                      />
                                    )}
                                  </Each>
                                </View>
                                <TextInput
                                  testID="nb3-recolor-hex-input"
                                  value={segColorHex()}
                                  onChange={(v) => segColorHex.set(v)}
                                  placeholder="#10B981"
                                  minHeight={32}
                                  fontSize={12.5}
                                />
                              </View>
                            </Field>
                          </If>

                          <If when={segAction() === "transform"}>
                            <View
                              testID="nb3-spatial-controls"
                              style={{
                                gap: 8,
                                padding: 10,
                                borderRadius: 10,
                                backgroundColor: STUDIO.inputBg,
                                borderWidth: 1,
                                borderColor: STUDIO.border,
                              }}
                            >
                              <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
                                <Text style={MICRO_LABEL}>{t("library.spatialTitle")}</Text>
                                <ActionButton
                                  label={t("common.reset")}
                                  size="xs"
                                  variant="ghost"
                                  onPress={() => {
                                    tfDxPct.set(0);
                                    tfDyPct.set(0);
                                    tfScalePct.set(100);
                                    tfRotateDeg.set(0);
                                  }}
                                />
                              </View>
                              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                                <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary }}>{t("library.moveX")}</Text>
                                <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                                  <ActionButton label="-10%" size="xs" variant="subtle" onPress={() => tfDxPct.set(Math.max(-45, tfDxPct() - 10))} />
                                  <Text style={{ fontSize: 12, fontWeight: "600", color: STUDIO.textPrimary, minWidth: 42, textAlign: "center", ...TABULAR_NUMS }}>
                                    {tfDxPct() > 0 ? `+${tfDxPct()}%` : `${tfDxPct()}%`}
                                  </Text>
                                  <ActionButton label="+10%" size="xs" variant="subtle" onPress={() => tfDxPct.set(Math.min(45, tfDxPct() + 10))} />
                                </View>
                              </View>
                              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                                <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary }}>{t("library.moveY")}</Text>
                                <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                                  <ActionButton label="-10%" size="xs" variant="subtle" onPress={() => tfDyPct.set(Math.max(-45, tfDyPct() - 10))} />
                                  <Text style={{ fontSize: 12, fontWeight: "600", color: STUDIO.textPrimary, minWidth: 42, textAlign: "center", ...TABULAR_NUMS }}>
                                    {tfDyPct() > 0 ? `+${tfDyPct()}%` : `${tfDyPct()}%`}
                                  </Text>
                                  <ActionButton label="+10%" size="xs" variant="subtle" onPress={() => tfDyPct.set(Math.min(45, tfDyPct() + 10))} />
                                </View>
                              </View>
                              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                                <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary }}>{t("library.scale")}</Text>
                                <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                                  <ActionButton label="-15%" size="xs" variant="subtle" onPress={() => tfScalePct.set(Math.max(40, tfScalePct() - 15))} />
                                  <Text style={{ fontSize: 12, fontWeight: "600", color: STUDIO.textPrimary, minWidth: 42, textAlign: "center", ...TABULAR_NUMS }}>
                                    {tfScalePct()}%
                                  </Text>
                                  <ActionButton label="+15%" size="xs" variant="subtle" onPress={() => tfScalePct.set(Math.min(200, tfScalePct() + 15))} />
                                </View>
                              </View>
                              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                                <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary }}>{t("library.rotate")}</Text>
                                <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                                  <ActionButton label="-15°" size="xs" variant="subtle" onPress={() => tfRotateDeg.set(Math.max(-180, tfRotateDeg() - 15))} />
                                  <Text style={{ fontSize: 12, fontWeight: "600", color: STUDIO.textPrimary, minWidth: 42, textAlign: "center", ...TABULAR_NUMS }}>
                                    {tfRotateDeg()}°
                                  </Text>
                                  <ActionButton label="+15°" size="xs" variant="subtle" onPress={() => tfRotateDeg.set(Math.min(180, tfRotateDeg() + 15))} />
                                </View>
                              </View>
                            </View>
                          </If>

                          <ActionButton
                            testID="nb3-apply-segment-btn"
                            icon="layers"
                            variant="primary"
                            size="md"
                            style={{ width: "100%" }}
                            loading={props.bridge.busy()?.startsWith(`segment:${job().id}:${out().index}`) ?? false}
                            label={t("library.applyAction", {
                              action:
                                segmentActionOptions().find((o) => o.value === segAction())
                                  ?.label ?? t("common.edit"),
                            })}
                            onPress={() => void submitSegmentAction(entry())}
                          />
                        </View>
                      </If>

                      <If
                        when={inspectorTab() === "edit" || (out().kind === "video" && inspectorTab() === "layers")}
                        else={
                          <If when={inspectorTab() === "details"}>
                          /* Details & Metadata Tab */
                          <View style={{ gap: 14 }}>
                            <View style={{ gap: 6 }}>
                              <View
                                style={{
                                  flexDirection: "row",
                                  alignItems: "center",
                                  justifyContent: "space-between",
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
                              <Scroll style={{ maxHeight: 110 }}>
                                <Text
                                  style={{
                                    fontSize: 13,
                                    lineHeight: 20,
                                    color: STUDIO.textPrimary,
                                    userSelect: "text",
                                  }}
                                >
                                  {job().spec.prompt || "—"}
                                </Text>
                              </Scroll>
                            </View>

                            <View style={{ height: 1, backgroundColor: STUDIO.borderSubtle }} />

                            <View
                              style={{
                                display: "grid",
                                gridTemplateColumns: "1fr 1fr",
                                columnGap: 14,
                                rowGap: 10,
                              }}
                            >
                              <View style={{ gap: 2 }}>
                                <Text style={MICRO_LABEL}>MODEL</Text>
                                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textPrimary }}>
                                  {modelLabel(job().spec.model)}
                                </Text>
                              </View>
                              <View style={{ gap: 2 }}>
                                <Text style={MICRO_LABEL}>RESOLUTION</Text>
                                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textPrimary, ...TABULAR_NUMS }}>
                                  {dimensionsLabel(out(), job().spec.aspect)}
                                </Text>
                              </View>
                              <View style={{ gap: 2 }}>
                                <Text style={MICRO_LABEL}>DURATION</Text>
                                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textPrimary, ...TABULAR_NUMS }}>
                                  {out().kind === "video"
                                    ? formatDuration(out().durationMs) || "—"
                                    : "Still"}
                                </Text>
                              </View>
                              <View style={{ gap: 2 }}>
                                <Text style={MICRO_LABEL}>SIZE</Text>
                                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textPrimary, ...TABULAR_NUMS }}>
                                  {formatBytes(out().bytes)}
                                </Text>
                              </View>
                              <View style={{ gap: 2 }}>
                                <Text style={MICRO_LABEL}>FORMAT</Text>
                                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textPrimary }}>
                                  {formatLabel(out())}
                                </Text>
                              </View>
                              <View style={{ gap: 2 }}>
                                <Text style={MICRO_LABEL}>CREATED</Text>
                                <Text style={{ fontSize: 12.5, fontWeight: "500", color: STUDIO.textPrimary, ...TABULAR_NUMS }}>
                                  {formatTimeAgo(job().finishedAt ?? job().createdAt)}
                                </Text>
                              </View>
                            </View>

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
                          </If>
                        }
                      >
                        {/* Native Edit / Extend Workbench */}
                        <View testID="workbench-panel" style={{ gap: 12 }}>
                          <If when={out().kind === "video"}>
                            <ChipGroup
                              variant="segmented"
                              options={[
                                { value: "edit", label: "Direct Edit", icon: "edit", testID: "workbench-video-edit" },
                                { value: "extend", label: "Extend Shot", icon: "play", testID: "workbench-video-extend" },
                              ]}
                              value={videoEditMode()}
                              onChange={(v) => videoEditMode.set(v)}
                            />
                          </If>

                          <Field
                            label={
                              out().kind === "image"
                                ? "Edit Instruction"
                                : videoEditMode() === "extend"
                                  ? "What happens next?"
                                  : "Direct Video Edit (Omni 1.2 Flash)"
                            }
                            right={
                              <Pill
                                label={
                                  workbenchCreditEstimate() === 0
                                    ? "0 cr"
                                    : `~${workbenchCreditEstimate()} cr`
                                }
                                tone={workbenchCreditEstimate() === 0 ? "success" : "accent"}
                              />
                            }
                          >
                            <TextInput
                              testID="workbench-prompt-input"
                              value={editPrompt()}
                              onChange={(v) => editPrompt.set(v)}
                              placeholder={
                                out().kind === "image"
                                  ? "e.g. Add northern lights in the sky, warmer window glow…"
                                  : videoEditMode() === "extend"
                                    ? "e.g. Camera rises smoothly above the mist revealing distant peaks…"
                                    : "e.g. Turn the forest into a snowy winter morning with falling snow…"
                              }
                              multiline
                              minHeight={84}
                              fontSize={13}
                            />
                          </Field>

                          {/* Quick One-Tap Edit Presets */}
                          <If
                            when={
                              out().kind === "image" ||
                              (out().kind === "video" && videoEditMode() === "edit")
                            }
                          >
                            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 5 }}>
                              <Each
                                of={
                                  out().kind === "image"
                                    ? IMAGE_EDIT_PRESETS
                                    : VIDEO_EDIT_PRESETS
                                }
                                key={(p) => p.label}
                              >
                                {(preset) => (
                                  <Button
                                    onPress={() => editPrompt.set(preset().prompt)}
                                    style={{
                                      paddingHorizontal: 8,
                                      paddingVertical: 3.5,
                                      borderRadius: 999,
                                      backgroundColor: "rgba(255, 255, 255, 0.04)",
                                      borderWidth: 1,
                                      borderColor: STUDIO.borderSubtle,
                                      cursor: "pointer",
                                      ...SMOOTH_TRANSITION,
                                    }}
                                    hoverStyle={{
                                      backgroundColor: STUDIO.accentTintBg,
                                      borderColor: STUDIO.borderAccent,
                                    }}
                                  >
                                    <Text style={{ fontSize: 11, color: STUDIO.textSecondary }}>
                                      {preset().label}
                                    </Text>
                                  </Button>
                                )}
                              </Each>
                            </View>
                          </If>

                          {/* Image Edit Model, 15 Ratios & NB3 1K/2K + Thinking */}
                          <If when={out().kind === "image"}>
                            <Field label={t("common.model")}>
                              <ChipGroup
                                options={IMAGE_MODELS.map((m) => ({
                                  value: m.id,
                                  label: m.label,
                                }))}
                                value={editImageModel()}
                                onChange={(v) => editImageModel.set(v)}
                              />
                            </Field>

                            <Field
                              label={t("common.aspectRatio")}
                              right={
                                <ActionButton
                                  testID="wb-aspects-toggle"
                                  label={showAllEditAspects() ? t("library.compact") : t("library.all15")}
                                  size="xs"
                                  variant="ghost"
                                  onPress={() => showAllEditAspects.set(!showAllEditAspects())}
                                />
                              }
                            >
                              <ChipGroup
                                options={editAspectOptions()}
                                value={editImageAspect()}
                                onChange={(v) => editImageAspect.set(v)}
                              />
                            </Field>

                            <If when={editImageModel() === "nano-banana-3"}>
                              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 10 }}>
                                <Field label={t("common.resolution")}>
                                  <ChipGroup
                                    options={[
                                      { value: "1k", label: "1K" },
                                      { value: "2k", label: "2K" },
                                    ]}
                                    value={editImageRes()}
                                    onChange={(v) => editImageRes.set(v)}
                                  />
                                </Field>
                                <Field label={t("studio.thinking")}>
                                  <ChipGroup
                                    options={THINKING_LEVELS.map((lv) => ({
                                      value: lv.id,
                                      label: t(`studio.thinking.${lv.id}` as I18nKey),
                                    }))}
                                    value={editThinking()}
                                    onChange={(v) => editThinking.set(v)}
                                  />
                                </Field>
                              </View>
                            </If>
                          </If>

                          {/* Video Extend Length Picker */}
                          <If when={out().kind === "video" && videoEditMode() === "extend"}>
                            <Field label={t("library.extendLength")} hint={t("library.extendHint")}>
                              <ChipGroup
                                options={EXTEND_DURATIONS.map((sec) => ({
                                  value: String(sec),
                                  label: `+${sec}s`,
                                  badge: `${sec * 3} ${t("common.cr")}`,
                                }))}
                                value={String(extendDuration())}
                                onChange={(v) => extendDuration.set(Number(v))}
                              />
                            </Field>
                          </If>

                          <ActionButton
                            testID="workbench-apply-btn"
                            icon="sparkles"
                            variant="primary"
                            size="md"
                            style={{ width: "100%" }}
                            loading={props.bridge.busy() === `followup:${job().id}:${out().index}`}
                            label={
                              out().kind === "image"
                                ? t("library.applyImageEdit")
                                : videoEditMode() === "extend"
                                  ? t("library.extendBtn", {
                                      sec: extendDuration(),
                                      cr: workbenchCreditEstimate(),
                                    })
                                  : t("library.applyVideoEdit", {
                                      cr: workbenchCreditEstimate(),
                                    })
                            }
                            onPress={() => void submitWorkbenchEdit(entry())}
                          />
                        </View>
                      </If>
                    </View>

                    {/* Secondary Utility Action Row */}
                    <View
                      style={{
                        borderTopWidth: 1,
                        borderTopColor: STUDIO.borderSubtle,
                        paddingTop: 12,
                        gap: 6,
                      }}
                    >
                      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                        <If when={out().kind === "image"}>
                          <ActionButton
                            testID="upscale-img-2k"
                            icon="sparkles"
                            label="2K"
                            size="xs"
                            variant="secondary"
                            loading={props.bridge.busy() === `imgupscale:${job().id}:${out().index}:2k`}
                            onPress={() => void triggerImageUpscale(entry(), "2k")}
                          />
                          <ActionButton
                            testID="upscale-img-4k"
                            icon="sparkles"
                            label="4K"
                            size="xs"
                            variant="secondary"
                            loading={props.bridge.busy() === `imgupscale:${job().id}:${out().index}:4k`}
                            onPress={() => void triggerImageUpscale(entry(), "4k")}
                          />
                          <ActionButton
                            testID="upscale-img-8k"
                            icon="sparkles"
                            label="8K"
                            size="xs"
                            variant="secondary"
                            loading={props.bridge.busy() === `imgupscale:${job().id}:${out().index}:8k`}
                            onPress={() => void triggerImageUpscale(entry(), "8k")}
                          />
                          <ActionButton
                            icon="video"
                            label={t("library.animate")}
                            size="xs"
                            variant="secondary"
                            onPress={() => void animateImageInStudio(entry())}
                          />
                        </If>
                        <If when={out().kind === "video"}>
                          <ActionButton
                            icon="sparkles"
                            label={t("library.upscale1080")}
                            size="xs"
                            variant="secondary"
                            onPress={() =>
                              void props.bridge.upscaleOutput(job().id, out().index)
                            }
                          />
                          <ActionButton
                            icon="frames"
                            label={t("library.useLastFrame")}
                            size="xs"
                            variant="secondary"
                            loading={props.bridge.busy() === `frame:${out().id}`}
                            onPress={() => void useLastFrameInStudio(entry())}
                          />
                        </If>
                        <ActionButton
                          icon="wand"
                          label={t("common.reuse")}
                          size="xs"
                          variant="ghost"
                          onPress={() => reuseInStudio(entry())}
                        />
                        <ActionButton
                          icon="folder"
                          label={t("common.finder")}
                          size="xs"
                          variant="ghost"
                          onPress={() => props.bridge.openInFinder(out().url)}
                        />
                        <If when={props.bridge.snapshot().env.logoEngine}>
                          <ActionButton
                            icon="wand"
                            label={t("library.cleanLogo")}
                            size="xs"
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
