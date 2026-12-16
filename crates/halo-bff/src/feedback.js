document.addEventListener("DOMContentLoaded", () => {
  const root = document.documentElement;
  const app = document.getElementById("main");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const enabled = () => root.dataset.style !== "material" && !reduced.matches && !document.hidden;

  // One non-interactive reticle spans buttons, including those in scrolling tab strips.
  const control = "button, [role=button], .btn, .gbtn, .id-btn, .fpill, .iconbtn, .repo-rss-btn, " +
    ".split-btn-act, .blob-icon-btn, .ns-icon-btn, .ns-subcard, .ns-tree-row, .cast-folder, .id-side-link, " +
    ".cast-dir > summary, .tree-dir > summary, .tree-file, .repo-book-row, .profile-org-tile, .dash-repo-item, " +
    ".sm-item, .sm-group > summary, .branch-item, .addfile-item, .goto-file-item, .pick-item, .site-account .item, .site-palette-item, " +
    ".branch-btn, .addfile-btn, .clone-pop > summary, .tabs > a, .seg > a, .site-account > summary, " +
    "details.reveal > summary, details.menu > summary";
  const disabled = ":disabled, [aria-disabled=true], [inert]";
  const reticle = document.createElement("div");
  reticle.setAttribute("aria-hidden", "true");
  let target, release, frame, last;
  const bounds = new ResizeObserver(place);
  const state = new MutationObserver(place);

  function dismiss() {
    clearTimeout(release);
    cancelAnimationFrame(frame);
    bounds.disconnect();
    state.disconnect();
    reticle.remove();
    target = last = null;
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
    const hit = event.target.closest(control);
    if (!hit || event.target.closest(disabled)) return;
    const button = hit.closest(".ns-tree-row, .cast-dir > summary, .tree-dir > summary") || hit;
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
      reticle.style.borderRadius = pixel ? getComputedStyle(button).borderRadius : "";
      reticle.classList.toggle("danger", button.matches(".danger"));
      const solid = button.matches(".primary, .clone-pop > summary, details.reveal:not(.ghost,.danger) > summary");
      reticle.classList.toggle("solid", solid || (!pixel && button.matches("header nav .on, .account-choice[aria-pressed=true]")));
      (button.closest("dialog") || document.body).append(reticle);
      bounds.observe(button);
      state.observe(button, {attributes:true, attributeFilter:["disabled", "aria-disabled", "inert"]});
      place();
    }
    if (!target) return;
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
