// EVA title decode. Keep the actual labels, link targets and line boxes intact.
document.addEventListener("DOMContentLoaded", () => {
  const root = document.documentElement;
  const app = document.getElementById("main");
  const reduce = matchMedia("(prefers-reduced-motion: reduce)");
  const heading = ".repo-title-name, .band > .head > .title, .id-head > .id-title, .org-band-title, h2.profile-name, #gate-title";
  const symbols = "!<>-_/[]{}=+*^?#";
  const random = (low, high) => low + Math.random() * (high - low);
  const segmenter = typeof Intl.Segmenter === "function" && new Intl.Segmenter();
  const letters = text => segmenter ? Array.from(segmenter.segment(text), s => s.segment) : Array.from(text);
  let title, brand, parts = [], signature, idle, swap, tick, clearSwap, light;

  function finish() {
    clearTimeout(tick);
    for (const part of parts) part.removeAttribute("data-ts-frame");
  }

  function decode(single = false) {
    const runs = parts.map(part => letters(part.textContent));
    const positions = runs.flatMap((run, i) => run.map((letter, j) => ({letter, i, j})))
      .filter(p => /[\p{L}\p{N}]/u.test(p.letter));
    if (!positions.length) return;
    const cells = single ? [positions[Math.floor(random(0, positions.length))]] : positions;
    const start = performance.now();
    function paint() {
      const elapsed = performance.now() - start;
      const step = Math.floor(elapsed / 40);
      const settled = single ? 0 : Math.max(0, step - 7);
      if (single ? elapsed >= 145 : settled >= Math.min(cells.length, 10)) return finish();
      const frame = runs.map(run => run.slice());
      for (let k = settled; k < cells.length; k++) {
        const {i, j} = cells[k];
        frame[i][j] = symbols[(k * 7 + step * 11) % symbols.length];
      }
      parts.forEach((part, i) => {
        const value = frame[i].join("");
        if (value !== part.textContent) part.dataset.tsFrame = value;
        else part.removeAttribute("data-ts-frame");
      });
      tick = setTimeout(paint, 40);
    }
    paint();
  }

  function pulse() {
    title.toggleAttribute("data-ts-light", true);
    light = setTimeout(() => title.removeAttribute("data-ts-light"), 480);
    if (!title.matches(":hover, :focus-within")) decode(true);
    idle = setTimeout(pulse, random(11000, 18000));
  }

  function swapName() {
    if (!brand.matches(":hover, :focus")) {
      brand.toggleAttribute("data-ts-swap", true);
      clearSwap = setTimeout(() => brand.removeAttribute("data-ts-swap"), 860);
    }
    swap = setTimeout(swapName, random(15000, 24000));
  }

  const visible = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (entry.target === title) {
        clearTimeout(idle);
        if (entry.isIntersecting) idle = setTimeout(pulse, random(4500, 9000));
        else finish();
      } else if (entry.target === brand) {
        clearTimeout(swap);
        if (entry.isIntersecting) swap = setTimeout(swapName, random(8000, 13000));
      }
    }
  });

  function sync(enter = true) {
    const name = app.querySelector("header:not(.site-rail) > a, header.site-rail .rail-brand");
    if (brand !== name) {
      if (brand) visible.unobserve(brand);
      clearTimeout(swap);
      clearTimeout(clearSwap);
      brand = name;
      if (brand) visible.observe(brand);
    }
    const next = app.querySelector(heading);
    const labels = next ? (next.matches(".profile-name, #gate-title") ? [next] :
      [...next.querySelectorAll(":scope > :is(a, strong, span:not([class]))")]) : [];
    const key = labels.map(el => el.textContent).join("/");
    if (title === next && key === signature && labels.every((el,i) => el === parts[i])) return;
    finish();
    clearTimeout(idle);
    clearTimeout(light);
    if (title) {
      title.removeAttribute("data-ts-light");
      visible.unobserve(title);
    }
    title = next;
    parts = labels;
    signature = key;
    if (title && key) {
      visible.observe(title);
      if (enter) decode();
    }
  }

  const changes = new MutationObserver(records => {
    if (!brand?.isConnected || (title && !title.isConnected) ||
        records.some(r => title ? title.contains(r.target) : r.addedNodes.length > 0)) sync();
  });
  let active = false;
  function update(event) {
    const enabled = root.dataset.style === "tsugumori" && !reduce.matches && !document.hidden;
    if (active === enabled) return;
    active = enabled;
    if (active) {
      changes.observe(app, {childList:true, characterData:true, subtree:true});
      sync(event?.type !== "visibilitychange");
    } else {
      changes.disconnect();
      visible.disconnect();
      finish();
      clearTimeout(light);
      title?.removeAttribute("data-ts-light");
      clearTimeout(idle);
      clearTimeout(swap);
      clearTimeout(clearSwap);
      brand?.removeAttribute("data-ts-swap");
      title = brand = null;
      parts = [];
    }
  }
  new MutationObserver(update).observe(root, {attributes:true, attributeFilter:["data-style"]});
  document.addEventListener("visibilitychange", update);
  reduce.addEventListener("change", update);
  update();
});
