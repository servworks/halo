(() => {
  function moveFocus(event) {
    const {target, key} = event;
    const vertical = key === "ArrowDown" || key === "ArrowUp";
    if (!vertical && !["ArrowLeft", "ArrowRight", "Home", "End"].includes(key)) return;
    if (vertical && target.matches(".site-account > summary, .site-nav-toggle")) {
      event.preventDefault();
      const ctrl = target.getAttribute("aria-controls");
      const menu = target.matches("summary") ? target.parentElement : (ctrl ? document.getElementById(ctrl) : target.nextElementSibling);
      if (!menu) return;
      if (!menu.open && target.getAttribute("aria-expanded") !== "true") target.click();
      requestAnimationFrame(() => {
        const options = menu.querySelectorAll("button:enabled, a[href]");
        options.item(key === "ArrowDown" ? 0 : options.length - 1)?.focus();
      });
      return;
    }
    if (!target.matches("button, a")) return;
    const group = target.parentElement;
    const account = target.closest("details.site-account[open]");
    const railNav = group.matches("header.site-rail > nav");
    const compact = railNav || group.matches(".site-nav-toggle[aria-expanded=true] + nav");
    const appearGroups = ".account-styles,.account-modes,.account-density,.account-nav-mode,.account-hues,.account-zoom";
    if (vertical && group.matches(appearGroups)) {
      const appearance = group.closest(".account-appearance");
      const groups = appearance ? Array.from(appearance.querySelectorAll(appearGroups)) : [];
      const gi = groups.indexOf(group);
      const nextGroup = gi >= 0 ? groups[gi + (key === "ArrowDown" ? 1 : -1)] : null;
      if (nextGroup) {
        event.preventDefault();
        const col = Math.min(Array.from(group.children).indexOf(target), nextGroup.children.length - 1);
        nextGroup.children[Math.max(0, col)]?.focus();
        return;
      }
    }
    const stacked = account && (vertical || key === "Home" || key === "End");
    if (vertical && !stacked && !compact) return;
    if (!stacked && !group.matches("header > nav,.account-styles,.account-modes,.account-density,.account-nav-mode,.account-hues,.account-zoom,.seg,.prio-seg,.filter-pills,.tabs,.cast-switch,.branch-tabs,.clone-tabs")) return;
    const buttons = Array.from((stacked || group).querySelectorAll(stacked ? "button, a[href]" : ":scope > :is(button,a[href])"))
      .filter(el => el.getClientRects().length && !el.matches(":disabled,[aria-disabled=true]"));
    let index = buttons.indexOf(target);
    if (index < 0 || buttons.length < 2) return;
    if (key === "Home") index = 0;
    else if (key === "End") index = buttons.length - 1;
    else index += key === "ArrowLeft" || key === "ArrowUp" ? -1 : 1;
    event.preventDefault();
    buttons[(index + buttons.length) % buttons.length].focus();
  }
  document.addEventListener("keydown", event => {
    if (event.defaultPrevented || event.isComposing || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
    if (document.querySelector("dialog[open]") || event.target.isContentEditable) return;
    moveFocus(event);
  });

  // The existing link or button stays the row's only primary keyboard target.
  const rows = ".open-row, a.tile, a.ns-subcard";
  const controls = "a, button, input, select, textarea, label, summary, [role=button], [role=link], [contenteditable], [inert]";
  let press, pending;
  function reset() {
    clearTimeout(pending);
    press = null;
  }
  document.addEventListener("pointerdown", event => {
    reset();
    const row = event.target.closest(rows);
    if (!row || event.button !== 0 || !event.isPrimary) return;
    press = {row, x: event.clientX, y: event.clientY, id: event.pointerId,
      control: event.target.closest(controls), start: event.timeStamp};
  }, true);
  document.addEventListener("pointermove", event => {
    if (!press || press.id !== event.pointerId || !event.buttons) return;
    if (Math.hypot(event.clientX - press.x, event.clientY - press.y) > 8) press.moved = true;
  }, {passive: true});
  document.addEventListener("pointercancel", reset, true);
  document.addEventListener("keydown", reset, true);
  window.addEventListener("blur", reset);
  document.addEventListener("click", event => {
    const row = event.target.closest(rows);
    if (!row || event.defaultPrevented || event.button !== 0) return;
    const target = row.matches("a") ? row : row.querySelector(".row-target");
    const control = event.target.closest(controls);
    if (!target || (control && control !== target)) return;
    if (event.detail === 0 && control) return;
    const down = press;
    press = null;
    const selected = () => {
      const selection = window.getSelection();
      return selection && !selection.isCollapsed && selection.containsNode(row, true);
    };
    if (selected() || (down && (down.moved || down.row !== row || down.control !== control ||
        (event.pointerType === "touch" && event.timeStamp - down.start > 500)))) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (event.altKey || event.shiftKey || event.metaKey || event.ctrlKey) return;
    const text = event.pointerType === "mouse" && getComputedStyle(event.target).cursor === "text";
    if (control) {
      if (control !== row || !text) return;
      event.preventDefault();
      event.stopPropagation();
    }
    if (event.detail > 1) return;
    const name = target.textContent;
    const open = () => {
      if (target.isConnected && target.textContent === name && !selected() &&
          !target.closest("[aria-disabled=true], [inert]")) target.click();
    };
    // Let a second click select a word before opening from selectable text.
    if (text) pending = setTimeout(open, 300);
    else open();
  }, true);
})();
