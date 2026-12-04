import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import zhCN from "./locales/zh-CN.json";
import enUS from "./locales/en-US.json";

function bootLanguage(): "zh-CN" | "en-US" {
  try {
    const lang = (JSON.parse(localStorage.getItem("aninest.boot") ?? "{}") as { language?: string }).language;
    return lang === "en-US" ? "en-US" : "zh-CN";
  } catch {
    return "zh-CN";
  }
}

export const resources = {
  "zh-CN": { translation: zhCN },
  "en-US": { translation: enUS },
} as const;

void i18n.use(initReactI18next).init({
  resources,
  lng: bootLanguage(),
  fallbackLng: "zh-CN",
  interpolation: { escapeValue: false },
  returnNull: false,
});

export default i18n;
