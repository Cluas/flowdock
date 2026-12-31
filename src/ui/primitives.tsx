import { Text, View, type JSX, type ViewStyle } from "nsh";
import { Button, Dialog, Input, Switch } from "nsh/base";
import type { AssetRecord, ToastNotice } from "../bridge";
import { t } from "../i18n";
import { Icon, type IconName } from "./icons";
import { MICRO_LABEL, SMOOTH_TRANSITION, STUDIO, TABULAR_NUMS } from "./theme";

export type ScreenId =
  | "studio"
  | "queue"
  | "library"
  | "profiles"
  | "browsers"
  | "characters"
  | "settings";

export interface StudioDraft {
  id: number;
  prompt?: string;
  mode?: "image" | "image_edit" | "video_text" | "video_frames" | "video_ingredients";
  model?: string;
  aspect?: string;
  startAsset?: AssetRecord | null;
  refAssets?: AssetRecord[] | null;
}

export const AVATAR_COLORS = [
  "#6E72F3",
  "#10B981",
  "#A855F7",
  "#F59E0B",
  "#EC4899",
  "#3B82F6",
  "#14B8A6",
  "#F43F5E",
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

export function formatDuration(ms: number | null | undefined): string {
  if (!ms || ms <= 0) return "";
  const totalSec = Math.round(ms / 1000);
  if (totalSec < 60) return `${totalSec}s`;
  const min = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  return `${min}:${String(sec).padStart(2, "0")}`;
}

export function formatTimeAgo(ts: number | null | undefined): string {
  if (!ts) return "—";
  const diff = Math.max(0, Date.now() - ts);
  const sec = Math.floor(diff / 1000);
  if (sec < 60) return t("common.time.secAgo", { n: sec });
  const min = Math.floor(sec / 60);
  if (min < 60) return t("common.time.minAgo", { n: min });
  const hr = Math.floor(min / 60);
  if (hr < 24) return t("common.time.hrAgo", { n: hr });
  const day = Math.floor(hr / 24);
  return t("common.time.dayAgo", { n: day });
}

export function modeLabel(mode: string): string {
  switch (mode) {
    case "image":
      return t("mode.image");
    case "image_edit":
      return t("mode.image_edit");
    case "image_upscale":
      return t("mode.image_upscale");
    case "image_segment":
      return t("mode.image_segment");
    case "video_text":
      return t("mode.video_text");
    case "video_frames":
      return t("mode.video_frames");
    case "video_ingredients":
      return t("mode.video_ingredients");
    case "video_extend":
      return t("mode.video_extend");
    case "video_edit":
      return t("mode.video_edit");
    case "video_upscale":
      return t("mode.video_upscale");
    case "character_sync":
      return t("mode.character_sync");
    default:
      return mode;
  }
}

export function stageLabel(stage: string | null | undefined): string {
  switch (stage) {
    case "waiting":
      return t("stage.waiting");
    case "opening":
      return t("stage.opening");
    case "project":
      return t("stage.project");
    case "settings":
      return t("stage.settings");
    case "assets":
      return t("stage.assets");
    case "images":
      return t("stage.images");
    case "prompt":
      return t("stage.prompt");
    case "price":
      return t("stage.price");
    case "submitting":
      return t("stage.submitting");
    case "generating":
      return t("stage.generating");
    case "downloading":
      return t("stage.downloading");
    default:
      return stage ?? t("stage.queued");
  }
}

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger" | "subtle";
export type ButtonSize = "xs" | "sm" | "md" | "lg";

export function ActionButton(props: {
  label: string;
  onPress?: () => void;
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: IconName;
  shortcut?: string;
  disabled?: boolean;
  loading?: boolean;
  selected?: boolean;
  testID?: string;
  style?: ViewStyle;
}) {
  const variant = () => props.variant ?? "secondary";
  const size = () => props.size ?? "md";

  const metrics = () => {
    switch (size()) {
      case "xs":
        return { px: 8, py: 4, radius: 7, fontSize: 11.5, iconSize: 12 };
      case "sm":
        return { px: 10, py: 6, radius: 8, fontSize: 12, iconSize: 13 };
      case "lg":
        return { px: 16, py: 9, radius: 10, fontSize: 13, iconSize: 14 };
      default:
        return { px: 13, py: 7.5, radius: 9, fontSize: 12.5, iconSize: 14 };
    }
  };

  const baseStyle = (): ViewStyle => {
    const m = metrics();
    const common: ViewStyle = {
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "center",
      gap: 6,
      paddingHorizontal: m.px,
      paddingVertical: m.py,
      borderRadius: m.radius,
      borderCurve: "continuous",
      borderWidth: 1,
      cursor: "pointer",
      ...SMOOTH_TRANSITION,
    };

    switch (variant()) {
      case "primary":
        return {
          ...common,
          backgroundColor: STUDIO.primaryBg,
          borderColor: STUDIO.primaryBorder,
          boxShadow: STUDIO.primaryShadow,
        };
      case "danger":
        return {
          ...common,
          backgroundColor: "rgba(244, 63, 94, 0.14)",
          borderColor: "rgba(251, 113, 133, 0.30)",
        };
      case "subtle":
        return {
          ...common,
          backgroundColor: "rgba(255, 255, 255, 0.04)",
          borderColor: "transparent",
        };
      case "ghost":
        return {
          ...common,
          backgroundColor: "transparent",
          borderColor: "transparent",
        };
      default:
        return {
          ...common,
          backgroundColor: STUDIO.surfaceRaised,
          borderColor: STUDIO.border,
        };
    }
  };

  const hoverStyle = (): ViewStyle => {
    switch (variant()) {
      case "primary":
        return {
          backgroundColor: STUDIO.primaryBgHover,
          borderColor: "#FFFFFF",
        };
      case "danger":
        return {
          backgroundColor: "rgba(244, 63, 94, 0.22)",
          borderColor: "rgba(251, 113, 133, 0.48)",
        };
      case "ghost":
      case "subtle":
        return {
          backgroundColor: "rgba(255, 255, 255, 0.075)",
        };
      default:
        return {
          backgroundColor: STUDIO.surfaceRaisedHover,
          borderColor: STUDIO.borderStrong,
        };
    }
  };

  const fgColor = () => {
    switch (variant()) {
      case "primary":
        return STUDIO.primaryFg;
      case "danger":
        return "#FDA4AF";
      case "ghost":
        return STUDIO.textSecondary;
      default:
        return STUDIO.textPrimary;
    }
  };

  return (
    <Button
      testID={props.testID}
      disabled={Boolean(props.disabled || props.loading)}
      selected={props.selected}
      onPress={props.onPress}
      style={[baseStyle(), props.style]}
      hoverStyle={hoverStyle()}
      activeStyle={{ opacity: 0.84, transform: "scale(0.985)" }}
      disabledStyle={{ opacity: 0.36 }}
    >
      <If when={props.icon}>
        {(ic) => <Icon name={ic()} size={metrics().iconSize} color={fgColor()} />}
      </If>
      <Text
        style={{
          fontSize: metrics().fontSize,
          fontWeight: variant() === "primary" ? "600" : "500",
          color: fgColor(),
          ...TABULAR_NUMS,
        }}
      >
        {props.loading ? `${props.label}…` : props.label}
      </Text>
      <If when={props.shortcut}>
        {(sc) => (
          <View
            style={{
              paddingHorizontal: 5,
              paddingVertical: 1,
              borderRadius: 4,
              backgroundColor:
                variant() === "primary"
                  ? "rgba(12, 12, 14, 0.12)"
                  : "rgba(255, 255, 255, 0.07)",
              marginLeft: 2,
            }}
          >
            <Text
              style={{
                fontSize: 10,
                fontWeight: "600",
                color: variant() === "primary" ? "#0C0C0EB8" : STUDIO.textTertiary,
                ...TABULAR_NUMS,
              }}
            >
              {sc()}
            </Text>
          </View>
        )}
      </If>
    </Button>
  );
}

export type PillTone = "neutral" | "accent" | "success" | "warn" | "danger";

export function Pill(props: {
  label: string;
  tone?: PillTone;
  dot?: boolean;
  pulse?: boolean;
  onPress?: () => void;
  testID?: string;
  style?: ViewStyle;
}) {
  const colors = () => STUDIO.tones[props.tone ?? "neutral"];

  const inner = (
    <View
      testID={props.onPress ? undefined : props.testID}
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: 5,
        paddingHorizontal: 8,
        paddingVertical: 3,
        borderRadius: 999,
        backgroundColor: colors().bg,
        borderWidth: 1,
        borderColor: colors().border,
        alignSelf: "flex-start",
        ...(props.style ?? {}),
      }}
    >
      <If when={props.dot}>
        <View
          style={{
            width: 6,
            height: 6,
            borderRadius: 3,
            backgroundColor: colors().dot,
            ...(props.pulse
              ? {
                  animationName: "pulse",
                  animationDuration: "1600ms",
                  animationIterationCount: "infinite",
                }
              : {}),
          }}
        />
      </If>
      <Text
        style={{
          fontSize: 11,
          fontWeight: "600",
          color: colors().fg,
          ...TABULAR_NUMS,
        }}
      >
        {props.label}
      </Text>
    </View>
  );

  if (props.onPress) {
    return (
      <Button
        testID={props.testID}
        onPress={props.onPress}
        style={{ cursor: "pointer", borderRadius: 999 }}
        hoverStyle={{ opacity: 0.88 }}
        activeStyle={{ opacity: 0.75 }}
      >
        {inner}
      </Button>
    );
  }
  return inner;
}

