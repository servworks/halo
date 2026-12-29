// Material selection motion.
(() => {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const enabled = () => document.documentElement.dataset.style === "material" && !reduced.matches;

  // Capture the outgoing shape in the scroll container's coordinate space.
  const pending = new WeakMap();
  document.addEventListener("click", event => {
    if (!enabled() || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const tab = event.target.closest(":is(header:not(.site-rail) nav,.seg,.filter-pills,.tabs,.cast-switch,.account-modes,.account-density,.account-nav-mode) > :is(a,button)");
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
