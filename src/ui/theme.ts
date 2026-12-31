import type { TextStyle, ViewStyle } from "nsh";

/**
 * FlowDock "Calm Obsidian Studio" Design System
 *
 * Calibrated for multi-hour creative sessions (Apple Pro Apps / Linear / Runway):
 * - Neutral warm-graphite obsidian layers instead of cold blue-tinted dark chrome
 * - Gentle contrast curve: #E6E8EE primary (~14:1), #9CA3B4 secondary (~6.8:1),
 *   #7D8496 tertiary (~4.6:1 WCAG AA legible)
 * - Hairline borders (0.055) + tonal surface separation instead of heavy box-in-box grids
 * - Restrained Ivory primary CTA (#ECEEF2 on dark) with zero neon purple glow;
 *   calm Indigo (#6E72F3) reserved purely for focus rings, active accents, and live pulses.
 */
export const STUDIO = {
  // Neutral warm-graphite obsidian surface hierarchy (L0 -> L3)
  bg: "#0C0C0E",
  bgSubtle: "#0E0E11",
  sidebar: "#111114",
  surface: "#16161A",
  surfaceHover: "#1B1B20",
  surfaceRaised: "#1E1E24",
  surfaceRaisedHover: "#25252D",
  inputBg: "#0A0A0C",
  mediaMat: "#050507",

  // Restrained hairline borders
  borderSubtle: "rgba(255, 255, 255, 0.045)",
  border: "rgba(255, 255, 255, 0.06)",
  borderStrong: "rgba(255, 255, 255, 0.11)",
  borderAccent: "rgba(110, 114, 243, 0.38)",

  // Balanced eye-comfort typography hierarchy
  textPrimary: "#E6E8EE",
  textSecondary: "#9CA3B4",
  textTertiary: "#7D8496",
  textInverse: "#0C0C0E",

  // Calm brand accent (focus, selection, active progress)
  accent: "#6E72F3",
  accentBright: "#8A8EF8",
  accentSoftText: "#E2E5FF",
  accentTintBg: "rgba(110, 114, 243, 0.13)",
  accentTintBgStrong: "rgba(110, 114, 243, 0.20)",

  // Restrained high-contrast Ivory Primary CTA (zero neon glow)
  primaryBg: "#ECEEF2",
  primaryBgHover: "#FFFFFF",
  primaryFg: "#0C0C0E",
  primaryBorder: "rgba(255, 255, 255, 0.85)",

  // Subtle physical depth (no neon spread)
  cardGradient:
    "linear-gradient(180deg, rgba(255, 255, 255, 0.024) 0%, rgba(255, 255, 255, 0.004) 100%)",
  cardShadow: "inset 0 1px 0 rgba(255, 255, 255, 0.04), 0 4px 16px rgba(0, 0, 0, 0.24)",
  primaryShadow: "0 2px 8px rgba(0, 0, 0, 0.36)",
  modalShadow: "inset 0 1px 0 rgba(255, 255, 255, 0.06), 0 24px 64px rgba(0, 0, 0, 0.58)",
  modalBackdrop: "rgba(0, 0, 0, 0.48)",

  // Dark-mode legible semantic palette (calm, high readability)
  tones: {
    accent: {
      bg: "rgba(110, 114, 243, 0.14)",
      border: "rgba(138, 142, 248, 0.30)",
      fg: "#C4C9FF",
      dot: "#8A8EF8",
    },
    success: {
      bg: "rgba(16, 185, 129, 0.12)",
      border: "rgba(52, 211, 153, 0.28)",
      fg: "#76E6B8",
      dot: "#34D399",
    },
    warn: {
      bg: "rgba(245, 158, 11, 0.13)",
      border: "rgba(251, 191, 36, 0.30)",
      fg: "#FCD34D",
      dot: "#FBBF24",
    },
    danger: {
      bg: "rgba(244, 63, 94, 0.13)",
      border: "rgba(251, 113, 133, 0.30)",
      fg: "#FDA4AF",
      dot: "#FB7185",
    },
    neutral: {
      bg: "rgba(255, 255, 255, 0.045)",
      border: "rgba(255, 255, 255, 0.08)",
      fg: "#A5ACB9",
      dot: "#7D8496",
    },
  },
} as const;

export const TABULAR_NUMS: TextStyle = {
  fontVariant: ["tabular-nums"],
};

export const MONO_TEXT: TextStyle = {
  fontFamily: "SF Mono, Menlo, Monaco, ui-monospace, monospace",
  fontVariant: ["tabular-nums"],
};

export const MICRO_LABEL: TextStyle = {
  fontSize: 10,
  fontWeight: "600",
  letterSpacing: 0.75,
  textTransform: "uppercase",
  color: STUDIO.textTertiary,
};

export const SMOOTH_TRANSITION: ViewStyle = {
  transitionProperty: "background-color, border-color, opacity, transform",
  transitionDuration: "140ms",
  transitionTimingFunction: "ease-out",
};