export function Card(props: {
  children?: JSX.Element;
  class?: string;
  elevated?: boolean;
  padding?: number;
  style?: ViewStyle;
  testID?: string;
}) {
  return (
    <View
      testID={props.testID}
      class={props.class}
      style={[
        {
          backgroundColor: props.elevated ? STUDIO.surfaceRaised : STUDIO.surface,
          backgroundImage: STUDIO.cardGradient,
          borderWidth: 1,
          borderColor: props.elevated ? STUDIO.borderStrong : STUDIO.border,
          borderRadius: 14,
          borderCurve: "continuous",
          padding: props.padding ?? 16,
          boxShadow: STUDIO.cardShadow,
        },
        props.style,
      ]}
    >
      {props.children}
    </View>
  );
}

export function StatTile(props: {
  label: string;
  value: string | number;
  tone?: PillTone;
  hint?: string;
}) {
  const tone = () => STUDIO.tones[props.tone ?? "neutral"];
  return (
    <View
      style={{
        flex: 1,
        minWidth: 130,
        backgroundColor: STUDIO.surface,
        borderWidth: 1,
        borderColor: props.tone && props.tone !== "neutral" ? tone().border : STUDIO.border,
        borderRadius: 12,
        borderCurve: "continuous",
        paddingHorizontal: 14,
        paddingVertical: 11,
        gap: 4,
      }}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
        <View
          style={{
            width: 6,
            height: 6,
            borderRadius: 3,
            backgroundColor: tone().dot,
          }}
        />
        <Text style={MICRO_LABEL}>{props.label}</Text>
      </View>
      <View style={{ flexDirection: "row", alignItems: "baseline", gap: 6 }}>
        <Text
          style={{
            fontSize: 20,
            fontWeight: "700",
            letterSpacing: -0.4,
            color: STUDIO.textPrimary,
            ...TABULAR_NUMS,
          }}
        >
          {String(props.value)}
        </Text>
        <If when={props.hint}>
          {(h) => (
            <Text style={{ fontSize: 11, color: STUDIO.textTertiary, ...TABULAR_NUMS }}>
              {h()}
            </Text>
          )}
        </If>
      </View>
    </View>
  );
}

