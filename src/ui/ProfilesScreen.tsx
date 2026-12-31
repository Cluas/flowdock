import { computed, Scroll, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import type {
  FlowDockBridge,
  FollowMode,
  Profile,
  ProfileInput,
  ProxyChange,
  ProxyCheck,
} from "../bridge";
import { t } from "../i18n";
import { Icon } from "./icons";
import {
  ActionButton,
  AVATAR_COLORS,
  AvatarBadge,
  Card,
  ChipGroup,
  EmptyState,
  Field,
  ModalDialog,
  Pill,
  TextInput,
  type ChipOption,
  type PillTone,
} from "./primitives";
import { MONO_TEXT, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

type ProfileFilter = "all" | "running" | "signin" | "issues";

const FOLLOW_MODE_OPTIONS: readonly ChipOption<FollowMode>[] = [
  { value: "proxy", label: "Follow Proxy" },
  { value: "system", label: "System" },
  { value: "fixed", label: "Fixed" },
];

const PROXY_MODE_OPTIONS: readonly ChipOption<"none" | "set" | "keep">[] = [
  { value: "none", label: "Direct (No Proxy)" },
  { value: "set", label: "Set Proxy" },
];

const PROXY_EDIT_OPTIONS: readonly ChipOption<"keep" | "set" | "none">[] = [
  { value: "keep", label: "Keep Current" },
  { value: "set", label: "Replace Proxy" },
  { value: "none", label: "Remove Proxy" },
];

function chromeTone(state: Profile["chrome"]["state"]): PillTone {
  switch (state) {
    case "running":
      return "success";
    case "starting":
    case "stopping":
      return "accent";
    case "error":
      return "danger";
    default:
      return "neutral";
  }
}

function chromeStatusText(p: Profile): string {
  switch (p.chrome.state) {
    case "running":
      if (p.chrome.mode === "plain") return t("profiles.signInActive");
      return t("profiles.engineActive");
    case "starting":
      return t("worker.wakingEngine");
    case "stopping":
      return t("profiles.stop") + "…";
    case "error":
      return t("worker.connectionIssue");
    default:
      return t("profiles.standby");
  }
}

function proxySummaryText(p: Profile): string {
  if (!p.proxy) return t("profiles.direct");
  const chk = p.proxy.lastCheck;
  if (!chk) return p.proxy.host;
  if (!chk.ok) return `${p.proxy.host} · Proxy failed`;
  const parts = [p.proxy.host];
  if (chk.countryCode) parts.push(chk.countryCode);
  if (chk.latencyMs != null) parts.push(`${chk.latencyMs}ms`);
  return parts.join(" · ");
}

function sessionTone(state: Profile["session"]["state"]): PillTone {
  switch (state) {
    case "signed_in":
      return "success";
    case "signed_out":
      return "warn";
    default:
      return "neutral";
  }
}

function formatCredits(credits: number | null): string {
  if (credits == null) return "— cr";
  return `${credits.toLocaleString()} cr`;
}

export function ProfilesScreen(props: {
  bridge: FlowDockBridge;
  onInspectBrowser: (profile: Profile) => void;
}) {
  const filter = signal<ProfileFilter>("all");
  const query = signal<string>("");

  // Add / Edit modal state
  const modalOpen = signal<boolean>(false);
  const editingId = signal<string | null>(null);
  const formName = signal<string>("");
  const formNote = signal<string>("");
  const formAvatar = signal<number>(0);
  const formProxyMode = signal<"keep" | "none" | "set">("none");
  const formProxyRaw = signal<string>("");
  const formTzMode = signal<FollowMode>("proxy");
  const formTzValue = signal<string>("");
  const formLangMode = signal<FollowMode>("proxy");
  const formLangValue = signal<string>("");
  const rawProxyCheck = signal<ProxyCheck | null>(null);

  // Bulk Add modal state
  const bulkOpen = signal<boolean>(false);
  const bulkPrefix = signal<string>("Profile");
  const bulkRaw = signal<string>("");

  const counts = computed(() => {
    const list = props.bridge.snapshot().profiles;
    return {
      all: list.length,
      running: list.filter(
        (p) => p.chrome.state === "running" || p.chrome.state === "starting",
      ).length,
      signin: list.filter((p) => p.session.state !== "signed_in").length,
      issues: list.filter(
        (p) => p.chrome.state === "error" || (p.proxy?.lastCheck != null && !p.proxy.lastCheck.ok),
      ).length,
    };
  });

  const bulkLineCount = computed(() => {
    return bulkRaw()
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l.length > 0 && !l.startsWith("#")).length;
  });

  const filterOptions = computed<ChipOption<ProfileFilter>[]>(() => {
    const c = counts();
    return [
      { value: "all", label: t("common.all"), badge: String(c.all) },
      {
        value: "running",
        label: t("profiles.active"),
        badge: String(c.running),
        dotColor: c.running > 0 ? STUDIO.tones.success.dot : STUDIO.textTertiary,
      },
      {
        value: "signin",
        label: t("profiles.needsSignIn"),
        badge: String(c.signin),
        dotColor: c.signin > 0 ? STUDIO.tones.warn.dot : STUDIO.textTertiary,
      },
      {
        value: "issues",
        label: t("profiles.issues"),
        badge: String(c.issues),
        dotColor: c.issues > 0 ? STUDIO.tones.danger.dot : STUDIO.textTertiary,
      },
    ];
  });

  const visibleProfiles = computed(() => {
    const f = filter();
    const q = query().trim().toLowerCase();
    return props.bridge.snapshot().profiles.filter((p) => {
      if (f === "running" && p.chrome.state !== "running" && p.chrome.state !== "starting") {
        return false;
      }
      if (f === "signin" && p.session.state === "signed_in") return false;
      if (
        f === "issues" &&
        p.chrome.state !== "error" &&
        !(p.proxy?.lastCheck != null && !p.proxy.lastCheck.ok)
      ) {
        return false;
      }
      if (
        q &&
        !p.name.toLowerCase().includes(q) &&
        !p.note.toLowerCase().includes(q) &&
        !(p.proxy?.host.toLowerCase().includes(q) ?? false)
      ) {
        return false;
      }
      return true;
    });
  });

  const openAddModal = () => {
    editingId.set(null);
    formName.set("");
    formNote.set("");
    formAvatar.set(props.bridge.snapshot().profiles.length % AVATAR_COLORS.length);
    formProxyMode.set("none");
    formProxyRaw.set("");
    formTzMode.set("proxy");
    formTzValue.set("");
    formLangMode.set("proxy");
    formLangValue.set("");
    rawProxyCheck.set(null);
    modalOpen.set(true);
  };

  const openEditModal = (p: Profile) => {
    editingId.set(p.id);
    formName.set(p.name);
    formNote.set(p.note);
    formAvatar.set(p.avatar);
    formProxyMode.set(p.proxy ? "keep" : "none");
    formProxyRaw.set("");
    formTzMode.set(p.network.prefs.timezone.mode);
    formTzValue.set(p.network.prefs.timezone.value ?? "");
    formLangMode.set(p.network.prefs.language.mode);
    formLangValue.set(p.network.prefs.language.value ?? "");
    rawProxyCheck.set(null);
    modalOpen.set(true);
  };

  const testFormProxy = async () => {
    const raw = formProxyRaw().trim();
    if (!raw) {
      props.bridge.notify("error", "Enter a proxy line to test.");
      return;
    }
    try {
      const res = await props.bridge.checkProxy({ raw });
      rawProxyCheck.set(res);
      props.bridge.notify(
        res.ok ? "ok" : "error",
        res.ok
          ? `Proxy OK · ${res.ip ?? ""} ${res.countryCode ?? ""} (${res.latencyMs ?? 0}ms)`
          : `Proxy failed: ${res.error ?? "unknown error"}`,
      );
    } catch {
      // handled
    }
  };

  const saveProfile = async () => {
    const name = formName().trim();
    if (!name) {
      props.bridge.notify("error", "Profile name is required.");
      return;
    }
    let proxy: ProxyChange;
    if (formProxyMode() === "set") {
      const raw = formProxyRaw().trim();
      if (!raw) {
        props.bridge.notify("error", "Enter a proxy line or switch to Direct.");
        return;
      }
      proxy = { mode: "set", raw };
    } else if (formProxyMode() === "keep" && editingId()) {
      proxy = { mode: "keep" };
    } else {
      proxy = { mode: "none" };
    }

    const input: ProfileInput = {
      name,
      avatar: formAvatar(),
      note: formNote().trim(),
      proxy,
      network: {
        timezone: {
          mode: formTzMode(),
          value: formTzMode() === "fixed" ? formTzValue().trim() || null : null,
        },
        language: {
          mode: formLangMode(),
          value: formLangMode() === "fixed" ? formLangValue().trim() || null : null,
        },
      },
    };

    try {
      const id = editingId();
      if (id) {
        await props.bridge.updateProfile(id, input);
        props.bridge.notify("ok", `Updated profile "${name}"`);
      } else {
        await props.bridge.createProfile(input);
        props.bridge.notify("ok", `Created profile "${name}"`);
      }
      modalOpen.set(false);
    } catch {
      // bridge notified
    }
  };

  const submitBulkAdd = async () => {
    const raw = bulkRaw().trim();
    if (!raw) {
      props.bridge.notify("error", "Paste at least one proxy line.");
      return;
    }
    try {
      const created = await props.bridge.bulkAddProfiles(raw, bulkPrefix().trim() || "Profile");
      bulkRaw.set("");
      bulkOpen.set(false);
      props.bridge.notify("ok", `Added ${created.length} profile${created.length === 1 ? "" : "s"}`);
    } catch {
      // handled
    }
  };

  return (
    <View testID="screen-profiles" style={{ flex: 1, minHeight: 0 }}>
      <Scroll style={{ flex: 1 }} contentStyle={{ padding: 20, gap: 16 }}>
        {/* Single Clean Top Toolbar Row */}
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
            options={filterOptions()}
            value={filter()}
            onChange={(v) => filter.set(v)}
          />
          <View style={{ flexDirection: "row", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <View style={{ width: 210 }}>
              <TextInput
                testID="profiles-search-input"
                value={query()}
                onChange={(v) => query.set(v)}
                placeholder="Search accounts or routes…"
                fontSize={12.5}
                minHeight={32}
                style={{ paddingVertical: 6 }}
              />
            </View>
            <ActionButton
              testID="profiles-bulk-btn"
              label="Batch Import"
              icon="layers"
              size="sm"
              variant="secondary"
              onPress={() => bulkOpen.set(true)}
            />
            <ActionButton
              testID="profiles-add-btn"
              label="Add Account"
              icon="plus"
              size="sm"
              variant="primary"
              onPress={openAddModal}
            />
          </View>
        </View>

        {/* Profiles Grid */}
        <If
          when={visibleProfiles().length > 0}
          else={
            <EmptyState
              icon="profiles"
              title={counts().all === 0 ? "No accounts connected" : "No matching accounts"}
              description={
                counts().all === 0
                  ? "Connect an account to unlock your credit pool, isolated generation slots, and optional network routing."
                  : "Try clearing your search or switching the active filter."
              }
              action={
                counts().all === 0 ? (
                  <ActionButton
                    label="Connect First Account"
                    icon="plus"
                    variant="primary"
                    size="sm"
                    onPress={openAddModal}
                  />
                ) : (
                  <ActionButton
                    label="Reset Filters"
                    size="sm"
                    variant="secondary"
                    onPress={() => {
                      filter.set("all");
                      query.set("");
                    }}
                  />
                )
              }
            />
          }
        >
          <View
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fill, minmax(360px, 1fr))",
              gap: 14,
            }}
          >
            <Each of={visibleProfiles()} key={(p) => p.id}>
              {(p) => {
                const isRunning = () => p().chrome.state === "running";
                const isStarting = () => p().chrome.state === "starting";
                const canStart = () =>
                  p().chrome.state === "stopped" || p().chrome.state === "error";
                const canStop = () => isRunning() || isStarting();
                const canDelete = () => canStart();
                const hasError = () =>
                  Boolean(p().chrome.error) ||
                  Boolean(p().proxy?.lastCheck && !p().proxy!.lastCheck!.ok);
                const errorSummary = () => {
                  if (p().chrome.error) return p().chrome.error!;
                  if (p().proxy?.lastCheck && !p().proxy!.lastCheck!.ok) {
                    return p().proxy!.lastCheck!.error ?? "Proxy unreachable";
                  }
                  return "";
                };

                return (
                  <Card
                    testID={`profile-card-${p().id}`}
                    padding={16}
                    style={{ gap: 12 }}
                  >
                    {/* Top Row: Avatar, Name + 1-line Note, Right-Aligned Credits + Session Pill */}
                    <View style={{ flexDirection: "row", alignItems: "flex-start", gap: 10 }}>
                      <AvatarBadge index={p().avatar} name={p().name} size={34} />
                      <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
                        <Text
                          style={{
                            fontSize: 14,
                            fontWeight: "650",
                            letterSpacing: -0.2,
                            color: STUDIO.textPrimary,
                            numberOfLines: 1,
                          }}
                        >
                          {p().name}
                        </Text>
                        <Text
                          style={{
                            fontSize: 11.5,
                            color: STUDIO.textSecondary,
                            numberOfLines: 1,
                          }}
                        >
                          {p().note || "Creative quota account"}
                        </Text>
                      </View>
                      <View style={{ alignItems: "flex-end", gap: 4, flexShrink: 0 }}>
                        <Text
                          style={{
                            fontSize: 12,
                            fontWeight: "600",
                            color:
                              p().flow.credits != null
                                ? STUDIO.textPrimary
                                : STUDIO.textTertiary,
                            ...MONO_TEXT,
                          }}
                        >
                          {formatCredits(p().flow.credits)}
                        </Text>
                        <Pill
                          label={
                            p().session.state === "signed_in"
                              ? "Signed In"
                              : p().session.state === "signed_out"
                                ? "Signed Out"
                                : "Unchecked"
                          }
                          tone={sessionTone(p().session.state)}
                          dot
                        />
                      </View>
                    </View>

                    {/* Clean Single Inline Telemetry Strip (no recessed dark box) */}
                    <View
                      style={{
                        flexDirection: "row",
                        alignItems: "center",
                        flexWrap: "wrap",
                        gap: 6,
                      }}
                    >
                      <View
                        style={{
                          width: 6,
                          height: 6,
                          borderRadius: 3,
                          backgroundColor: STUDIO.tones[chromeTone(p().chrome.state)].dot,
                          ...(isRunning() || isStarting()
                            ? {
                                animationName: "pulse",
                                animationDuration: "1600ms",
                                animationIterationCount: "infinite",
                              }
                            : {}),
                        }}
                      />
                      <Text
                        style={{
                          fontSize: 12,
                          fontWeight: "500",
                          color: isRunning() ? STUDIO.textPrimary : STUDIO.textSecondary,
                        }}
                      >
                        {chromeStatusText(p())}
                      </Text>
                      <Text style={{ fontSize: 12, color: STUDIO.textTertiary }}>·</Text>
                      <Text
                        style={{
                          fontSize: 11.5,
                          color:
                            p().proxy?.lastCheck && !p().proxy!.lastCheck!.ok
                              ? STUDIO.tones.danger.fg
                              : STUDIO.textSecondary,
                          ...MONO_TEXT,
                        }}
                      >
                        {proxySummaryText(p())}
                      </Text>
                      <If when={isRunning() && p().chrome.controlMode !== "agent_managed"}>
                        <Pill
                          label={
                            p().chrome.controlMode === "needs_human"
                              ? "Needs Human"
                              : "Human Takeover"
                          }
                          tone={
                            p().chrome.controlMode === "needs_human" ? "danger" : "warn"
                          }
                        />
                      </If>
                      <If when={p().chrome.parked}>
                        <Text style={{ fontSize: 11.5, color: STUDIO.textTertiary }}>
                          · Parked
                        </Text>
                      </If>
                      <If when={p().chrome.resting}>
                        <Text style={{ fontSize: 11.5, color: STUDIO.tones.warn.fg }}>
                          · Resting
                        </Text>
                      </If>
                    </View>

                    {/* Soft Rose Callout ONLY on Actual Errors */}
                    <If when={hasError()}>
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
                            fontSize: 11.5,
                            color: STUDIO.tones.danger.fg,
                            flex: 1,
                            numberOfLines: 2,
                          }}
                        >
                          {errorSummary()}
                        </Text>
                      </View>
                    </If>

                    <If when={p().chrome.takeoverReason}>
                      {(reason) => (
                        <View
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            gap: 8,
                            paddingHorizontal: 10,
                            paddingVertical: 7,
                            borderRadius: 8,
                            borderCurve: "continuous",
                            backgroundColor: STUDIO.tones.warn.bg,
                            borderWidth: 1,
                            borderColor: STUDIO.tones.warn.border,
                          }}
                        >
                          <Icon name="user" size={13} color={STUDIO.tones.warn.dot} />
                          <Text
                            style={{
                              fontSize: 11.5,
                              color: STUDIO.tones.warn.fg,
                              flex: 1,
                              numberOfLines: 2,
                            }}
                          >
                            Takeover: {reason()}
                          </Text>
                        </View>
                      )}
                    </If>

                    {/* Unified, Crystal-Clear Action Semantics */}
                    <View style={{ flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 6 }}>
                      <If when={canStart()}>
                        <If
                          when={p().session.state === "signed_in"}
                          else={
                            <>
                              <ActionButton
                                label="Sign In"
                                icon="user"
                                size="sm"
                                variant="primary"
                                loading={props.bridge.busy() === `chrome:${p().id}`}
                                onPress={() => void props.bridge.startChrome(p().id, "plain")}
                              />
                              <ActionButton
                                label="Warm Engine"
                                icon="play"
                                size="sm"
                                variant="ghost"
                                loading={props.bridge.busy() === `chrome:${p().id}`}
                                onPress={() => void props.bridge.startChrome(p().id, "control")}
                              />
                            </>
                          }
                        >
                          <ActionButton
                            label="Warm Engine"
                            icon="play"
                            size="sm"
                            variant="secondary"
                            loading={props.bridge.busy() === `chrome:${p().id}`}
                            onPress={() => void props.bridge.startChrome(p().id, "control")}
                          />
                          <ActionButton
                            label="Re-auth"
                            icon="user"
                            size="sm"
                            variant="ghost"
                            loading={props.bridge.busy() === `chrome:${p().id}`}
                            onPress={() => void props.bridge.startChrome(p().id, "plain")}
                          />
                        </If>
                      </If>

                      <If when={isRunning()}>
                        <ActionButton
                          label="Inspect Session"
                          icon="browsers"
                          size="sm"
                          variant="secondary"
                          onPress={() => props.onInspectBrowser(p())}
                        />
                        <If
                          when={p().chrome.controlMode !== "agent_managed"}
                          else={
                            <ActionButton
                              label="Take Over"
                              size="sm"
                              variant="ghost"
                              loading={props.bridge.busy() === `takeover:${p().id}`}
                              onPress={() => {
                                void props.bridge.takeOverBrowser(p().id);
                                props.onInspectBrowser(p());
                              }}
                            />
                          }
                        >
                          <ActionButton
                            label="Resume Auto"
                            size="sm"
                            variant="primary"
                            loading={props.bridge.busy() === `handback:${p().id}`}
                            onPress={() => void props.bridge.handBackBrowser(p().id)}
                          />
                        </If>
                      </If>

                      <If when={canStop()}>
                        <ActionButton
                          label="Stop"
                          size="sm"
                          variant="danger"
                          loading={props.bridge.busy() === `chrome:${p().id}`}
                          onPress={() => void props.bridge.stopChrome(p().id)}
                        />
                      </If>
                    </View>

                    {/* Quiet Bottom Utility Row */}
                    <View
                      style={{
                        borderTopWidth: 1,
                        borderTopColor: STUDIO.borderSubtle,
                        paddingTop: 9,
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                        flexWrap: "wrap",
                        gap: 6,
                      }}
                    >
                      <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
                        <ActionButton
                          label="Check Session"
                          size="xs"
                          variant="ghost"
                          loading={props.bridge.busy() === `session:${p().id}`}
                          onPress={() => void props.bridge.refreshSession(p().id)}
                        />
                        <If when={p().proxy}>
                          <ActionButton
                            label="Check Proxy"
                            size="xs"
                            variant="ghost"
                            loading={props.bridge.busy() === `proxy:${p().id}`}
                            onPress={() => void props.bridge.checkProxy({ profileId: p().id })}
                          />
                        </If>
                      </View>
                      <View style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
                        <ActionButton
                          label="Edit"
                          icon="edit"
                          size="xs"
                          variant="ghost"
                          onPress={() => openEditModal(p())}
                        />
                        <Button
                          testID={`profile-delete-${p().name}`}
                          disabled={!canDelete()}
                          onPress={() => void props.bridge.deleteProfile(p().id)}
                          style={{
                            flexDirection: "row",
                            alignItems: "center",
                            gap: 5,
                            paddingHorizontal: 8,
                            paddingVertical: 4,
                            borderRadius: 7,
                            borderCurve: "continuous",
                            backgroundColor: "transparent",
                            cursor: "pointer",
                            ...SMOOTH_TRANSITION,
                          }}
                          hoverStyle={{
                            backgroundColor: STUDIO.tones.danger.bg,
                          }}
                          activeStyle={{ opacity: 0.8 }}
                          disabledStyle={{ opacity: 0.35 }}
                        >
                          <Icon name="trash" size={12} color={STUDIO.tones.danger.fg} />
                          <Text
                            style={{
                              fontSize: 11.5,
                              fontWeight: "500",
                              color: STUDIO.tones.danger.fg,
                            }}
                          >
                            Delete
                          </Text>
                        </Button>
                      </View>
                    </View>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>
      </Scroll>

      {/* Add / Edit Account Modal */}
      <ModalDialog
        testID="profile-modal"
        open={modalOpen()}
        title={editingId() ? "Edit Account" : "Add Account"}
        subtitle="Each account maintains its own isolated quota pool, encrypted credentials, and optional network route."
        onClose={() => modalOpen.set(false)}
        width={540}
        footer={
          <View style={{ flexDirection: "row", gap: 8 }}>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => modalOpen.set(false)}
            />
            <ActionButton
              testID="profile-save-btn"
              label={editingId() ? "Save Changes" : "Create Profile"}
              variant="primary"
              loading={
                props.bridge.busy() === "profile:save" ||
                (editingId() !== null && props.bridge.busy() === `profile:save:${editingId()}`)
              }
              onPress={() => void saveProfile()}
            />
          </View>
        }
      >
        <Scroll style={{ maxHeight: 430 }} contentStyle={{ gap: 14 }}>
          <Field label="Profile Name">
            <TextInput
              testID="profile-name-input"
              value={formName()}
              onChange={(v) => formName.set(v)}
              placeholder="e.g. Studio US-01"
            />
          </Field>

          <Field label="Note (optional)">
            <TextInput
              testID="profile-note-input"
              value={formNote()}
              onChange={(v) => formNote.set(v)}
              placeholder="Account label, plan tier, or region notes"
            />
          </Field>

          <Field label="Avatar Color">
            <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
              <Each of={AVATAR_COLORS} key={(c) => c}>
                {(color, idx) => (
                  <Button
                    onPress={() => formAvatar.set(idx())}
                    style={{
                      width: 28,
                      height: 28,
                      borderRadius: 14,
                      backgroundColor: color(),
                      borderWidth: formAvatar() === idx() ? 2.5 : 1,
                      borderColor:
                        formAvatar() === idx()
                          ? STUDIO.textPrimary
                          : "rgba(255, 255, 255, 0.16)",
                      boxShadow:
                        formAvatar() === idx()
                          ? `0 0 0 3px ${color()}44`
                          : undefined,
                      cursor: "pointer",
                      ...SMOOTH_TRANSITION,
                    }}
                  />
                )}
              </Each>
            </View>
          </Field>

          <Field label="Proxy Route">
            <ChipGroup
              variant="segmented"
              options={editingId() ? PROXY_EDIT_OPTIONS : PROXY_MODE_OPTIONS}
              value={formProxyMode()}
              onChange={(v) => formProxyMode.set(v)}
            />
          </Field>

          <If when={formProxyMode() === "set"}>
            <Field
              label="Proxy Address"
              hint="Supports http://, https://, socks5://, host:port, or host:port:user:pass"
            >
              <View style={{ flexDirection: "row", gap: 8, alignItems: "center" }}>
                <View style={{ flex: 1 }}>
                  <TextInput
                    testID="profile-proxy-input"
                    value={formProxyRaw()}
                    onChange={(v) => formProxyRaw.set(v)}
                    placeholder="socks5://user:pass@1.2.3.4:1080"
                  />
                </View>
                <ActionButton
                  label="Test"
                  size="sm"
                  variant="secondary"
                  loading={props.bridge.busy() === "proxy:raw"}
                  onPress={() => void testFormProxy()}
                />
              </View>
            </Field>
            <If when={rawProxyCheck()}>
              {(chk) => (
                <View
                  style={{
                    paddingHorizontal: 11,
                    paddingVertical: 8,
                    borderRadius: 9,
                    backgroundColor: chk().ok
                      ? STUDIO.tones.success.bg
                      : STUDIO.tones.danger.bg,
                    borderWidth: 1,
                    borderColor: chk().ok
                      ? STUDIO.tones.success.border
                      : STUDIO.tones.danger.border,
                  }}
                >
                  <Text
                    style={{
                      fontSize: 12,
                      fontWeight: "600",
                      color: chk().ok
                        ? STUDIO.tones.success.fg
                        : STUDIO.tones.danger.fg,
                      ...TABULAR_NUMS,
                    }}
                  >
                    {chk().ok
                      ? `Reachable · ${chk().ip ?? ""} (${chk().countryCode ?? ""}) ${chk().latencyMs ?? 0}ms`
                      : `Check failed: ${chk().error ?? "Error"}`}
                  </Text>
                </View>
              )}
            </If>
          </If>

          <Field label="Timezone Emulation">
            <ChipGroup
              variant="segmented"
              options={FOLLOW_MODE_OPTIONS}
              value={formTzMode()}
              onChange={(v) => formTzMode.set(v)}
            />
          </Field>
          <If when={formTzMode() === "fixed"}>
            <TextInput
              value={formTzValue()}
              onChange={(v) => formTzValue.set(v)}
              placeholder="e.g. America/Los_Angeles"
            />
          </If>

          <Field label="Language Emulation">
            <ChipGroup
              variant="segmented"
              options={FOLLOW_MODE_OPTIONS}
              value={formLangMode()}
              onChange={(v) => formLangMode.set(v)}
            />
          </Field>
          <If when={formLangMode() === "fixed"}>
            <TextInput
              value={formLangValue()}
              onChange={(v) => formLangValue.set(v)}
              placeholder="e.g. en-US"
            />
          </If>
        </Scroll>
      </ModalDialog>

      {/* Bulk Add Proxy Modal */}
      <ModalDialog
        testID="bulk-proxy-modal"
        open={bulkOpen()}
        title="Bulk Add Profiles from Proxy List"
        subtitle="Creates one isolated profile per proxy line. Blank lines and # comments are skipped."
        onClose={() => bulkOpen.set(false)}
        width={520}
        footer={
          <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
            <If when={bulkLineCount() > 0}>
              <Text style={{ fontSize: 11.5, color: STUDIO.textSecondary, ...TABULAR_NUMS }}>
                {bulkLineCount()} proxy line{bulkLineCount() === 1 ? "" : "s"} detected
              </Text>
            </If>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => bulkOpen.set(false)}
            />
            <ActionButton
              testID="bulk-proxy-submit-btn"
              label="Import Profiles"
              icon="layers"
              variant="primary"
              loading={props.bridge.busy() === "profile:bulk"}
              onPress={() => void submitBulkAdd()}
            />
          </View>
        }
      >
        <View style={{ gap: 12 }}>
          <Field label="Name Prefix">
            <TextInput
              testID="bulk-prefix-input"
              value={bulkPrefix()}
              onChange={(v) => bulkPrefix.set(v)}
              placeholder="Profile"
            />
          </Field>
          <Field label="Proxy List (one per line)">
            <TextInput
              testID="bulk-raw-input"
              value={bulkRaw()}
              onChange={(v) => bulkRaw.set(v)}
              placeholder={"1.2.3.4:8080\nsocks5://user:pass@5.6.7.8:1080"}
              multiline
              minHeight={136}
            />
          </Field>
        </View>
      </ModalDialog>
    </View>
  );
}
