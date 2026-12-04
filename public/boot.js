// 在界面渲染前应用上次的主题，避免启动时闪烁。须为外部脚本以符合 CSP。
(function () {
  try {
    var boot = JSON.parse(localStorage.getItem("aninest.boot") || "{}");
    var root = document.documentElement;
    var dark = boot.theme === "dark" ? true : boot.theme === "light" ? false : window.matchMedia("(prefers-color-scheme: dark)").matches;
    root.classList.toggle("dark", dark);
    root.style.colorScheme = dark ? "dark" : "light";
    if (boot.language) root.lang = boot.language;
  } catch (e) {}
})();
