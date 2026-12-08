/* Pre-paint synchronous theme initializer (zero FOUC).
 * Interactive theme toggling, cross-subdomain cookie sync, desktop dropdowns,
 * and mobile drawer live in canonical /static/apda-nav/apda-nav.js.
 */
(() => {
  try {
    const m = document.cookie.match(/(?:^|;\s*)apda_theme=(light|dark)(?:;|$)/);
    let saved = m ? m[1] : null;
    if (!saved) {
      const local =
        window.localStorage.getItem("darkmode") ||
        window.localStorage.getItem("theme");
      if (local === "dark" || local === "light") saved = local;
    }
    const sysDark =
      window.matchMedia &&
      window.matchMedia("(prefers-color-scheme: dark)").matches;
    const resolved = saved || (sysDark ? "dark" : "light");
    document.documentElement.setAttribute("data-theme", resolved);
    document.documentElement.setAttribute("data-darkmode", resolved);
  } catch {
    // Ignore storage/cookie read errors in restricted contexts.
  }
})();
