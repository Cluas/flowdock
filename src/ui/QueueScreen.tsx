import { computed, Image, Scroll, signal, Text, Video, View } from "nsh";
import { Button, Progress } from "nsh/base";
import { MODELS, type FlowDockBridge, type Job } from "../bridge";
import { t } from "../i18n";
import { Icon } from "./icons";
import {
  ActionButton,
  Card,
  ChipGroup,
  EmptyState,
  fileUrl,
  formatTimeAgo,
  modeLabel,
  Pill,
  stageLabel,
  type ChipOption,
  type PillTone,
  type ScreenId,
} from "./primitives";
import { MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

type QueueFilter = "all" | "running" | "queued" | "problem" | "done";

const MODEL_LABELS = new Map<string, string>(MODELS.map((m) => [m.id, m.label]));

function modelLabel(id: string): string {
  return MODEL_LABELS.get(id) ?? id;
}

function statusTone(status: Job["status"]): PillTone {
  switch (status) {
    case "running":
      return "accent";
    case "queued":
      return "neutral";
    case "done":
      return "success";
    case "failed":
      return "danger";
    case "cancelled":
      return "warn";
  }
}

function statusLabel(status: Job["status"]): string {
  switch (status) {
    case "running":
      return t("queue.running");
    case "queued":
      return t("queue.queued");
    case "done":
      return t("queue.completed");
    case "failed":
      return t("queue.failed");
    case "cancelled":
      return t("queue.cancelled");
  }
}

export function QueueScreen(props: {
  bridge: FlowDockBridge;
  onNavigate: (s: ScreenId) => void;
  onInspectProfile?: (profileId: string) => void;
}) {
  const filter = signal<QueueFilter>("all");

  const stats = computed(() => {
    const jobs = props.bridge.snapshot().jobs;
    let running = 0;
    let queued = 0;
    let done = 0;
    let problem = 0;
    for (const j of jobs) {
      if (j.status === "running") running++;
      else if (j.status === "queued") queued++;
      else if (j.status === "done") done++;
      else problem++;
    }
    return { all: jobs.length, running, queued, done, problem };
  });

  const filterOptions = computed<ChipOption<QueueFilter>[]>(() => {
    const s = stats();
    return [
      { value: "all", label: t("common.all"), badge: String(s.all) },
      {
        value: "running",
        label: t("queue.running"),
        dotColor: STUDIO.tones.accent.dot,
        badge: String(s.running),
      },
      {
        value: "queued",
        label: t("queue.queued"),
        dotColor: STUDIO.tones.warn.dot,
        badge: String(s.queued),
      },
      {
        value: "problem",
        label: t("queue.attention"),
        dotColor: STUDIO.tones.danger.dot,
        badge: String(s.problem),
      },
      {
        value: "done",
        label: t("queue.completed"),
        dotColor: STUDIO.tones.success.dot,
        badge: String(s.done),
      },
    ];
  });

  const profileNames = computed(() => {
    const map = new Map<string, string>();
    for (const p of props.bridge.snapshot().profiles) {
      map.set(p.id, p.name);
    }
    return map;
  });

  const holds = computed(() =>
    Object.entries(props.bridge.snapshot().queue.holds).map(([profileId, reason]) => ({
      profileId,
      profileName: profileNames().get(profileId) ?? profileId,
      reason,
    })),
  );

  const visibleJobs = computed(() => {
    const f = filter();
    const list = props.bridge.snapshot().jobs.filter((j) => {
      if (f === "all") return true;
      if (f === "problem") return j.status === "failed" || j.status === "cancelled";
      return j.status === f;
    });
    const rank = (s: Job["status"]) =>
      s === "running" ? 0 : s === "queued" ? 1 : s === "failed" ? 2 : 3;
    return [...list].sort(
      (a, b) => rank(a.status) - rank(b.status) || b.createdAt - a.createdAt,
    );
  });

  const completedIds = computed(() =>
    props.bridge
      .snapshot()
      .jobs.filter((j) => j.status === "done")
      .map((j) => j.id),
  );

  const problemIds = computed(() =>
    props.bridge
      .snapshot()
      .jobs.filter((j) => j.status === "failed" || j.status === "cancelled")
      .map((j) => j.id),
  );

  const togglePause = async () => {
    const next = !props.bridge.snapshot().queue.paused;
    await props.bridge.setQueuePaused(next);
    props.bridge.notify("info", next ? "Queue paused" : "Queue resumed");
  };

  const clearCompleted = async () => {
    const ids = completedIds();
    if (ids.length === 0) return;
    await props.bridge.removeJobs(ids);
    props.bridge.notify(
      "ok",
      `Cleared ${ids.length} completed job${ids.length === 1 ? "" : "s"}`,
    );
  };

  const clearFailed = async () => {
    const ids = problemIds();
    if (ids.length === 0) return;
    await props.bridge.removeJobs(ids);
    props.bridge.notify(
      "ok",
      `Cleared ${ids.length} failed job${ids.length === 1 ? "" : "s"}`,
    );
  };

  const inspectProfile = (profileId: string) => {
    if (props.onInspectProfile) {
      props.onInspectProfile(profileId);
    } else {
      props.onNavigate("browsers");
    }
  };

  return (
    <View testID="screen-queue" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        {/* Single Unified Toolbar: Segmented Filter + Queue Controls */}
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
            <If when={filter() === "problem" && problemIds().length > 0}>
              <ActionButton
                icon="trash"
                label={t("queue.clearFailed")}
                size="sm"
                variant="ghost"
                loading={props.bridge.busy() === "jobs:remove"}
                onPress={() => void clearFailed()}
              />
            </If>
            <If when={completedIds().length > 0}>
              <ActionButton
                testID="queue-clear-finished-btn"
                icon="trash"
                label={t("queue.clearCompleted", { n: completedIds().length })}
                size="sm"
                variant="ghost"
                loading={props.bridge.busy() === "jobs:remove"}
                onPress={() => void clearCompleted()}
              />
            </If>
            <ActionButton
              testID="queue-pause-btn"
              icon={props.bridge.snapshot().queue.paused ? "play" : "pause"}
              label={props.bridge.snapshot().queue.paused ? t("queue.resumeQueue") : t("queue.pauseQueue")}
              size="sm"
              variant={props.bridge.snapshot().queue.paused ? "primary" : "secondary"}
              loading={props.bridge.busy() === "queue:pause"}
              onPress={() => void togglePause()}
            />
          </View>
        </View>

        {/* Paused Banner */}
        <If when={props.bridge.snapshot().queue.paused}>
          <Card
            testID="queue-paused-banner"
            padding={14}
            style={{
              backgroundColor: STUDIO.tones.warn.bg,
              borderColor: STUDIO.tones.warn.border,
              borderLeftWidth: 3,
              borderLeftColor: STUDIO.tones.warn.dot,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1 }}>
              <View
                style={{
                  width: 30,
                  height: 30,
                  borderRadius: 8,
                  backgroundColor: "rgba(251, 191, 36, 0.14)",
                  borderWidth: 1,
                  borderColor: "rgba(251, 191, 36, 0.3)",
                  alignItems: "center",
                  justifyContent: "center",
                  flexShrink: 0,
                }}
              >
                <Icon name="pause" size={14} color={STUDIO.tones.warn.dot} />
              </View>
              <View style={{ flex: 1, gap: 2 }}>
                <Text style={{ fontSize: 13, fontWeight: "600", color: STUDIO.tones.warn.fg }}>
                  {t("queue.pausedTitle")}
                </Text>
                <Text style={{ fontSize: 12, color: STUDIO.textSecondary, lineHeight: 17 }}>
                  {t("queue.pausedDesc")}
                </Text>
              </View>
            </View>
            <ActionButton
              icon="play"
              label={t("queue.resume")}
              size="sm"
              variant="primary"
              onPress={() => void togglePause()}
            />
          </Card>
        </If>

        {/* Profile Holds Banner */}
        <If when={holds().length > 0}>
          <Card
            testID="queue-holds-banner"
            padding={14}
            style={{
              backgroundColor: STUDIO.tones.danger.bg,
              borderColor: STUDIO.tones.danger.border,
              borderLeftWidth: 3,
              borderLeftColor: STUDIO.tones.danger.dot,
              gap: 10,
            }}
          >
            <View style={{ flexDirection: "row", alignItems: "center", gap: 7 }}>
              <Icon name="alert" size={15} color={STUDIO.tones.danger.dot} />
              <Text
                style={{
                  color: STUDIO.tones.danger.fg,
                  fontSize: 13,
                  fontWeight: "700",
                  ...TABULAR_NUMS,
                }}
              >
                {t("queue.profileHolds", { n: holds().length })}
              </Text>
            </View>
            <View style={{ gap: 8 }}>
              <Each of={holds()} key={(h) => h.profileId}>
                {(h) => (
                  <View
                    style={{
                      flexDirection: "row",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 12,
                      paddingHorizontal: 11,
                      paddingVertical: 8,
                      borderRadius: 9,
                      borderCurve: "continuous",
                      backgroundColor: "rgba(9, 11, 16, 0.45)",
                      borderWidth: 1,
                      borderColor: "rgba(251, 113, 133, 0.2)",
                    }}
                  >
                    <View style={{ flex: 1, gap: 2 }}>
                      <Text
                        style={{ fontSize: 12.5, fontWeight: "600", color: STUDIO.textPrimary }}
                      >
                        {h().profileName}
                      </Text>
                      <Text style={{ fontSize: 12, color: STUDIO.textSecondary }}>
                        {h().reason}
                      </Text>
                    </View>
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
                      <ActionButton
                        icon="browsers"
                        label="Verify Session"
                        size="xs"
                        variant="ghost"
                        onPress={() => inspectProfile(h().profileId)}
                      />
                      <ActionButton
                        label="Release Hold"
                        size="xs"
                        variant="secondary"
                        loading={props.bridge.busy() === `hold:${h().profileId}`}
                        onPress={() => void props.bridge.releaseHold(h().profileId)}
                      />
                    </View>
                  </View>
                )}
              </Each>
            </View>
          </Card>
        </If>

        {/* Jobs List */}
        <If
          when={visibleJobs().length > 0}
          else={
            <EmptyState
              icon="queue"
              title={stats().all === 0 ? "Queue is empty" : "No jobs match this filter"}
              description={
                stats().all === 0
                  ? "Jobs submitted from Studio, API, MCP, or Character Sync appear here."
                  : "Switch to another status filter to inspect other queued or historical jobs."
              }
              action={
                stats().all === 0 ? (
                  <ActionButton
                    icon="studio"
                    label="Go to Studio"
                    variant="primary"
                    size="sm"
                    onPress={() => props.onNavigate("studio")}
                  />
                ) : (
                  <ActionButton
                    label="Show All Jobs"
                    variant="secondary"
                    size="sm"
                    onPress={() => filter.set("all")}
                  />
                )
              }
            />
          }
        >
          <View style={{ gap: 10 }}>
            <Each of={visibleJobs()} key={(j) => j.id}>
              {(job) => {
                const isRunning = () => job().status === "running";
                const isFailed = () => job().status === "failed";
                const firstOutput = () =>
                  job().status === "done" && job().outputs.length > 0
                    ? job().outputs[0]
                    : null;
                const waitingReason = () => props.bridge.snapshot().queue.waiting[job().id];
                const canCancel = () => job().status === "queued" || job().status === "running";
                const canRetry = () => job().status === "failed" || job().status === "cancelled";
                const canRemove = () => !canCancel();
                const canInspectBrowser = () => isFailed() || Boolean(job().uncertain);
                const inspectableProfileId = () =>
                  canInspectBrowser()
                    ? job().profileId ?? (job().pool.length === 1 ? job().pool[0] : null)
                    : null;

                const metadataLine = () => {
                  const j = job();
                  const parts: string[] = [
                    modeLabel(j.spec.mode),
                    modelLabel(j.spec.model),
                    j.spec.aspect,
                    `${j.spec.count}×`,
                  ];
                  if (j.profileId) {
                    parts.push(profileNames().get(j.profileId) ?? j.profileId);
                  }
                  parts.push(formatTimeAgo(j.finishedAt ?? j.createdAt));
                  if (j.attempts > 1) {
                    parts.push(`Retry #${j.attempts}`);
                  }
                  return parts.join(" · ");
                };

                return (
                  <Card
                    testID={`queue-job-${job().id}`}
                    elevated={isRunning()}
                    padding={14}
                    style={{
                      gap: 10,
                      ...(isRunning()
                        ? {
                            borderLeftWidth: 3,
                            borderLeftColor: STUDIO.accent,
                            borderColor: STUDIO.borderAccent,
                          }
                        : isFailed()
                          ? {
                              borderLeftWidth: 3,
                              borderLeftColor: STUDIO.tones.danger.dot,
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
                      {/* Left: Optional Completed Thumbnail + Prompt & Clean Metadata */}
                      <View
                        style={{
                          flexDirection: "row",
                          alignItems: "flex-start",
                          gap: 12,
                          flex: 1,
                          minWidth: 0,
                        }}
                      >
                        <If when={firstOutput()}>
                          {(out) => (
                            <Button
                              accessibilityLabel="Open in Library"
                              onPress={() => props.onNavigate("library")}
                              style={{
                                width: 56,
                                height: 32,
                                borderRadius: 6,
                                borderCurve: "continuous",
                                overflow: "hidden",
                                backgroundColor: STUDIO.mediaMat,
                                borderWidth: 1,
                                borderColor: STUDIO.border,
                                alignItems: "center",
                                justifyContent: "center",
                                flexShrink: 0,
                                marginTop: 2,
                                cursor: "pointer",
                                ...SMOOTH_TRANSITION,
                              }}
                              hoverStyle={{
                                borderColor: STUDIO.borderStrong,
                                opacity: 0.9,
                              }}
                            >
                              <If
                                when={out().kind === "image"}
                                else={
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
                                }
                              >
                                <Image
                                  src={fileUrl(out().url)}
                                  style={{
                                    width: "100%",
                                    height: "100%",
                                    objectFit: "cover",
                                  }}
                                />
                              </If>
                            </Button>
                          )}
                        </If>

                        <View style={{ flex: 1, minWidth: 0, gap: 6 }}>
                          <Text
                            style={{
                              fontSize: 13.5,
                              fontWeight: "600",
                              color: STUDIO.textPrimary,
                              lineHeight: 19,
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
                              dot
                              pulse={isRunning()}
                              label={statusLabel(job().status)}
                              tone={statusTone(job().status)}
                            />
                            <If when={isRunning() ? job().stage : null}>
                              {(st) => (
                                <Pill
                                  dot
                                  pulse
                                  label={stageLabel(st())}
                                  tone="accent"
                                />
                              )}
                            </If>
                            <Text
                              style={{
                                fontSize: 11.5,
                                color: STUDIO.textTertiary,
                                ...TABULAR_NUMS,
                              }}
                            >
                              {metadataLine()}
                            </Text>
                          </View>
                        </View>
                      </View>

                      {/* Right: Credit Telemetry & Actions */}
                      <View
                        style={{
                          flexDirection: "row",
                          gap: 6,
                          alignItems: "center",
                          flexShrink: 0,
                        }}
                      >
                        <View
                          style={{
                            paddingHorizontal: 8,
                            paddingVertical: 4,
                            borderRadius: 7,
                            borderCurve: "continuous",
                            backgroundColor: STUDIO.inputBg,
                            borderWidth: 1,
                            borderColor: STUDIO.borderSubtle,
                          }}
                        >
                          <Text
                            style={{
                              ...MONO_TEXT,
                              fontSize: 11.5,
                              fontWeight: "600",
                              color:
                                job().charged != null
                                  ? STUDIO.textPrimary
                                  : STUDIO.textSecondary,
                            }}
                          >
                            {job().charged != null ? `${job().charged} cr` : `~${job().estimate} cr`}
                          </Text>
                        </View>

                        <If when={canInspectBrowser()}>
                          <ActionButton
                            icon="browsers"
                            label="Diagnostics"
                            size="xs"
                            variant="ghost"
                            onPress={() => {
                              const pid = inspectableProfileId();
                              if (pid) inspectProfile(pid);
                              else props.onNavigate("browsers");
                            }}
                          />
                        </If>
                        <If when={canCancel()}>
                          <ActionButton
                            testID={`queue-cancel-${job().spec.prompt}`}
                            label="Cancel"
                            size="xs"
                            variant="danger"
                            loading={props.bridge.busy() === `job:cancel:${job().id}`}
                            onPress={() => void props.bridge.cancelJob(job().id)}
                          />
                        </If>
                        <If when={canRetry()}>
                          <ActionButton
                            icon="refresh"
                            label={job().uncertain || job().paidRetry ? "Force Retry" : "Retry"}
                            size="xs"
                            variant="secondary"
                            loading={props.bridge.busy() === `job:retry:${job().id}`}
                            onPress={() =>
                              void props.bridge.retryJob(
                                job().id,
                                Boolean(job().uncertain || job().paidRetry),
                              )
                            }
                          />
                        </If>
                        <If when={canRemove()}>
                          <ActionButton
                            testID={`queue-remove-${job().spec.prompt}`}
                            icon="trash"
                            label="Remove"
                            size="xs"
                            variant="ghost"
                            onPress={() => void props.bridge.removeJobs([job().id])}
                          />
                        </If>
                      </View>
                    </View>

                    {/* Indeterminate Live Progress Bar */}
                    <If when={isRunning()}>
                      <Progress
                        indeterminate
                        accessibilityLabel={`Running ${stageLabel(job().stage)}`}
                        trackStyle={{
                          height: 3,
                          borderRadius: 999,
                          backgroundColor: "rgba(255, 255, 255, 0.08)",
                          overflow: "hidden",
                        }}
                        indicatorStyle={{
                          height: 3,
                          width: "35%",
                          borderRadius: 999,
                          backgroundColor: STUDIO.accentBright,
                          animationName: "pulse",
                          animationDuration: "1400ms",
                          animationIterationCount: "infinite",
                        }}
                      />
                    </If>

                    {/* Waiting Reason */}
                    <If when={waitingReason()}>
                      {(reason) => (
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            gap: 7,
                            paddingHorizontal: 10,
                            paddingVertical: 7,
                            borderRadius: 8,
                            borderCurve: "continuous",
                            backgroundColor: "rgba(255, 255, 255, 0.03)",
                            borderWidth: 1,
                            borderColor: STUDIO.borderSubtle,
                          }}
                        >
                          <Icon name="bolt" size={12} color={STUDIO.tones.warn.dot} />
                          <Text style={{ fontSize: 12, color: STUDIO.textSecondary, flex: 1 }}>
                            Waiting: {reason()}
                          </Text>
                        </View>
                      )}
                    </If>

                    {/* Recessed Error Callout */}
                    <If when={job().error}>
                      {(err) => (
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "flex-start",
                            gap: 8,
                            paddingHorizontal: 11,
                            paddingVertical: 8,
                            borderRadius: 9,
                            borderCurve: "continuous",
                            backgroundColor: STUDIO.tones.danger.bg,
                            borderWidth: 1,
                            borderColor: STUDIO.tones.danger.border,
                          }}
                        >
                          <Icon
                            name="alert"
                            size={14}
                            color={STUDIO.tones.danger.dot}
                            style={{ marginTop: 1 }}
                          />
                          <Text
                            style={{
                              color: "#FDA4AF",
                              fontSize: 12,
                              lineHeight: 17,
                              flex: 1,
                              userSelect: "text",
                            }}
                          >
                            Error{job().errorCode ? ` (${job().errorCode})` : ""}: {err()}
                          </Text>
                        </View>
                      )}
                    </If>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>
      </Scroll>
    </View>
  );
}
