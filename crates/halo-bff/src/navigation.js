(() => {
  function moveFocus(event) {
    const {target, key} = event;
    const vertical = key === "ArrowDown" || key === "ArrowUp";
    if (!vertical && !["ArrowLeft", "ArrowRight", "Home", "End"].includes(key)) return;
    if (vertical && target.matches(".site-account > summary, .site-nav-toggle")) {
      event.preventDefault();
      const menu = target.matches("summary") ? target.parentElement : target.nextElementSibling;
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
    const compact = group.matches(".site-nav-toggle[aria-expanded=true] + nav");
    if (vertical && group.matches(".account-styles,.account-modes")) {
      const peer = key === "ArrowDown" ? group.nextElementSibling : group.previousElementSibling;
      if (peer?.matches(".account-styles,.account-modes")) {
        event.preventDefault();
        peer.children[Array.from(group.children).indexOf(target)]?.focus();
        return;
      }
    }
    const stacked = account && (vertical || key === "Home" || key === "End");
    if (vertical && !stacked && !compact) return;
    if (!stacked && !group.matches("header > nav,.account-styles,.account-modes,.seg,.filter-pills,.tabs,.cast-switch,.branch-tabs,.clone-tabs")) return;
    const buttons = Array.from((stacked || group).querySelectorAll(stacked ? "button, a[href]" : ":scope > :is(button,a[href])"))
      .filter(el => el.getClientRects().length && !el.matches(":disabled,[aria-disabled=true]"));
    let index = buttons.indexOf(target);
    if (index < 0 || buttons.length < 2) return;
    if (key === "Home") index = 0;
    else if (key === "End") index = buttons.length - 1;
    else if (key === "ArrowDown" && group.matches(".account-modes")) index = buttons.findIndex(el => !el.matches(".account-choice"));
    else if (key === "ArrowUp" && group.matches(".account-styles")) index = -1;
    else index += key === "ArrowLeft" || key === "ArrowUp" ? -1 : 1;
    event.preventDefault();
    buttons[(index + buttons.length) % buttons.length].focus();
  }
  document.addEventListener("keydown", event => {
    if (event.defaultPrevented || event.isComposing || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
    if (document.querySelector("dialog[open]") || event.target.isContentEditable) return;
    moveFocus(event);
  });
})();