export function SectionHeader(props: {
  title?: string;
  subtitle?: string;
  actions?: JSX.Element;
}) {
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 14,
      }}
    >
      <View style={{ flex: 1, gap: 2 }}>
        <If when={props.title}>
          {(t) => (
            <Text
              style={{
                fontSize: 16,
                fontWeight: "650",
                letterSpacing: -0.3,
                color: STUDIO.textPrimary,
              }}
            >
              {t()}
            </Text>
          )}
        </If>
        <If when={props.subtitle}>
          <Text style={{ fontSize: 12.5, color: STUDIO.textSecondary, lineHeight: 18 }}>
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

export function Field(props: {
  label: string;
  hint?: string;
  right?: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <View style={{ gap: 6 }}>
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 8,
        }}
      >
        <Text style={{ fontSize: 11.5, fontWeight: "600", color: STUDIO.textSecondary }}>
          {props.label}
        </Text>
        <If when={props.right}>{props.right}</If>
      </View>
      {props.children}
      <If when={props.hint}>
        <Text style={{ fontSize: 11.5, color: STUDIO.textTertiary, lineHeight: 16 }}>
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
  fontSize?: number;
  style?: ViewStyle;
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
      style={[
        {
          backgroundColor: STUDIO.inputBg,
          color: STUDIO.textPrimary,
          placeholderColor: STUDIO.textTertiary,
          caretColor: STUDIO.accentBright,
          borderWidth: 1,
          borderColor: STUDIO.border,
          borderRadius: 10,
          borderCurve: "continuous",
          paddingHorizontal: 12,
          paddingVertical: props.multiline ? 10 : 8,
          fontSize: props.fontSize ?? 13,
          lineHeight: props.multiline ? 20 : 18,
          minHeight: props.minHeight ?? (props.multiline ? 82 : 36),
          ...SMOOTH_TRANSITION,
        },
        props.style,
      ]}
      hoverStyle={{ borderColor: STUDIO.borderStrong }}
      focusStyle={{
        borderColor: STUDIO.borderAccent,
        boxShadow: "0 0 0 3px rgba(110, 114, 243, 0.14)",
      }}
    />
  );
}

