// Material touch feedback and selection motion.
(() => {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const enabled = () => document.documentElement.dataset.style === "material" && !reduced.matches;
  const controls = [
    ".btn", ".gbtn", ".id-btn", ".fpill", ".iconbtn", ".theme-card", ".account-choice",
    ".cast-folder", ".ns-tree-row", ".id-side-link", ".site-account > summary", ".repo-rss-btn",
    ".sm-item", ".repo-book-row", ".tree-file", ".branch-item", ".addfile-item", ".goto-file-item",
    ".cast-dir > summary", ".tree-dir > summary", ".sm-group > summary", ".ns-subcard", ".id-app-card",
    "button.primary", "button.ghost", "button.small", "button.danger", ".prio-btn",
    ".branch-btn", ".addfile-btn", ".clone-pop > summary", ".blob-icon-btn", ".ns-icon-btn", ".split-btn-act",
    "details.reveal > summary", "details.menu > summary", "button[type=submit]", ".actions > button",
    ".site-switch-btn", ".site-search-btn", ".pick-button", ".pick-item", ".site-account .item",
    ".live-pill button", ".toast-x", ".site-palette-item", ".site-palette-kbd", ".who > a.item",
    ":is(header nav,.tabs,.seg,.cast-switch) > :is(button,a)"
  ].join(",");

  function ripple(event) {
    if (!enabled()) return;
    const target = event.target.closest(controls);
    if (!target || event.target.closest(":disabled,[aria-disabled=true],[inert]")) return;
    const rect = target.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const keyboard = event.type === "keydown";
    target.style.setProperty("--ink-x", keyboard ? "50%" : 100 * (event.clientX - rect.left) / rect.width + "%");
    target.style.setProperty("--ink-y", keyboard ? "50%" : 100 * (event.clientY - rect.top) / rect.height + "%");
    if (target.hasAttribute("data-m3-ink")) {
      for (const animation of target.getAnimations({subtree: true})) {
        if (["m3-ripple", "m3-fade"].includes(animation.animationName)) animation.currentTime = 0;
      }
    }
    target.setAttribute("data-m3-ink", "");
  }
  document.addEventListener("pointerdown", event => {
    if (event.button === 0 && event.isPrimary) ripple(event);
  }, {passive: true});
  document.addEventListener("keydown", event => {
    if (!event.repeat && (event.key === " " || event.key === "Enter")) ripple(event);
  });
  function clearInk(event) {
    if (event.animationName !== "m3-fade") return;
    event.target.removeAttribute("data-m3-ink");
    event.target.style.removeProperty("--ink-x");
    event.target.style.removeProperty("--ink-y");
  }
  document.addEventListener("animationend", clearInk);
  document.addEventListener("animationcancel", clearInk);

  // Capture the outgoing shape in the scroll container's coordinate space.
  const pending = new WeakMap();
  document.addEventListener("click", event => {
    if (!enabled() || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const tab = event.target.closest(":is(header nav,.seg,.filter-pills,.tabs,.cast-switch,.account-modes) > :is(a,button)");
    if (!tab) return;
    const previous = tab.parentElement.querySelector(":scope > :is(.on,[aria-pressed=true])");
    if (!previous || previous === tab || previous.offsetTop !== tab.offsetTop ||
        !previous.offsetWidth || !tab.offsetWidth) return;
    const span = previous.offsetWidth / tab.offsetWidth;
    const distance = previous.offsetLeft - tab.offsetLeft + (previous.offsetWidth - tab.offsetWidth) / 2;
    const stretch = Math.min(1, span) + Math.abs(distance) / tab.offsetWidth;
    tab.style.setProperty("--m3-from", distance + "px");
    tab.style.setProperty("--m3-span", span);
    tab.style.setProperty("--m3-stretch", Math.min(2.4, stretch));
    tab.setAttribute("data-m3-travel", "");
    clearTimeout(pending.get(tab));
    pending.set(tab, setTimeout(() => {
      tab.style.removeProperty("--m3-from");
      tab.style.removeProperty("--m3-span");
      tab.style.removeProperty("--m3-stretch");
      tab.removeAttribute("data-m3-travel");
      pending.delete(tab);
    }, 600));
  }, true);
})();
