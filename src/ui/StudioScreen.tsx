import { computed, Image, Picker, Scroll, signal, Text, Video, View } from "nsh";
import { Button } from "nsh/base";
import {
  estimateJobCredits,
  IMAGE_ASPECTS,
  kindOfMode,
  MODELS,
  VIDEO_ASPECTS,
  type AssetRecord,
  type FlowDockBridge,
  type FollowUpKind,
  type Job,
  type JobMode,
  type Output,
} from "../bridge";
import {
  ActionButton,
  Card,
  ChipGroup,
  Field,
  fileUrl,
  formatTimeAgo,
  ModalDialog,
  Pill,
  SectionHeader,
  stageLabel,
  TextInput,
  type ChipOption,
  type PillTone,
  type ScreenId,
} from "./primitives";

type ComposerMode = "image" | "video_text" | "video_frames" | "video_ingredients";

const MODE_OPTIONS: readonly ChipOption<ComposerMode>[] = [
  { value: "image", label: "Image", testID: "studio-mode-image" },
  { value: "video_text", label: "Text to Video", testID: "studio-mode-video-text" },
  { value: "video_frames", label: "Frames to Video", testID: "studio-mode-video-frames" },
  { value: "video_ingredients", label: "Ingredients", testID: "studio-mode-video-ingredients" },
];

const COUNT_OPTIONS: readonly ChipOption<string>[] = [
  { value: "1", label: "1x" },
  { value: "2", label: "2x" },
  { value: "3", label: "3x" },
  { value: "4", label: "4x" },
];

