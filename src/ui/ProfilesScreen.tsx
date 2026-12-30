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
import {
  ActionButton,
  AVATAR_COLORS,
  AvatarBadge,
  Card,
  ChipGroup,
  Field,
  ModalDialog,
  Pill,
  SectionHeader,
  TextInput,
  type ChipOption,
  type PillTone,
} from "./primitives";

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

  const filterOptions = computed<ChipOption<ProfileFilter>[]>(() => {
    const c = counts();
    return [
      { value: "all", label: "All", badge: String(c.all) },
      { value: "running", label: "Running", badge: String(c.running) },
      { value: "signin", label: "Needs Sign-in", badge: String(c.signin) },
      { value: "issues", label: "Issues", badge: String(c.issues) },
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
        <SectionHeader
          title="Profiles"
          subtitle={`${counts().all} profiles · ${counts().running} Chrome running · isolated profile + proxy per worker`}
          actions={
            <View style={{ flexDirection: "row", gap: 8 }}>
              <ActionButton
                testID="profiles-bulk-btn"
                label="Bulk Add Proxies"
                size="sm"
                variant="secondary"
                onPress={() => bulkOpen.set(true)}
              />
              <ActionButton
                testID="profiles-add-btn"
                label="Add Profile"
                size="sm"
                variant="primary"
                onPress={openAddModal}
              />
            </View>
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
          <View style={{ width: 250 }}>
            <TextInput
              testID="profiles-search-input"
              value={query()}
              onChange={(v) => query.set(v)}
              placeholder="Search profiles or hosts..."
            />
          </View>
        </View>

        <If
          when={visibleProfiles().length > 0}
          else={
            <Card style={{ alignItems: "center", paddingVertical: 40, gap: 10 }}>
              <Text class="text-foreground" style={{ fontSize: 15, fontWeight: "600" }}>
                {counts().all === 0 ? "No profiles yet" : "No matching profiles"}
              </Text>
              <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
                Create a profile to run an isolated Chrome instance with its own proxy and Google Flow session.
              </Text>
              <If when={counts().all === 0}>
                <ActionButton
                  label="Create First Profile"
                  variant="primary"
                  size="sm"
                  onPress={openAddModal}
                />
              </If>
            </Card>
          }
        >
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 14 }}>
            <Each of={visibleProfiles()} key={(p) => p.id}>
              {(p) => {
                const isRunning = () => p().chrome.state === "running";
                const isStarting = () => p().chrome.state === "starting";
                const canStart = () =>
                  p().chrome.state === "stopped" || p().chrome.state === "error";
                const canStop = () => isRunning() || isStarting();
                const canDelete = () => canStart();

                return (
                  <Card
                    testID={`profile-card-${p().id}`}
                    style={{ width: 356, gap: 12 }}
                  >
                    {/* Header */}
                    <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                      <AvatarBadge index={p().avatar} name={p().name} size={38} />
                      <View style={{ flex: 1, minWidth: 0 }}>
                        <Text
                          class="text-foreground"
                          style={{ fontSize: 15, fontWeight: "700", numberOfLines: 1 }}
                        >
                          {p().name}
                        </Text>
                        <If when={p().note}>
                          <Text
                            class="text-muted-foreground"
                            style={{ fontSize: 12, numberOfLines: 1 }}
                          >
                            {p().note}
                          </Text>
                        </If>
                      </View>
                      <Pill
                        label={
                          p().flow.credits != null
                            ? `${p().flow.credits} cr`
                            : "Credits ?"
                        }
                        tone={p().flow.credits != null ? "accent" : "neutral"}
                      />
                    </View>

                    {/* Status Pills */}
                    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                      <Pill
                        label={`Chrome: ${p().chrome.state}`}
                        tone={chromeTone(p().chrome.state)}
                      />
                      <If when={p().chrome.parked}>
                        <Pill label="Parked" tone="neutral" />
                      </If>
                      <If when={p().chrome.resting}>
                        <Pill label="Resting" tone="warn" />
                      </If>
                      <Pill
                        label={
                          p().session.state === "signed_in"
                            ? "Signed In"
                            : p().session.state === "signed_out"
                              ? "Signed Out"
                              : "Session Unknown"
                        }
                        tone={sessionTone(p().session.state)}
                      />
                    </View>

                    {/* Proxy Box */}
                    <View class="bg-muted rounded-lg px-3 py-2" style={{ gap: 3 }}>
                      <Text class="text-foreground" style={{ fontSize: 12, fontWeight: "600" }}>
                        {p().proxy
                          ? `${p().proxy!.scheme}://${p().proxy!.host}:${p().proxy!.port}${p().proxy!.username ? ` (${p().proxy!.username})` : ""}`
                          : "Direct Connection (No Proxy)"}
                      </Text>
                      <If when={p().proxy?.lastCheck}>
                        {(chk) => (
                          <Text
                            style={{
                              fontSize: 11,
                              color: chk().ok ? "#248A3D" : "#D70015",
                            }}
                          >
                            {chk().ok
                              ? `OK · ${chk().ip ?? ""} ${chk().countryCode ?? ""} ${chk().latencyMs != null ? `(${chk().latencyMs}ms)` : ""}`
                              : `Failed · ${chk().error ?? "Unreachable"}`}
                          </Text>
                        )}
                      </If>
                      <If when={p().chrome.error}>
                        {(err) => (
                          <Text style={{ fontSize: 11, color: "#D70015" }}>
                            Chrome error: {err()}
                          </Text>
                        )}
                      </If>
                    </View>

                    {/* Primary Chrome Controls */}
                    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 6 }}>
                      <If when={canStart()}>
                        <ActionButton
                          label="Open Chrome"
                          size="sm"
                          variant="primary"
                          loading={props.bridge.busy() === `chrome:${p().id}`}
                          onPress={() => void props.bridge.startChrome(p().id, "control")}
                        />
                        <ActionButton
                          label="Sign In"
                          size="sm"
                          variant="secondary"
                          loading={props.bridge.busy() === `chrome:${p().id}`}
                          onPress={() => void props.bridge.startChrome(p().id, "plain")}
                        />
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
                      <If when={isRunning()}>
                        <ActionButton
                          label="Focus"
                          size="sm"
                          variant="secondary"
                          onPress={() => void props.bridge.focusChrome(p().id)}
                        />
                        <ActionButton
                          label="Park"
                          size="sm"
                          variant="secondary"
                          onPress={() => void props.bridge.parkChrome(p().id)}
                        />
                        <ActionButton
                          label="Live View"
                          size="sm"
                          variant="secondary"
                          onPress={() => props.onInspectBrowser(p())}
                        />
                      </If>
                    </View>

                    {/* Utility Controls */}
                    <View
                      class="border-t border-border"
                      style={{
                        paddingTop: 8,
                        flexDirection: "row",
                        flexWrap: "wrap",
                        gap: 6,
                        justifyContent: "space-between",
                      }}
                    >
                      <View style={{ flexDirection: "row", gap: 6 }}>
                        <If when={p().proxy}>
                          <ActionButton
                            label="Check Proxy"
                            size="sm"
                            variant="ghost"
                            loading={props.bridge.busy() === `proxy:${p().id}`}
                            onPress={() => void props.bridge.checkProxy({ profileId: p().id })}
                          />
                        </If>
                        <ActionButton
                          label="Check Session"
                          size="sm"
                          variant="ghost"
                          loading={props.bridge.busy() === `session:${p().id}`}
                          onPress={() => void props.bridge.refreshSession(p().id)}
                        />
                      </View>
                      <View style={{ flexDirection: "row", gap: 6 }}>
                        <ActionButton
                          label="Edit"
                          size="sm"
                          variant="ghost"
                          onPress={() => openEditModal(p())}
                        />
                        <ActionButton
                          testID={`profile-delete-${p().name}`}
                          label="Delete"
                          size="sm"
                          variant="ghost"
                          disabled={!canDelete()}
                          onPress={() => void props.bridge.deleteProfile(p().id)}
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

      {/* Add / Edit Profile Modal */}
      <ModalDialog
        testID="profile-modal"
        open={modalOpen()}
        title={editingId() ? "Edit Profile" : "Add Profile"}
        subtitle="Each profile gets an isolated Chrome user-data directory, cookies, and optional proxy."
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
        <Scroll style={{ maxHeight: 420 }} contentStyle={{ gap: 12 }}>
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
            <View style={{ flexDirection: "row", gap: 8 }}>
              <Each of={AVATAR_COLORS} key={(c) => c}>
                {(color, idx) => (
                  <Button
                    onPress={() => formAvatar.set(idx())}
                    style={{
                      width: 28,
                      height: 28,
                      borderRadius: 14,
                      backgroundColor: color(),
                      borderWidth: formAvatar() === idx() ? 3 : 0,
                      borderColor: "#FFFFFF",
                    }}
                  />
                )}
              </Each>
            </View>
          </Field>

          <Field label="Proxy">
            <ChipGroup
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
                <Text style={{ fontSize: 12, color: chk().ok ? "#248A3D" : "#D70015" }}>
                  {chk().ok
                    ? `Reachable: ${chk().ip ?? ""} (${chk().countryCode ?? ""}) ${chk().latencyMs ?? 0}ms`
                    : `Check failed: ${chk().error ?? "Error"}`}
                </Text>
              )}
            </If>
          </If>

          <Field label="Timezone Emulation">
            <ChipGroup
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
        subtitle="Creates one profile per proxy line. Blank lines and # comments are skipped."
        onClose={() => bulkOpen.set(false)}
        width={520}
        footer={
          <View style={{ flexDirection: "row", gap: 8 }}>
            <ActionButton
              label="Cancel"
              variant="ghost"
              onPress={() => bulkOpen.set(false)}
            />
            <ActionButton
              testID="bulk-proxy-submit-btn"
              label="Import Profiles"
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
              minHeight={130}
            />
          </Field>
        </View>
      </ModalDialog>
    </View>
  );
}
