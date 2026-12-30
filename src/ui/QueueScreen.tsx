import { computed, Scroll, signal, Text, View } from "nsh";
import type { FlowDockBridge, Job } from "../bridge";
import {
  ActionButton,
  Card,
  ChipGroup,
  formatTimeAgo,
  Pill,
  SectionHeader,
  stageLabel,
  type ChipOption,
  type PillTone,
  type ScreenId,
} from "./primitives";

type QueueFilter = "all" | "running" | "queued" | "problem" | "done";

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

export function QueueScreen(props: {
  bridge: FlowDockBridge;
  onNavigate: (s: ScreenId) => void;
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
      { value: "all", label: "All", badge: String(s.all) },
      { value: "running", label: "Running", badge: String(s.running) },
      { value: "queued", label: "Queued", badge: String(s.queued) },
      { value: "problem", label: "Failed / Cancelled", badge: String(s.problem) },
      { value: "done", label: "Done", badge: String(s.done) },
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

  const finishedIds = computed(() =>
    props.bridge
      .snapshot()
      .jobs.filter((j) => j.status === "done" || j.status === "failed" || j.status === "cancelled")
      .map((j) => j.id),
  );

  const togglePause = async () => {
    const next = !props.bridge.snapshot().queue.paused;
    await props.bridge.setQueuePaused(next);
    props.bridge.notify("info", next ? "Queue paused" : "Queue resumed");
  };

  const clearFinished = async () => {
    const ids = finishedIds();
    if (ids.length === 0) return;
    await props.bridge.removeJobs(ids);
    props.bridge.notify("ok", `Removed ${ids.length} finished job${ids.length === 1 ? "" : "s"}`);
  };

  return (
    <View testID="screen-queue" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        <SectionHeader
          title="Queue"
          subtitle={`${stats().running} running · ${stats().queued} queued · ${stats().done} done`}
          actions={
            <View style={{ flexDirection: "row", gap: 8 }}>
              <If when={finishedIds().length > 0}>
                <ActionButton
                  testID="queue-clear-finished-btn"
                  label={`Clear Finished (${finishedIds().length})`}
                  size="sm"
                  variant="ghost"
                  loading={props.bridge.busy() === "jobs:remove"}
                  onPress={() => void clearFinished()}
                />
              </If>
              <ActionButton
                testID="queue-pause-btn"
                label={props.bridge.snapshot().queue.paused ? "Resume Queue" : "Pause Queue"}
                size="sm"
                variant={props.bridge.snapshot().queue.paused ? "primary" : "secondary"}
                loading={props.bridge.busy() === "queue:pause"}
                onPress={() => void togglePause()}
              />
            </View>
          }
        />

        {/* Paused Banner */}
        <If when={props.bridge.snapshot().queue.paused}>
          <Card
            testID="queue-paused-banner"
            style={{
              backgroundColor: "#FF950016",
              borderColor: "#FF950055",
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
            }}
          >
            <Text class="text-foreground" style={{ fontSize: 13, flex: 1 }}>
              Queue is paused. Running jobs will finish, and waiting jobs will not start until resumed.
            </Text>
            <ActionButton
              label="Resume"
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
            style={{
              backgroundColor: "#FF3B3014",
              borderColor: "#FF3B3044",
              gap: 8,
            }}
          >
            <Text style={{ color: "#D70015", fontSize: 13, fontWeight: "700" }}>
              Profile Holds ({holds().length})
            </Text>
            <Each of={holds()} key={(h) => h.profileId}>
              {(h) => (
                <View
                  style={{
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 10,
                  }}
                >
                  <View style={{ flex: 1 }}>
                    <Text class="text-foreground" style={{ fontSize: 13, fontWeight: "600" }}>
                      {h().profileName}
                    </Text>
                    <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                      {h().reason}
                    </Text>
                  </View>
                  <ActionButton
                    label="Release Hold"
                    size="sm"
                    variant="secondary"
                    loading={props.bridge.busy() === `hold:${h().profileId}`}
                    onPress={() => void props.bridge.releaseHold(h().profileId)}
                  />
                </View>
              )}
            </Each>
          </Card>
        </If>

        {/* Filter Bar */}
        <ChipGroup options={filterOptions()} value={filter()} onChange={(v) => filter.set(v)} />

        {/* Jobs List */}
        <If
          when={visibleJobs().length > 0}
          else={
            <Card style={{ alignItems: "center", paddingVertical: 36, gap: 10 }}>
              <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "600" }}>
                {stats().all === 0 ? "Queue is empty" : "No jobs match this filter"}
              </Text>
              <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                Jobs submitted from Studio, API, MCP, or Character Sync appear here.
              </Text>
              <If when={stats().all === 0}>
                <ActionButton
                  label="Go to Studio"
                  variant="primary"
                  size="sm"
                  onPress={() => props.onNavigate("studio")}
                />
              </If>
            </Card>
          }
        >
          <View style={{ gap: 10 }}>
            <Each of={visibleJobs()} key={(j) => j.id}>
              {(job) => {
                const waitingReason = () => props.bridge.snapshot().queue.waiting[job().id];
                const canCancel = () => job().status === "queued" || job().status === "running";
                const canRetry = () => job().status === "failed" || job().status === "cancelled";
                const canRemove = () => !canCancel();

                return (
                  <Card testID={`queue-job-${job().id}`} style={{ gap: 8 }}>
                    <View
                      style={{
                        flexDirection: "row",
                        alignItems: "flex-start",
                        justifyContent: "space-between",
                        gap: 12,
                      }}
                    >
                      <View style={{ flex: 1, gap: 5 }}>
                        <Text class="text-foreground" style={{ fontSize: 14, fontWeight: "600" }}>
                          {job().spec.prompt}
                        </Text>
                        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6, alignItems: "center" }}>
                          <Pill label={job().status.toUpperCase()} tone={statusTone(job().status)} />
                          <If when={job().stage}>
                            {(st) => <Pill label={stageLabel(st())} tone="accent" />}
                          </If>
                          <Pill label={job().spec.mode} tone="neutral" />
                          <Pill label={job().spec.model} tone="neutral" />
                          <Pill label={`${job().spec.aspect} · ${job().spec.count}x`} tone="neutral" />
                          <If when={job().profileId}>
                            {(pid) => (
                              <Pill label={profileNames().get(pid()) ?? pid()} tone="neutral" />
                            )}
                          </If>
                          <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
                            {formatTimeAgo(job().createdAt)} · attempts: {job().attempts}
                          </Text>
                        </View>
                      </View>

                      <View style={{ flexDirection: "row", gap: 6, alignItems: "center" }}>
                        <Text class="text-muted-foreground" style={{ fontSize: 12, fontWeight: "600" }}>
                          {job().charged != null ? `${job().charged} cr` : `~${job().estimate} cr`}
                        </Text>
                        <If when={canCancel()}>
                          <ActionButton
                            testID={`queue-cancel-${job().spec.prompt}`}
                            label="Cancel"
                            size="sm"
                            variant="danger"
                            loading={props.bridge.busy() === `job:cancel:${job().id}`}
                            onPress={() => void props.bridge.cancelJob(job().id)}
                          />
                        </If>
                        <If when={canRetry()}>
                          <ActionButton
                            label={job().uncertain || job().paidRetry ? "Force Retry" : "Retry"}
                            size="sm"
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
                            label="Remove"
                            size="sm"
                            variant="ghost"
                            onPress={() => void props.bridge.removeJobs([job().id])}
                          />
                        </If>
                      </View>
                    </View>

                    <If when={waitingReason()}>
                      {(reason) => (
                        <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                          Waiting: {reason()}
                        </Text>
                      )}
                    </If>

                    <If when={job().error}>
                      {(err) => (
                        <Text style={{ color: "#D70015", fontSize: 12 }}>
                          Error{job().errorCode ? ` (${job().errorCode})` : ""}: {err()}
                        </Text>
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
