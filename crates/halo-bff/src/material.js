// Material touch feedback and tab motion.
(() => {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const enabled = () => document.documentElement.dataset.style === "material" && !reduced.matches;
  const controls = [
    ".btn", ".gbtn", ".id-btn", ".fpill", ".iconbtn", ".theme-card", ".account-choice",
    ".cast-folder", ".ns-tree-row", ".id-side-link", ".site-account > summary",
    "button.primary", "button.ghost", "button.small", "button.danger", ".prio-btn",
    ".branch-btn", ".addfile-btn", ".clone-pop > summary", ".blob-icon-btn", ".ns-icon-btn", ".split-btn-act",
    "details.reveal > summary", "details.menu > summary", "button[type=submit]", ".actions > button",
    ".site-switch-btn", ".site-search-btn", ":is(header nav,.tabs,.seg,.cast-switch) > :is(button,a)"
  ].join(",");

  function ripple(event) {
    if (!enabled()) return;
    const target = event.target.closest(controls);
    if (!target || target.matches(":disabled,[aria-disabled=true]")) return;
    const rect = target.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const keyboard = event.type === "keydown";
    target.style.setProperty("--ink-x", keyboard ? "50%" : 100 * (event.clientX - rect.left) / rect.width + "%");
    target.style.setProperty("--ink-y", keyboard ? "50%" : 100 * (event.clientY - rect.top) / rect.height + "%");
    if (target.hasAttribute("data-m3-ink")) {
      for (const animation of target.getAnimations({subtree: true})) {
        if (animation.animationName === "m3-ripple") animation.currentTime = 0;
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
    if (event.animationName !== "m3-ripple") return;
    event.target.removeAttribute("data-m3-ink");
    event.target.style.removeProperty("--ink-x");
    event.target.style.removeProperty("--ink-y");
  }
  document.addEventListener("animationend", clearInk);
  document.addEventListener("animationcancel", clearInk);

  // Measure the outgoing tab before the router changes the selection.
  document.addEventListener("click", event => {
    if (!enabled()) return;
    const tab = event.target.closest(":is(.tabs,.cast-switch) > :is(a,button)");
    if (!tab) return;
    const previous = tab.parentElement.querySelector(":scope > :is(.on,[aria-pressed=true])");
    if (!previous || previous === tab || previous.offsetTop !== tab.offsetTop || !tab.offsetWidth) return;
    const distance = previous.offsetLeft - tab.offsetLeft + (previous.offsetWidth - tab.offsetWidth) / 2;
    tab.style.setProperty("--m3-from", distance + "px");
    tab.style.setProperty("--m3-span", previous.offsetWidth / tab.offsetWidth);
    setTimeout(() => {
      tab.style.removeProperty("--m3-from");
      tab.style.removeProperty("--m3-span");
    }, 600);
  }, true);
})();
