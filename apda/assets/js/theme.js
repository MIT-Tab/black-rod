(() => {
  const root = document.documentElement;
  const system = window.matchMedia("(prefers-color-scheme: dark)");
  // Django admin uses the same storage key and values for its theme toggle.
  const storageKey = "theme";
  let storage;
  try {
    storage = window.localStorage;
  } catch {
    // The theme can still follow the system with browser storage disabled.
  }

  function readSharedCookie() {
    try {
      const m = document.cookie.match(
        /(?:^|;\s*)apda_theme=(light|dark)(?:;|$)/,
      );
      return m ? m[1] : null;
    } catch {
      return null;
    }
  }

  function writeSharedCookie(mode) {
    try {
      const host = window.location.hostname || "";
      const domain =
        host === "apda.online" || host.endsWith(".apda.online")
          ? "; domain=.apda.online"
          : "";
      const secure = window.location.protocol === "https:" ? "; Secure" : "";
      if (mode === "light" || mode === "dark") {
        document.cookie = `apda_theme=${mode}${domain}; path=/; max-age=31536000; SameSite=Lax${secure}`;
      } else {
        document.cookie = `apda_theme=${domain}; path=/; max-age=0; SameSite=Lax${secure}`;
      }
    } catch {
      // Ignore cookie write failures.
    }
  }

  function readPreference(fallback = "auto") {
    const shared = readSharedCookie();
    if (shared) return shared;
    try {
      return storage?.getItem(storageKey) || "auto";
    } catch {
      return fallback;
    }
  }

  const nextMode = { auto: "light", light: "dark", dark: "auto" };
  const names = { auto: "System", light: "Light", dark: "Dark" };
  let preference = "auto";
  let picker;

  function applyTheme(mode) {
    preference = mode === "light" || mode === "dark" ? mode : "auto";
    if (picker) {
      const label = `Appearance: ${names[preference]}. Switch to ${names[nextMode[preference]].toLowerCase()}.`;
      picker.setAttribute("aria-label", label);
      picker.title = label;
      picker.querySelectorAll("[data-theme-icon]").forEach((icon) => {
        icon.toggleAttribute("hidden", icon.dataset.themeIcon !== preference);
      });
    }
    const systemTheme = system.matches ? "dark" : "light";
    const theme = preference === "auto" ? systemTheme : preference;
    if (root.dataset.theme !== theme) {
      root.dataset.theme = theme;
      document.dispatchEvent(new Event("standings:themechange"));
    }
  }

  applyTheme(readPreference());
  system.addEventListener("change", () => applyTheme(preference));
  window.addEventListener("storage", (event) => {
    if (
      event.storageArea === storage &&
      (event.key === storageKey || event.key === null)
    ) {
      applyTheme(readPreference(preference));
    }
  });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted) applyTheme(readPreference(preference));
  });

  document.addEventListener("DOMContentLoaded", () => {
    picker = document.getElementById("appearance-theme");
    if (!picker) return;
    applyTheme(preference);
    picker.hidden = false;
    picker.addEventListener("click", () => {
      applyTheme(nextMode[preference]);
      writeSharedCookie(preference);
      try {
        storage?.setItem(storageKey, preference);
      } catch {
        // Keep the selection active for this page when it cannot be saved.
      }
    });
  });

  // Sync mobile nav drawer backdrop & close on outside tap or Escape.
  function closeNavDrawer() {
    const drawer = document.getElementById("navbarSupportedContent");
    if (drawer && drawer.classList.contains("show")) {
      drawer.classList.remove("show");
      document
        .querySelectorAll('[data-ui-collapse="navbarSupportedContent"]')
        .forEach((btn) => btn.setAttribute("aria-expanded", "false"));
    }
    const backdrop = document.getElementById("apda-mobile-backdrop");
    if (backdrop) {
      backdrop.classList.remove("is-open");
    }
  }

  function syncDrawerBackdrop() {
    const drawer = document.getElementById("navbarSupportedContent");
    if (!drawer) return;
    let backdrop = document.getElementById("apda-mobile-backdrop");
    if (!backdrop) {
      backdrop = document.createElement("div");
      backdrop.id = "apda-mobile-backdrop";
      backdrop.addEventListener("click", closeNavDrawer);
      document.body.appendChild(backdrop);
    }
    backdrop.classList.toggle("is-open", drawer.classList.contains("show"));
  }

  document.addEventListener("DOMContentLoaded", () => {
    const drawer = document.getElementById("navbarSupportedContent");
    if (drawer && typeof MutationObserver === "function") {
      new MutationObserver(syncDrawerBackdrop).observe(drawer, {
        attributes: true,
        attributeFilter: ["class"],
      });
    }
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeNavDrawer();
  });
  document.addEventListener("click", (event) => {
    const drawer = document.getElementById("navbarSupportedContent");
    if (!drawer || !drawer.classList.contains("show")) return;
    if (
      !drawer.contains(event.target) &&
      !event.target.closest('[data-ui-collapse="navbarSupportedContent"]')
    ) {
      closeNavDrawer();
    }
  });
})();
