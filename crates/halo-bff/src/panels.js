// Retain the frame, never the menu contents, after a native close or a view unmount.
(() => {
  const root = document.documentElement;
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const panels = new Map(), exits = new Map();
  const transient = ".site-palette, .modal-card, .site-account > div, details.menu > div, " +
    ".site-nav-toggle + nav, .id-drawer, .ns-drawer, .addfile-drawer, .desk-drawer, .ws-pop, details.reveal > .panel, " +
    ".pick-menu, .branch-menu, .clone-menu, .goto-file-menu, .addfile-menu, .topo-inspector, .symbol-outline";

  function close(panel, last) {
    panels.delete(panel);
    resize.unobserve(panel);
    if (!panels.size) changes.disconnect();
    if (!last.box || reduced.matches || document.hidden || last.style !== root.dataset.style) return;
    const frame = document.createElement("div");
    frame.className = "panel-exit";
    frame.inert = true;
    frame.setAttribute("aria-hidden", "true");
    Object.assign(frame.style, last.box);
    for (const [key, value] of last.captions) frame.style.setProperty(key, value);
    document.body.append(frame);
    exits.set(panel, frame);
    const finish = () => {
      frame.remove();
      if (exits.get(panel) === frame) exits.delete(panel);
    };
    Promise.allSettled(frame.getAnimations({subtree:true}).map(a => a.finished)).then(finish);
  }

  function measure() {
    for (const [panel, last] of panels) {
      const box = panel.getBoundingClientRect();
      if (!panel.isConnected || !box.width || !box.height || panel.closest("details:not([open])")) {
        close(panel, last);
        continue;
      }
      const zoom = root.currentCSSZoom || parseFloat(root.style.zoom) || 1;
      last.box = {
        left: box.left / zoom + "px", top: box.top / zoom + "px",
        width: box.width / zoom + "px", height: box.height / zoom + "px"
      };
    }
  }

  const resize = new ResizeObserver(measure);
  const changes = new MutationObserver(measure);
  const entrances = new Set(["ts-arrive", "pixel-form", "m3-enter", "m3-drawer", "m3-expand"]);
  document.addEventListener("animationstart", event => {
    if (!entrances.has(event.animationName) || event.pseudoElement) return;
    const panel = event.target;
    if (!panel.matches(transient) || reduced.matches || !panel.isConnected) return;
    exits.get(panel)?.remove();
    const css = getComputedStyle(panel);
    const captions = root.dataset.style === "tsugumori"
      ? ["--ts-unit", "--ts-code", "--ts-size"].map(k => [k, css.getPropertyValue(k)]) : [];
    panels.set(panel, {style:root.dataset.style, captions});
    resize.observe(panel);
    changes.observe(document.getElementById("main"), {
      childList:true, subtree:true, attributes:true, attributeFilter:["open", "hidden", "aria-expanded"]
    });
    measure();
  });
  document.addEventListener("animationend", event => {
    if (entrances.has(event.animationName) && panels.has(event.target)) measure();
  });
  document.addEventListener("scroll", measure, true);
  window.addEventListener("resize", measure);
  function reset() {
    changes.disconnect();
    resize.disconnect();
    panels.clear();
    for (const frame of exits.values()) frame.remove();
    exits.clear();
  }
  new MutationObserver(records => {
    if (records[0].oldValue !== root.dataset.style) reset();
  }).observe(root, {attributeOldValue:true, attributeFilter:["data-style"]});
  reduced.addEventListener("change", reset);
  document.addEventListener("visibilitychange", reset);
})();
