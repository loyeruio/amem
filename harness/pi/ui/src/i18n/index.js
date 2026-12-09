import { useSyncExternalStore } from "react";
import en from "./en.js";
import zhCN from "./zh-CN.js";

const storageKey = "amem-language";
const listeners = new Set();
const dictionaries = { en, "zh-CN": zhCN };

function browserLanguage() {
  try {
    const saved = localStorage.getItem(storageKey);
    if (saved === "en" || saved === "zh-CN") return saved;
  } catch {}
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

let language = browserLanguage();
applyDocumentLanguage();

function applyDocumentLanguage() {
  document.documentElement.lang = language;
  document.title = tr("Amem · Memory workspace");
}

export const currentLanguage = () => language;
const subscribe = (listener) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};

export function setLanguage(next) {
  if (next === language || !Object.hasOwn(dictionaries, next)) return;
  language = next;
  applyDocumentLanguage();
  try { localStorage.setItem(storageKey, next); } catch {}
  for (const listener of listeners) listener();
}

export function tr(key, values = []) {
  const dictionary = dictionaries[language];
  const template = Object.hasOwn(dictionary, key) ? dictionary[key] : key;
  return values.length ? template.replace(/\{(\d+)\}/g, (_, index) => values[Number(index)] ?? "") : template;
}

export function useT() {
  const selected = useSyncExternalStore(subscribe, currentLanguage);
  return { language: selected, t: tr, setLanguage };
}