const DISTRIBUTE_OPTIONS: readonly ChipOption<"pool" | "each">[] = [
  { value: "pool", label: "Auto Pool" },
  { value: "each", label: "Every Selected Profile" },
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

export function StudioScreen(props: {
  bridge: FlowDockBridge;
  onNavigate: (s: ScreenId) => void;
}) {
  const mode = signal<ComposerMode>("image");
  const model = signal<string>("nano-banana-2.1");
  const aspect = signal<string>("16:9");
  const resolution = signal<string>("360p");
  const durationSec = signal<number>(10);
  const count = signal<number>(1);
  const prompt = signal<string>("");
  const targetProfile = signal<string>("all");
  const distribute = signal<"pool" | "each">("pool");
  const search = signal<string>("");

  // Reference attachments
  const refPathInput = signal<string>("");
  const startAsset = signal<AssetRecord | null>(null);
  const endAsset = signal<AssetRecord | null>(null);
  const refAssets = signal<AssetRecord[]>([]);
  const selectedCharIds = signal<string[]>([]);

  // Follow-up modal state
  const followUpTarget = signal<{ job: Job; output: Output; kind: FollowUpKind } | null>(null);
  const followUpPrompt = signal<string>("");

  const availableModels = computed(() => {
    const k = kindOfMode(mode());
    return MODELS.filter((m) => m.kind === k);
  });

  const activeModel = computed(
    () => availableModels().find((m) => m.id === model()) ?? availableModels()[0],
  );

  const aspectOptions = computed<ChipOption<string>[]>(() => {
    const list = kindOfMode(mode()) === "image" ? IMAGE_ASPECTS : VIDEO_ASPECTS;
    return list.map((a) => ({ value: a, label: a }));
  });

  const modelOptions = computed<ChipOption<string>[]>(() =>
    availableModels().map((m) => ({
      value: m.id,
      label: m.label,
      testID: `studio-model-${m.id}`,
    })),
  );

  const resolutionOptions = computed<ChipOption<string>[]>(() =>
    activeModel().resolutions.map((r) => ({ value: r, label: r })),
  );

  const durationOptions = computed<ChipOption<string>[]>(() =>
    activeModel().durations.map((d) => ({ value: String(d), label: `${d}s` })),
  );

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
    const mult =
      distribute() === "each" ? Math.max(1, selectedProfileIds().length) : 1;
    return perJob * mult;
  });

  const handleModeChange = (next: ComposerMode) => {
    mode.set(next);
    const k = kindOfMode(next);
    const models = MODELS.filter((m) => m.kind === k);
    if (!models.some((m) => m.id === model())) {
      const first = models[0];
      model.set(first.id);
      if (first.resolutions.length > 0) resolution.set(first.resolutions[0]);
      if (first.defaultDuration) durationSec.set(first.defaultDuration);
    }
    const aspects = k === "image" ? IMAGE_ASPECTS : VIDEO_ASPECTS;
    if (!(aspects as readonly string[]).includes(aspect())) {
      aspect.set(aspects[0]);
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
    try {
      const picked = await Picker.pickImages({ multiple: mode() !== "video_frames", limit: 6 });
      if (picked.length === 0) return;
      props.bridge.notify(
        "info",
        `Selected ${picked.map((p) => p.file.name).join(", ")}. Enter full path to stage into FlowDock assets.`,
      );
    } catch {
      props.bridge.notify("info", "Enter a local file path below to stage reference media.");
    }
  };

  const toggleCharacter = (id: string) => {
    selectedCharIds.update((prev) =>
      prev.includes(id) ? prev.filter((c) => c !== id) : [...prev, id],
    );
  };

  const submitPrompt = async () => {
    const lines = prompt()
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l.length > 0 && !l.startsWith("#"));
    if (lines.length === 0) {
      props.bridge.notify("error", "Enter a prompt before generating.");
      return;
    }
    const pids = selectedProfileIds();
    if (pids.length === 0) {
      props.bridge.notify("error", "Create at least one profile before enqueuing jobs.");
      return;
    }
    const m = activeModel();
    const jobMode: JobMode = mode();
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
        prompts: lines,
        profileIds: pids,
        distribute: distribute(),
        origin: lines.length > 1 ? "batch" : "studio",
      });
      prompt.set("");
      props.bridge.notify("ok", `Enqueued ${created.length} job${created.length === 1 ? "" : "s"}`);
    } catch {
      // handled by bridge toast
    }
  };

  const submitFollowUp = async () => {
    const target = followUpTarget();
    if (!target) return;
    const text = followUpPrompt().trim();
    if (!text) {
      props.bridge.notify("error", "Enter a follow-up prompt.");
      return;
    }
    try {
      await props.bridge.followUpOutput(target.job.id, target.output.index, target.kind, text);
      followUpTarget.set(null);
      followUpPrompt.set("");
      props.bridge.notify("ok", `Queued ${target.kind} job`);
    } catch {
      // handled
    }
  };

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
    <View testID="screen-studio" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        <SectionHeader
          title="Studio"
          subtitle="Compose prompts, configure models & references, and review recent generation turns."
          actions={
            <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
              <ActionButton
                label="View Queue"
                size="sm"
                variant="secondary"
                onPress={() => props.onNavigate("queue")}
              />
              <If when={props.bridge.snapshot().profiles.length === 0}>
                <ActionButton
                  label="Add Profile"
                  size="sm"
                  variant="primary"
                  onPress={() => props.onNavigate("profiles")}
                />
              </If>
            </View>
          }
        />

        {/* Composer Card */}
        <Card testID="studio-composer" style={{ gap: 14 }}>
          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
            <ChipGroup options={MODE_OPTIONS} value={mode()} onChange={handleModeChange} />
            <Pill
              testID="studio-credit-estimate"
              label={
                creditEstimate() === 0
                  ? "Est. 0 credits"
                  : `Est. ${creditEstimate()} credits`
              }
              tone={creditEstimate() > 0 ? "accent" : "success"}
            />
          </View>

          <Field
            label="Prompt"
            hint="One prompt per line for batch generation. Prefix comments with #."
          >
            <TextInput
              testID="studio-prompt-input"
              value={prompt()}
              onChange={(v) => prompt.set(v)}
              placeholder="Describe the image or video you want Google Flow to generate..."
              multiline
              minHeight={84}
            />
          </Field>

          {/* Model & Aspect */}
          <View style={{ gap: 10 }}>
            <Field label={`Model — ${activeModel().blurb}`}>
              <ChipGroup
                options={modelOptions()}
                value={activeModel().id}
                onChange={handleModelChange}
              />
            </Field>

            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 16 }}>
              <Field label="Aspect Ratio">
                <ChipGroup
                  options={aspectOptions()}
                  value={aspect()}
                  onChange={(v) => aspect.set(v)}
                />
              </Field>

              <Field label="Outputs">
                <ChipGroup
                  options={COUNT_OPTIONS}
                  value={String(count())}
                  onChange={(v) => count.set(Number(v))}
                />
              </Field>

              <If when={resolutionOptions().length > 0}>
                <Field label="Resolution">
                  <ChipGroup
                    options={resolutionOptions()}
                    value={resolution()}
                    onChange={(v) => resolution.set(v)}
                  />
                </Field>
              </If>

              <If when={durationOptions().length > 0}>
                <Field label="Duration">
                  <ChipGroup
                    options={durationOptions()}
                    value={String(durationSec())}
                    onChange={(v) => durationSec.set(Number(v))}
                  />
                </Field>
              </If>
            </View>
          </View>

          {/* Reference Attachments & Characters */}
          <View class="border-t border-border" style={{ paddingTop: 12, gap: 10 }}>
            <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
              <Text class="text-foreground" style={{ fontSize: 12, fontWeight: "600" }}>
                References & Attachments
              </Text>
              <ActionButton
                label="Pick Images"
                size="sm"
                variant="ghost"
                onPress={() => void pickWithSystem()}
              />
            </View>

            <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
              <View style={{ flex: 1 }}>
                <TextInput
                  testID="studio-stage-path-input"
                  value={refPathInput()}
                  onChange={(v) => refPathInput.set(v)}
                  placeholder="/path/to/reference.png (local file to stage)"
                />
              </View>
              <If
                when={mode() === "video_frames"}
                else={
                  <ActionButton
                    label="Stage Ref"
                    size="sm"
                    variant="secondary"
                    loading={props.bridge.busy() === "stage:file"}
                    onPress={() => void stagePath("ref")}
                  />
                }
              >
                <ActionButton
                  label="Set Start Frame"
                  size="sm"
                  variant="secondary"
                  onPress={() => void stagePath("start")}
                />
                <ActionButton
                  label="Set End Frame"
                  size="sm"
                  variant="secondary"
                  onPress={() => void stagePath("end")}
                />
              </If>
            </View>

            {/* Staged chips */}
            <If when={startAsset() || endAsset() || refAssets().length > 0}>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                <If when={startAsset()}>
                  {(a) => (
                    <ActionButton
                      label={`Start: ${a().name} ✕`}
                      size="sm"
                      variant="secondary"
                      onPress={() => startAsset.set(null)}
                    />
                  )}
                </If>
                <If when={endAsset()}>
                  {(a) => (
                    <ActionButton
                      label={`End: ${a().name} ✕`}
                      size="sm"
                      variant="secondary"
                      onPress={() => endAsset.set(null)}
                    />
                  )}
                </If>
                <Each of={refAssets()} key={(a) => a.token}>
                  {(a) => (
                    <ActionButton
                      label={`${a().name} ✕`}
                      size="sm"
                      variant="secondary"
                      onPress={() =>
                        refAssets.update((prev) => prev.filter((x) => x.token !== a().token))
                      }
                    />
                  )}
                </Each>
              </View>
            </If>

            {/* Character pills if characters exist */}
            <If when={props.bridge.snapshot().characters.length > 0}>
              <View style={{ gap: 6 }}>
                <Text class="text-muted-foreground" style={{ fontSize: 11, fontWeight: "600" }}>
                  Attach Characters
                </Text>
                <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                  <Each of={props.bridge.snapshot().characters} key={(c) => c.id}>
                    {(c) => {
                      const on = () => selectedCharIds().includes(c().id);
                      return (
                        <Button
                          onPress={() => toggleCharacter(c().id)}
                          class={`px-2.5 py-1 rounded-md border ${
                            on() ? "bg-primary border-primary" : "bg-secondary border-border"
                          }`}
                        >
                          <Text
                            class={on() ? "text-primary-foreground" : "text-secondary-foreground"}
                            style={{ fontSize: 12 }}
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

          {/* Target Profile + Submit */}
          <View
            class="border-t border-border"
            style={{
              paddingTop: 12,
              flexDirection: "row",
              alignItems: "flex-end",
              justifyContent: "space-between",
              flexWrap: "wrap",
              gap: 12,
            }}
          >
            <View style={{ flex: 1, minWidth: 240, gap: 8 }}>
              <Field label="Target Profile">
                <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                  <Button
                    testID="studio-profile-all"
                    onPress={() => targetProfile.set("all")}
                    class={`px-2.5 py-1 rounded-md border ${
                      targetProfile() === "all"
                        ? "bg-primary border-primary"
                        : "bg-secondary border-border"
                    }`}
                  >
                    <Text
                      class={
                        targetProfile() === "all"
                          ? "text-primary-foreground"
                          : "text-secondary-foreground"
                      }
                      style={{ fontSize: 12, fontWeight: "600" }}
                    >
                      All Profiles ({props.bridge.snapshot().profiles.length})
                    </Text>
                  </Button>
                  <Each of={props.bridge.snapshot().profiles} key={(p) => p.id}>
                    {(p) => {
                      const active = () => targetProfile() === p().id;
                      return (
                        <Button
                          onPress={() => targetProfile.set(p().id)}
                          class={`px-2.5 py-1 rounded-md border ${
                            active() ? "bg-primary border-primary" : "bg-secondary border-border"
                          }`}
                        >
                          <Text
                            class={
                              active() ? "text-primary-foreground" : "text-secondary-foreground"
                            }
                            style={{ fontSize: 12 }}
                          >
                            {p().name}
                          </Text>
                        </Button>
                      );
                    }}
                  </Each>
                </View>
              </Field>
              <If when={targetProfile() === "all" && props.bridge.snapshot().profiles.length > 1}>
                <ChipGroup
                  options={DISTRIBUTE_OPTIONS}
                  value={distribute()}
                  onChange={(v) => distribute.set(v)}
                />
              </If>
            </View>

            <ActionButton
              testID="studio-generate-btn"
              label={
                creditEstimate() > 0
                  ? `Generate (${creditEstimate()} cr)`
                  : "Generate"
              }
              variant="primary"
              loading={props.bridge.busy() === "jobs:add"}
              onPress={() => void submitPrompt()}
            />
          </View>
        </Card>

        {/* Turn History */}
        <View style={{ gap: 10 }}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <Text class="text-foreground" style={{ fontSize: 16, fontWeight: "700" }}>
              Turn History ({filteredJobs().length})
            </Text>
            <View style={{ width: 240 }}>
              <TextInput
                testID="studio-history-search"
                value={search()}
                onChange={(v) => search.set(v)}
                placeholder="Filter prompts or models..."
              />
            </View>
          </View>

          <If
            when={filteredJobs().length > 0}
            else={
              <Card style={{ alignItems: "center", paddingVertical: 32, gap: 6 }}>
                <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "600" }}>
                  No generations yet
                </Text>
                <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                  Enter a prompt above and click Generate to start a Flow turn.
                </Text>
              </Card>
            }
          >
            <Each of={filteredJobs()} key={(j) => j.id}>
              {(job) => (
                <Card testID={`studio-turn-${job().id}`} style={{ gap: 10 }}>
                  <View
                    style={{
                      flexDirection: "row",
                      alignItems: "flex-start",
                      justifyContent: "space-between",
                      gap: 12,
                    }}
                  >
                    <View style={{ flex: 1, gap: 4 }}>
                      <Text class="text-foreground" style={{ fontSize: 14, fontWeight: "600" }}>
                        {job().spec.prompt}
                      </Text>
                      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6, alignItems: "center" }}>
                        <Pill label={job().status.toUpperCase()} tone={jobStatusTone(job().status)} />
                        <If when={job().status === "running" && job().stage}>
                          <Pill label={stageLabel(job().stage)} tone="accent" />
                        </If>
                        <Pill label={job().spec.model} tone="neutral" />
                        <Pill label={job().spec.aspect} tone="neutral" />
                        <Pill label={`${job().spec.count}x`} tone="neutral" />
                        <If when={job().profileId}>
                          {(pid) => (
                            <Pill
                              label={profileMap().get(pid()) ?? pid()}
                              tone="neutral"
                            />
                          )}
                        </If>
                        <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                          {formatTimeAgo(job().createdAt)}
                        </Text>
                      </View>
                    </View>
                    <Text class="text-muted-foreground" style={{ fontSize: 12, fontWeight: "600" }}>
                      {job().charged != null
                        ? `${job().charged} cr`
                        : `~${job().estimate} cr`}
                    </Text>
                  </View>

                  <If when={job().error}>
                    {(err) => (
                      <Text style={{ color: "#D70015", fontSize: 12 }}>{err()}</Text>
                    )}
                  </If>

                  <If when={job().outputs.length > 0}>
                    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 10 }}>
                      <Each of={job().outputs} key={(o) => o.id}>
                        {(out) => (
                          <View
                            class="bg-muted border border-border rounded-lg p-2"
                            style={{ width: 220, gap: 6 }}
                          >
                            <If
                              when={out().kind === "video"}
                              else={
                                <Image
                                  src={fileUrl(out().url)}
                                  style={{
                                    width: "100%",
                                    height: 124,
                                    borderRadius: 6,
                                    backgroundColor: "#00000022",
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
                                  height: 124,
                                  borderRadius: 6,
                                  backgroundColor: "#000000",
                                }}
                              />
                            </If>
                            <Text
                              class="text-foreground"
                              style={{ fontSize: 11, fontWeight: "500", numberOfLines: 1 }}
                            >
                              {out().name}
                            </Text>
                            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 4 }}>
                              <ActionButton
                                label="Finder"
                                size="sm"
                                variant="ghost"
                                onPress={() => props.bridge.openInFinder(out().url)}
                              />
                              <If when={out().kind === "video"}>
                                <ActionButton
                                  label="Extend"
                                  size="sm"
                                  variant="secondary"
                                  onPress={() => {
                                    followUpPrompt.set("");
                                    followUpTarget.set({
                                      job: job(),
                                      output: out(),
                                      kind: "extend",
                                    });
                                  }}
                                />
                                <ActionButton
                                  label="Edit"
                                  size="sm"
                                  variant="secondary"
                                  onPress={() => {
                                    followUpPrompt.set("");
                                    followUpTarget.set({
                                      job: job(),
                                      output: out(),
                                      kind: "edit",
                                    });
                                  }}
                                />
                                <ActionButton
                                  label="Upscale"
                                  size="sm"
                                  variant="secondary"
                                  onPress={() =>
                                    void props.bridge.upscaleOutput(job().id, out().index)
                                  }
                                />
                              </If>
                            </View>
                          </View>
                        )}
                      </Each>
                    </View>
                  </If>
                </Card>
              )}
            </Each>
          </If>
        </View>
      </Scroll>

      {/* Follow-up (Extend / Edit) Modal */}
      <ModalDialog
        open={followUpTarget() !== null}
        title={
          followUpTarget()?.kind === "extend" ? "Extend Video (+4s)" : "Edit Video"
        }
        subtitle={followUpTarget()?.output.name}
        onClose={() => followUpTarget.set(null)}
        footer={
          <View style={{ flexDirection: "row", gap: 8 }}>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => followUpTarget.set(null)}
            />
            <ActionButton
              label={followUpTarget()?.kind === "extend" ? "Queue Extend" : "Queue Edit"}
              variant="primary"
              onPress={() => void submitFollowUp()}
            />
          </View>
        }
      >
        <Field label="Follow-up Prompt">
          <TextInput
            value={followUpPrompt()}
            onChange={(v) => followUpPrompt.set(v)}
            placeholder="Describe how to continue or modify the video..."
            multiline
            minHeight={80}
          />
        </Field>
      </ModalDialog>
    </View>
  );
}
