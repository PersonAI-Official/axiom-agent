/** @type {import('tailwindcss').Config} */

export default {
  darkMode: "class",
  content: ["./index.html", "./src/**/*.{js,ts,vue}"],
  theme: {
    container: {
      center: true,
    },
    extend: {
      colors: {
        // Mission Control 色板
        base: {
          900: "#070A0F", // 最深底
          800: "#0A0D12", // 主背景
          700: "#11151D", // 卡片表面
          600: "#161B26", // 抬升表面
          500: "#1C2230", // 悬停表面
          400: "#232B3A", // 边框/分隔
          300: "#2E3850", // 强边框
        },
        ink: {
          DEFAULT: "#E6EAF0", // 主文字
          soft: "#B4BCCE", // 次文字
          muted: "#7C8699", // 弱文字
          faint: "#525B6E", // 极弱
        },
        teal: {
          DEFAULT: "#3DD9C9", // 主色
          soft: "#5EEAD4",
          deep: "#0E7C70",
          glow: "rgba(61, 217, 201, 0.35)",
        },
        amber: {
          DEFAULT: "#F2B544",
          soft: "#FCD34D",
          glow: "rgba(242, 181, 68, 0.3)",
        },
        danger: {
          DEFAULT: "#F25C5C",
          soft: "#F87171",
          glow: "rgba(242, 92, 92, 0.3)",
        },
        ok: {
          DEFAULT: "#4ADE80",
          soft: "#86EFAC",
        },
        info: {
          DEFAULT: "#60A5FA",
          soft: "#93C5FD",
        },
      },
      fontFamily: {
        sans: ['"IBM Plex Sans"', "system-ui", "sans-serif"],
        mono: ['"IBM Plex Mono"', "ui-monospace", "monospace"],
      },
      boxShadow: {
        glow: "0 0 0 1px rgba(61, 217, 201, 0.25), 0 0 24px -6px rgba(61, 217, 201, 0.35)",
        card: "0 1px 0 0 rgba(255,255,255,0.02) inset, 0 8px 30px -12px rgba(0,0,0,0.6)",
      },
      keyframes: {
        breathe: {
          "0%, 100%": { opacity: "1", transform: "scale(1)" },
          "50%": { opacity: "0.55", transform: "scale(0.82)" },
        },
        blink: {
          "0%, 49%": { opacity: "1" },
          "50%, 100%": { opacity: "0" },
        },
        sweep: {
          "0%": { transform: "translateX(-100%)" },
          "100%": { transform: "translateX(200%)" },
        },
        floatIn: {
          "0%": { opacity: "0", transform: "translateY(8px)" },
          "100%": { opacity: "1", transform: "translateY(0)" },
        },
      },
      animation: {
        breathe: "breathe 2.2s ease-in-out infinite",
        blink: "blink 1.1s step-end infinite",
        sweep: "sweep 2.8s ease-in-out infinite",
        floatIn: "floatIn 0.4s ease-out both",
      },
    },
  },
  plugins: [],
};
