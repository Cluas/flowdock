import { computed, Picker, Scroll, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import {
  VOICES,
  type Character,
  type FlowDockBridge,
  type VoiceChoice,
} from "../bridge";
import {
  ActionButton,
  Card,
  ChipGroup,
  Field,
  ModalDialog,
  Pill,
  SectionHeader,
  TextInput,
  type ChipOption,
} from "./primitives";

type VoiceFilter = "all" | "female" | "male" | "neutral";

const VOICE_FILTER_OPTIONS: readonly ChipOption<VoiceFilter>[] = [
  { value: "all", label: "All (30)" },
  { value: "female", label: "Female" },
  { value: "male", label: "Male" },
  { value: "neutral", label: "Neutral" },
];

function voiceSummary(v: VoiceChoice): string {
  if (v.kind === "auto") return "Auto voice";
  if (v.kind === "preset") return `Preset: ${v.preset}`;
  return `Custom (${v.base})`;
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

  // Sync selection state
  const syncCharIds = signal<string[]>([]);
  const syncProfileIds = signal<string[]>([]);

  const filteredVoices = computed(() => {
    const f = voiceFilter();
    if (f === "all") return VOICES;
    return VOICES.filter((v) => v.gender === f);
  });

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
        props.bridge.notify(
          "info",
          `Picked ${picked[0].file.name}. Paste its full file path below to stage into assets.`,
        );
      }
    } catch {
      props.bridge.notify("info", "Enter a local portrait image path below to stage.");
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
      props.bridge.notify("error", "Stage a portrait asset or enter an existing portrait token.");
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
    if (cids.length === 0 || pids.length === 0) {
      props.bridge.notify("error", "Select at least one character and one profile to sync.");
      return;
    }
    try {
      const jobs = await props.bridge.syncCharacters(cids, pids);
      props.bridge.notify("ok", `Queued ${jobs.length} character sync job${jobs.length === 1 ? "" : "s"}`);
    } catch {
      // handled
    }
  };

  return (
    <View testID="screen-characters" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        <SectionHeader
          title="Characters"
          subtitle="Manage shared cast portraits & 30 preset voices, and sync them across Flow profiles."
          actions={
            <ActionButton
              testID="characters-add-btn"
              label="New Character"
              size="sm"
              variant="primary"
              onPress={openCreate}
            />
          }
        />

        {/* Shared Characters List */}
        <If
          when={props.bridge.snapshot().characters.length > 0}
          else={
            <Card style={{ alignItems: "center", paddingVertical: 36, gap: 10 }}>
              <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "600" }}>
                No shared characters yet
              </Text>
              <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                Create reusable characters with portrait references and Flow voice presets, then reference them with @Name.
              </Text>
              <ActionButton
                label="Create Character"
                size="sm"
                variant="primary"
                onPress={openCreate}
              />
            </Card>
          }
        >
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 12 }}>
            <Each of={props.bridge.snapshot().characters} key={(c) => c.id}>
              {(ch) => {
                const selectedForSync = () => syncCharIds().includes(ch().id);
                return (
                  <Card testID={`character-card-${ch().id}`} style={{ width: 320, gap: 10 }}>
                    <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                      <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
                        @{ch().name}
                      </Text>
                      <Pill label={voiceSummary(ch().voice)} tone="accent" />
                    </View>
                    <Text class="text-muted-foreground" style={{ fontSize: 12, numberOfLines: 3 }}>
                      {ch().personality || "No personality notes"}
                    </Text>
                    <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                      Portrait: {ch().portraitToken}
                    </Text>
                    <View style={{ flexDirection: "row", gap: 6, flexWrap: "wrap" }}>
                      <ActionButton
                        label={selectedForSync() ? "Selected for Sync ✓" : "Select for Sync"}
                        size="sm"
                        variant={selectedForSync() ? "primary" : "secondary"}
                        onPress={() => toggleSyncChar(ch().id)}
                      />
                      <ActionButton
                        label="Edit"
                        size="sm"
                        variant="ghost"
                        onPress={() => openEdit(ch())}
                      />
                      <ActionButton
                        label="Delete"
                        size="sm"
                        variant="ghost"
                        onPress={() => void props.bridge.deleteCharacter(ch().id)}
                      />
                    </View>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>

        {/* Sync to Profiles Panel */}
        <Card testID="characters-sync-panel" style={{ gap: 12 }}>
          <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "700" }}>
            Sync Characters to Profiles
          </Text>
          <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
            Choose target profiles below and queue background sync jobs so each Flow account has your characters ready.
          </Text>

          <If
            when={props.bridge.snapshot().profiles.length > 0}
            else={
              <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                No profiles available yet. Add a profile first.
              </Text>
            }
          >
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
              <Each of={props.bridge.snapshot().profiles} key={(p) => p.id}>
                {(p) => {
                  const active = () => syncProfileIds().includes(p().id);
                  return (
                    <Button
                      onPress={() => toggleSyncProfile(p().id)}
                      class={`px-3 py-1.5 rounded-lg border ${
                        active()
                          ? "bg-primary border-primary"
                          : "bg-secondary border-border"
                      }`}
                    >
                      <Text
                        class={
                          active() ? "text-primary-foreground" : "text-secondary-foreground"
                        }
                        style={{ fontSize: 12, fontWeight: "500" }}
                      >
                        {p().name}
                      </Text>
                    </Button>
                  );
                }}
              </Each>
            </View>
          </If>

          <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
            <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
              Selected: {syncCharIds().length} character(s) → {syncProfileIds().length} profile(s)
            </Text>
            <ActionButton
              testID="characters-sync-btn"
              label="Sync to Profiles"
              size="sm"
              variant="primary"
              loading={props.bridge.busy() === "char:sync"}
              onPress={() => void runSync()}
            />
          </View>
        </Card>
      </Scroll>

      {/* Create / Edit Character Modal */}
      <ModalDialog
        testID="character-modal"
        open={modalOpen()}
        title={editingId() ? "Edit Character" : "New Character"}
        subtitle="Configure identity, portrait asset, and one of Google Flow's 30 preset voices."
        onClose={() => modalOpen.set(false)}
        width={600}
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
              variant="primary"
              loading={props.bridge.busy() === "char:save"}
              onPress={() => void saveCharacter()}
            />
          </View>
        }
      >
        <Scroll style={{ maxHeight: 460 }} contentStyle={{ gap: 12 }}>
          <Field label="Character Name">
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
              placeholder="Warm, energetic host wearing a navy jacket..."
              multiline
              minHeight={64}
            />
          </Field>

          <Field
            label="Portrait Asset"
            hint="Stage a local image file or paste an existing asset token."
          >
            <View style={{ gap: 6 }}>
              <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
                <View style={{ flex: 1 }}>
                  <TextInput
                    value={portraitPath()}
                    onChange={(v) => portraitPath.set(v)}
                    placeholder="/path/to/portrait.png"
                  />
                </View>
                <ActionButton
                  label="Stage"
                  size="sm"
                  variant="secondary"
                  onPress={() => void stageAsset("portrait")}
                />
                <ActionButton
                  label="Pick"
                  size="sm"
                  variant="ghost"
                  onPress={() => void pickPortrait()}
                />
              </View>
              <TextInput
                testID="character-portrait-token-input"
                value={portraitToken()}
                onChange={(v) => portraitToken.set(v)}
                placeholder="Staged portrait token"
              />
            </View>
          </Field>

          <Field label="Full-body Reference (optional)">
            <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
              <View style={{ flex: 1 }}>
                <TextInput
                  value={bodyPath()}
                  onChange={(v) => bodyPath.set(v)}
                  placeholder="/path/to/body.png"
                />
              </View>
              <ActionButton
                label="Stage"
                size="sm"
                variant="secondary"
                onPress={() => void stageAsset("body")}
              />
            </View>
            <If when={bodyToken()}>
              <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                Body token: {bodyToken()}
              </Text>
            </If>
          </Field>

          <Field label="Voice Mode">
            <ChipGroup
              options={[
                { value: "auto", label: "Auto" },
                { value: "preset", label: "Voice Preset (30)" },
              ]}
              value={voiceMode()}
              onChange={(v) => voiceMode.set(v)}
            />
          </Field>

          <If when={voiceMode() === "preset"}>
            <View style={{ gap: 8 }}>
              <ChipGroup
                options={VOICE_FILTER_OPTIONS}
                value={voiceFilter()}
                onChange={(v) => voiceFilter.set(v)}
              />
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                <Each of={filteredVoices()} key={(v) => v.id}>
                  {(v) => {
                    const active = () => voicePreset() === v().id;
                    return (
                      <Button
                        onPress={() => voicePreset.set(v().id)}
                        class={`px-2.5 py-1.5 rounded-lg border ${
                          active()
                            ? "bg-primary border-primary"
                            : "bg-secondary border-border"
                        }`}
                        style={{ width: 175 }}
                      >
                        <Text
                          class={
                            active() ? "text-primary-foreground" : "text-secondary-foreground"
                          }
                          style={{ fontSize: 12, fontWeight: "600" }}
                        >
                          {v().id}
                        </Text>
                        <Text
                          class={
                            active() ? "text-primary-foreground" : "text-muted-foreground"
                          }
                          style={{ fontSize: 10, opacity: 0.85, numberOfLines: 1 }}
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
