document.addEventListener("DOMContentLoaded", () => {
  const root = document.documentElement;
  const app = document.getElementById("main");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const enabled = () => root.dataset.style !== "material" && !reduced.matches && !document.hidden;

  const control = [
    "button", "[role=button]", "summary:not(.prose summary)", ".btn", ".gbtn", ".id-btn", ".fpill", ".iconbtn",
    ".repo-rss-btn", ".split-btn-act", "a.split-btn-count", ".blob-icon-btn", ".ns-icon-btn", ".ns-subcard",
    ".ns-tree-row", ".cast-folder", ".id-side-link", ".tree-file", ".repo-book-row", ".profile-org-tile",
    ".dash-repo-item", ".sm-item", ".branch-item", ".addfile-item", ".goto-file-item", ".pick-item",
    ".site-account .item", ".site-palette-item", ".branch-btn", ".addfile-btn", ".tabs > a", ".seg > a",
    "header nav > a", ".dash-tab", ".id-app-card", "a.id-chip", "a.chip", ".who > a.item", ".theme-card", ".account-choice"
  ].join(",");
  const disabled = ":disabled, [aria-disabled=true], [inert]";

  function controlFor(element) {
    const hit = element.closest(control);
    if (!hit || element.closest(disabled)) return null;
    return hit.closest(".ns-tree-row, .cast-dir > summary, .tree-dir > summary") || hit;
  }

  function ripple(event) {
    if (root.dataset.style !== "material" || reduced.matches || document.hidden) return;
    const target = controlFor(event.target);
    if (!target) return;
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

  // One non-interactive reticle spans buttons, including those in scrolling tab strips.
  const reticle = document.createElement("div");
  reticle.setAttribute("aria-hidden", "true");
  let target, release, frame, last;
  const bounds = new ResizeObserver(place);
  const state = new MutationObserver(place);

  function dismiss() {
    clearTimeout(release);
    cancelAnimationFrame(frame);
    app.removeEventListener("pointermove", trackPixels);
    bounds.disconnect();
    state.disconnect();
    reticle.remove();
    target = last = null;
  }

  // Pointer coordinates and the cached rectangle are both in viewport pixels.
  function trackPixels(event) {
    if (!last || !target.contains(event.target)) return;
    const {box, zoom} = last;
    const pointer = event.type.startsWith("pointer");
    const x = pointer ? Math.round((event.clientX - box.left) / zoom) + "px" : "50%";
    const y = pointer ? Math.round((event.clientY - box.top) / zoom) + "px" : "50%";
    reticle.style.setProperty("--px-x", x);
    reticle.style.setProperty("--px-y", y);
    if (event.type === "pointerdown" || event.type === "keydown") reticle.style.setProperty("--px-hit", x);
  }

  function place() {
    if (!target) return;
    const box = target.getBoundingClientRect();
    if (!box.width || !box.height || target.matches(disabled)) return dismiss();
    const zoom = root.currentCSSZoom || parseFloat(root.style.zoom) || 1;
    if (last && last.zoom === zoom && last.box.x === box.x && last.box.y === box.y &&
        last.box.width === box.width && last.box.height === box.height) return;
    last = {box, zoom};
    const leg = Math.min(10, Math.floor(Math.min(box.width, box.height) / (3 * zoom)));
    reticle.style.setProperty("--ts-leg", leg + "px");
    Object.assign(reticle.style, {
      left: box.left / zoom + "px", top: box.top / zoom + "px",
      width: box.width / zoom + "px", height: box.height / zoom + "px"
    });
  }

  function feedback(event) {
    if (!enabled() || (event.type === "pointerdown" && event.button !== 0)) return;
    const button = controlFor(event.target);
    if (!button) return;
    const press = event.type === "pointerdown" || event.type === "keydown";
    if (event.type === "keydown" && (event.repeat || ![" ", "Enter"].includes(event.key))) return;
    if (event.type === "focusin" && !event.target.matches(":focus-visible")) return;
    if (event.type === "pointerover" && event.pointerType === "touch") return;
    if (button === target && !press) return;
    clearTimeout(release);
    if (target !== button) {
      dismiss();
      target = button;
      const pixel = root.dataset.style !== "tsugumori";
      reticle.className = pixel ? "pixel-feedback" : "ts-reticle";
      if (pixel) app.addEventListener("pointermove", trackPixels, {passive: true});
      reticle.style.borderRadius = pixel ? getComputedStyle(button).borderRadius : "";
      reticle.classList.toggle("danger", button.matches(".danger"));
      const solid = button.matches(".primary, .clone-pop > summary, details.reveal:not(.ghost,.danger) > summary");
      reticle.classList.toggle("solid", solid || button.matches("header:not(.site-rail) nav .on, .account-choice[aria-pressed=true]"));
      (button.closest("dialog") || document.body).append(reticle);
      bounds.observe(button);
      state.observe(button, {attributes:true, attributeFilter:["disabled", "aria-disabled", "inert"]});
      place();
    }
    if (!target) return;
    if (reticle.classList.contains("pixel-feedback")) trackPixels(event);
    cancelAnimationFrame(frame);
    const until = performance.now() + 480;
    function follow(now) {
      place();
      if (target && now < until) frame = requestAnimationFrame(follow);
    }
    frame = requestAnimationFrame(follow);
    const sweep = document.createElement("span");
    reticle.classList.toggle("down", press);
    if (press) sweep.className = "scan";
    reticle.replaceChildren(sweep);
    if (press && reticle.classList.contains("pixel-feedback")) {
      for (let column = 1; column <= 5; column++) {
        const pixel = document.createElement("i");
        pixel.style.setProperty("--column", column);
        reticle.append(pixel);
      }
    }
  }

  for (const type of ["pointerover", "pointerdown", "focusin", "keydown"]) {
    app.addEventListener(type, feedback, true);
  }
  app.addEventListener("pointerout", event => {
    if (!target?.contains(event.target) || target.contains(event.relatedTarget)) return;
    if (event.pointerType === "touch") release = setTimeout(dismiss, 380);
    else if (!target.matches(":focus-visible, :has(:focus-visible)")) dismiss();
  }, true);
  app.addEventListener("focusout", event => {
    if (target?.contains(event.target) && !target.matches(":hover")) dismiss();
  }, true);
  for (const type of ["pointerup", "keyup"]) {
    window.addEventListener(type, () => reticle.classList.remove("down"), true);
  }
  window.addEventListener("pointercancel", dismiss, true);
  window.addEventListener("blur", dismiss);
  window.addEventListener("resize", place);
  app.addEventListener("animationend", place);
  app.addEventListener("transitionend", place);
  document.addEventListener("scroll", place, true);

  new MutationObserver(() => {
    if (!enabled() || (reticle.classList.contains("ts-reticle") !== (root.dataset.style === "tsugumori"))) dismiss();
  }).observe(root, {attributes:true, attributeFilter:["data-style"]});
  reduced.addEventListener("change", dismiss);
  document.addEventListener("visibilitychange", dismiss);
});