export function ToggleSwitch(props: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label?: string;
  description?: string;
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
      style={{ cursor: "pointer" }}
      trackClass="w-10 h-6 rounded-full p-0.5 justify-center"
      trackStyle={{
        backgroundColor: props.checked ? STUDIO.accent : "rgba(255, 255, 255, 0.12)",
        borderWidth: 1,
        borderColor: props.checked ? "rgba(165, 180, 252, 0.35)" : STUDIO.border,
        ...SMOOTH_TRANSITION,
      }}
      thumbClass="w-5 h-5 rounded-full bg-white"
      thumbStyle={{
        alignSelf: props.checked ? "flex-end" : "flex-start",
        boxShadow: "0 1px 3px rgba(0, 0, 0, 0.35)",
      }}
    >
      <If when={props.label}>
        <View style={{ gap: 1 }}>
          <Text style={{ fontSize: 13, fontWeight: "500", color: STUDIO.textPrimary }}>
            {props.label}
          </Text>
          <If when={props.description}>
            <Text style={{ fontSize: 11.5, color: STUDIO.textTertiary }}>
              {props.description}
            </Text>
          </If>
        </View>
      </If>
    </Switch>
  );
}

export interface ChipOption<T extends string> {
  value: T;
  label: string;
  badge?: string;
  dotColor?: string;
  icon?: IconName;
  testID?: string;
}

