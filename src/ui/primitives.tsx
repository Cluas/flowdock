import { Text, View, type JSX, type ViewStyle } from "nsh";
import { Button, Dialog, Input, Switch } from "nsh/base";
import type { ToastNotice } from "../bridge";

export type ScreenId =
  | "studio"
  | "queue"
  | "library"
  | "profiles"
  | "browsers"
  | "characters"
  | "settings";

export const AVATAR_COLORS = [
  "#007AFF",
  "#34C759",
  "#AF52DE",
  "#FF9500",
  "#FF2D55",
  "#5856D6",
  "#00C7BE",
  "#FF3B30",
] as const;

export function fileUrl(path: string | null | undefined): string {
  if (!path) return "";
  if (
    path.startsWith("file://") ||
    path.startsWith("http://") ||
    path.startsWith("https://") ||
    path.startsWith("data:")
  ) {
    return path;
  }
  return `file://${path}`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatTimeAgo(ts: number | null | undefined): string {
  if (!ts) return "—";
  const diff = Math.max(0, Date.now() - ts);
  const sec = Math.floor(diff / 1000);
  if (sec < 60) return `${sec}s ago`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m ago`;
  const hr = Math.floor(min / 60);
  if (hr < 24) return `${hr}h ago`;
  const day = Math.floor(hr / 24);
  return `${day}d ago`;
}

export function stageLabel(stage: string | null | undefined): string {
  switch (stage) {
    case "waiting":
      return "Waiting";
    case "opening":
      return "Opening Chrome";
    case "project":
      return "Opening Project";
    case "settings":
      return "Configuring Model";
    case "assets":
      return "Uploading Assets";
    case "images":
      return "Attaching Frames";
    case "prompt":
      return "Entering Prompt";
    case "price":
      return "Checking Price";
    case "submitting":
      return "Submitting";
    case "generating":
      return "Generating";
    case "downloading":
      return "Downloading";
    default:
      return stage ?? "Queued";
  }
}

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md";

export function ActionButton(props: {
  label: string;
  onPress?: () => void;
  variant?: ButtonVariant;
  size?: ButtonSize;
  disabled?: boolean;
  loading?: boolean;
  selected?: boolean;
  testID?: string;
  style?: ViewStyle;
}) {
  const variantClass = () => {
    switch (props.variant ?? "secondary") {
      case "primary":
        return "bg-primary border border-primary hover:opacity-90 active:opacity-80";
      case "danger":
        return "bg-destructive border border-destructive hover:opacity-90 active:opacity-80";
      case "ghost":
        return "bg-transparent border border-transparent hover:bg-accent active:opacity-80";
      default:
        return "bg-secondary border border-border hover:bg-accent active:opacity-80";
    }
  };

  const textClass = () => {
    switch (props.variant ?? "secondary") {
      case "primary":
        return "text-primary-foreground font-semibold";
      case "danger":
        return "text-white font-semibold";
      case "ghost":
        return "text-foreground font-medium";
      default:
        return "text-secondary-foreground font-medium";
    }
  };

  const sizeClass = () =>
    (props.size ?? "md") === "sm" ? "px-2.5 py-1.5 rounded-md" : "px-3.5 py-2 rounded-lg";

  const textSize = () => ((props.size ?? "md") === "sm" ? 12 : 13);

  return (
    <Button
      testID={props.testID}
      disabled={Boolean(props.disabled || props.loading)}
      selected={props.selected}
      onPress={props.onPress}
      class={`flex-row items-center justify-center disabled:opacity-45 ${sizeClass()} ${variantClass()}`}
      style={props.style}
    >
      <Text class={textClass()} style={{ fontSize: textSize() }}>
        {props.loading ? `${props.label}…` : props.label}
      </Text>
    </Button>
  );
}

export type PillTone = "neutral" | "accent" | "success" | "warn" | "danger";

export function Pill(props: { label: string; tone?: PillTone; testID?: string }) {
  const colors = (): { bg: string; fg: string; border: string } => {
    switch (props.tone ?? "neutral") {
      case "accent":
        return { bg: "#007AFF1A", fg: "#007AFF", border: "#007AFF44" };
      case "success":
        return { bg: "#34C7591A", fg: "#248A3D", border: "#34C75944" };
      case "warn":
        return { bg: "#FF95001A", fg: "#B25000", border: "#FF950044" };
      case "danger":
        return { bg: "#FF3B301A", fg: "#D70015", border: "#FF3B3044" };
      default:
        return { bg: "#8E8E931A", fg: "#636366", border: "#8E8E9333" };
    }
  };

  return (
    <View
      testID={props.testID}
      style={{
        paddingHorizontal: 8,
        paddingVertical: 3,
        borderRadius: 999,
        backgroundColor: colors().bg,
        borderWidth: 1,
        borderColor: colors().border,
        alignSelf: "flex-start",
      }}
    >
      <Text style={{ fontSize: 11, fontWeight: "600", color: colors().fg }}>{props.label}</Text>
    </View>
  );
}

export function Card(props: {
  children?: JSX.Element;
  class?: string;
  style?: ViewStyle;
  testID?: string;
}) {
  return (
    <View
      testID={props.testID}
      class={`bg-card border border-border rounded-xl p-4 ${props.class ?? ""}`}
      style={props.style}
    >
      {props.children}
    </View>
  );
}

export function SectionHeader(props: {
  title: string;
  subtitle?: string;
  actions?: JSX.Element;
}) {
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 12,
        marginBottom: 14,
      }}
    >
      <View style={{ flex: 1, gap: 2 }}>
        <Text class="text-foreground" style={{ fontSize: 22, fontWeight: "700" }}>
          {props.title}
        </Text>
        <If when={props.subtitle}>
          <Text class="text-muted-foreground" style={{ fontSize: 13 }}>
            {props.subtitle}
          </Text>
        </If>
      </View>
      <If when={props.actions}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
          {props.actions}
        </View>
      </If>
    </View>
  );
}

export function Field(props: { label: string; hint?: string; children?: JSX.Element }) {
  return (
    <View style={{ gap: 5 }}>
      <Text class="text-foreground" style={{ fontSize: 12, fontWeight: "600" }}>
        {props.label}
      </Text>
      {props.children}
      <If when={props.hint}>
        <Text class="text-muted-foreground" style={{ fontSize: 11 }}>
          {props.hint}
        </Text>
      </If>
    </View>
  );
}

export function TextInput(props: {
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  multiline?: boolean;
  masked?: boolean;
  readonly?: boolean;
  testID?: string;
  minHeight?: number;
  onSubmit?: (text: string) => void;
}) {
  return (
    <Input
      testID={props.testID}
      value={props.value}
      placeholder={props.placeholder}
      multiline={props.multiline}
      masked={props.masked}
      readonly={props.readonly}
      onChange={(e) => props.onChange(e.value)}
      onSubmit={props.onSubmit ? (e) => props.onSubmit?.(e.text) : undefined}
      class="bg-background text-foreground border border-input rounded-lg px-3 py-2"
      style={{
        fontSize: 13,
        minHeight: props.minHeight ?? (props.multiline ? 76 : 36),
      }}
    />
  );
}

export function ToggleSwitch(props: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label?: string;
  disabled?: boolean;
  testID?: string;
}) {
  return (
    <Switch
      testID={props.testID}
      checked={props.checked}
      disabled={props.disabled}
      onChange={(e) => props.onChange(e.checked)}
      class="flex-row items-center gap-2.5 disabled:opacity-45"
      trackClass="w-10 h-6 rounded-full bg-muted checked:bg-primary p-0.5 justify-center"
      thumbClass="w-5 h-5 rounded-full bg-white checked:translate-x-4"
    >
      <If when={props.label}>
        <Text class="text-foreground" style={{ fontSize: 13, fontWeight: "500" }}>
          {props.label}
        </Text>
      </If>
    </Switch>
  );
}

export interface ChipOption<T extends string> {
  value: T;
  label: string;
  badge?: string;
  testID?: string;
}

export function ChipGroup<T extends string>(props: {
  options: readonly ChipOption<T>[];
  value: T;
  onChange: (value: T) => void;
  wrap?: boolean;
}) {
  return (
    <View
      style={{
        flexDirection: "row",
        flexWrap: props.wrap === false ? "nowrap" : "wrap",
        gap: 6,
      }}
    >
      <Each of={props.options} key={(o) => o.value}>
        {(opt) => {
          const active = () => props.value === opt().value;
          return (
            <Button
              testID={opt().testID}
              selected={active()}
              onPress={() => props.onChange(opt().value)}
              class={`px-3 py-1.5 rounded-lg border ${
                active()
                  ? "bg-primary border-primary"
                  : "bg-secondary border-border hover:bg-accent"
              }`}
            >
              <View style={{ flexDirection: "row", alignItems: "center", gap: 5 }}>
                <Text
                  class={active() ? "text-primary-foreground" : "text-secondary-foreground"}
                  style={{ fontSize: 12, fontWeight: active() ? "600" : "500" }}
                >
                  {opt().label}
                </Text>
                <If when={opt().badge}>
                  <Text
                    class={active() ? "text-primary-foreground" : "text-muted-foreground"}
                    style={{ fontSize: 11, opacity: 0.8 }}
                  >
                    {opt().badge}
                  </Text>
                </If>
              </View>
            </Button>
          );
        }}
      </Each>
    </View>
  );
}

export function AvatarBadge(props: { index: number; name: string; size?: number }) {
  const size = () => props.size ?? 32;
  const color = () => AVATAR_COLORS[Math.abs(props.index) % AVATAR_COLORS.length];
  const initials = () => {
    const clean = props.name.trim();
    if (!clean) return "P";
    const parts = clean.split(/\s+/);
    if (parts.length >= 2) return (parts[0][0] + parts[1][0]).toUpperCase();
    return clean.slice(0, 2).toUpperCase();
  };

  return (
    <View
      style={{
        width: size(),
        height: size(),
        borderRadius: size() / 2,
        backgroundColor: color(),
        alignItems: "center",
        justifyContent: "center",
      }}
    >
      <Text style={{ color: "#FFFFFF", fontSize: Math.max(10, Math.floor(size() * 0.38)), fontWeight: "700" }}>
        {initials()}
      </Text>
    </View>
  );
}

export function ModalDialog(props: {
  open: boolean;
  title: string;
  subtitle?: string;
  onClose: () => void;
  children?: JSX.Element;
  footer?: JSX.Element;
  width?: number;
  testID?: string;
}) {
  return (
    <Dialog
      testID={props.testID}
      open={props.open}
      animation="fade"
      accessibilityLabel={props.title}
      onOpenChange={(e) => {
        if (!e.open) props.onClose();
      }}
      backdropStyle={{ backgroundColor: "#00000066" }}
      style={{
        flex: 1,
        alignItems: "center",
        justifyContent: "center",
        padding: 24,
      }}
    >
      <View
        class="bg-card border border-border rounded-2xl p-5"
        style={{
          width: props.width ?? 520,
          maxWidth: "100%",
          maxHeight: "90%",
          gap: 14,
        }}
      >
        <View
          style={{
            flexDirection: "row",
            alignItems: "flex-start",
            justifyContent: "space-between",
            gap: 12,
          }}
        >
          <View style={{ flex: 1, gap: 2 }}>
            <Text class="text-foreground" style={{ fontSize: 17, fontWeight: "700" }}>
              {props.title}
            </Text>
            <If when={props.subtitle}>
              <Text class="text-muted-foreground" style={{ fontSize: 12 }}>
                {props.subtitle}
              </Text>
            </If>
          </View>
          <ActionButton label="Close" size="sm" variant="ghost" onPress={props.onClose} />
        </View>
        {props.children}
        <If when={props.footer}>
          <View
            style={{
              flexDirection: "row",
              justifyContent: "flex-end",
              alignItems: "center",
              gap: 8,
              paddingTop: 6,
            }}
          >
            {props.footer}
          </View>
        </If>
      </View>
    </Dialog>
  );
}

export function ToastBanner(props: { toast: ToastNotice | null; onDismiss: () => void }) {
  return (
    <If when={props.toast}>
      {(t) => {
        const bg = () =>
          t().tone === "error" ? "#D70015" : t().tone === "ok" ? "#248A3D" : "#1C1C1E";
        return (
          <View
            testID="toast-banner"
            style={{
              position: "absolute",
              right: 20,
              bottom: 20,
              backgroundColor: bg(),
              paddingHorizontal: 14,
              paddingVertical: 10,
              borderRadius: 10,
              flexDirection: "row",
              alignItems: "center",
              gap: 10,
              maxWidth: 460,
            }}
          >
            <Text style={{ color: "#FFFFFF", fontSize: 13, fontWeight: "500", flex: 1 }}>
              {t().message}
            </Text>
            <Button onPress={props.onDismiss} style={{ paddingHorizontal: 6, paddingVertical: 2 }}>
              <Text style={{ color: "#FFFFFFCC", fontSize: 12, fontWeight: "700" }}>✕</Text>
            </Button>
          </View>
        );
      }}
    </If>
  );
}
