const ALLOWED_PREFIXES = [
  "/core/debaters/",
  "/core/schools/",
  "/core/teams/",
  "/core/tournaments/",
  "/core/videos/",
  "/core/motions/",
  "/core/resources/",
  "/core/toty",
  "/core/soty",
  "/core/noty",
  "/core/coty",
  "/DOTY",
  "/stats/",
];

const BLOCKED_SUBSTRINGS = [
  "/create",
  "/edit",
  "/delete",
  "/random",
  "/my-resources",
  "/autocomplete",
  "/tab-cards",
  "/partnership-paths",
  "/import",
  "/data-entry",
  "/merge",
  "/claim",
  "/logout",
];

function isPrefetchable(anchor) {
  if (
    !anchor ||
    anchor.target === "_blank" ||
    anchor.hasAttribute("download")
  ) {
    return false;
  }
  const href = anchor.getAttribute("href");
  if (!href || href.startsWith("#")) return false;
  let url;
  try {
    url = new URL(anchor.href, window.location.href);
  } catch {
    return false;
  }
  if (url.origin !== window.location.origin) return false;
  if (
    url.pathname === window.location.pathname &&
    url.search === window.location.search
  ) {
    return false;
  }
  const { pathname } = url;
  const allowed =
    pathname === "/" ||
    pathname === "/games/" ||
    ALLOWED_PREFIXES.some((prefix) => pathname.startsWith(prefix));
  if (!allowed) return false;
  if (BLOCKED_SUBSTRINGS.some((segment) => pathname.includes(segment))) {
    return false;
  }
  return true;
}

export default function initHoverPrefetch() {
  if (
    typeof HTMLScriptElement !== "undefined" &&
    typeof HTMLScriptElement.supports === "function" &&
    HTMLScriptElement.supports("speculationrules")
  ) {
    return;
  }
  if (navigator.connection?.saveData) return;

  const prefetched = new Set();
  let hoverTimer = null;

  const prefetchUrl = (url) => {
    if (prefetched.has(url)) return;
    prefetched.add(url);
    const link = document.createElement("link");
    link.rel = "prefetch";
    link.as = "document";
    link.href = url;
    document.head.append(link);
  };

  document.addEventListener(
    "pointerenter",
    (event) => {
      const anchor = event.target?.closest?.("a[href]");
      if (!isPrefetchable(anchor)) return;
      clearTimeout(hoverTimer);
      hoverTimer = window.setTimeout(() => {
        prefetchUrl(anchor.href);
      }, 65);
    },
    true,
  );

  document.addEventListener(
    "pointerleave",
    (event) => {
      if (event.target?.closest?.("a[href]")) {
        clearTimeout(hoverTimer);
      }
    },
    true,
  );

  document.addEventListener(
    "touchstart",
    (event) => {
      const anchor = event.target?.closest?.("a[href]");
      if (isPrefetchable(anchor)) {
        prefetchUrl(anchor.href);
      }
    },
    { capture: true, passive: true },
  );
}
