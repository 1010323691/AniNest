// 在界面渲染前应用上次的主题，避免启动时闪烁。须为外部脚本以符合 CSP。
(function () {
  try {
    var boot = JSON.parse(localStorage.getItem("aninest.boot") || "{}");
    var root = document.documentElement;
    // 手机首次打开、还没记过主题时默认浅色（手机端主题按设备保存）
    var theme = boot.theme || (window.matchMedia("(max-width: 767.98px), (max-height: 500px) and (hover: none) and (pointer: coarse)").matches ? "light" : "system");
    var dark = theme === "dark" ? true : theme === "light" ? false : window.matchMedia("(prefers-color-scheme: dark)").matches;
    root.classList.toggle("dark", dark);
    root.style.colorScheme = dark ? "dark" : "light";
    var meta = document.querySelector('meta[name="theme-color"]');
    if (meta) meta.setAttribute("content", dark ? "#10131a" : "#ffffff");
    if (boot.language) root.lang = boot.language;
  } catch (e) {}
})();
