import { computed, Image, Picker, Scroll, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import {
  VOICES,
  type AssetRecord,
  type Character,
  type FlowDockBridge,
  type VoiceChoice,
} from "../bridge";
import { Icon } from "./icons";
import {
  ActionButton,
  AvatarBadge,
  Card,
  ChipGroup,
  EmptyState,
  Field,
  fileUrl,
  ModalDialog,
  Pill,
  TextInput,
  type ChipOption,
} from "./primitives";
import { MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

type VoiceFilter = "all" | "female" | "male" | "neutral";

const VOICE_FILTER_OPTIONS: readonly ChipOption<VoiceFilter>[] = [
  { value: "all", label: "All (30)" },
  { value: "female", label: "Female" },
  { value: "male", label: "Male" },
  { value: "neutral", label: "Neutral" },
];

function voiceSummary(v: VoiceChoice): string {
  if (v.kind === "auto") return "Auto voice";
  if (v.kind === "preset") return `Voice · ${v.preset}`;
  return `Custom · ${v.base}`;
}

export function CharactersScreen(props: { bridge: FlowDockBridge }) {
  // Editor modal state
  const modalOpen = signal<boolean>(false);
  const editingId = signal<string | null>(null);
  const name = signal<string>("");
  const personality = signal<string>("");
  const portraitToken = signal<string>("");
  const portraitPath = signal<string>("");
  const bodyToken = signal<string>("");
  const bodyPath = signal<string>("");
  const voiceMode = signal<"auto" | "preset">("auto");
  const voicePreset = signal<string>("Zephyr");
  const voiceFilter = signal<VoiceFilter>("all");

  // Local cache of token -> localPath from staged assets in this session
  const stagedPaths = signal<Record<string, string>>({});

  // Sync selection state
  const syncCharIds = signal<string[]>([]);
  const syncProfileIds = signal<string[]>([]);

  const characters = computed(() => props.bridge.snapshot().characters);
  const hasCharacters = computed(() => characters().length > 0);
  const canSync = computed(
    () => syncCharIds().length > 0 && syncProfileIds().length > 0,
  );

  const filteredVoices = computed(() => {
    const f = voiceFilter();
    if (f === "all") return VOICES;
    return VOICES.filter((v) => v.gender === f);
  });

  const resolveAssetUrl = (
    token: string | null | undefined,
    resolvedPath?: string | null,
  ): string | null => {
    if (resolvedPath) return fileUrl(resolvedPath);
    if (!token) return null;
    const cached = stagedPaths()[token];
    if (cached) return fileUrl(cached);
    const snapWithAssets = props.bridge.snapshot() as { assets?: AssetRecord[] };
    const found = snapWithAssets.assets?.find((a) => a.token === token);
    if (found?.localPath) return fileUrl(found.localPath);
    if (
      token.startsWith("file://") ||
      token.startsWith("http://") ||
      token.startsWith("https://") ||
      token.startsWith("/")
    ) {
      return fileUrl(token);
    }
    return null;
  };

  const openCreate = () => {
    editingId.set(null);
    name.set("");
    personality.set("");
    portraitToken.set("");
    portraitPath.set("");
    bodyToken.set("");
    bodyPath.set("");
    voiceMode.set("auto");
    voicePreset.set("Zephyr");
    voiceFilter.set("all");
    modalOpen.set(true);
  };

  const openEdit = (ch: Character) => {
    editingId.set(ch.id);
    name.set(ch.name);
    personality.set(ch.personality);
    portraitToken.set(ch.portraitToken);
    portraitPath.set("");
    bodyToken.set(ch.bodyToken ?? "");
    bodyPath.set("");
    if (ch.voice.kind === "preset") {
      voiceMode.set("preset");
      voicePreset.set(ch.voice.preset);
    } else {
      voiceMode.set("auto");
    }
    voiceFilter.set("all");
    modalOpen.set(true);
  };

  const stageAsset = async (slot: "portrait" | "body") => {
    const path = (slot === "portrait" ? portraitPath() : bodyPath()).trim();
    if (!path) {
      props.bridge.notify("info", "Enter a local image path to stage.");
      return;
    }
    try {
      const asset = await props.bridge.stageFile(path);
      stagedPaths.update((prev) => ({ ...prev, [asset.token]: asset.localPath }));
      if (slot === "portrait") {
        portraitToken.set(asset.token);
        portraitPath.set("");
      } else {
        bodyToken.set(asset.token);
        bodyPath.set("");
      }
      props.bridge.notify("ok", `Staged ${asset.name}`);
    } catch {
      // handled
    }
  };

  const pickPortrait = async () => {
    try {
      const picked = await Picker.pickImages({ multiple: false, limit: 1 });
      if (picked.length > 0) {
        const asset = await props.bridge.stagePickedFile(picked[0].file);
        stagedPaths.update((prev) => ({ ...prev, [asset.token]: asset.localPath }));
        portraitToken.set(asset.token);
        portraitPath.set("");
        props.bridge.notify("ok", `Staged portrait "${asset.name}"`);
      }
    } catch {
      props.bridge.notify("info", "Enter a local portrait image path below to stage.");
    }
  };

  const pickBody = async () => {
    try {
      const picked = await Picker.pickImages({ multiple: false, limit: 1 });
      if (picked.length > 0) {
        const asset = await props.bridge.stagePickedFile(picked[0].file);
        stagedPaths.update((prev) => ({ ...prev, [asset.token]: asset.localPath }));
        bodyToken.set(asset.token);
        bodyPath.set("");
        props.bridge.notify("ok", `Staged body reference "${asset.name}"`);
      }
    } catch {
      props.bridge.notify("info", "Enter a local full-body image path below to stage.");
    }
  };

  const saveCharacter = async () => {
    const cleanName = name().trim();
    if (!cleanName) {
      props.bridge.notify("error", "Character name is required.");
      return;
    }
    const pToken = portraitToken().trim();
    if (!pToken) {
      props.bridge.notify("error", "Pick or stage a portrait image first.");
      return;
    }
    const voice: VoiceChoice =
      voiceMode() === "preset"
        ? { kind: "preset", preset: voicePreset() }
        : { kind: "auto" };

    try {
      await props.bridge.saveCharacter(
        {
          name: cleanName,
          personality: personality().trim(),
          portrait: pToken,
          body: bodyToken().trim() || null,
          voice,
        },
        editingId() ?? undefined,
      );
      modalOpen.set(false);
      props.bridge.notify("ok", `Saved character "${cleanName}"`);
    } catch {
      // handled
    }
  };

  const toggleSyncChar = (id: string) => {
    syncCharIds.update((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  const toggleSyncProfile = (id: string) => {
    syncProfileIds.update((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  const runSync = async () => {
    const cids = syncCharIds();
    const pids = syncProfileIds();
    if (cids.length === 0 || pids.length === 0) return;
    try {
      const jobs = await props.bridge.syncCharacters(cids, pids);
      props.bridge.notify(
        "ok",
        `Queued ${jobs.length} character sync job${jobs.length === 1 ? "" : "s"}`,
      );
    } catch {
      // handled
    }
  };

  return (
    <View testID="screen-characters" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        {/* Clean 1-line bar (no duplicate giant Characters title) */}
        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
          }}
        >
          <Text style={{ fontSize: 12.5, color: STUDIO.textSecondary, flex: 1 }}>
            Build a shared cast with portrait references & 30 Google Flow voice presets, then sync across profiles.
          </Text>
          <ActionButton
            testID="characters-add-btn"
            label="New Character"
            icon="plus"
            size="sm"
            variant={hasCharacters() ? "primary" : "secondary"}
            onPress={openCreate}
          />
        </View>

        {/* Shared Characters Grid */}
        <If
          when={hasCharacters()}
          else={
            <EmptyState
              icon="characters"
              title="No shared characters yet"
              description="Create reusable characters with portrait references and Flow voice presets, then mention them in Studio prompts with @Name."
              action={
                <ActionButton
                  label="Create Character"
                  icon="plus"
                  size="sm"
                  variant="primary"
                  onPress={openCreate}
                />
              }
            />
          }
        >
          <View
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fill, minmax(300px, 1fr))",
              gap: 14,
            }}
          >
            <Each of={characters()} key={(c) => c.id}>
              {(ch, idx) => {
                const selectedForSync = () => syncCharIds().includes(ch().id);
                const portraitUrl = () => resolveAssetUrl(ch().portraitToken, ch().portraitPath);

                return (
                  <Card
                    testID={`character-card-${ch().id}`}
                    padding={16}
                    style={{
                      gap: 12,
                      borderColor: selectedForSync() ? STUDIO.borderAccent : STUDIO.border,
                      backgroundColor: selectedForSync()
                        ? STUDIO.surfaceRaised
                        : STUDIO.surface,
                      boxShadow: selectedForSync()
                        ? "0 0 0 1px rgba(110, 114, 243, 0.2), 0 10px 26px rgba(0, 0, 0, 0.32)"
                        : STUDIO.cardShadow,
                      ...SMOOTH_TRANSITION,
                    }}
                  >
                    {/* Character Header with 48x48 Portrait Thumbnail or AvatarBadge */}
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
                      <If
                        when={portraitUrl()}
                        else={<AvatarBadge index={idx()} name={ch().name} size={48} />}
                      >
                        {(url) => (
                          <View
                            style={{
                              width: 48,
                              height: 48,
                              borderRadius: 11,
                              borderCurve: "continuous",
                              overflow: "hidden",
                              borderWidth: 1,
                              borderColor: STUDIO.borderStrong,
                              backgroundColor: STUDIO.mediaMat,
                              flexShrink: 0,
                            }}
                          >
                            <Image
                              src={url()}
                              style={{ width: 48, height: 48, objectFit: "cover" }}
                            />
                          </View>
                        )}
                      </If>

                      <View style={{ flex: 1, minWidth: 0, gap: 5 }}>
                        <View style={{ flexDirection: "row", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                          <View
                            style={{
                              paddingHorizontal: 7,
                              paddingVertical: 2,
                              borderRadius: 6,
                              backgroundColor: STUDIO.accentTintBg,
                              borderWidth: 1,
                              borderColor: STUDIO.borderAccent,
                            }}
                          >
                            <Text
                              style={{
                                fontSize: 12.5,
                                fontWeight: "700",
                                color: STUDIO.accentSoftText,
                                numberOfLines: 1,
                              }}
                            >
                              @{ch().name}
                            </Text>
                          </View>
                        </View>
                        <View style={{ flexDirection: "row", alignItems: "center", gap: 5, flexWrap: "wrap" }}>
                          <Pill label={voiceSummary(ch().voice)} tone="neutral" />
                          <If when={ch().bodyToken}>
                            <Pill label="+ Full-body" tone="accent" />
                          </If>
                        </View>
                      </View>
                    </View>

                    {/* Personality Summary */}
                    <Text
                      style={{
                        fontSize: 12.5,
                        color: ch().personality ? STUDIO.textSecondary : STUDIO.textTertiary,
                        lineHeight: 18,
                        numberOfLines: 3,
                        minHeight: 36,
                      }}
                    >
                      {ch().personality || "No personality or visual direction notes yet."}
                    </Text>

                    {/* Card Footer */}
                    <View
                      style={{
                        borderTopWidth: 1,
                        borderTopColor: STUDIO.borderSubtle,
                        paddingTop: 10,
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 6,
                      }}
                    >
                      <ActionButton
                        label={selectedForSync() ? "Selected" : "Select for Sync"}
                        icon={selectedForSync() ? "check" : "plus"}
                        size="xs"
                        variant={selectedForSync() ? "primary" : "secondary"}
                        onPress={() => toggleSyncChar(ch().id)}
                      />
                      <View style={{ flexDirection: "row", gap: 4 }}>
                        <ActionButton
                          label="Edit"
                          icon="edit"
                          size="xs"
                          variant="ghost"
                          onPress={() => openEdit(ch())}
                        />
                        <ActionButton
                          label="Delete"
                          icon="trash"
                          size="xs"
                          variant="ghost"
                          onPress={() => void props.bridge.deleteCharacter(ch().id)}
                        />
                      </View>
                    </View>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>

        {/* Sync to Profiles Panel — hidden completely when 0 characters */}
        <If when={hasCharacters()}>
          <Card testID="characters-sync-panel" style={{ gap: 14 }}>
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                flexWrap: "wrap",
                gap: 10,
              }}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1 }}>
                <View
                  style={{
                    width: 32,
                    height: 32,
                    borderRadius: 9,
                    borderCurve: "continuous",
                    backgroundColor: STUDIO.accentTintBg,
                    borderWidth: 1,
                    borderColor: STUDIO.borderAccent,
                    alignItems: "center",
                    justifyContent: "center",
                    flexShrink: 0,
                  }}
                >
                  <Icon name="refresh" size={15} color={STUDIO.accentBright} />
                </View>
                <View style={{ flex: 1, gap: 2 }}>
                  <Text style={{ fontSize: 14.5, fontWeight: "700", color: STUDIO.textPrimary }}>
                    Sync Characters to Profiles
                  </Text>
                  <Text style={{ fontSize: 12, color: STUDIO.textSecondary }}>
                    Select characters above and target profiles below to queue background sync jobs.
                  </Text>
                </View>
              </View>

              <Pill
                label={`${syncCharIds().length} char → ${syncProfileIds().length} profile${syncProfileIds().length === 1 ? "" : "s"}`}
                tone={canSync() ? "accent" : "neutral"}
              />
            </View>

            <If
              when={props.bridge.snapshot().profiles.length > 0}
              else={
                <View
                  style={{
                    padding: 12,
                    borderRadius: 10,
                    backgroundColor: STUDIO.inputBg,
                    borderWidth: 1,
                    borderColor: STUDIO.borderSubtle,
                  }}
                >
                  <Text style={{ fontSize: 12, color: STUDIO.textTertiary }}>
                    No profiles available yet. Add a profile first to enable character syncing.
                  </Text>
                </View>
              }
            >
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
                <Each of={props.bridge.snapshot().profiles} key={(p) => p.id}>
                  {(p) => {
                    const active = () => syncProfileIds().includes(p().id);
                    return (
                      <Button
                        onPress={() => toggleSyncProfile(p().id)}
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 7,
                          paddingHorizontal: 10,
                          paddingVertical: 6,
                          borderRadius: 9,
                          borderCurve: "continuous",
                          backgroundColor: active() ? STUDIO.accentTintBg : STUDIO.inputBg,
                          borderWidth: 1,
                          borderColor: active() ? STUDIO.borderAccent : STUDIO.border,
                          cursor: "pointer",
                          ...SMOOTH_TRANSITION,
                        }}
                        hoverStyle={{
                          backgroundColor: active()
                            ? STUDIO.accentTintBgStrong
                            : STUDIO.surfaceRaised,
                          borderColor: active() ? STUDIO.borderAccent : STUDIO.borderStrong,
                        }}
                      >
                        <AvatarBadge index={p().avatar} name={p().name} size={20} />
                        <Text
                          style={{
                            fontSize: 12,
                            fontWeight: active() ? "600" : "500",
                            color: active() ? STUDIO.accentSoftText : STUDIO.textSecondary,
                          }}
                        >
                          {p().name}
                        </Text>
                        <If when={active()}>
                          <Icon name="check" size={12} color={STUDIO.accentBright} />
                        </If>
                      </Button>
                    );
                  }}
                </Each>
              </View>
            </If>

            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                justifyContent: "space-between",
                flexWrap: "wrap",
                gap: 10,
                paddingTop: 10,
                borderTopWidth: 1,
                borderTopColor: STUDIO.borderSubtle,
              }}
            >
              <Text style={{ fontSize: 12, color: STUDIO.textSecondary, ...TABULAR_NUMS }}>
                Selected: {syncCharIds().length} character(s) → {syncProfileIds().length} profile(s)
              </Text>
              <ActionButton
                testID="characters-sync-btn"
                label="Sync to Profiles"
                icon="refresh"
                size="sm"
                variant={canSync() ? "primary" : "secondary"}
                disabled={!canSync()}
                loading={props.bridge.busy() === "char:sync"}
                onPress={() => void runSync()}
              />
            </View>
          </Card>
        </If>
      </Scroll>

      {/* Create / Edit Character Modal */}
      <ModalDialog
        testID="character-modal"
        open={modalOpen()}
        title={editingId() ? "Edit Character" : "New Character"}
        subtitle="Configure identity, staged portrait reference, and one of Google Flow's 30 preset voices."
        onClose={() => modalOpen.set(false)}
        width={620}
        footer={
          <View style={{ flexDirection: "row", gap: 8 }}>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => modalOpen.set(false)}
            />
            <ActionButton
              testID="character-save-btn"
              label="Save Character"
              icon="check"
              variant="primary"
              loading={props.bridge.busy() === "char:save"}
              onPress={() => void saveCharacter()}
            />
          </View>
        }
      >
        <Scroll style={{ maxHeight: 470 }} contentStyle={{ gap: 14 }}>
          <Field label="Character Name" hint="Mentioned in prompts as @Name">
            <TextInput
              testID="character-name-input"
              value={name()}
              onChange={(v) => name.set(v)}
              placeholder="e.g. Mira Chen"
            />
          </Field>

          <Field label="Personality / Visual Notes">
            <TextInput
              value={personality()}
              onChange={(v) => personality.set(v)}
              placeholder="Warm, energetic host wearing a navy jacket…"
              multiline
              minHeight={68}
            />
          </Field>

          <Field
            label="Portrait Reference"
            hint="Pick an image directly from Finder, or paste a local path / existing asset token below."
          >
            <View style={{ gap: 10 }}>
              {/* 1-Click Pick + Live Thumbnail Preview */}
              <View style={{ flexDirection: "row", alignItems: "center", gap: 12 }}>
                <View
                  style={{
                    width: 56,
                    height: 56,
                    borderRadius: 12,
                    borderCurve: "continuous",
                    overflow: "hidden",
                    backgroundColor: STUDIO.mediaMat,
                    borderWidth: 1,
                    borderColor: portraitToken() ? STUDIO.borderStrong : STUDIO.border,
                    alignItems: "center",
                    justifyContent: "center",
                    flexShrink: 0,
                  }}
                >
                  <If
                    when={resolveAssetUrl(portraitToken())}
                    else={
                      <Icon
                        name={portraitToken() ? "check" : "image"}
                        size={18}
                        color={
                          portraitToken() ? STUDIO.tones.success.dot : STUDIO.textTertiary
                        }
                      />
                    }
                  >
                    {(url) => (
                      <Image
                        src={url()}
                        style={{ width: 56, height: 56, objectFit: "cover" }}
                      />
                    )}
                  </If>
                </View>

                <View style={{ flex: 1, gap: 6 }}>
                  <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <ActionButton
                      label={portraitToken() ? "Replace Portrait" : "Pick Portrait Image"}
                      icon="paperclip"
                      size="sm"
                      variant="secondary"
                      loading={props.bridge.busy() === "stage:file"}
                      onPress={() => void pickPortrait()}
                    />
                    <If when={portraitToken()}>
                      <Pill label="Staged" tone="success" dot />
                    </If>
                  </View>
                  <Text style={{ fontSize: 11, color: STUDIO.textTertiary }}>
                    PNG, JPEG, or WebP portrait image staged into FlowDock assets.
                  </Text>
                </View>
              </View>

              {/* Subtle Path & Token Fallback */}
              <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
                <View style={{ flex: 1 }}>
                  <TextInput
                    value={portraitPath()}
                    onChange={(v) => portraitPath.set(v)}
                    placeholder="Or paste local path: /path/to/portrait.png"
                    fontSize={12}
                    minHeight={32}
                  />
                </View>
                <ActionButton
                  label="Stage Path"
                  size="xs"
                  variant="ghost"
                  onPress={() => void stageAsset("portrait")}
                />
              </View>
              <TextInput
                testID="character-portrait-token-input"
                value={portraitToken()}
                onChange={(v) => portraitToken.set(v)}
                placeholder="Staged portrait token"
                fontSize={12}
                minHeight={32}
              />
            </View>
          </Field>

          <Field label="Full-body Reference (optional)">
            <View style={{ gap: 6 }}>
              <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
                <ActionButton
                  label={bodyToken() ? "Replace Full-Body" : "Pick Full-Body"}
                  icon="paperclip"
                  size="xs"
                  variant="secondary"
                  loading={props.bridge.busy() === "stage:file"}
                  onPress={() => void pickBody()}
                />
                <View style={{ flex: 1 }}>
                  <TextInput
                    value={bodyPath()}
                    onChange={(v) => bodyPath.set(v)}
                    placeholder="Or /path/to/body.png"
                    fontSize={12}
                    minHeight={32}
                  />
                </View>
                <ActionButton
                  label="Stage"
                  size="xs"
                  variant="ghost"
                  onPress={() => void stageAsset("body")}
                />
              </View>
              <If when={bodyToken()}>
                <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
                  <Pill label="Full-body staged" tone="accent" dot />
                  <Text
                    style={{
                      fontSize: 11,
                      color: STUDIO.textTertiary,
                      flex: 1,
                      numberOfLines: 1,
                      ...MONO_TEXT,
                    }}
                  >
                    {bodyToken()}
                  </Text>
                </View>
              </If>
            </View>
          </Field>

          <Field label="Voice Mode">
            <ChipGroup
              variant="segmented"
              options={[
                { value: "auto", label: "Auto" },
                { value: "preset", label: "Voice Preset (30)" },
              ]}
              value={voiceMode()}
              onChange={(v) => voiceMode.set(v)}
            />
          </Field>

          <If when={voiceMode() === "preset"}>
            <View style={{ gap: 10 }}>
              <ChipGroup
                variant="segmented"
                options={VOICE_FILTER_OPTIONS}
                value={voiceFilter()}
                onChange={(v) => voiceFilter.set(v)}
              />
              <View
                style={{
                  display: "grid",
                  gridTemplateColumns: "repeat(auto-fill, minmax(170px, 1fr))",
                  gap: 7,
                }}
              >
                <Each of={filteredVoices()} key={(v) => v.id}>
                  {(v) => {
                    const active = () => voicePreset() === v().id;
                    return (
                      <Button
                        onPress={() => voicePreset.set(v().id)}
                        style={{
                          paddingHorizontal: 10,
                          paddingVertical: 8,
                          borderRadius: 9,
                          borderCurve: "continuous",
                          backgroundColor: active() ? STUDIO.accentTintBg : STUDIO.inputBg,
                          borderWidth: 1,
                          borderColor: active() ? STUDIO.borderAccent : STUDIO.border,
                          gap: 2,
                          alignItems: "flex-start",
                          cursor: "pointer",
                          ...SMOOTH_TRANSITION,
                        }}
                        hoverStyle={{
                          backgroundColor: active()
                            ? STUDIO.accentTintBgStrong
                            : STUDIO.surfaceRaised,
                          borderColor: active() ? STUDIO.borderAccent : STUDIO.borderStrong,
                        }}
                      >
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            justifyContent: "space-between",
                            width: "100%",
                          }}
                        >
                          <Text
                            style={{
                              fontSize: 12,
                              fontWeight: "600",
                              color: active() ? STUDIO.accentSoftText : STUDIO.textPrimary,
                            }}
                          >
                            {v().id}
                          </Text>
                          <If when={active()}>
                            <Icon name="check" size={11} color={STUDIO.accentBright} />
                          </If>
                        </View>
                        <Text
                          style={{
                            fontSize: 10.5,
                            color: active() ? STUDIO.tones.accent.fg : STUDIO.textTertiary,
                            numberOfLines: 1,
                          }}
                        >
                          {v().description}
                        </Text>
                      </Button>
                    );
                  }}
                </Each>
              </View>
            </View>
          </If>
        </Scroll>
      </ModalDialog>
    </View>
  );
}
