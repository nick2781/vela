(() => {
  const key = "ui-mode";
  const system = window.matchMedia("(prefers-color-scheme: dark)");
  const selector = "[data-site-theme]";
  const modes = {
    system: { next: "light", glyph: "desktop_windows", en: "System", zh: "跟随系统" },
    light: { next: "dark", glyph: "light_mode", en: "Light", zh: "浅色" },
    dark: { next: "system", glyph: "dark_mode", en: "Dark", zh: "深色" },
  };
  const normalize = (value) => value === "light" || value === "dark" ? value : "system";
  let preference = "system";

  try {
    preference = normalize(localStorage.getItem(key));
  } catch {
    // A blocked storage API still allows a preference for the current page.
  }

  function applyTheme() {
    const dark = preference === "dark" || (preference === "system" && system.matches);
    const root = document.documentElement;
    if (dark) root.dataset.mode = "dark";
    else delete root.dataset.mode;
    root.dataset.themeMode = preference;
    root.style.colorScheme = dark ? "dark" : "light";

    const chinese = root.lang.toLowerCase().startsWith("zh");
    const mode = modes[preference];
    const next = modes[mode.next];
    const action = chinese ? `切换到${next.zh}` : `Switch to ${next.en}`;
    for (const control of document.querySelectorAll(selector)) {
      control.dataset.themeMode = preference;
      control.dataset.tooltip = action;
      control.setAttribute("aria-label", chinese ? `主题：${mode.zh}。${action}` : `Theme: ${mode.en}. ${action}`);
      const icon = control.querySelector("[data-theme-icon]");
      if (icon) icon.textContent = mode.glyph;
    }
    for (const source of document.querySelectorAll("[data-theme-image]")) {
      source.media = dark ? "all" : "not all";
    }
  }

  document.addEventListener("click", (event) => {
    if (!(event.target instanceof Element) || !event.target.closest(selector)) return;
    preference = modes[preference].next;
    try {
      if (preference === "system") localStorage.removeItem(key);
      else localStorage.setItem(key, preference);
    } catch {
      // Keep the selection active in memory when it cannot be saved.
    }
    applyTheme();
  });

  system.addEventListener("change", () => {
    if (preference === "system") applyTheme();
  });
  window.addEventListener("storage", (event) => {
    if (event.storageArea === localStorage && (event.key === key || event.key === null)) {
      preference = normalize(event.newValue);
      applyTheme();
    }
  });
  document.addEventListener("DOMContentLoaded", applyTheme);
  document.addEventListener("astro:after-swap", applyTheme);
  document.addEventListener("site:language-change", applyTheme);
  applyTheme();
})();
