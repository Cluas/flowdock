import {
  cleanup,
  computed,
  effect,
  Image,
  keymap,
  Picker,
  Scroll,
  signal,
  Text,
  Video,
  View,
} from "nsh";
import { Button, Progress } from "nsh/base";
import {
  estimateJobCredits,
  IMAGE_ASPECTS,
  IMAGE_ASPECTS_EXTRA,
  kindOfMode,
  MODELS,
  THINKING_LEVELS,
  VIDEO_ASPECTS,
  type AssetRecord,
  type FlowDockBridge,
  type Job,
  type JobMode,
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
  formatTimeAgo,
  Pill,
  stageLabel,
  TextInput,
  type ChipOption,
  type PillTone,
  type ScreenId,
  type StudioDraft,
} from "./primitives";
import { SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

type ComposerMode = "image" | "image_edit" | "video_text" | "video_frames" | "video_ingredients";

function modeOptions(): ChipOption<ComposerMode>[] {
  return [
    { value: "image", label: t("mode.image"), icon: "image", testID: "studio-mode-image" },
    { value: "image_edit", label: t("mode.image_edit"), icon: "edit", testID: "studio-mode-image-edit" },
    { value: "video_text", label: t("mode.video_text"), icon: "video", testID: "studio-mode-video-text" },
    { value: "video_frames", label: t("mode.video_frames"), icon: "frames", testID: "studio-mode-video-frames" },
    { value: "video_ingredients", label: t("mode.video_ingredients"), icon: "layers", testID: "studio-mode-video-ingredients" },
  ];
}

const COUNT_OPTIONS: readonly ChipOption<string>[] = [
  { value: "1", label: "1x" },
  { value: "2", label: "2x" },
  { value: "3", label: "3x" },
  { value: "4", label: "4x" },
];

function distributeOptions(): ChipOption<"pool" | "each">[] {
  return [
    { value: "pool", label: t("studio.autoPool") },
    { value: "each", label: t("studio.everyAccount") },
  ];
}

const STARTER_PROMPTS: readonly { label: string; text: string }[] = [
  {
    label: "Alpine Cabin",
    text: "Warm lantern-lit wooden cabin in a snowy alpine valley at twilight, pine forest in soft mist, 35mm cinematic film grain",
  },
  {
    label: "Misty Forest Aerial",
    text: "Slow sweeping aerial shot over an ancient misty redwood forest at golden sunrise, volumetric sunbeams piercing the canopy",
  },
  {
    label: "Neon Rain Street",
    text: "Rain-slicked Tokyo alleyway at night reflecting cyan and magenta neon signs, shallow depth of field, atmospheric bokeh",
  },
];

function jobStatusTone(status: Job["status"]): PillTone {
  switch (status) {
    case "running":
      return "accent";
    case "done":
      return "success";
    case "failed":
      return "danger";
    case "cancelled":
      return "warn";
    default:
      return "neutral";
  }
}

function composerModeFromJob(jobMode: JobMode): ComposerMode {
  if (
    jobMode === "image" ||
    jobMode === "image_edit" ||
    jobMode === "video_text" ||
    jobMode === "video_frames" ||
    jobMode === "video_ingredients"
  ) {
    return jobMode;
  }
  return "video_text";
}

function modelLabel(modelId: string): string {
  return MODELS.find((m) => m.id === modelId)?.label ?? modelId;
}

function StagedAssetThumb(props: {
  asset: AssetRecord;
  role: "Start" | "End" | "Ref";
  onRemove: () => void;
}) {
  return (
    <View
      style={{
        width: 48,
        height: 48,
        borderRadius: 9,
        borderCurve: "continuous",
        overflow: "hidden",
        backgroundColor: STUDIO.mediaMat,
        borderWidth: 1,
        borderColor: STUDIO.borderStrong,
        position: "relative",
      }}
    >
      <Image
        src={fileUrl(props.asset.localPath)}
        style={{
          width: 48,
          height: 48,
          objectFit: "cover",
        }}
      />
      <View
        style={{
          position: "absolute",
          left: 3,
          bottom: 3,
          paddingHorizontal: 4,
          paddingVertical: 1,
          borderRadius: 4,
          backgroundColor: "rgba(10, 10, 12, 0.82)",
          borderWidth: 1,
          borderColor: "rgba(255, 255, 255, 0.12)",
        }}
      >
        <Text
          style={{
            fontSize: 8.5,
            fontWeight: "700",
            letterSpacing: 0.3,
            color: STUDIO.textPrimary,
          }}
        >
          {props.role}
        </Text>
      </View>
      <Button
        onPress={props.onRemove}
        style={{
          position: "absolute",
          top: 3,
          right: 3,
          width: 16,
          height: 16,
          borderRadius: 8,
          backgroundColor: "rgba(10, 10, 12, 0.84)",
          borderWidth: 1,
          borderColor: "rgba(255, 255, 255, 0.18)",
          alignItems: "center",
          justifyContent: "center",
          cursor: "pointer",
        }}
        hoverStyle={{ backgroundColor: "rgba(244, 63, 94, 0.85)" }}
      >
        <Icon name="close" size={9} color={STUDIO.textPrimary} />
      </Button>
    </View>
  );
}

export function StudioScreen(props: {
  bridge: FlowDockBridge;
  onNavigate: (s: ScreenId) => void;
  draft?: () => StudioDraft | null;
  onInspectOutput?: (outputId: string, openEdit?: boolean) => void;
}) {
  const mode = signal<ComposerMode>("image");
  const model = signal<string>("nano-banana-3");
  const aspect = signal<string>("16:9");
  const showAllAspects = signal<boolean>(false);
  const resolution = signal<string>("1k");
  const thinkingLevel = signal<ThinkingLevel>("medium");
  const transparentBg = signal<boolean>(false);
  const durationSec = signal<number>(10);
  const count = signal<number>(1);
  const prompt = signal<string>("");
  const targetProfile = signal<string>("all");
  const distribute = signal<"pool" | "each">("pool");
  const search = signal<string>("");

  // Reference attachments & collapsible drawer
  const refPathInput = signal<string>("");
  const startAsset = signal<AssetRecord | null>(null);
  const endAsset = signal<AssetRecord | null>(null);
  const refAssets = signal<AssetRecord[]>([]);
  const selectedCharIds = signal<string[]>([]);
  const refsManualExpanded = signal<boolean | null>(null);

  const availableModels = computed(() => {
    const k = kindOfMode(mode());
    return MODELS.filter((m) => m.kind === k);
  });

  const activeModel = computed(
    () => availableModels().find((m) => m.id === model()) ?? availableModels()[0],
  );

  const aspectOptions = computed<ChipOption<string>[]>(() => {
    if (kindOfMode(mode()) !== "image") {
      return VIDEO_ASPECTS.map((a) => ({ value: a, label: a }));
    }
    const base: readonly string[] = showAllAspects()
      ? [...IMAGE_ASPECTS, ...IMAGE_ASPECTS_EXTRA]
      : IMAGE_ASPECTS;
    const list = base.includes(aspect()) ? base : [...base, aspect()];
    return list.map((a) => ({ value: a, label: a, testID: `studio-aspect-${a.replace(":", "x")}` }));
  });

  const modelOptions = computed<ChipOption<string>[]>(() =>
    availableModels().map((m) => ({
      value: m.id,
      label: m.label,
      testID: `studio-model-${m.id}`,
    })),
  );

  const resolutionOptions = computed<ChipOption<string>[]>(() =>
    activeModel().resolutions.map((r) => ({
      value: r,
      label: r.toUpperCase(),
      testID: `studio-res-${r}`,
    })),
  );

  const durationOptions = computed<ChipOption<string>[]>(() =>
    activeModel().durations.map((d) => ({ value: String(d), label: `${d}s` })),
  );

  const promptLines = computed(() =>
    prompt()
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l.length > 0 && !l.startsWith("#")),
  );

  const attachedCount = computed(
    () =>
      (startAsset() ? 1 : 0) +
      (endAsset() ? 1 : 0) +
      refAssets().length +
      selectedCharIds().length,
  );

  const refsExpanded = computed(() => {
    const manual = refsManualExpanded();
    if (manual !== null) return manual;
    return (
      mode() === "image_edit" ||
      mode() === "video_frames" ||
      mode() === "video_ingredients" ||
      attachedCount() > 0
    );
  });

  const selectedProfileIds = computed(() => {
    const all = props.bridge.snapshot().profiles;
    if (targetProfile() === "all") return all.map((p) => p.id);
    return all.some((p) => p.id === targetProfile()) ? [targetProfile()] : all.map((p) => p.id);
  });

  const creditEstimate = computed(() => {
    const m = activeModel();
    const perJob = estimateJobCredits({
      mode: mode(),
      model: m.id,
      count: count(),
      resolution: m.resolutions.length > 0 ? resolution() : null,
      durationSec: m.durations.length > 0 ? durationSec() : null,
    });
    const batchCount = Math.max(1, promptLines().length);
    const mult =
      distribute() === "each" ? Math.max(1, selectedProfileIds().length) : 1;
    return perJob * batchCount * mult;
  });

  const handleModeChange = (next: ComposerMode) => {
    mode.set(next);
    refsManualExpanded.set(null);
    const k = kindOfMode(next);
    const models = MODELS.filter((m) => m.kind === k);
    if (!models.some((m) => m.id === model())) {
      const first = models[0];
      model.set(first.id);
      if (first.resolutions.length > 0) resolution.set(first.resolutions[0]);
      if (first.defaultDuration) durationSec.set(first.defaultDuration);
    }
    const validAspects: readonly string[] =
      k === "image" ? [...IMAGE_ASPECTS, ...IMAGE_ASPECTS_EXTRA] : VIDEO_ASPECTS;
    if (!validAspects.includes(aspect())) {
      aspect.set(validAspects[0]);
    }
  };

  const handleModelChange = (nextId: string) => {
    model.set(nextId);
    const found = MODELS.find((m) => m.id === nextId);
    if (found) {
      if (found.resolutions.length > 0 && !found.resolutions.includes(resolution())) {
        resolution.set(found.resolutions[0]);
      }
      if (found.durations.length > 0 && !found.durations.includes(durationSec())) {
        durationSec.set(found.defaultDuration ?? found.durations[0]);
      }
    }
  };

  const reuseJob = (job: Job) => {
    const nextMode = composerModeFromJob(job.spec.mode);
    handleModeChange(nextMode);
    if (MODELS.some((m) => m.id === job.spec.model)) {
      handleModelChange(job.spec.model);
    }
    if (job.spec.aspect) {
      aspect.set(job.spec.aspect);
      if ((IMAGE_ASPECTS_EXTRA as readonly string[]).includes(job.spec.aspect)) {
        showAllAspects.set(true);
      }
    }
    if (job.spec.count >= 1 && job.spec.count <= 4) count.set(job.spec.count);
    if (job.spec.resolution) resolution.set(job.spec.resolution);
    if (job.spec.thinkingLevel) thinkingLevel.set(job.spec.thinkingLevel);
    if (job.spec.transparentBg != null) transparentBg.set(Boolean(job.spec.transparentBg));
    if (job.spec.durationSec) durationSec.set(job.spec.durationSec);
    prompt.set(job.spec.prompt);
    props.bridge.notify("info", "Loaded turn into Composer.");
  };

  const stagePath = async (slot: "start" | "end" | "ref") => {
    const path = refPathInput().trim();
    if (!path) {
      props.bridge.notify("info", "Enter a local file path to stage.");
      return;
    }
    try {
      const asset = await props.bridge.stageFile(path);
      if (slot === "start") startAsset.set(asset);
      else if (slot === "end") endAsset.set(asset);
      else refAssets.update((prev) => [...prev, asset]);
      refPathInput.set("");
      props.bridge.notify("ok", `Staged ${asset.name}`);
    } catch {
      // bridge already notified
    }
  };

  const pickWithSystem = async () => {
    let picked: Awaited<ReturnType<typeof Picker.pickImages>>;
    try {
      picked = await Picker.pickImages({
        multiple: true,
        limit: mode() === "video_frames" ? 2 : 6,
      });
    } catch {
      props.bridge.notify("info", "Enter a local file path below to stage reference media.");
      return;
    }
    if (picked.length === 0) return;
    let staged = 0;
    for (const item of picked) {
      try {
        const asset = await props.bridge.stagePickedFile(item.file);
        if (mode() === "video_frames") {
          if (!startAsset()) {
            startAsset.set(asset);
          } else {
            endAsset.set(asset);
          }
        } else {
          refAssets.update((prev) => [...prev, asset]);
        }
        staged++;
      } catch {
        // bridge already notified
      }
    }
    if (staged > 0) {
      props.bridge.notify("ok", `Staged ${staged} image${staged === 1 ? "" : "s"}`);
    }
  };

  const toggleCharacter = (id: string) => {
    selectedCharIds.update((prev) =>
      prev.includes(id) ? prev.filter((c) => c !== id) : [...prev, id],
    );
  };

  const submitPrompt = async () => {
    const lines = promptLines();
    if (lines.length === 0) {
      props.bridge.notify("error", "Enter a prompt before generating.");
      return;
    }
    const pids = selectedProfileIds();
    if (pids.length === 0) {
      props.bridge.notify("error", "Connect at least one account before generating.");
      return;
    }
    const m = activeModel();
    const jobMode: JobMode = mode();
    if (jobMode === "image_edit" && refAssets().length === 0) {
      props.bridge.notify("error", "Pick a local image to edit first.");
      return;
    }
    try {
      const created = await props.bridge.addJobs({
        mode: jobMode,
        model: m.id,
        aspect: aspect(),
        count: count(),
        resolution: m.resolutions.length > 0 ? resolution() : null,
        durationSec: m.durations.length > 0 ? durationSec() : null,
        startImage: jobMode === "video_frames" ? startAsset()?.token ?? null : null,
        endImage: jobMode === "video_frames" ? endAsset()?.token ?? null : null,
        refImages: refAssets().length > 0 ? refAssets().map((a) => a.token) : null,
        characters: selectedCharIds().length > 0 ? selectedCharIds() : null,
        editVideo: null,
        thinkingLevel: m.id === "nano-banana-3" ? thinkingLevel() : null,
        transparentBg: kindOfMode(jobMode) === "image" && transparentBg() ? true : null,
        prompts: lines,
        profileIds: pids,
        distribute: distribute(),
        origin: lines.length > 1 ? "batch" : "studio",
      });
      props.bridge.notify("ok", `Enqueued ${created.length} job${created.length === 1 ? "" : "s"}`);
    } catch {
      // handled by bridge toast
    }
  };

  // Apply incoming draft handoffs (e.g. "Reuse in Studio" from Library)
  let lastDraftId: number | null = null;
  effect(() => {
    const d = props.draft?.();
    if (!d || d.id === lastDraftId) return;
    lastDraftId = d.id;
    if (d.mode) handleModeChange(d.mode);
    if (d.model && MODELS.some((m) => m.id === d.model)) {
      handleModelChange(d.model);
    }
    if (d.aspect) aspect.set(d.aspect);
    if (d.prompt !== undefined) prompt.set(d.prompt);
    if (d.startAsset) {
      startAsset.set(d.startAsset);
      refsManualExpanded.set(true);
    }
  });

  // Bind ⌘↩ while Studio is mounted to submit the current prompt
  try {
    const unbindSubmit = keymap.bind(
      "mod+enter",
      () => {
        void submitPrompt();
      },
      { when: "always" },
    );
    cleanup(unbindSubmit);
  } catch {
    // Ignore in environments without keymap support.
  }

  const profileMap = computed(() => {
    const map = new Map<string, string>();
    for (const p of props.bridge.snapshot().profiles) {
      map.set(p.id, p.name);
    }
    return map;
  });

  const filteredJobs = computed(() => {
    const needle = search().trim().toLowerCase();
    const list = props.bridge.snapshot().jobs.filter((j) => j.spec.mode !== "character_sync");
    if (!needle) return list;
    return list.filter(
      (j) =>
        j.spec.prompt.toLowerCase().includes(needle) ||
        j.spec.model.toLowerCase().includes(needle),
    );
  });

  return (
    <View testID="screen-studio" style={{ flex: 1, minHeight: 0, backgroundColor: STUDIO.bg }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 18 }}>
        {/* Sleek Composer */}
        <Card testID="studio-composer" padding={18} style={{ gap: 15 }}>
          {/* Composer Top Bar: Segmented Mode Switcher + Live Credit Pill */}
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 10,
            }}
          >
            <ChipGroup
              variant="segmented"
              options={modeOptions()}
              value={mode()}
              onChange={handleModeChange}
            />
            <Pill
              testID="studio-credit-estimate"
              dot
              label={
                creditEstimate() === 0
                  ? t("studio.estCreditsFree")
                  : t("studio.estCredits", { n: creditEstimate() })
              }
              tone={creditEstimate() > 0 ? "accent" : "success"}
            />
          </View>

          {/* Luminous Prompt Canvas */}
          <View style={{ gap: 8 }}>
            <TextInput
              testID="studio-prompt-input"
              value={prompt()}
              onChange={(v) => prompt.set(v)}
              placeholder={
                mode() === "image_edit"
                  ? t("studio.promptEditPlaceholder")
                  : t("studio.promptPlaceholder")
              }
              multiline
              minHeight={88}
              fontSize={14}
            />

            {/* Meta Row: Batch Line Counter + Inline Clear / First-Time Starter Prompts */}
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                flexWrap: "wrap",
                gap: 8,
                paddingHorizontal: 2,
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Text
                  style={{
                    fontSize: 11,
                    color:
                      promptLines().length > 1
                        ? STUDIO.accentBright
                        : STUDIO.textTertiary,
                    fontWeight: promptLines().length > 1 ? "600" : "500",
                    ...TABULAR_NUMS,
                  }}
                >
                  {promptLines().length === 0
                    ? t("studio.batchHint")
                    : promptLines().length === 1
                      ? t("studio.onePrompt")
                      : t("studio.batchCount", { n: promptLines().length })}
                </Text>

                <If when={prompt().trim().length > 0}>
                  <ActionButton
                    label={t("common.clear")}
                    size="xs"
                    variant="ghost"
                    onPress={() => prompt.set("")}
                  />
                </If>
              </View>

              <If when={filteredJobs().length === 0 && prompt().trim().length === 0}>
                <View style={{ flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
                  <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>{t("studio.try")}</Text>
                  <Each of={STARTER_PROMPTS} key={(s) => s.label}>
                    {(starter) => (
                      <Button
                        onPress={() => prompt.set(starter().text)}
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 4,
                          paddingHorizontal: 8,
                          paddingVertical: 3,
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
                        <Icon name="sparkles" size={11} color={STUDIO.accentBright} />
                        <Text
                          style={{
                            fontSize: 11,
                            fontWeight: "500",
                            color: STUDIO.textSecondary,
                          }}
                        >
                          {starter().label}
                        </Text>
                      </Button>
                    )}
                  </Each>
                </View>
              </If>
            </View>
          </View>

          {/* Clean 2-Row Parameter Dock */}
          <View style={{ gap: 12 }}>
            {/* Row 1: Model */}
            <Field
              label={t("common.model")}
              right={
                <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>
                  {activeModel().blurb}
                </Text>
              }
            >
              <ChipGroup
                options={modelOptions()}
                value={activeModel().id}
                onChange={handleModelChange}
              />
            </Field>

            {/* Row 2: Aspect Ratio + Outputs + Resolution + NB3 Thinking/Alpha + Duration */}
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 18 }}>
              <Field
                label={t("common.aspectRatio")}
                right={
                  kindOfMode(mode()) === "image" ? (
                    <ActionButton
                      testID="studio-aspects-toggle"
                      label={showAllAspects() ? t("studio.compactRatios") : t("studio.all14Ratios")}
                      size="xs"
                      variant="ghost"
                      onPress={() => showAllAspects.set(!showAllAspects())}
                    />
                  ) : undefined
                }
              >
                <ChipGroup
                  options={aspectOptions()}
                  value={aspect()}
                  onChange={(v) => aspect.set(v)}
                />
              </Field>

              <Field label={t("common.outputs")}>
                <ChipGroup
                  options={COUNT_OPTIONS}
                  value={String(count())}
                  onChange={(v) => count.set(Number(v))}
                />
              </Field>

              <If when={resolutionOptions().length > 0}>
                <Field label={t("common.resolution")}>
                  <ChipGroup
                    options={resolutionOptions()}
                    value={resolution()}
                    onChange={(v) => resolution.set(v)}
                  />
                </Field>
              </If>

              <If when={activeModel().id === "nano-banana-3"}>
                <Field label={t("studio.thinking")}>
                  <ChipGroup
                    options={THINKING_LEVELS.map((lv) => ({
                      value: lv.id,
                      label: t(`studio.thinking.${lv.id}` as I18nKey),
                      testID: `studio-thinking-${lv.id}`,
                    }))}
                    value={thinkingLevel()}
                    onChange={(v) => thinkingLevel.set(v)}
                  />
                </Field>
              </If>

              <If when={kindOfMode(mode()) === "image"}>
                <Field label={t("studio.transparency")}>
                  <Button
                    testID="studio-alpha-toggle"
                    onPress={() => transparentBg.set(!transparentBg())}
                    style={{
                      flexDirection: "row",
                      alignItems: "center",
                      gap: 6,
                      height: 30,
                      paddingHorizontal: 11,
                      borderRadius: 8,
                      borderCurve: "continuous",
                      backgroundColor: transparentBg() ? STUDIO.accentTintBg : STUDIO.inputBg,
                      borderWidth: 1,
                      borderColor: transparentBg() ? STUDIO.borderAccent : STUDIO.border,
                      cursor: "pointer",
                      ...SMOOTH_TRANSITION,
                    }}
                    hoverStyle={{ borderColor: STUDIO.borderStrong }}
                  >
                    <Icon
                      name="layers"
                      size={12}
                      color={transparentBg() ? STUDIO.accentBright : STUDIO.textTertiary}
                    />
                    <Text
                      style={{
                        fontSize: 12,
                        fontWeight: transparentBg() ? "600" : "500",
                        color: transparentBg() ? STUDIO.accentSoftText : STUDIO.textSecondary,
                      }}
                    >
                      {transparentBg() ? t("studio.alphaOn") : t("studio.alphaOff")}
                    </Text>
                  </Button>
                </Field>
              </If>

              <If when={durationOptions().length > 0}>
                <Field label={t("common.duration")}>
                  <ChipGroup
                    options={durationOptions()}
                    value={String(durationSec())}
                    onChange={(v) => durationSec.set(Number(v))}
                  />
                </Field>
              </If>
            </View>
          </View>

          {/* Collapsible References & Cast Drawer */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              paddingTop: 10,
              gap: 10,
            }}
          >
            <Button
              testID="studio-refs-toggle"
              onPress={() => refsManualExpanded.set(!refsExpanded())}
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                paddingHorizontal: 8,
                paddingVertical: 6,
                marginHorizontal: -8,
                borderRadius: 8,
                borderCurve: "continuous",
                cursor: "pointer",
                ...SMOOTH_TRANSITION,
              }}
              hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.035)" }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                <Icon
                  name="paperclip"
                  size={13}
                  color={attachedCount() > 0 ? STUDIO.accentBright : STUDIO.textSecondary}
                />
                <Text
                  style={{
                    fontSize: 12,
                    fontWeight: "600",
                    color: STUDIO.textSecondary,
                  }}
                >
                  {t("studio.refsCast")}
                </Text>
                <If when={attachedCount() > 0}>
                  <Pill label={t("studio.attached", { n: attachedCount() })} tone="accent" />
                </If>
                <If when={attachedCount() === 0 && mode() === "image_edit"}>
                  <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>
                    {t("studio.hintEditImage")}
                  </Text>
                </If>
                <If when={attachedCount() === 0 && mode() === "video_frames"}>
                  <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>
                    {t("studio.hintFrames")}
                  </Text>
                </If>
                <If when={attachedCount() === 0 && mode() === "video_ingredients"}>
                  <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>
                    {t("studio.hintIngredients")}
                  </Text>
                </If>
              </View>
              <Icon
                name={refsExpanded() ? "chevron-down" : "chevron-right"}
                size={14}
                color={STUDIO.textTertiary}
              />
            </Button>

            <If when={refsExpanded()}>
              <View style={{ gap: 10 }}>
                {/* Primary 1-Click Picker + Staged 48×48 Thumbnails */}
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    flexWrap: "wrap",
                    gap: 10,
                  }}
                >
                  <ActionButton
                    label={t("studio.pickImages")}
                    icon="image"
                    size="sm"
                    variant="secondary"
                    loading={props.bridge.busy() === "stage:file"}
                    onPress={() => void pickWithSystem()}
                  />

                  <If when={startAsset()}>
                    {(a) => (
                      <StagedAssetThumb
                        asset={a()}
                        role="Start"
                        onRemove={() => startAsset.set(null)}
                      />
                    )}
                  </If>
                  <If when={endAsset()}>
                    {(a) => (
                      <StagedAssetThumb
                        asset={a()}
                        role="End"
                        onRemove={() => endAsset.set(null)}
                      />
                    )}
                  </If>
                  <Each of={refAssets()} key={(a) => a.token}>
                    {(a) => (
                      <StagedAssetThumb
                        asset={a()}
                        role="Ref"
                        onRemove={() =>
                          refAssets.update((prev) =>
                            prev.filter((x) => x.token !== a().token),
                          )
                        }
                      />
                    )}
                  </Each>
                </View>

                {/* Secondary Local Path Fallback */}
                <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
                  <View style={{ flex: 1 }}>
                    <TextInput
                      testID="studio-stage-path-input"
                      value={refPathInput()}
                      onChange={(v) => refPathInput.set(v)}
                      placeholder="/path/to/reference.png (local file fallback)"
                      minHeight={32}
                      fontSize={12}
                    />
                  </View>
                  <If
                    when={mode() === "video_frames"}
                    else={
                      <ActionButton
                        label="Stage Ref"
                        size="xs"
                        variant="subtle"
                        loading={props.bridge.busy() === "stage:file"}
                        onPress={() => void stagePath("ref")}
                      />
                    }
                  >
                    <ActionButton
                      label="Start Frame"
                      size="xs"
                      variant="subtle"
                      onPress={() => void stagePath("start")}
                    />
                    <ActionButton
                      label="End Frame"
                      size="xs"
                      variant="subtle"
                      onPress={() => void stagePath("end")}
                    />
                  </If>
                </View>

                {/* @Character Cast Selector */}
                <If when={props.bridge.snapshot().characters.length > 0}>
                  <View style={{ gap: 6 }}>
                    <Text
                      style={{
                        fontSize: 11,
                        fontWeight: "600",
                        color: STUDIO.textTertiary,
                      }}
                    >
                      Cast Characters
                    </Text>
                    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                      <Each of={props.bridge.snapshot().characters} key={(c) => c.id}>
                        {(c) => {
                          const on = () => selectedCharIds().includes(c().id);
                          return (
                            <Button
                              selected={on()}
                              onPress={() => toggleCharacter(c().id)}
                              style={{
                                paddingHorizontal: 10,
                                paddingVertical: 5,
                                borderRadius: 8,
                                borderCurve: "continuous",
                                borderWidth: 1,
                                cursor: "pointer",
                                backgroundColor: on()
                                  ? STUDIO.accentTintBg
                                  : "rgba(255, 255, 255, 0.035)",
                                borderColor: on()
                                  ? STUDIO.borderAccent
                                  : STUDIO.borderSubtle,
                                ...SMOOTH_TRANSITION,
                              }}
                              hoverStyle={{
                                backgroundColor: on()
                                  ? STUDIO.accentTintBgStrong
                                  : "rgba(255, 255, 255, 0.07)",
                              }}
                            >
                              <Text
                                style={{
                                  fontSize: 12,
                                  fontWeight: on() ? "600" : "500",
                                  color: on()
                                    ? STUDIO.accentSoftText
                                    : STUDIO.textSecondary,
                                }}
                              >
                                @{c().name}
                              </Text>
                            </Button>
                          );
                        }}
                      </Each>
                    </View>
                  </View>
                </If>
              </View>
            </If>
          </View>

          {/* Footer Action Bar */}
          <View
            style={{
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
              paddingTop: 14,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 12,
            }}
          >
            <View
              style={{
                flex: 1,
                minWidth: 260,
                flexDirection: "row",
                alignItems: "center",
                flexWrap: "wrap",
                gap: 8,
              }}
            >
              <Button
                testID="studio-profile-all"
                selected={targetProfile() === "all"}
                onPress={() => targetProfile.set("all")}
                style={{
                  flexDirection: "row",
                  alignItems: "center",
                  gap: 6,
                  paddingHorizontal: 10,
                  paddingVertical: 5.5,
                  borderRadius: 8,
                  borderCurve: "continuous",
                  borderWidth: 1,
                  cursor: "pointer",
                  backgroundColor:
                    targetProfile() === "all"
                      ? STUDIO.accentTintBg
                      : "rgba(255, 255, 255, 0.035)",
                  borderColor:
                    targetProfile() === "all"
                      ? STUDIO.borderAccent
                      : STUDIO.borderSubtle,
                  ...SMOOTH_TRANSITION,
                }}
                hoverStyle={{
                  backgroundColor:
                    targetProfile() === "all"
                      ? STUDIO.accentTintBgStrong
                      : "rgba(255, 255, 255, 0.07)",
                }}
              >
                <Text
                  style={{
                    fontSize: 12,
                    fontWeight: targetProfile() === "all" ? "600" : "500",
                    color:
                      targetProfile() === "all"
                        ? STUDIO.accentSoftText
                        : STUDIO.textSecondary,
                    ...TABULAR_NUMS,
                  }}
                >
                  {t("studio.allAccounts", { n: props.bridge.snapshot().profiles.length })}
                </Text>
              </Button>

              <Each of={props.bridge.snapshot().profiles} key={(p) => p.id}>
                {(p) => {
                  const active = () => targetProfile() === p().id;
                  const dotColor = () =>
                    p().chrome.state === "running"
                      ? p().chrome.controlMode === "needs_human"
                        ? STUDIO.tones.warn.dot
                        : STUDIO.tones.success.dot
                      : "rgba(255, 255, 255, 0.22)";
                  return (
                    <Button
                      selected={active()}
                      onPress={() => targetProfile.set(p().id)}
                      style={{
                        flexDirection: "row",
                        alignItems: "center",
                        gap: 6,
                        maxWidth: 160,
                        paddingHorizontal: 10,
                        paddingVertical: 5.5,
                        borderRadius: 8,
                        borderCurve: "continuous",
                        borderWidth: 1,
                        cursor: "pointer",
                        backgroundColor: active()
                          ? STUDIO.accentTintBg
                          : "rgba(255, 255, 255, 0.035)",
                        borderColor: active()
                          ? STUDIO.borderAccent
                          : STUDIO.borderSubtle,
                        ...SMOOTH_TRANSITION,
                      }}
                      hoverStyle={{
                        backgroundColor: active()
                          ? STUDIO.accentTintBgStrong
                          : "rgba(255, 255, 255, 0.07)",
                      }}
                    >
                      <View
                        style={{
                          width: 6,
                          height: 6,
                          borderRadius: 3,
                          flexShrink: 0,
                          backgroundColor: dotColor(),
                        }}
                      />
                      <Text
                        style={{
                          fontSize: 12,
                          fontWeight: active() ? "600" : "500",
                          color: active()
                            ? STUDIO.accentSoftText
                            : STUDIO.textSecondary,
                          flexShrink: 1,
                          numberOfLines: 1,
                        }}
                      >
                        {p().name}
                      </Text>
                    </Button>
                  );
                }}
              </Each>

              <If when={props.bridge.snapshot().profiles.length === 0}>
                <ActionButton
                  label="Add Account"
                  icon="plus"
                  size="xs"
                  variant="subtle"
                  onPress={() => props.onNavigate("profiles")}
                />
              </If>

              <If when={targetProfile() === "all" && props.bridge.snapshot().profiles.length > 1}>
                <ChipGroup
                  variant="segmented"
                  options={distributeOptions()}
                  value={distribute()}
                  onChange={(v) => distribute.set(v)}
                />
              </If>
            </View>

            <ActionButton
              testID="studio-generate-btn"
              icon="sparkles"
              variant="primary"
              size="lg"
              shortcut="⌘↩"
              label={
                creditEstimate() > 0
                  ? `${t("studio.generate")} · ${creditEstimate()} ${t("common.cr")}`
                  : t("studio.generate")
              }
              loading={props.bridge.busy() === "jobs:add"}
              onPress={() => void submitPrompt()}
            />
          </View>
        </Card>

        {/* Elevated Turn History Feed */}
        <View style={{ gap: 12 }}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
              <Text
                style={{
                  fontSize: 15,
                  fontWeight: "700",
                  letterSpacing: -0.25,
                  color: STUDIO.textPrimary,
                }}
              >
                {t("studio.turnHistory")}
              </Text>
              <Pill label={String(filteredJobs().length)} tone="neutral" />
            </View>

            <View style={{ width: 240 }}>
              <TextInput
                testID="studio-history-search"
                value={search()}
                onChange={(v) => search.set(v)}
                placeholder={t("studio.filterTurns")}
                minHeight={32}
                fontSize={12.5}
              />
            </View>
          </View>

          <If
            when={filteredJobs().length > 0}
            else={
              <EmptyState
                icon="studio"
                title={t("studio.noTurnsTitle")}
                description={t("studio.noTurnsDesc")}
              />
            }
          >
            <Each of={filteredJobs()} key={(j) => j.id}>
              {(job) => {
                const isRunning = () => job().status === "running";
                return (
                  <Card
                    testID={`studio-turn-${job().id}`}
                    padding={16}
                    style={{
                      gap: 12,
                      ...(isRunning()
                        ? {
                            borderColor: STUDIO.borderAccent,
                            borderLeftWidth: 3,
                            borderLeftColor: STUDIO.accent,
                          }
                        : {}),
                    }}
                  >
                    <View
                      style={{
                        flexDirection: "row",
                        alignItems: "flex-start",
                        justifyContent: "space-between",
                        gap: 14,
                      }}
                    >
                      <View style={{ flex: 1, minWidth: 0, gap: 7 }}>
                        <Text
                          style={{
                            fontSize: 13.5,
                            fontWeight: "600",
                            lineHeight: 19,
                            color: STUDIO.textPrimary,
                          }}
                        >
                          {job().spec.prompt}
                        </Text>
                        <View
                          style={{
                            flexDirection: "row",
                            flexWrap: "wrap",
                            gap: 8,
                            alignItems: "center",
                          }}
                        >
                          <Pill
                            label={
                              isRunning() && job().stage
                                ? stageLabel(job().stage)
                                : job().status === "done"
                                  ? "Completed"
                                  : job().status === "failed"
                                    ? "Failed"
                                    : job().status === "cancelled"
                                      ? "Cancelled"
                                      : job().status === "running"
                                        ? "Running"
                                        : "Queued"
                            }
                            tone={jobStatusTone(job().status)}
                            dot
                            pulse={isRunning()}
                          />
                          <Text
                            style={{
                              fontSize: 11.5,
                              color: STUDIO.textTertiary,
                              ...TABULAR_NUMS,
                            }}
                          >
                            {[
                              modelLabel(job().spec.model),
                              job().spec.aspect,
                              `${job().spec.count}×`,
                              job().profileId
                                ? profileMap().get(job().profileId!) ?? job().profileId!
                                : null,
                              formatTimeAgo(job().createdAt),
                            ]
                              .filter(Boolean)
                              .join(" · ")}
                          </Text>
                        </View>
                      </View>

                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 8,
                          flexShrink: 0,
                        }}
                      >
                        <Text
                          style={{
                            fontSize: 12,
                            fontWeight: "600",
                            color: STUDIO.textSecondary,
                            ...TABULAR_NUMS,
                          }}
                        >
                          {job().charged != null
                            ? `${job().charged} cr`
                            : `~${job().estimate} cr`}
                        </Text>
                        <ActionButton
                          label="Reuse"
                          icon="wand"
                          size="xs"
                          variant="ghost"
                          onPress={() => reuseJob(job())}
                        />
                      </View>
                    </View>

                    {/* Indeterminate Live Progress Bar */}
                    <If when={isRunning()}>
                      <Progress
                        indeterminate
                        accessibilityLabel={`Running ${stageLabel(job().stage)}`}
                        style={{
                          width: "100%",
                          height: 3,
                          borderRadius: 2,
                          overflow: "hidden",
                        }}
                        trackStyle={{
                          width: "100%",
                          height: 3,
                          borderRadius: 2,
                          backgroundColor: "rgba(99, 102, 241, 0.16)",
                        }}
                        indicatorStyle={{
                          width: "42%",
                          height: 3,
                          borderRadius: 2,
                          backgroundColor: STUDIO.accentBright,
                          animationName: "pulse",
                          animationDuration: "1400ms",
                          animationIterationCount: "infinite",
                        }}
                      />
                    </If>

                    <If when={job().error}>
                      {(err) => (
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            gap: 8,
                            paddingHorizontal: 10,
                            paddingVertical: 7,
                            borderRadius: 8,
                            borderCurve: "continuous",
                            backgroundColor: STUDIO.tones.danger.bg,
                            borderWidth: 1,
                            borderColor: STUDIO.tones.danger.border,
                          }}
                        >
                          <Icon name="alert" size={13} color={STUDIO.tones.danger.dot} />
                          <Text
                            style={{
                              flex: 1,
                              fontSize: 12,
                              color: STUDIO.tones.danger.fg,
                              lineHeight: 16,
                            }}
                          >
                            {err()}
                          </Text>
                        </View>
                      )}
                    </If>

                    {/* Completed Media Preview Cards */}
                    <If when={job().outputs.length > 0}>
                      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 12 }}>
                        <Each of={job().outputs} key={(o) => o.id}>
                          {(out) => (
                            <View
                              style={{
                                width: 260,
                                borderRadius: 12,
                                borderCurve: "continuous",
                                overflow: "hidden",
                                backgroundColor: STUDIO.bgSubtle,
                                borderWidth: 1,
                                borderColor: STUDIO.border,
                              }}
                            >
                              {/* 16:9 Media Stage */}
                              <View
                                style={{
                                  width: "100%",
                                  height: 146,
                                  backgroundColor: STUDIO.mediaMat,
                                  position: "relative",
                                }}
                              >
                                <If
                                  when={out().kind === "video"}
                                  else={
                                    <Image
                                      src={fileUrl(out().url)}
                                      style={{
                                        width: "100%",
                                        height: 146,
                                        objectFit: "cover",
                                      }}
                                    />
                                  }
                                >
                                  <Video
                                    src={fileUrl(out().url)}
                                    controls
                                    paused
                                    style={{
                                      width: "100%",
                                      height: 146,
                                      backgroundColor: STUDIO.mediaMat,
                                    }}
                                  />
                                </If>

                                {/* Overlay Type Badge */}
                                <View
                                  style={{
                                    position: "absolute",
                                    top: 8,
                                    left: 8,
                                    flexDirection: "row",
                                    alignItems: "center",
                                    gap: 4,
                                    paddingHorizontal: 7,
                                    paddingVertical: 2.5,
                                    borderRadius: 6,
                                    backgroundColor: "rgba(7, 8, 11, 0.78)",
                                    borderWidth: 1,
                                    borderColor: "rgba(255, 255, 255, 0.12)",
                                  }}
                                >
                                  <Icon
                                    name={out().kind === "video" ? "video" : "image"}
                                    size={10}
                                    color={STUDIO.textPrimary}
                                  />
                                  <Text
                                    style={{
                                      fontSize: 9.5,
                                      fontWeight: "700",
                                      letterSpacing: 0.6,
                                      color: STUDIO.textPrimary,
                                    }}
                                  >
                                    {out().kind === "video" ? "VIDEO" : "IMAGE"}
                                  </Text>
                                </View>
                              </View>

                              {/* Media Meta & Actions */}
                              <View style={{ padding: 10, gap: 8 }}>
                                <Text
                                  style={{
                                    fontSize: 11.5,
                                    fontWeight: "500",
                                    color: STUDIO.textPrimary,
                                    numberOfLines: 1,
                                  }}
                                >
                                  {out().name}
                                </Text>
                                <View
                                  style={{
                                    flexDirection: "row",
                                    flexWrap: "wrap",
                                    gap: 4,
                                    alignItems: "center",
                                  }}
                                >
                                  <If when={props.onInspectOutput}>
                                    <ActionButton
                                      label={out().kind === "video" ? "Edit / Extend" : "Edit"}
                                      icon="edit"
                                      size="xs"
                                      variant="subtle"
                                      onPress={() => props.onInspectOutput?.(out().id, true)}
                                    />
                                  </If>
                                  <ActionButton
                                    label="Finder"
                                    icon="folder"
                                    size="xs"
                                    variant="ghost"
                                    onPress={() => props.bridge.openInFinder(out().url)}
                                  />
                                  <If when={out().kind === "video"}>
                                    <ActionButton
                                      label="Upscale"
                                      size="xs"
                                      variant="ghost"
                                      onPress={() =>
                                        void props.bridge.upscaleOutput(job().id, out().index)
                                      }
                                    />
                                  </If>
                                </View>
                              </View>
                            </View>
                          )}
                        </Each>
                      </View>
                    </If>
                  </Card>
                );
              }}
            </Each>
          </If>
        </View>
      </Scroll>
    </View>
  );
}
