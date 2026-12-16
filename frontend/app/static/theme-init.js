(function () {
  var ALLOWED_THEMES = { light: true, dark: true };
  var ALLOWED_DENSITIES = { comfortable: true, compact: true };
  var root = document.documentElement;

  var theme = null;
  var density = null;
  try {
    theme = window.localStorage.getItem("sunustock.theme");
    density = window.localStorage.getItem("sunustock.density");
  } catch (_err) {
    // Stockage local indisponible (navigation privée stricte) : repli silencieux.
  }

  if (!theme || !ALLOWED_THEMES[theme]) {
    var prefersDark =
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches;
    theme = prefersDark ? "dark" : "light";
  }

  root.setAttribute("data-theme", theme);
  if (density && ALLOWED_DENSITIES[density]) {
    root.setAttribute("data-density", density);
  }
})();