export function ChipGroup<T extends string>(props: {
  options: readonly ChipOption<T>[];
  value: T;
  onChange: (value: T) => void;
  wrap?: boolean;
  variant?: "chips" | "segmented";
}) {
  const isSegmented = () => props.variant === "segmented";

  return (
    <View
      style={
        isSegmented()
          ? {
              flexDirection: "row",
              flexWrap: props.wrap === false ? "nowrap" : "wrap",
              alignItems: "center",
              gap: 2,
              padding: 3,
              borderRadius: 10,
              borderCurve: "continuous",
              backgroundColor: STUDIO.inputBg,
              borderWidth: 1,
              borderColor: STUDIO.border,
              alignSelf: "flex-start",
            }
          : {
              flexDirection: "row",
              flexWrap: props.wrap === false ? "nowrap" : "wrap",
              gap: 5,
            }
      }
    >
      <Each of={props.options} key={(o) => o.value}>
        {(opt) => {
          const active = () => props.value === opt().value;
          return (
            <Button
              testID={opt().testID}
              selected={active()}
              onPress={() => props.onChange(opt().value)}
              style={{
                flexDirection: "row",
                alignItems: "center",
                gap: 5,
                paddingHorizontal: isSegmented() ? 10 : 9,
                paddingVertical: isSegmented() ? 5 : 5.5,
                borderRadius: isSegmented() ? 7 : 8,
                borderCurve: "continuous",
                borderWidth: 1,
                cursor: "pointer",
                backgroundColor: active()
                  ? isSegmented()
                    ? STUDIO.surfaceRaisedHover
                    : STUDIO.accentTintBg
                  : isSegmented()
                    ? "transparent"
                    : "rgba(255, 255, 255, 0.03)",
                borderColor: active()
                  ? isSegmented()
                    ? STUDIO.borderStrong
                    : STUDIO.borderAccent
                  : "transparent",
                ...SMOOTH_TRANSITION,
              }}
              hoverStyle={{
                backgroundColor: active()
                  ? isSegmented()
                    ? STUDIO.surfaceRaisedHover
                    : STUDIO.accentTintBgStrong
                  : "rgba(255, 255, 255, 0.065)",
              }}
            >
              <If when={opt().dotColor}>
                {(dc) => (
                  <View
                    style={{
                      width: 6,
                      height: 6,
                      borderRadius: 3,
                      backgroundColor: dc(),
                    }}
                  />
                )}
              </If>
              <If when={opt().icon}>
                {(ic) => (
                  <Icon
                    name={ic()}
                    size={13}
                    color={active() ? STUDIO.textPrimary : STUDIO.textSecondary}
                  />
                )}
              </If>
              <Text
                style={{
                  fontSize: 12,
                  fontWeight: active() ? "600" : "500",
                  color: active()
                    ? isSegmented()
                      ? STUDIO.textPrimary
                      : STUDIO.accentSoftText
                    : STUDIO.textSecondary,
                  ...TABULAR_NUMS,
                }}
              >
                {opt().label}
              </Text>
              <If when={opt().badge}>
                <Text
                  style={{
                    fontSize: 11,
                    fontWeight: "600",
                    color: active() ? STUDIO.textSecondary : STUDIO.textTertiary,
                    marginLeft: 1,
                    ...TABULAR_NUMS,
                  }}
                >
                  {opt().badge}
                </Text>
              </If>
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
        borderRadius: Math.max(7, Math.round(size() * 0.28)),
        borderCurve: "continuous",
        backgroundColor: `${color()}24`,
        borderWidth: 1,
        borderColor: `${color()}55`,
        alignItems: "center",
        justifyContent: "center",
        flexShrink: 0,
      }}
    >
      <Text
        style={{
          color: STUDIO.textPrimary,
          fontSize: Math.max(10, Math.floor(size() * 0.36)),
          fontWeight: "700",
        }}
      >
        {initials()}
      </Text>
    </View>
  );
}

export function EmptyState(props: {
  icon: IconName;
  title: string;
  description: string;
  action?: JSX.Element;
}) {
  return (
    <Card
      style={{
        alignItems: "center",
        justifyContent: "center",
        paddingVertical: 44,
        paddingHorizontal: 24,
        gap: 10,
      }}
    >
      <View
        style={{
          width: 42,
          height: 42,
          borderRadius: 11,
          borderCurve: "continuous",
          backgroundColor: "rgba(255, 255, 255, 0.04)",
          borderWidth: 1,
          borderColor: STUDIO.border,
          alignItems: "center",
          justifyContent: "center",
          marginBottom: 2,
        }}
      >
        <Icon name={props.icon} size={19} color={STUDIO.textSecondary} />
      </View>
      <Text style={{ fontSize: 14.5, fontWeight: "600", color: STUDIO.textPrimary }}>
        {props.title}
      </Text>
      <Text
        style={{
          fontSize: 12.5,
          color: STUDIO.textSecondary,
          textAlign: "center",
          maxWidth: 420,
          lineHeight: 18,
        }}
      >
        {props.description}
      </Text>
      <If when={props.action}>
        <View style={{ marginTop: 6 }}>{props.action}</View>
      </If>
    </Card>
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
      backdropStyle={{
        backgroundColor: STUDIO.modalBackdrop,
        backdropFilter: "blur(14px)",
      }}
      style={{
        flex: 1,
        alignItems: "center",
        justifyContent: "center",
        padding: 24,
      }}
    >
      <View
        style={{
          width: props.width ?? 540,
          maxWidth: "100%",
          maxHeight: "90%",
          backgroundColor: STUDIO.surface,
          backgroundImage: STUDIO.cardGradient,
          borderWidth: 1,
          borderColor: STUDIO.borderStrong,
          borderRadius: 18,
          borderCurve: "continuous",
          padding: 20,
          gap: 14,
          boxShadow: STUDIO.modalShadow,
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
            <Text
              style={{
                fontSize: 16,
                fontWeight: "650",
                letterSpacing: -0.3,
                color: STUDIO.textPrimary,
              }}
            >
              {props.title}
            </Text>
            <If when={props.subtitle}>
              <Text style={{ fontSize: 12, color: STUDIO.textSecondary }}>
                {props.subtitle}
              </Text>
            </If>
          </View>
          <ActionButton
            label={t("common.close")}
            icon="close"
            size="xs"
            variant="ghost"
            onPress={props.onClose}
          />
        </View>
        {props.children}
        <If when={props.footer}>
          <View
            style={{
              flexDirection: "row",
              justifyContent: "flex-end",
              alignItems: "center",
              gap: 8,
              paddingTop: 10,
              borderTopWidth: 1,
              borderTopColor: STUDIO.borderSubtle,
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
        const tone = () =>
          t().tone === "error"
            ? STUDIO.tones.danger
            : t().tone === "ok"
              ? STUDIO.tones.success
              : STUDIO.tones.accent;
        return (
          <View
            testID="toast-banner"
            style={{
              position: "absolute",
              right: 20,
              bottom: 20,
              backgroundColor: STUDIO.surfaceRaised,
              borderWidth: 1,
              borderColor: tone().border,
              paddingHorizontal: 14,
              paddingVertical: 10,
              borderRadius: 11,
              borderCurve: "continuous",
              flexDirection: "row",
              alignItems: "center",
              gap: 10,
              maxWidth: 460,
              boxShadow: "0 12px 32px rgba(0, 0, 0, 0.48)",
            }}
          >
            <View
              style={{
                width: 7,
                height: 7,
                borderRadius: 3.5,
                backgroundColor: tone().dot,
                flexShrink: 0,
              }}
            />
            <Text
              style={{
                color: STUDIO.textPrimary,
                fontSize: 12.5,
                fontWeight: "500",
                flex: 1,
              }}
            >
              {t().message}
            </Text>
            <Button
              onPress={props.onDismiss}
              style={{ padding: 4, borderRadius: 6, cursor: "pointer" }}
              hoverStyle={{ backgroundColor: "rgba(255, 255, 255, 0.08)" }}
            >
              <Icon name="close" size={12} color={STUDIO.textSecondary} />
            </Button>
          </View>
        );
      }}
    </If>
  );
}
