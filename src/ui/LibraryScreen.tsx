import { computed, Image, Scroll, signal, Text, Video, View } from "nsh";
import type { FlowDockBridge, FollowUpKind, Job, Output } from "../bridge";
import {
  ActionButton,
  Card,
  ChipGroup,
  Field,
  fileUrl,
  formatBytes,
  formatTimeAgo,
  ModalDialog,
  Pill,
  SectionHeader,
  TextInput,
  type ChipOption,
} from "./primitives";

type LibraryFilter = "all" | "favorites" | "image" | "video";

interface LibraryEntry {
  job: Job;
  output: Output;
}

export function LibraryScreen(props: { bridge: FlowDockBridge }) {
  const filter = signal<LibraryFilter>("all");
  const query = signal<string>("");
  const followUpTarget = signal<{ entry: LibraryEntry; kind: FollowUpKind } | null>(null);
  const followUpPrompt = signal<string>("");

  const allEntries = computed<LibraryEntry[]>(() => {
    const list: LibraryEntry[] = [];
    for (const job of props.bridge.snapshot().jobs) {
      for (const output of job.outputs) {
        list.push({ job, output });
      }
    }
    return list;
  });

  const filterOptions = computed<ChipOption<LibraryFilter>[]>(() => {
    const all = allEntries();
    return [
      { value: "all", label: "All", badge: String(all.length) },
      {
        value: "favorites",
        label: "Favorites",
        badge: String(all.filter((e) => e.output.favorite).length),
      },
      {
        value: "image",
        label: "Images",
        badge: String(all.filter((e) => e.output.kind === "image").length),
      },
      {
        value: "video",
        label: "Videos",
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
        !job.spec.model.toLowerCase().includes(q)
      ) {
        return false;
      }
      return true;
    });
  });

  const extractFrame = async (output: Output) => {
    try {
      const asset = await props.bridge.extractLastFrame(output.id);
      props.bridge.notify("ok", `Extracted last frame: ${asset.name} (${asset.token})`);
    } catch {
      // handled
    }
  };

  const cleanLogo = async (output: Output) => {
    try {
      await props.bridge.cleanOutputLogo(output.id);
      props.bridge.notify("ok", `Logo cleanup finished for ${output.name}`);
    } catch {
      // handled
    }
  };

  const submitFollowUp = async () => {
    const t = followUpTarget();
    if (!t) return;
    const text = followUpPrompt().trim();
    if (!text) {
      props.bridge.notify("error", "Enter a prompt for the follow-up job.");
      return;
    }
    try {
      await props.bridge.followUpOutput(t.entry.job.id, t.entry.output.index, t.kind, text);
      followUpTarget.set(null);
      followUpPrompt.set("");
      props.bridge.notify("ok", `Queued ${t.kind} job`);
    } catch {
      // handled
    }
  };

  return (
    <View testID="screen-library" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        <SectionHeader
          title="Library"
          subtitle={`${allEntries().length} saved output${allEntries().length === 1 ? "" : "s"} in ${props.bridge.snapshot().env.libraryDir}`}
          actions={
            <ActionButton
              label="Open Library Folder"
              size="sm"
              variant="secondary"
              onPress={() => props.bridge.openInFinder(props.bridge.snapshot().env.libraryDir)}
            />
          }
        />

        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            justifyContent: "space-between",
            flexWrap: "wrap",
            gap: 10,
          }}
        >
          <ChipGroup options={filterOptions()} value={filter()} onChange={(v) => filter.set(v)} />
          <View style={{ width: 260 }}>
            <TextInput
              testID="library-search-input"
              value={query()}
              onChange={(v) => query.set(v)}
              placeholder="Search outputs or prompts..."
            />
          </View>
        </View>

        <If
          when={visibleEntries().length > 0}
          else={
            <Card style={{ alignItems: "center", paddingVertical: 40, gap: 6 }}>
              <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "600" }}>
                {allEntries().length === 0 ? "No outputs yet" : "No matching outputs"}
              </Text>
              <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                Completed images and videos downloaded from Google Flow are collected here.
              </Text>
            </Card>
          }
        >
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 14 }}>
            <Each of={visibleEntries()} key={(e) => e.output.id}>
              {(entry) => {
                const out = () => entry().output;
                const job = () => entry().job;
                return (
                  <Card
                    testID={`library-item-${out().id}`}
                    style={{ width: 300, gap: 10 }}
                  >
                    <If
                      when={out().kind === "video"}
                      else={
                        <Image
                          src={fileUrl(out().url)}
                          style={{
                            width: "100%",
                            height: 170,
                            borderRadius: 8,
                            backgroundColor: "#00000018",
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
                          height: 170,
                          borderRadius: 8,
                          backgroundColor: "#000000",
                        }}
                      />
                    </If>

                    <View style={{ gap: 4 }}>
                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "center",
                          justifyContent: "space-between",
                          gap: 8,
                        }}
                      >
                        <Text
                          class="text-foreground"
                          style={{ fontSize: 13, fontWeight: "600", flex: 1, numberOfLines: 1 }}
                        >
                          {out().name}
                        </Text>
                        <ActionButton
                          label={out().favorite ? "★" : "☆"}
                          size="sm"
                          variant={out().favorite ? "primary" : "ghost"}
                          onPress={() =>
                            void props.bridge.setOutputFavorite(out().id, !out().favorite)
                          }
                        />
                      </View>
                      <Text
                        class="text-muted-foreground"
                        style={{ fontSize: 12, numberOfLines: 2 }}
                      >
                        {job().spec.prompt}
                      </Text>
                      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 5, marginTop: 2 }}>
                        <Pill label={out().kind.toUpperCase()} tone="neutral" />
                        <Pill label={formatBytes(out().bytes)} tone="neutral" />
                        <If when={out().variant && out().variant !== "original"}>
                          <Pill label={String(out().variant)} tone="accent" />
                        </If>
                        <If when={out().logo}>
                          {(logo) => (
                            <Pill
                              label={`Logo: ${logo().state}`}
                              tone={
                                logo().state === "removed"
                                  ? "success"
                                  : logo().state === "failed"
                                    ? "danger"
                                    : "neutral"
                              }
                            />
                          )}
                        </If>
                        <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                          {formatTimeAgo(job().finishedAt ?? job().createdAt)}
                        </Text>
                      </View>
                    </View>

                    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                      <ActionButton
                        label="Open in Finder"
                        size="sm"
                        variant="secondary"
                        onPress={() => props.bridge.openInFinder(out().url)}
                      />
                      <ActionButton
                        label="Clean Logo"
                        size="sm"
                        variant="secondary"
                        loading={props.bridge.busy() === `logo:${out().id}`}
                        onPress={() => void cleanLogo(out())}
                      />
                      <If when={out().kind === "video"}>
                        <ActionButton
                          label="Last Frame"
                          size="sm"
                          variant="secondary"
                          loading={props.bridge.busy() === `frame:${out().id}`}
                          onPress={() => void extractFrame(out())}
                        />
                        <ActionButton
                          label="Extend"
                          size="sm"
                          variant="ghost"
                          onPress={() => {
                            followUpPrompt.set("");
                            followUpTarget.set({ entry: entry(), kind: "extend" });
                          }}
                        />
                        <ActionButton
                          label="Edit"
                          size="sm"
                          variant="ghost"
                          onPress={() => {
                            followUpPrompt.set("");
                            followUpTarget.set({ entry: entry(), kind: "edit" });
                          }}
                        />
                        <ActionButton
                          label="Upscale"
                          size="sm"
                          variant="ghost"
                          onPress={() => void props.bridge.upscaleOutput(job().id, out().index)}
                        />
                      </If>
                    </View>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>
      </Scroll>

      {/* Follow-up Modal */}
      <ModalDialog
        open={followUpTarget() !== null}
        title={
          followUpTarget()?.kind === "extend" ? "Extend Video (+4s)" : "Edit Video"
        }
        subtitle={followUpTarget()?.entry.output.name}
        onClose={() => followUpTarget.set(null)}
        footer={
          <View style={{ flexDirection: "row", gap: 8 }}>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => followUpTarget.set(null)}
            />
            <ActionButton
              label="Submit Follow-up"
              variant="primary"
              onPress={() => void submitFollowUp()}
            />
          </View>
        }
      >
        <Field label="Prompt">
          <TextInput
            value={followUpPrompt()}
            onChange={(v) => followUpPrompt.set(v)}
            placeholder="Describe the extension or edit..."
            multiline
            minHeight={84}
          />
        </Field>
      </ModalDialog>
    </View>
  );
}
