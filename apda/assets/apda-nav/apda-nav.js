/* =====================================================================
   APDA Unified Navigation JS — Canonical Single Source of Truth
   Rendered identically across:
     - Home      (https://apda.online/)
     - Forum     (https://apda.online/forum/)
     - Standings (https://results.apda.online/)
   Handles cross-subdomain dark/light theme sync, desktop dropdowns,
   and the mobile slide-out navigation drawer.
   ===================================================================== */
(() => {
  const root = document.documentElement;
  if (root.dataset.apdaNavInitialized === "1") return;
  root.dataset.apdaNavInitialized = "1";

  const sysDark = window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: dark)")
    : { matches: false, addEventListener: null };

  function readThemeCookie() {
    try {
      const m = document.cookie.match(
        /(?:^|;\s*)apda_theme=(light|dark)(?:;|$)/,
      );
      return m ? m[1] : null;
    } catch {
      return null;
    }
  }

  function writeThemeCookie(mode) {
    try {
      const host = window.location.hostname || "";
      const domain =
        host === "apda.online" || host.endsWith(".apda.online")
          ? "; domain=.apda.online"
          : "";
      const secure = window.location.protocol === "https:" ? "; Secure" : "";
      document.cookie = `apda_theme=${mode}${domain}; path=/; max-age=31536000; SameSite=Lax${secure}`;
    } catch {
      // Ignore cookie write failures.
    }
  }

  function readStoredTheme() {
    const cookieVal = readThemeCookie();
    if (cookieVal) return cookieVal;
    try {
      const dm = window.localStorage.getItem("darkmode");
      if (dm === "dark" || dm === "light") return dm;
      const th = window.localStorage.getItem("theme");
      if (th === "dark" || th === "light") return th;
    } catch {
      // Ignore storage read failures.
    }
    return null;
  }

  function writeStoredTheme(mode) {
    writeThemeCookie(mode);
    try {
      window.localStorage.setItem("darkmode", mode);
      window.localStorage.setItem("theme", mode);
    } catch {
      // Ignore storage write failures.
    }
  }

  function applyTheme(mode) {
    let resolved;
    if (mode === "dark" || mode === "light") {
      resolved = mode;
    } else {
      resolved = sysDark.matches ? "dark" : "light";
    }
    const changed =
      root.getAttribute("data-darkmode") !== resolved ||
      root.getAttribute("data-theme") !== resolved;
    root.setAttribute("data-darkmode", resolved);
    root.setAttribute("data-theme", resolved);

    const btn = document.getElementById("apda-theme-toggle");
    if (btn) {
      const label =
        resolved === "dark" ? "Switch to light mode" : "Switch to dark mode";
      btn.setAttribute("aria-label", label);
      btn.setAttribute("title", label);
    }

    if (changed) {
      document.dispatchEvent(new Event("standings:themechange"));
      document.dispatchEvent(new Event("apda:themechange"));
    }
  }

  function initNav() {
    applyTheme(readStoredTheme());

    const themeBtn = document.getElementById("apda-theme-toggle");
    if (themeBtn && !themeBtn.dataset.apdaBound) {
      themeBtn.dataset.apdaBound = "1";
      themeBtn.addEventListener("click", () => {
        const isDark =
          root.getAttribute("data-darkmode") === "dark" ||
          root.getAttribute("data-theme") === "dark";
        const next = isDark ? "light" : "dark";
        writeStoredTheme(next);
        applyTheme(next);
      });
    }

    const nav = document.querySelector(".apda-unified-nav");
    const toggleBtn = document.getElementById("apda-mobile-toggle");
    const closeBtn = document.getElementById("apda-mobile-close");
    const drawer = document.getElementById("apda-mobile-drawer");
    const backdrop = document.getElementById("apda-mobile-backdrop");
    let behindDrawer = [];

    function setDrawer(open) {
      if (!drawer || !backdrop || drawer.classList.contains("is-open") === open)
        return;
      drawer.classList.toggle("is-open", open);
      backdrop.classList.toggle("is-open", open);
      if (toggleBtn) toggleBtn.setAttribute("aria-expanded", String(open));
      if (open) {
        // Keep Tab out of the covered page, preserving any existing inert regions.
        behindDrawer = [...drawer.parentElement.children].filter(
          (el) => el !== drawer && el !== backdrop && !el.inert,
        );
        behindDrawer.forEach((el) => (el.inert = true));
        closeBtn?.focus({ preventScroll: true });
      } else {
        behindDrawer.forEach((el) => (el.inert = false));
        behindDrawer = [];
        toggleBtn?.focus({ preventScroll: true });
      }
    }

    function closeDesktopDropdowns(exceptItem) {
      if (!nav) return;
      nav.querySelectorAll(".apda-nav-item.is-open").forEach((item) => {
        if (item === exceptItem) return;
        item.classList.remove("is-open");
        const link = item.querySelector(":scope > .apda-nav-link");
        if (link) link.setAttribute("aria-expanded", "false");
      });
    }

    if (toggleBtn && !toggleBtn.dataset.apdaBound) {
      toggleBtn.dataset.apdaBound = "1";
      toggleBtn.addEventListener("click", () => {
        setDrawer(!drawer || !drawer.classList.contains("is-open"));
      });
    }

    if (closeBtn && !closeBtn.dataset.apdaBound) {
      closeBtn.dataset.apdaBound = "1";
      closeBtn.addEventListener("click", () => setDrawer(false));
    }

    if (backdrop && !backdrop.dataset.apdaBound) {
      backdrop.dataset.apdaBound = "1";
      backdrop.addEventListener("click", () => setDrawer(false));
    }

    if (drawer) {
      window.addEventListener("resize", () => {
        // Signed-in users see the drawer at wider breakpoints.
        if (toggleBtn && !toggleBtn.getClientRects().length) setDrawer(false);
      });
      drawer.querySelectorAll(".apda-dr-toggle").forEach((btn) => {
        if (btn.getAttribute("data-apda-bound") === "1") return;
        btn.setAttribute("data-apda-bound", "1");
        btn.addEventListener("click", () => {
          const grp = btn.closest(".apda-dr-group");
          if (!grp) return;
          const open = grp.classList.toggle("is-open");
          btn.setAttribute("aria-expanded", String(open));
        });
      });
    }

    if (nav) {
      nav
        .querySelectorAll(".apda-nav-item.has-dropdown > .apda-nav-link")
        .forEach((link) => {
          if (link.getAttribute("data-apda-bound") === "1") return;
          link.setAttribute("data-apda-bound", "1");
          const href = link.getAttribute("href") || "";
          if (href === "#" || link.hasAttribute("data-apda-dropdown-toggle")) {
            const item = link.closest(".apda-nav-item");
            if (!item) return;
            item.addEventListener("pointerleave", () => {
              item.classList.remove("is-dismissed");
            });
            link.addEventListener("keydown", (event) => {
              if (event.key === " " && link.tagName === "A") {
                event.preventDefault();
                link.click();
              }
            });
            link.addEventListener("click", (event) => {
              event.preventDefault();
              const willOpen = !item.classList.contains("is-open");
              closeDesktopDropdowns(item);
              item.classList.toggle(
                "is-dismissed",
                !willOpen && item.matches(":hover"),
              );
              item.classList.toggle("is-open", willOpen);
              link.setAttribute("aria-expanded", String(willOpen));
            });
          }
        });
    }

    function closeOtherMenus(event) {
      closeDesktopDropdowns(event.target.closest(".apda-nav-item"));
    }
    document.addEventListener("focusin", closeOtherMenus);
    document.addEventListener("click", closeOtherMenus);

    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        const focused = nav?.querySelector(
          ".has-dropdown.is-open:focus-within",
        );
        if (focused) focused.querySelector(".apda-nav-link")?.focus();
        nav
          ?.querySelector(".has-dropdown:hover")
          ?.classList.add("is-dismissed");
        setDrawer(false);
        closeDesktopDropdowns(null);
      }
    });

    document.addEventListener("apda:site-pjax-swapped", () => {
      setDrawer(false);
      closeDesktopDropdowns(null);
    });
  }

  applyTheme(readStoredTheme());

  if (sysDark.addEventListener) {
    sysDark.addEventListener("change", () => {
      if (!readStoredTheme()) applyTheme(null);
    });
  }

  window.addEventListener("storage", (event) => {
    if (
      event.key === "darkmode" ||
      event.key === "theme" ||
      event.key === null
    ) {
      applyTheme(readStoredTheme());
    }
  });

  window.addEventListener("pageshow", (event) => {
    if (event.persisted) applyTheme(readStoredTheme());
  });

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initNav, { once: true });
  } else {
    initNav();
  }
})();
