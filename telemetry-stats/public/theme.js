(function () {
  var stored = null;
  try {
    stored = localStorage.getItem("cw-stats-theme");
  } catch (error) {
    stored = null;
  }
  var dark = stored ? stored === "dark" : !(window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches);
  document.documentElement.setAttribute("data-theme", dark ? "dark" : "light");
})();
